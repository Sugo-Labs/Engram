#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Secuencias del servicio y de la entrada de arranque heredada, con el doble del sistema: qué
//! programas se lanzan (y en qué orden) y qué se le cuenta al usuario. NADA de esto toca el sistema:
//! ni el registro de Windows, ni la carpeta de configuración, ni el demonio en marcha.

mod doble_servicio;

use doble_servicio::{
    correr, definicion, orden_en_esta_maquina, Escenario, RespuestaPrograma, SistemaDoble,
};
use engram_motor::json::leer;
use engram_motor::servicio::definicion::unir;
use engram_motor::servicio::windows::NOMBRE_VBS;
use engram_motor::servicio::{
    crear, Definicion, Ejecucion, EntradaDeArranque, PlataformaServicio, Registro,
};
use std::path::PathBuf;

const RAIZ: &str = "/opt/engram";
const OTRA: &str = "/home/u/otra-instalacion";
const SUPERVISADAS: [PlataformaServicio; 2] = [PlataformaServicio::Linux, PlataformaServicio::Mac];

fn def() -> Definicion {
    definicion(RAIZ, "/home/sugo", "/nada/daemon.log")
}

fn entrada(plataforma: PlataformaServicio) -> Box<dyn EntradaDeArranque> {
    crear(plataforma, def()).unwrap()
}

/// La unidad y el plist tal como los escribía la 5.2.0, con su `WorkingDirectory` en `raiz`.
fn fichero_heredado(plataforma: PlataformaServicio, raiz: &str) -> (PathBuf, String) {
    match plataforma {
        PlataformaServicio::Linux => (
            unir("/home/sugo", &[".config", "systemd", "user", "engram.service"]).into(),
            format!(
                "[Unit]\nDescription=SUGO Engram — daemon de memoria asociativa local\n\n[Service]\nType=simple\nExecStart=\"{raiz}/bin/engram\" \"demonio\"\nWorkingDirectory={raiz}\nRestart=on-failure\n\n[Install]\nWantedBy=default.target\n"
            ),
        ),
        _ => (
            unir(
                "/home/sugo",
                &["Library", "LaunchAgents", "es.sugo.engram.plist"],
            )
            .into(),
            format!(
                "<plist version=\"1.0\">\n<dict>\n    <key>Label</key>\n    <string>es.sugo.engram</string>\n    <key>WorkingDirectory</key>\n    <string>{raiz}</string>\n    <key>KeepAlive</key>\n    <true/>\n</dict>\n</plist>\n"
            ),
        ),
    }
}

/// El valor `Run` que dice `dato`, como lo contesta `reg query`.
fn salida_de_reg_query(dato: &str) -> RespuestaPrograma {
    RespuestaPrograma {
        prefijo: "reg query".into(),
        ejecucion: Ejecucion {
            status: Some(0),
            stdout: format!("\r\n    SUGO Engram Daemon    REG_SZ    {dato}\r\n\r\n"),
            ..Default::default()
        },
    }
}

/// El valor `Run` propio en la forma `programa` (`wscript.exe` a secas o por su ruta).
fn valor_propio(programa: &str) -> String {
    format!("{programa} \"{}\"", unir(RAIZ, &["data", NOMBRE_VBS]))
}

/// Un sistema con la entrada propia de `plataforma` registrada.
fn con_entrada(plataforma: PlataformaServicio) -> Escenario {
    let mut e = Escenario::default();
    if plataforma == PlataformaServicio::Windows {
        e.programas
            .push(salida_de_reg_query(&valor_propio("wscript.exe")));
    } else {
        let (ruta, texto) = fichero_heredado(plataforma, RAIZ);
        e.artefacto = ruta.clone();
        e.existe_artefacto = true;
        e.contenidos.push((ruta, texto));
    }
    e
}

