#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Secuencia de operaciones de cada orden del servicio de arranque, con el doble del sistema: qué
//! se escribe, qué programas se lanzan (y con qué argumentos) y qué se le cuenta al usuario, en los
//! casos de ya instalado, no instalado, demonio vivo y demonio muerto. NADA de esto toca el sistema:
//! ni el registro de Windows, ni la carpeta de configuración, ni el demonio en marcha.
//!
//! Las expectativas están escritas a mano (sobreviven a Node); la comparación contra las secuencias
//! de Node es `servicio_diferencial.rs`.

mod doble_servicio;

use doble_servicio::{
    correr, definicion, orden_en_esta_maquina, Escenario, RespuestaPrograma, SistemaDoble,
};
use engram_motor::json::leer;
use engram_motor::servicio::{
    crear, linux, macos, windows, Ejecucion, OrdenLanzada, PlataformaServicio, Servicio,
};

fn orden() -> OrdenLanzada {
    OrdenLanzada::demonio_de_rust("/opt/engram/bin/engram")
}

fn servicio(plataforma: PlataformaServicio) -> Box<dyn Servicio> {
    crear(
        plataforma,
        definicion(
            "/opt/engram",
            "/home/sugo",
            None,
            orden(),
            "/nada/daemon.log",
        ),
    )
    .unwrap()
}

fn escenario(plataforma: PlataformaServicio) -> Escenario {
    let def = definicion(
        "/opt/engram",
        "/home/sugo",
        None,
        orden(),
        "/nada/daemon.log",
    );
    let artefacto = match plataforma {
        PlataformaServicio::Windows => windows::artefactos(&def, "wscript.exe").ruta_vbs,
        PlataformaServicio::Linux => linux::artefactos(&def).ruta_unidad,
        PlataformaServicio::Mac => macos::artefactos(&def).ruta_plist,
    };
    Escenario {
        artefacto: artefacto.into(),
        ..Default::default()
    }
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

/// Las anotaciones como líneas legibles (sin el contenido de lo escrito, que ya cubre el diferencial).
fn resumen(doble: &SistemaDoble) -> Vec<String> {
    doble
        .anotaciones()
        .into_iter()
        .map(|a| match a[0].as_str() {
            "escribir" => format!("escribir {}", a[1]),
            _ => a.join(" "),
        })
        .collect()
}

// ── Windows ──────────────────────────────────────────────────────────────────────────────────────

#[test]
fn windows_instalar_escribe_el_lanzador_y_registra_la_clave() {
    let s = servicio(PlataformaServicio::Windows);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Windows));
    let (salida, error) = correr(s.as_ref(), "install", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert!(r[0].starts_with("escribir ") && r[0].ends_with("daemon-launcher.vbs"));
    assert!(r[1].starts_with(
        "ejecutar reg add HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run /v SUGO Engram Daemon /t REG_SZ /d wscript.exe \""
    ));
    assert!(r[1].ends_with(" /f"));
    assert_eq!(r.len(), 2);
    assert!(salida.starts_with(
        "✓ registrado en el arranque de sesión (HKCU\\…\\Run «SUGO Engram Daemon», sin admin).\n  Lanzador oculto: "
    ));
    let arrancar = orden_en_esta_maquina("/opt/engram", "servicio start");
    assert!(salida.contains(&format!(
        "  Arráncalo ahora sin reiniciar sesión: {arrancar}\n"
    )));
}

#[test]
fn windows_instalar_con_reg_fallando_devuelve_el_error_de_reg() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas
        .push(falla("reg add", 1, "  Acceso denegado \r\n"));
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "install", &d);
    assert_eq!(
        error.as_deref(),
        Some("reg add falló (código 1): Acceso denegado")
    );
    assert_eq!(salida, "");
}

#[test]
fn windows_parar_con_demonio_vivo_pide_el_apagado_limpio_y_nada_mas() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.demonio = Some(leer(r#"{"pid":42}"#).unwrap());
    e.apagado_ok = true;
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "stop", &d);
    assert_eq!(error, None);
    assert_eq!(resumen(&d), ["apagar_demonio service stop"]);
    assert_eq!(salida, "✓ daemon apagado limpiamente (admin.shutdown).\n");
}

#[test]
fn windows_parar_si_no_acepta_el_apagado_mata_por_pid() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.demonio = Some(leer(r#"{"pid":42}"#).unwrap());
    let d = SistemaDoble::nuevo(e);
    let (salida, _) = correr(s.as_ref(), "stop", &d);
    assert_eq!(
        resumen(&d),
        [
            "apagar_demonio service stop",
            "consultar_demonio",
            "terminar_proceso 42"
        ]
    );
    assert_eq!(
        salida,
        "⚠ daemon terminado por PID 42 (no respondió al apagado limpio).\n"
    );
}

#[test]
fn windows_parar_con_demonio_muerto_avisa_sin_matar_nada() {
    let s = servicio(PlataformaServicio::Windows);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Windows));
    let (salida, error) = correr(s.as_ref(), "stop", &d);
    assert_eq!(error, None);
    assert_eq!(
        resumen(&d),
        ["apagar_demonio service stop", "consultar_demonio"]
    );
    assert_eq!(
        salida,
        "⚠ no había daemon en marcha que detener (o no respondió por IPC).\n"
    );
}

#[test]
fn windows_parar_sin_pid_entero_no_termina_ningun_proceso() {
    let s = servicio(PlataformaServicio::Windows);
    for estado in [r#"{"pid":1.5}"#, r#"{"pid":"7"}"#, r#"{}"#] {
        let mut e = escenario(PlataformaServicio::Windows);
        e.demonio = Some(leer(estado).unwrap());
        let d = SistemaDoble::nuevo(e);
        correr(s.as_ref(), "stop", &d);
        assert!(
            !resumen(&d).iter().any(|l| l.contains("terminar_proceso")),
            "{estado}"
        );
    }
}

#[test]
fn windows_desinstalar_registrado_para_consulta_borra_clave_y_lanzador() {
    let s = servicio(PlataformaServicio::Windows);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Windows));
    let (salida, error) = correr(s.as_ref(), "uninstall", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert_eq!(r[0], "apagar_demonio service stop");
    assert_eq!(r[1], "consultar_demonio");
    assert!(r[2].starts_with("ejecutar reg query "));
    assert!(r[3].starts_with("ejecutar reg delete ") && r[3].ends_with(" /f"));
    // La baja se RELEE antes de tocar el lanzador (relectura = r[4]).
    assert!(r[4].starts_with("ejecutar reg query "));
    assert!(r[5].starts_with("borrar ") && r[5].ends_with("daemon-launcher.vbs"));
    assert!(salida.ends_with(
        "✓ entrada de arranque «SUGO Engram Daemon» eliminada (registro + lanzador).\n"
    ));
}

#[test]
fn windows_desinstalar_sin_entrada_no_ejecuta_reg_delete_pero_si_borra_el_lanzador() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(falla("reg query", 1, "no se encontró"));
    let d = SistemaDoble::nuevo(e);
    let (_, error) = correr(s.as_ref(), "uninstall", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert!(!r.iter().any(|l| l.contains("reg delete")));
    assert!(r.last().unwrap().starts_with("borrar "));
}

#[test]
fn windows_arrancar_exige_el_lanzador_y_lo_ejecuta_con_wscript() {
    let s = servicio(PlataformaServicio::Windows);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Windows));
    let (_, error) = correr(s.as_ref(), "start", &d);
    assert!(error
        .unwrap()
        .contains("— ¿instalaste el servicio? (engram servicio install)"));
    assert_eq!(resumen(&d).len(), 1); // solo la comprobación `existe`

    let mut e = escenario(PlataformaServicio::Windows);
    e.existe_artefacto = true;
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "start", &d);
    assert_eq!(error, None);
    assert!(resumen(&d)[1].starts_with("ejecutar wscript.exe "));
    assert_eq!(
        salida,
        "✓ daemon lanzado (oculto) vía daemon-launcher.vbs.\n"
    );
}

#[test]
fn reiniciar_es_parar_y_luego_arrancar() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.existe_artefacto = true;
    e.apagado_ok = true;
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "restart", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert_eq!(r[0], "apagar_demonio service stop");
    assert!(r[1].starts_with("existe "));
    assert!(r[2].starts_with("ejecutar wscript.exe "));
    assert!(salida.starts_with("✓ daemon apagado limpiamente"));
    assert!(salida.ends_with("vía daemon-launcher.vbs.\n"));
}

#[test]
fn reiniciar_no_arranca_si_parar_falla() {
    let s = servicio(PlataformaServicio::Linux);
    let mut e = escenario(PlataformaServicio::Linux);
    e.programas.push(falla(
        "systemctl --user stop",
        5,
        "Unit engram.service not loaded.",
    ));
    let d = SistemaDoble::nuevo(e);
    let (_, error) = correr(s.as_ref(), "restart", &d);
    assert_eq!(
        error.as_deref(),
        Some("systemctl --user stop falló (código 5): Unit engram.service not loaded.")
    );
    assert!(!resumen(&d)
        .iter()
        .any(|l| l.contains("systemctl --user start")));
}

// ── Parar de verdad y arrancar comprobado ────────────────────────────────────────────────────────
//
// Causa raíz: `restart` decía «apagado» y «lanzado» con el demonio viejo todavía cerrando la base;
// el nuevo se encontraba al viejo vivo y se retiraba. La parada espera a que el viejo SALGA, el
// arranque a que el nuevo RESPONDA, y ninguna de las dos mata a nadie. Las esperas del doble son
// de tiempo virtual: estas pruebas no duermen.