/// Un demonio con PID que acepta el cierre.
fn con_demonio(mut e: Escenario) -> Escenario {
    e.demonio = Some(leer(r#"{"pid":42}"#).unwrap());
    e.apagado_ok = true;
    e
}

fn falla(prefijo: &str, status: i32, stderr: &str) -> RespuestaPrograma {
    RespuestaPrograma {
        prefijo: prefijo.to_string(),
        ejecucion: Ejecucion {
            status: Some(status),
            stderr: stderr.to_string(),
            ..Default::default()
        },
    }
}

fn posicion(lineas: &[String], empieza: &str) -> usize {
    lineas
        .iter()
        .position(|l| l.starts_with(empieza))
        .unwrap_or(usize::MAX)
}

fn cambios(lineas: &[String]) -> Vec<&String> {
    lineas
        .iter()
        .filter(|l| {
            [
                "ejecutar reg delete",
                "ejecutar systemctl --user disable",
                "borrar ",
                "apagar_demonio",
            ]
            .iter()
            .any(|p| l.starts_with(p))
                || l.starts_with("ejecutar launchctl bootout")
        })
        .collect()
}

fn quitar(plataforma: PlataformaServicio, d: &SistemaDoble) -> (Result<bool, String>, Vec<String>) {
    let mut dicho = Vec::new();
    let r = entrada(plataforma)
        .quitar_si_es_propia(d, &mut |m| dicho.push(m.texto))
        .map_err(|e| e.to_string());
    (r, dicho)
}

// ── Reconocer y quitar la entrada heredada ───────────────────────────────────────────────────────

#[test]
fn windows_quita_la_entrada_propia_en_sus_dos_formas_y_despues_su_lanzador() {
    for programa in ["wscript.exe", r"C:\Windows\System32\wscript.exe"] {
        let mut e = Escenario::default();
        e.programas
            .push(salida_de_reg_query(&valor_propio(programa)));
        let d = SistemaDoble::nuevo(e);
        assert_eq!(quitar(PlataformaServicio::Windows, &d).0, Ok(true));
        let l = d.lineas();
        let borra_valor = posicion(&l, "ejecutar reg delete ");
        let borra_vbs = posicion(&l, "borrar ");
        assert!(borra_valor < borra_vbs && borra_vbs < l.len(), "{l:?}");
        assert!(l[borra_vbs].ends_with(NOMBRE_VBS), "{l:?}");
    }
}

#[test]
fn linux_y_mac_quitan_la_unidad_y_el_plist_que_escribia_la_5_2_0() {
    for plataforma in SUPERVISADAS {
        let d = SistemaDoble::nuevo(con_entrada(plataforma));
        assert_eq!(
            entrada(plataforma).consultar(&d),
            Registro::Propia,
            "{plataforma:?}"
        );
        assert_eq!(quitar(plataforma, &d).0, Ok(true), "{plataforma:?}");
        let l = d.lineas();
        let parada = match plataforma {
            PlataformaServicio::Linux => "ejecutar systemctl --user disable --now engram",
            _ => "ejecutar launchctl bootout gui/501/es.sugo.engram",
        };
        assert!(posicion(&l, parada) < posicion(&l, "borrar "), "{l:?}");
    }
}

/// Ajena, ilegible o ausente: no se toca nada.
#[test]
fn lo_ajeno_lo_ilegible_y_lo_ausente_no_se_tocan() {
    let mut casos = Vec::new();
    let mut ajena = Escenario::default();
    ajena.programas.push(salida_de_reg_query(
        r#"wscript.exe "D:\Otra\data\daemon-launcher.vbs""#,
    ));
    casos.push((PlataformaServicio::Windows, ajena));
    let mut ilegible = Escenario::default();
    ilegible.programas.push(RespuestaPrograma {
        prefijo: "reg query".into(),
        ejecucion: Ejecucion::default(),
    });
    casos.push((PlataformaServicio::Windows, ilegible));
    let mut ausente = Escenario::default();
    ausente.programas.push(falla("reg query", 1, ""));
    casos.push((PlataformaServicio::Windows, ausente));
    for plataforma in SUPERVISADAS {
        let mut ajena = con_entrada(plataforma);
        ajena.contenidos = vec![fichero_heredado(plataforma, OTRA)];
        casos.push((plataforma, ajena));
        let mut ilegible = con_entrada(plataforma);
        ilegible.contenidos.clear();
        casos.push((plataforma, ilegible));
        // La que no dice de qué carpeta es pudo escribirla el usuario.
        let mut sin_raiz = con_entrada(plataforma);
        sin_raiz.contenidos[0].1 = "ExecStart=engram demonio\n".to_string();
        casos.push((plataforma, sin_raiz));
        casos.push((plataforma, Escenario::default()));
    }
    for (plataforma, e) in casos {
        let d = SistemaDoble::nuevo(e);
        let (r, dicho) = quitar(plataforma, &d);
        assert_eq!(r, Ok(false), "{plataforma:?}");
        assert!(dicho.is_empty(), "{dicho:?}");
        assert!(cambios(&d.lineas()).is_empty(), "{:?}", d.lineas());
    }
}

/// Con el valor vivo o sin poder releerlo, un lanzador borrado dejaría una entrada apuntando a la
/// nada: se conserva y no se anuncia la baja.
#[test]
fn windows_sin_baja_confirmada_no_borra_el_lanzador() {
    let persiste = Ejecucion {
        status: Some(0),
        ..Default::default()
    };
    for tras_borrar in [persiste, Ejecucion::default()] {
        let mut e = con_entrada(PlataformaServicio::Windows);
        e.tras_borrar = Some(tras_borrar);
        let d = SistemaDoble::nuevo(e);
        let (r, dicho) = quitar(PlataformaServicio::Windows, &d);
        assert!(r.unwrap_err().contains("No se pudo confirmar"));
        assert!(dicho.is_empty(), "{dicho:?}");
        assert_eq!(
            posicion(&d.lineas(), "borrar "),
            usize::MAX,
            "{:?}",
            d.lineas()
        );
    }
}

/// `quitar` a secas es solo la entrada: lo usa el relevo, que no borra nada de la 4.x.
#[test]
fn windows_quitar_la_entrada_no_borra_el_lanzador() {
    let d = SistemaDoble::nuevo(con_entrada(PlataformaServicio::Windows));
    entrada(PlataformaServicio::Windows)
        .quitar(&d, &mut |_| {})
        .unwrap();
    let l = d.lineas();
    assert!(posicion(&l, "ejecutar reg delete ") < l.len(), "{l:?}");
    assert_eq!(posicion(&l, "borrar "), usize::MAX, "{l:?}");
}

// ── Parar y arrancar ─────────────────────────────────────────────────────────────────────────────

/// El supervisor relanzaría al demonio: la entrada propia se quita ANTES de pedir el cierre.
#[test]
fn parar_quita_antes_la_entrada_que_supervisa() {
    for plataforma in SUPERVISADAS {
        let d = SistemaDoble::nuevo(con_demonio(con_entrada(plataforma)));
        let (codigo, out, err) = correr(plataforma, &def(), &["stop"], &d);
        assert_eq!((codigo, err.as_str()), (0, ""), "{out}");
        let l = d.lineas();
        assert!(
            posicion(&l, "borrar ") < posicion(&l, "apagar_demonio service stop"),
            "{l:?}"
        );
        assert!(
            out.contains("se ha quitado el arranque automático"),
            "{out}"
        );
        assert!(out.contains("daemon detenido."), "{out}");
    }
}

#[test]
fn parar_sigue_por_la_tuberia_si_no_puede_quitar_la_entrada() {
    let mut e = con_demonio(con_entrada(PlataformaServicio::Linux));
    e.programas
        .push(falla("systemctl", 1, "Failed to connect to bus"));
    let d = SistemaDoble::nuevo(e);
    let (codigo, out, _) = correr(PlataformaServicio::Linux, &def(), &["stop"], &d);
    assert_eq!(codigo, 0, "{out}");
    assert!(
        out.contains("no se pudo quitar el arranque automático"),
        "{out}"
    );
    assert!(out.contains("daemon apagado limpiamente"), "{out}");
}

#[test]
fn parar_no_toca_la_entrada_de_windows_ni_la_de_otra_instalacion() {
    let windows = con_entrada(PlataformaServicio::Windows);
    let mut ajena = con_entrada(PlataformaServicio::Linux);
    ajena.contenidos = vec![fichero_heredado(PlataformaServicio::Linux, OTRA)];
    for (plataforma, e) in [
        (PlataformaServicio::Windows, windows),
        (PlataformaServicio::Linux, ajena),
    ] {
        let d = SistemaDoble::nuevo(con_demonio(e));
        let (codigo, out, _) = correr(plataforma, &def(), &["stop"], &d);
        assert_eq!(codigo, 0, "{out}");
        assert_eq!(cambios(&d.lineas()), ["apagar_demonio service stop"]);
        assert_eq!(out, "✓ daemon apagado limpiamente (admin.shutdown).\n");
    }
}

#[test]
fn parar_termina_por_pid_al_que_no_acepta_el_cierre() {
    let mut e = con_demonio(Escenario::default());
    e.apagado_ok = false;
    e.sondeos_vivo_tras_cierre = 0;
    let d = SistemaDoble::nuevo(e);
    let (_, out, _) = correr(PlataformaServicio::Windows, &def(), &["stop"], &d);
    assert!(d.lineas().contains(&"terminar_proceso 42".to_string()));
    assert!(out.contains("terminado por PID 42"), "{out}");
}

#[test]
fn reiniciar_no_lanza_el_nuevo_hasta_que_el_viejo_ha_salido() {
    let mut e = con_demonio(Escenario::default());
    e.anotar_esperas = true;
    e.sondeos_vivo_tras_cierre = 3;
    let d = SistemaDoble::nuevo(e);
    let (codigo, out, _) = correr(PlataformaServicio::Windows, &def(), &["restart"], &d);
    assert_eq!(codigo, 0, "{out}");
    let l = d.lineas();
    let salio = posicion(&l, "sondear salida listo");
    let lanzo = posicion(&l, "lanzar_demonio Respetar");
    assert!(salio < lanzo && lanzo < l.len(), "{l:?}");
    assert_eq!(l.last().unwrap(), "sondear respuesta listo");
    assert!(out.ends_with("✓ daemon lanzado.\n"), "{out}");
}

#[test]
fn reiniciar_con_un_demonio_que_no_sale_falla_sin_lanzar_nada_ni_matar() {
    let mut e = con_demonio(Escenario::default());
    e.no_sale = true;
    let d = SistemaDoble::nuevo(e);
    let (codigo, out, err) = correr(PlataformaServicio::Windows, &def(), &["restart"], &d);
    assert_eq!((codigo, out.as_str()), (1, ""));
    assert!(err.contains("no ha terminado en 30 s"), "{err}");
    let l = d.lineas();
    assert!(
        !l.iter()
            .any(|x| x.starts_with("lanzar_demonio") || x.starts_with("terminar_proceso")),
        "{l:?}"
    );
}

#[test]
fn arrancar_con_el_demonio_en_marcha_no_lanza_otro_y_lo_dice() {
    let d = SistemaDoble::nuevo(con_demonio(Escenario::default()));
    let (codigo, out, _) = correr(PlataformaServicio::Windows, &def(), &["start"], &d);
    assert_eq!(codigo, 0);
    assert!(out.contains("ya estaba en marcha"), "{out}");
    assert_eq!(posicion(&d.lineas(), "lanzar_demonio"), usize::MAX);
}

#[test]
fn si_el_nuevo_no_responde_se_dice_en_vez_de_lanzado() {
    let e = Escenario {
        no_responde: true,
        ..Escenario::default()
    };
    let d = SistemaDoble::nuevo(e);
    let (codigo, out, err) = correr(PlataformaServicio::Windows, &def(), &["start"], &d);
    assert_eq!(codigo, 1);
    assert!(err.contains("no responde tras 60 s"), "{err}");
    assert!(!out.contains("daemon lanzado"), "{out}");
}

// ── status ───────────────────────────────────────────────────────────────────────────────────────

/// `status` solo mira: dice si queda una entrada (propia, con la orden que la quita; ajena, con su
/// ruta; o sin poder comprobar) y el JSON no la cuenta.
#[test]
fn status_cuenta_la_entrada_que_queda_sin_tocar_nada() {
    let mut ajena = Escenario::default();
    ajena.programas.push(salida_de_reg_query(
        r#"wscript.exe "D:\Otra Instalación\data\daemon-launcher.vbs""#,
    ));
    let mut ilegible = Escenario::default();
    ilegible.programas.push(RespuestaPrograma {
        prefijo: "reg query".into(),
        ejecucion: Ejecucion::default(),
    });
    let mut ausente = Escenario::default();
    ausente.programas.push(falla("reg query", 1, ""));
    let quita = orden_en_esta_maquina(RAIZ, "instalar --apply");
    for (e, esperado) in [
        (
            con_entrada(PlataformaServicio::Windows),
            Some(quita.as_str()),
        ),
        (ajena, Some(r"(ruta D:\Otra Instalación)")),
        (ilegible, Some("No se pudo comprobar")),
        (ausente, None),
    ] {
        let d = SistemaDoble::nuevo(e);
        let (codigo, out, _) = correr(PlataformaServicio::Windows, &def(), &["status"], &d);
        assert_eq!(codigo, 0);
        match esperado {
            Some(t) => assert!(out.contains(t), "{t}: {out}"),
            None => assert!(!out.contains("arranque automático"), "{out}"),
        }
        let (_, json, _) = correr(
            PlataformaServicio::Windows,
            &def(),
            &["status", "--json"],
            &d,
        );
        assert!(
            json.starts_with(r#"{"running":false,"daemon_status":null,"log":"#),
            "{json}"
        );
        assert!(cambios(&d.lineas()).is_empty(), "{:?}", d.lineas());
    }
}