/// Escenario de Windows con lanzador, demonio con PID que acepta el apagado y sondeos anotados.
fn windows_con_demonio_que_cierra() -> Escenario {
    let mut e = escenario(PlataformaServicio::Windows);
    e.existe_artefacto = true;
    e.apagado_ok = true;
    e.demonio = Some(leer(r#"{"pid":42}"#).unwrap());
    e.anotar_esperas = true;
    e
}

fn cuenta(r: &[String], linea: &str) -> usize {
    r.iter().filter(|l| l.as_str() == linea).count()
}

#[test]
fn reiniciar_no_lanza_el_nuevo_hasta_que_el_viejo_ha_salido() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = windows_con_demonio_que_cierra();
    e.sondeos_vivo_tras_cierre = 3;
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "restart", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    let pidio = r
        .iter()
        .position(|l| l == "apagar_demonio service stop")
        .unwrap();
    let salio = r.iter().position(|l| l == "sondear salida listo").unwrap();
    let lanzo = r
        .iter()
        .position(|l| l.starts_with("ejecutar wscript.exe "))
        .unwrap();
    assert_eq!(cuenta(&r, "sondear salida pendiente"), 3, "{r:?}");
    assert!(pidio < salio && salio < lanzo, "{r:?}");
    // Y solo cuando el nuevo responde se dice «lanzado».
    assert_eq!(r.last().unwrap(), "sondear respuesta listo");
    assert!(
        salida.starts_with("✓ daemon apagado limpiamente"),
        "{salida}"
    );
    assert!(salida.ends_with("vía daemon-launcher.vbs.\n"), "{salida}");
}

#[test]
fn reiniciar_con_un_demonio_que_no_sale_falla_sin_lanzar_nada_ni_matar() {
    for plataforma in [PlataformaServicio::Windows, PlataformaServicio::Linux] {
        let s = servicio(plataforma);
        let mut e = windows_con_demonio_que_cierra();
        e.artefacto = escenario(plataforma).artefacto;
        e.no_sale = true;
        let d = SistemaDoble::nuevo(e);
        let (salida, error) = correr(s.as_ref(), "restart", &d);
        let error = error.expect("debe fallar");
        assert!(
            error.contains("no ha terminado en 30 s") && error.contains("no se mata"),
            "{error}"
        );
        let r = resumen(&d);
        assert!(
            !r.iter().any(|l| l.contains("wscript")
                || l.contains("systemctl --user start")
                || l.contains("terminar_proceso")),
            "{r:?}"
        );
        // «Apagado» no se dijo: el demonio sigue ahí.
        assert_eq!(salida, "");
    }
}

#[test]
fn parar_no_dice_apagado_hasta_que_ha_salido() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = windows_con_demonio_que_cierra();
    e.sondeos_vivo_tras_cierre = 2;
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "stop", &d);
    assert_eq!(error, None);
    assert_eq!(
        resumen(&d),
        [
            "apagar_demonio service stop",
            "sondear salida pendiente",
            "sondear salida pendiente",
            "sondear salida listo"
        ]
    );
    assert_eq!(salida, "✓ daemon apagado limpiamente (admin.shutdown).\n");
}

#[test]
fn arrancar_espera_a_que_el_nuevo_responda_antes_de_decir_lanzado() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = windows_con_demonio_que_cierra();
    e.sondeos_hasta_responder = 2;
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "start", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert_eq!(cuenta(&r, "sondear respuesta pendiente"), 2, "{r:?}");
    assert_eq!(r.last().unwrap(), "sondear respuesta listo");
    assert_eq!(
        salida,
        "✓ daemon lanzado (oculto) vía daemon-launcher.vbs.\n"
    );
}

#[test]
fn si_el_nuevo_no_responde_se_dice_en_vez_de_lanzado() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = windows_con_demonio_que_cierra();
    e.no_responde = true;
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "restart", &d);
    let error = error.expect("debe fallar");
    assert!(error.contains("no responde tras 60 s"), "{error}");
    assert!(!salida.contains("daemon lanzado"), "{salida}");
}

// ── Linux ────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn linux_instalar_verifica_systemd_escribe_la_unidad_y_la_habilita() {
    let s = servicio(PlataformaServicio::Linux);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Linux));
    let (salida, error) = correr(s.as_ref(), "install", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert_eq!(r[0], "ejecutar systemctl --user --version");
    assert!(r[1].starts_with("crear_carpetas "));
    assert!(r[2].starts_with("escribir ") && r[2].ends_with("engram.service"));
    assert_eq!(r[3], "ejecutar systemctl --user daemon-reload");
    assert_eq!(r[4], "ejecutar systemctl --user enable --now engram");
    assert_eq!(r.len(), 5);
    assert!(salida.starts_with(
        "✓ unit «engram.service» instalada, habilitada y arrancada (relanza si falla).\n  Unit: "
    ));
    assert!(salida.ends_with("loginctl enable-linger $USER (opcional, decides tú).\n"));
}

#[test]
fn linux_sin_systemctl_o_sin_bus_da_el_remedio_y_no_toca_nada() {
    let s = servicio(PlataformaServicio::Linux);
    let mut e = escenario(PlataformaServicio::Linux);
    e.programas.push(RespuestaPrograma {
        prefijo: "systemctl".into(),
        ejecucion: Ejecucion {
            status: None,
            no_encontrado: true,
            ..Default::default()
        },
    });
    let d = SistemaDoble::nuevo(e);
    let (_, error) = correr(s.as_ref(), "install", &d);
    assert!(error
        .unwrap()
        .starts_with("systemctl no está instalado: este SO no usa systemd"));
    assert_eq!(resumen(&d).len(), 1);

    let mut e = escenario(PlataformaServicio::Linux);
    e.programas.push(falla(
        "systemctl",
        1,
        "Failed to connect to bus: No medium found",
    ));
    let d = SistemaDoble::nuevo(e);
    let (_, error) = correr(s.as_ref(), "stop", &d);
    assert!(error
        .unwrap()
        .starts_with("systemd de usuario no disponible («Failed to connect to bus»)"));
    assert_eq!(resumen(&d).len(), 1);
}

#[test]
fn linux_desinstalar_tolera_que_disable_falle_y_borra_la_unidad() {
    let s = servicio(PlataformaServicio::Linux);
    let mut e = escenario(PlataformaServicio::Linux);
    e.programas.push(falla(
        "systemctl --user disable",
        1,
        "Unit file engram.service does not exist.",
    ));
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "uninstall", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert_eq!(r[1], "ejecutar systemctl --user disable --now engram");
    assert!(r[2].starts_with("borrar "));
    assert_eq!(r[3], "ejecutar systemctl --user daemon-reload");
    assert_eq!(
        salida,
        "✓ unit «engram.service» deshabilitada y eliminada.\n"
    );
}

#[test]
fn linux_estado_registrado_y_no_registrado() {
    let s = servicio(PlataformaServicio::Linux);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Linux));
    let r = s.esta_registrado(&d);
    assert!(!r.registrado);
    let instalar = orden_en_esta_maquina("/opt/engram", "servicio install");
    assert!(r.detalle.ends_with(&format!("(instálala: {instalar})")));
    assert_eq!(resumen(&d).len(), 1); // sin unidad no se pregunta a systemd

    let mut e = escenario(PlataformaServicio::Linux);
    e.existe_artefacto = true;
    e.programas.push(RespuestaPrograma {
        prefijo: "systemctl --user is-enabled".into(),
        ejecucion: Ejecucion {
            status: Some(1),
            stdout: "disabled\n".into(),
            ..Default::default()
        },
    });
    let d = SistemaDoble::nuevo(e);
    let r = s.esta_registrado(&d);
    assert!(r.registrado);
    assert_eq!(r.detalle, "unit «engram.service» (disabled)");
}

#[test]
fn el_informe_humano_de_linux_lleva_el_recordatorio_y_el_de_windows_no() {
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Linux));
    let (texto, _) = correr(servicio(PlataformaServicio::Linux).as_ref(), "status", &d);
    assert!(
        texto.ends_with("  24/7 sin sesión abierta: loginctl enable-linger $USER (opcional).\n")
    );
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Windows));
    let (texto, _) = correr(servicio(PlataformaServicio::Windows).as_ref(), "status", &d);
    assert!(!texto.contains("enable-linger"));
}

#[test]
fn el_estado_consulta_primero_el_registro_y_luego_el_demonio() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.demonio = Some(leer(r#"{"version":"4.22.0"}"#).unwrap());
    let d = SistemaDoble::nuevo(e);
    let estado = s.estado(&d);
    assert!(estado.registro.registrado);
    assert!(estado.demonio.is_some());
    let r = resumen(&d);
    assert!(r[0].starts_with("ejecutar reg query "));
    assert_eq!(r[1], "consultar_demonio");
    // `status` informa, no altera: ni escribe, ni borra, ni apaga.
    assert_eq!(r.len(), 2);
}

/// La salida de `reg query` con el valor propio apuntando a `dato`.
fn salida_de_reg_query(dato: &str) -> RespuestaPrograma {
    RespuestaPrograma {
        prefijo: "reg query".into(),
        ejecucion: Ejecucion {
            status: Some(0),
            stdout: format!(
                "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    SUGO Engram Daemon    REG_SZ    {dato}\r\n\r\n"
            ),
            ..Default::default()
        },
    }
}

/// Causa raíz: `status` daba «instalado» leyendo la clave `Run` global sin mirar a qué raíz
/// apunta. Con la entrada de OTRA instalación debe decirlo (y su ruta), no llamarla suya; con la
/// propia, o sin dato que comparar, sigue siendo «instalado». Solo lectura: el registro es el doble.
#[test]
fn windows_status_distingue_el_servicio_propio_del_de_otra_instalacion() {
    let s = servicio(PlataformaServicio::Windows);
    let def = definicion(
        "/opt/engram",
        "/home/sugo",
        None,
        orden(),
        "/nada/daemon.log",
    );
    let propio = windows::artefactos(&def, "wscript.exe").valor_run;

    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(salida_de_reg_query(&propio));
    let r = s.esta_registrado(&SistemaDoble::nuevo(e));
    assert!(r.registrado && r.es_propio() && r.ajeno.is_none(), "{r:?}");

    // Sin dato que comparar (salida vacía): como antes, propio. No se acusa sin prueba.
    let r = s.esta_registrado(&SistemaDoble::nuevo(escenario(PlataformaServicio::Windows)));
    assert!(r.registrado && r.es_propio());

    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(salida_de_reg_query(
        r#"wscript.exe "D:\Otra Instalación\Engram\data\daemon-launcher.vbs""#,
    ));
    let d = SistemaDoble::nuevo(e);
    let estado = s.estado(&d);
    assert!(estado.registro.registrado && !estado.registro.es_propio());
    assert_eq!(
        estado.registro.ajeno.as_deref(),
        Some(r"D:\Otra Instalación\Engram")
    );
    assert!(estado
        .registro
        .detalle
        .contains(r"otra instalación (ruta D:\Otra Instalación\Engram)"));
    let json = engram_motor::servicio::informe::estado_json(&estado).unwrap();
    assert!(json.starts_with(r#"{"installed":false,"#), "{json}");
    assert!(
        json.contains(r#""otra_instalacion":"D:\\Otra Instalación\\Engram""#),
        "{json}"
    );
    let (texto, _) = correr(s.as_ref(), "status", &d);
    assert!(
        texto.contains("✗ hay un servicio registrado por otra instalación"),
        "{texto}"
    );
    // Solo lectura: `status` no escribe, borra ni lanza nada más que la consulta.
    assert!(resumen(&d)
        .iter()
        .all(|l| l.starts_with("ejecutar reg query") || l == "consultar_demonio"));
}

/// Causa raíz: `install` y `uninstall` operaban sobre la entrada de arranque de otra instalación
/// (la de Node, p. ej.) porque el supervisor es global por usuario. Con entrada ajena se niegan
/// SIN escribir, borrar ni parar nada; con la propia, o sin entrada, proceden. La sustitución
/// anunciada (el relevo) usa `instalar` a secas y no pasa por esta guarda.
#[test]
fn registrar_y_retirar_se_niegan_ante_una_entrada_ajena_y_no_tocan_nada() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(salida_de_reg_query(
        r#"wscript.exe "D:\Otra Instalación\Engram\data\daemon-launcher.vbs""#,
    ));
    let d = SistemaDoble::nuevo(e);
    let mut sin_mensajes = |_m: engram_motor::servicio::Mensaje| {};
    for r in [
        s.registrar_propio(&d, &mut sin_mensajes),
        s.retirar_propio(&d, &mut sin_mensajes),
    ] {
        assert_eq!(
            r,
            Err(engram_motor::error::ErrorServicio::EntradaAjena {
                ruta: r#"D:\Otra Instalación\Engram"#.into()
            })
        );
    }
    // Solo se consultó el registro: ni `reg add`/`reg delete`, ni escritura, ni apagado.
    assert!(
        resumen(&d)
            .iter()
            .all(|l| l.starts_with("ejecutar reg query")),
        "{:?}",
        resumen(&d)
    );

    // Entrada propia: procede (es el `install` de siempre).
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Windows));
    assert!(s.registrar_propio(&d, &mut sin_mensajes).is_ok());
    assert!(resumen(&d)
        .iter()
        .any(|l| l.starts_with("ejecutar reg add")));
}

/// Causa raíz: la unidad de systemd y el plist se llaman igual para todas las instalaciones del
/// usuario, así que `install`/`uninstall` podían pisar la de Node sin que `status` ni nadie lo
/// dijera. Su `WorkingDirectory` dice de quién es: otra raíz es ajena (y se niegan), la propia o
/// sin dato legible es propia.
#[test]
fn linux_y_mac_reconocen_la_entrada_de_otra_instalacion_por_su_directorio_de_trabajo() {
    let mut sin_mensajes = |_m: engram_motor::servicio::Mensaje| {};
    for plataforma in [PlataformaServicio::Linux, PlataformaServicio::Mac] {
        let s = servicio(plataforma);
        let con = |trabajo: &str| {
            let mut e = escenario(plataforma);
            e.existe_artefacto = true;
            let texto = match plataforma {
                PlataformaServicio::Linux => format!(
                    "[Service]
ExecStart=\"node\" \"{trabajo}/bin/engramd.js\"
WorkingDirectory={trabajo}
"
                ),
                _ => format!(
                    "<dict><key>WorkingDirectory</key>
    <string>{trabajo}</string></dict>"
                ),
            };
            e.contenidos.push((e.artefacto.clone(), texto));
            SistemaDoble::nuevo(e)
        };
        // De otra instalación: ajena, con su ruta, y install/uninstall se niegan sin escribir.
        let d = con("/home/u/engram-node");
        let r = s.esta_registrado(&d);
        assert!(r.registrado && !r.es_propio(), "{plataforma:?} {r:?}");
        assert_eq!(r.ajeno.as_deref(), Some("/home/u/engram-node"));
        assert!(matches!(
            s.registrar_propio(&d, &mut sin_mensajes),
            Err(engram_motor::error::ErrorServicio::EntradaAjena { .. })
        ));
        assert!(matches!(
            s.retirar_propio(&d, &mut sin_mensajes),
            Err(engram_motor::error::ErrorServicio::EntradaAjena { .. })
        ));
        assert!(
            resumen(&d)
                .iter()
                .all(|l| !l.starts_with("escribir") && !l.starts_with("borrar")),
            "{:?}",
            resumen(&d)
        );
        // De esta (misma raíz, con barra final): propia.
        let r = s.esta_registrado(&con("/opt/engram/"));
        assert!(r.registrado && r.es_propio(), "{plataforma:?} {r:?}");
        // Sin contenido legible: propia (ante la duda no se acusa).
        let mut e = escenario(plataforma);
        e.existe_artefacto = true;
        assert!(s.esta_registrado(&SistemaDoble::nuevo(e)).es_propio());
    }
}

// ── macOS ────────────────────────────────────────────────────────────────────────────────────────

#[test]
fn mac_instalar_usa_bootstrap_y_cae_a_load_si_falla() {
    let s = servicio(PlataformaServicio::Mac);
    let mut e = escenario(PlataformaServicio::Mac);
    e.programas
        .push(falla("launchctl bootstrap", 5, "Bootstrap failed"));
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "install", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert!(r[0].starts_with("crear_carpetas "));
    assert!(r[1].starts_with("escribir ") && r[1].ends_with("es.sugo.engram.plist"));
    assert_eq!(r[2], "uid");
    assert!(r[3].starts_with("ejecutar launchctl bootstrap gui/501 "));
    assert!(r[4].starts_with("ejecutar launchctl load -w "));
    assert!(salida.starts_with("✓ LaunchAgent «es.sugo.engram» instalado y cargado"));
}

#[test]
fn mac_instalar_con_las_dos_vias_fallando_junta_los_dos_motivos() {
    let s = servicio(PlataformaServicio::Mac);
    let mut e = escenario(PlataformaServicio::Mac);
    e.programas.push(falla("launchctl bootstrap", 5, " uno "));
    e.programas.push(falla("launchctl load", 1, " dos "));
    let d = SistemaDoble::nuevo(e);
    let (_, error) = correr(s.as_ref(), "install", &d);
    assert_eq!(
        error.as_deref(),
        Some("launchctl no pudo cargar el agente: uno / dos")
    );
}

#[test]
fn mac_parar_descarga_el_agente_y_avisa_si_no_estaba_cargado() {
    let s = servicio(PlataformaServicio::Mac);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Mac));
    let (salida, _) = correr(s.as_ref(), "stop", &d);
    assert_eq!(
        resumen(&d),
        ["uid", "ejecutar launchctl bootout gui/501/es.sugo.engram"]
    );
    assert_eq!(
        salida,
        "✓ daemon detenido (launchctl bootout; volverá al próximo login).\n"
    );

    let mut e = escenario(PlataformaServicio::Mac);
    e.programas
        .push(falla("launchctl bootout", 3, "No such process"));
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "stop", &d);
    assert_eq!(error, None);
    assert!(resumen(&d)[2].starts_with("ejecutar launchctl unload "));
    assert!(salida.starts_with("⚠ solicitud de parada enviada"));
}

#[test]
fn mac_parar_con_las_dos_descargas_fallando_mira_si_sigue_cargado() {
    let s = servicio(PlataformaServicio::Mac);
    // Sigue cargado (`print` responde): es un fallo, no un «ya estaba parado».
    let mut e = escenario(PlataformaServicio::Mac);
    e.programas.push(falla("launchctl bootout", 3, "x"));
    e.programas
        .push(falla("launchctl unload", 5, " no se pudo "));
    let d = SistemaDoble::nuevo(e);
    let (_, error) = correr(s.as_ref(), "stop", &d);
    assert_eq!(
        error.as_deref(),
        Some("launchctl unload falló (código 5): no se pudo")
    );
    // Launchd ya no lo conoce (`print` falla): no había nada que parar.
    let mut e = escenario(PlataformaServicio::Mac);
    e.programas.push(falla("launchctl bootout", 3, "x"));
    e.programas.push(falla("launchctl unload", 5, "y"));
    e.programas.push(falla("launchctl print", 113, "z"));
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "stop", &d);
    assert_eq!(error, None);
    assert!(salida.starts_with("⚠ solicitud de parada enviada"));
}

#[test]
fn mac_arrancar_tolera_el_bootstrap_pero_no_el_kickstart() {
    let s = servicio(PlataformaServicio::Mac);
    let mut e = escenario(PlataformaServicio::Mac);
    e.programas
        .push(falla("launchctl bootstrap", 37, "already bootstrapped"));
    e.programas
        .push(falla("launchctl kickstart", 113, " no existe "));
    let d = SistemaDoble::nuevo(e);
    let (_, error) = correr(s.as_ref(), "start", &d);
    assert_eq!(
        error.as_deref(),
        Some("launchctl kickstart falló: no existe — ¿instalaste el servicio? (engram servicio install)")
    );
    assert_eq!(resumen(&d)[0], "uid");
}

#[test]
fn mac_desinstalar_descarga_y_borra_el_plist() {
    let s = servicio(PlataformaServicio::Mac);
    let d = SistemaDoble::nuevo(escenario(PlataformaServicio::Mac));
    let (salida, _) = correr(s.as_ref(), "uninstall", &d);
    let r = resumen(&d);
    assert_eq!(r[1], "ejecutar launchctl bootout gui/501/es.sugo.engram");
    assert!(r[2].starts_with("borrar "));
    assert_eq!(
        salida,
        "✓ LaunchAgent «es.sugo.engram» descargado y plist eliminado.\n"
    );
}

// ── Baja confirmada y autorreparación de la entrada de arranque (Windows) ────────────────────────

/// Respuesta de `reg query` que nunca llega a hacerse (sin código de salida), como un `reg` ausente.
fn reg_sin_lanzar() -> Ejecucion {
    Ejecucion {
        status: None,
        stderr: "spawn reg ENOENT".to_string(),
        no_encontrado: true,
        ..Default::default()
    }
}

/// Causa raíz: el lanzador se borraba tras `reg delete` sin comprobar que el valor había
/// desaparecido; con el valor vivo, Windows Script Host avisaba de un fichero inexistente en cada
/// inicio de sesión. Si la relectura dice que SIGUE, el error es veraz y el lanzador se conserva.
#[test]
fn windows_desinstalar_con_el_valor_persistente_no_borra_el_lanzador() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.tras_borrar = Some(Ejecucion {
        status: Some(0),
        ..Default::default()
    });
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "uninstall", &d);
    let error = error.expect("debe fallar");
    assert!(
        error.contains("No se pudo confirmar") && error.contains("sigue presente"),
        "{error}"
    );
    assert!(
        !resumen(&d).iter().any(|l| l.starts_with("borrar ")),
        "{:?}",
        resumen(&d)
    );
    assert!(!salida.contains("eliminada"), "{salida}");
}

/// Igual con la relectura imposible: sin saber si el valor sigue, no se borra el lanzador.
#[test]
fn windows_desinstalar_con_la_relectura_ilegible_no_borra_el_lanzador() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.tras_borrar = Some(reg_sin_lanzar());
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "uninstall", &d);
    let error = error.expect("debe fallar");
    assert!(
        error.contains("No se pudo confirmar") && error.contains("spawn reg ENOENT"),
        "{error}"
    );
    assert!(!resumen(&d).iter().any(|l| l.starts_with("borrar ")));
    assert!(!salida.contains("eliminada"), "{salida}");
}

/// Un segundo desinstalar (valor ya inexistente) sigue siendo idempotente: no hay `reg delete` ni
/// relectura, y el lanzador se borra.
#[test]
fn windows_doble_desinstalar_sigue_siendo_idempotente() {
    let s = servicio(PlataformaServicio::Windows);
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(falla("reg query", 1, "no se encontró"));
    let d = SistemaDoble::nuevo(e);
    let (salida, error) = correr(s.as_ref(), "uninstall", &d);
    assert_eq!(error, None);
    let r = resumen(&d);
    assert_eq!(
        r.iter()
            .filter(|l| l.starts_with("ejecutar reg query"))
            .count(),
        1
    );
    assert!(r.last().unwrap().starts_with("borrar "));
    assert!(salida.contains("eliminada"), "{salida}");
}

/// Ejecuta la autorreparación sobre `d` y devuelve los avisos y el error.
fn sanear(s: &dyn Servicio, d: &SistemaDoble) -> (Vec<String>, Option<String>) {
    let mut avisos = Vec::new();
    let r = s.sanear_entrada_huerfana(d, &mut |m| avisos.push(m.texto));
    (avisos, r.err().map(|e| e.to_string()))
}

/// Los cinco casos de la autorreparación: solo una entrada PROPIA cuyo lanzador ya no existe se
/// retira (y se avisa de cómo volver a registrarla); en cualquier otro caso no se toca nada.
#[test]
fn windows_sanear_solo_retira_la_entrada_propia_sin_lanzador() {
    let s = servicio(PlataformaServicio::Windows);
    let def = definicion(
        "/opt/engram",
        "/home/sugo",
        None,
        orden(),
        "/nada/daemon.log",
    );
    let propio = windows::artefactos(&def, "wscript.exe").valor_run;
    let ajeno = r#"wscript.exe "D:\Otra Instalación\Engram\data\daemon-launcher.vbs""#;
    let hay_delete = |d: &SistemaDoble| resumen(d).iter().any(|l| l.contains("reg delete"));

    // 1) Propia y sin lanzador: se retira, con el aviso y sin tocar nada más.
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(salida_de_reg_query(&propio));
    let d = SistemaDoble::nuevo(e);
    let (avisos, error) = sanear(s.as_ref(), &d);
    assert_eq!(error, None);
    assert!(hay_delete(&d));
    assert_eq!(avisos.len(), 1);
    let instalar = orden_en_esta_maquina("/opt/engram", "servicio install");
    assert!(
        avisos[0].contains("entrada de arranque") && avisos[0].contains(&instalar),
        "{avisos:?}"
    );

    // 2) Propia pero con el lanzador presente: sana, no se toca.
    let mut e = escenario(PlataformaServicio::Windows);
    e.existe_artefacto = true;
    e.programas.push(salida_de_reg_query(&propio));
    let d = SistemaDoble::nuevo(e);
    assert_eq!(sanear(s.as_ref(), &d), (vec![], None));
    assert!(!hay_delete(&d));

    // 3) De otra instalación: jamás se retira, aunque su lanzador no exista aquí.
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(salida_de_reg_query(ajeno));
    let d = SistemaDoble::nuevo(e);
    assert_eq!(sanear(s.as_ref(), &d), (vec![], None));
    assert!(!hay_delete(&d));

    // 4) Sin entrada.
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(falla("reg query", 1, "no se encontró"));
    let d = SistemaDoble::nuevo(e);
    assert_eq!(sanear(s.as_ref(), &d), (vec![], None));
    assert!(!hay_delete(&d));

    // 5) Registro ilegible: sin lectura no se sabe de quién es.
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(RespuestaPrograma {
        prefijo: "reg query".into(),
        ejecucion: reg_sin_lanzar(),
    });
    let d = SistemaDoble::nuevo(e);
    assert_eq!(sanear(s.as_ref(), &d), (vec![], None));
    assert!(!hay_delete(&d));
}

/// Si la baja de la entrada rota no se puede confirmar, la autorreparación falla sin avisar de una
/// retirada que no consta.
#[test]
fn windows_sanear_sin_confirmar_la_baja_devuelve_error_y_no_avisa() {
    let s = servicio(PlataformaServicio::Windows);
    let def = definicion(
        "/opt/engram",
        "/home/sugo",
        None,
        orden(),
        "/nada/daemon.log",
    );
    let mut e = escenario(PlataformaServicio::Windows);
    e.programas.push(salida_de_reg_query(
        &windows::artefactos(&def, "wscript.exe").valor_run,
    ));
    e.tras_borrar = Some(Ejecucion {
        status: Some(0),
        ..Default::default()
    });
    let d = SistemaDoble::nuevo(e);
    let (avisos, error) = sanear(s.as_ref(), &d);
    assert!(avisos.is_empty(), "{avisos:?}");
    assert!(error.is_some());
}

/// En Linux y macOS no hay un estado equivalente evidente: la autorreparación no toca nada.
#[test]
fn linux_y_mac_no_tienen_autorreparacion_de_entrada() {
    for p in [PlataformaServicio::Linux, PlataformaServicio::Mac] {
        let s = servicio(p);
        let d = SistemaDoble::nuevo(escenario(p));
        assert_eq!(sanear(s.as_ref(), &d), (vec![], None));
        assert!(d.anotaciones().is_empty(), "{:?}", d.anotaciones());
    }
}
