// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! La propuesta de traslado de `engram instalar --en` y `engram relevo --hallar` como PROCESO en un
//! cajón aislado (`comun::entorno`: hogar, temporal y base propios; ni el `.env`, ni el demonio, ni
//! la configuración de ningún cliente reales) sobre una instalación de Node DE JUGUETE
//! (`comun::nodo`, la misma del relevo). La 4.x se «descubre» por el rastro que deja en el
//! `~/.claude.json` del hogar aislado, como en una máquina real.
//!
//! Casos de la especificación: a (sin 4.x), b (plan), c (`--sin-trasladar`), d (`--trasladar` y
//! `--trasladar-desde`, con el mismo resultado que `engram relevo`; la 4.x del caso es una 4.22,
//! sin suelo de versión), e (sin terminal) y f (varias). La entrada estándar de estas órdenes no es una terminal, así
//! que la pregunta interactiva se prueba con dobles en el módulo `relevo::propuesta`.
//!
//! Ninguna prueba descarga un modelo ni sale a la red: todas pasan `--sin-modelo`.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use comun::nodo::{claude_json_con_nodo, fabricar_nodo, MEMORIAS};
use comun::proceso::{huella_arbol, nombre_exe, nombres_en, stdout_de, texto_de};
use engram_motor::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use engram_motor::json::{leer, Valor};
use engram_motor::rutas::instalacion;
use std::path::{Path, PathBuf};
use std::process::Output;

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Cajón con el ejecutable SUELTO y una instalación de Node de juguete en `nodo/`.
struct Cajon {
    base: comun::cajon::Cajon,
    suelto: PathBuf,
}

impl Cajon {
    /// Con una 4.x de la versión `version` y SIN rastro en los clientes (ver [`Cajon::dejar_rastro`]).
    fn nuevo(nombre: &str, version: &str) -> Self {
        let base = comun::cajon::Cajon::nuevo(nombre);
        let suelto = base.colocar(EXE, "descargas");
        let c = Self { base, suelto };
        fabricar_nodo(&c.nodo(), version);
        c
    }

    fn nodo(&self) -> PathBuf {
        self.base.cajon.join("nodo")
    }

    fn destino(&self) -> PathBuf {
        self.base.cajon.join("instalada")
    }

    fn hogar(&self) -> PathBuf {
        comun::entorno::hogar_de(&self.base.cajon)
    }

    /// El `~/.claude.json` del hogar aislado apunta el servidor MCP a `nodo`, como lo dejó Node, y
    /// la carpeta figura en `projects` (ver `comun::nodo`).
    fn dejar_rastro(&self, nodo: &Path) {
        std::fs::create_dir_all(self.hogar()).unwrap();
        std::fs::write(
            self.hogar().join(".claude.json"),
            claude_json_con_nodo(nodo, true),
        )
        .unwrap();
    }

    /// Una segunda 4.x, señalada por el `.mcp.json` del directorio de trabajo.
    fn segunda_nodo(&self) -> PathBuf {
        let otro = self.base.cajon.join("nodo-2");
        fabricar_nodo(&otro, "4.24.0");
        let servidor = otro.join("src").join("server.js");
        let json = format!(
            "{{\"mcpServers\":{{\"engram\":{{\"command\":\"node\",\"args\":[{}]}}}}}}",
            engram_motor::json::escribir(&Valor::Texto(servidor.to_string_lossy().into_owned()))
                .unwrap()
        );
        std::fs::write(self.base.ws().join(".mcp.json"), json).unwrap();
        otro
    }

    /// `exe args...` con el entorno aislado y SIN `MCP_MEMORY_DB`: el relevo calcula la base de la
    /// instalación destino él mismo.
    fn lanzar(&self, exe: &Path, args: &[&str]) -> Output {
        // Un relevo real a la vez por binario: ver `comun::serie`.
        let _serie = comun::serie::un_relevo_a_la_vez();
        let mut orden = self.base.orden(exe);
        orden.args(args);
        self.base.ejecutar(orden, None)
    }

    /// `engram instalar --en <destino> <extra> --sin-modelo` desde el ejecutable suelto.
    fn instalar(&self, extra: &[&str]) -> Output {
        let destino = self.destino();
        let mut args = vec![
            "instalar",
            "--en",
            destino.to_str().unwrap(),
            "--sin-modelo",
        ];
        args.extend_from_slice(extra);
        self.lanzar(&self.suelto, &args)
    }

    /// `engram relevo --apply` de la misma 4.x hacia el destino (la referencia de la prueba d).
    fn relevo(&self) -> Output {
        let (nodo, destino) = (self.nodo(), self.destino());
        self.lanzar(
            &self.suelto,
            &[
                "relevo",
                "--desde",
                nodo.to_str().unwrap(),
                "--en",
                destino.to_str().unwrap(),
                "--sin-arranque",
                "--sin-modelo",
                "--apply",
            ],
        )
    }
}

fn memorias(base: &Path) -> i64 {
    let c = Conexion::abrir(base, ModoApertura::SoloLectura, Sincronizacion::Completa).unwrap();
    let n = c
        .preparar("SELECT COUNT(*) FROM memories")
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap()
        .unwrap();
    n
}

/// Lo que cuenta de una instalación para compararla con otra: qué hay en `data/` y en `bin/`. Los
/// laterales de SQLite (`-wal`, `-shm`) quedan fuera: que sigan o no ahí al terminar depende de
/// quién cerró la base la última vez, no de lo que se instaló.
fn forma_de(raiz: &Path) -> (Vec<String>, Vec<String>) {
    let datos = nombres_en(&raiz.join("data"))
        .into_iter()
        .filter(|n| !n.ends_with("-wal") && !n.ends_with("-shm"))
        .collect();
    (datos, nombres_en(&raiz.join("bin")))
}

#[test]
fn sin_ninguna_4x_la_instalacion_no_dice_nada_nuevo_y_no_pregunta() {
    // El rastro no existe: la 4.x está en `nodo/` pero nadie la señala.
    let c = Cajon::nuevo("traslado-a-sin", "4.23.0");
    for extra in [&["--apply"][..], &["--apply", "--sin-trasladar"]] {
        let o = c.instalar(extra);
        assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
        let salida = stdout_de(&o);
        for ajeno in ["4.x", "trasladar", "relevo"] {
            assert!(!salida.contains(ajeno), "{ajeno}: {salida}");
        }
        assert!(instalacion::es_raiz(&c.destino()));
        std::fs::remove_dir_all(c.destino()).unwrap();
    }
}

#[test]
fn trasladar_sin_4x_lo_dice_e_instala_y_una_carpeta_indicada_invalida_sale_con_2_sin_instalar() {
    let c = Cajon::nuevo("traslado-a-trasladar", "4.23.0");
    let o = c.instalar(&["--apply", "--trasladar"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert!(
        stdout_de(&o).contains("nada que trasladar"),
        "{}",
        texto_de(&o)
    );
    assert!(instalacion::es_raiz(&c.destino()));
    std::fs::remove_dir_all(c.destino()).unwrap();

    // Una carpeta que es de la serie 5 (descartada con motivo) y una que no es de Engram.
    let quinta = c.base.cajon.join("quinta");
    fabricar_nodo(&quinta, "5.0.0");
    for (carpeta, esperado) in [
        (quinta, "5.0.0"),
        (c.base.cajon.join("nada"), "no se reconoce"),
    ] {
        let o = c.instalar(&["--apply", "--trasladar-desde", carpeta.to_str().unwrap()]);
        assert_eq!(o.status.code(), Some(2), "{}", texto_de(&o));
        assert!(stdout_de(&o).contains(esperado), "{}", texto_de(&o));
        assert!(!c.destino().exists(), "no se instala nada");
    }
}

#[test]
fn el_plan_cuenta_la_4x_hallada_y_no_modifica_nada() {
    let c = Cajon::nuevo("traslado-b-plan", "4.23.0");
    c.dejar_rastro(&c.nodo());
    let antes = huella_arbol(&c.nodo());
    let o = c.instalar(&[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let salida = stdout_de(&o);
    assert!(salida.contains("Instalación 4.x hallada"), "{salida}");
    assert!(
        salida.contains("4.23.0") && salida.contains("nodo"),
        "{salida}"
    );
    assert!(salida.contains("se te preguntará"), "{salida}");
    assert!(!c.destino().exists());
    assert_eq!(huella_arbol(&c.nodo()), antes);
}

/// La simulación de `--trasladar` enseña el plan del relevo (el de `engram relevo` sin `--apply`) y
/// no crea la instalación ni toca ni un byte de la 4.x.
#[test]
fn la_simulacion_de_trasladar_enseña_el_plan_del_relevo_y_no_cambia_nada() {
    let c = Cajon::nuevo("traslado-b-plan-relevo", "4.23.0");
    c.dejar_rastro(&c.nodo());
    let antes = huella_arbol(&c.nodo());
    let o = c.instalar(&["--trasladar"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let salida = stdout_de(&o);
    assert!(salida.contains("Copiar el corpus"), "{salida}");
    assert!(salida.contains("Copiar el modelo embebedor"), "{salida}");
    assert!(!c.destino().exists());
    assert_eq!(huella_arbol(&c.nodo()), antes);
}

#[test]
fn sin_trasladar_instala_deja_node_intacto_y_da_la_orden_del_relevo() {
    let c = Cajon::nuevo("traslado-c-sin", "4.23.0");
    c.dejar_rastro(&c.nodo());
    let antes = huella_arbol(&c.nodo());
    let o = c.instalar(&["--apply", "--sin-trasladar"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert!(
        stdout_de(&o).contains("engram relevo --desde"),
        "{}",
        texto_de(&o)
    );
    assert_eq!(huella_arbol(&c.nodo()), antes, "Node intacto byte a byte");
    let raiz = c.destino();
    assert!(raiz.join("bin").join(nombre_exe()).is_file());
    // Nada de Node viaja: ni el modelo ni la identidad.
    assert!(!raiz.join("data").join("hive-identity.json").exists());
    let base = raiz.join("data").join("memories.db");
    assert!(!base.exists() || memorias(&base) == 0);
}

/// Decir «no» no cierra la puerta: tras instalar sin trasladar, la base de la instalación nueva
/// existe pero no tiene memorias, y un relevo posterior la aparta y trae las de la 4.x.
#[test]
fn tras_instalar_sin_trasladar_el_relevo_trae_las_memorias_y_aparta_la_base_vacia() {
    let c = Cajon::nuevo("traslado-c-despues", "4.23.0");
    c.dejar_rastro(&c.nodo());
    let o = c.instalar(&["--apply", "--sin-trasladar"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let salida = stdout_de(&o);
    let datos = c.destino().join("data");
    let base = datos.join("memories.db");
    assert!(base.is_file(), "la instalación crea su base");
    assert_eq!(memorias(&base), 0);

    let antes = huella_arbol(&c.nodo());
    let o = c.relevo();
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    assert_eq!(memorias(&base), MEMORIAS, "{}", texto_de(&o));
    let apartadas: Vec<String> = nombres_en(&datos)
        .into_iter()
        .filter(|n| n.starts_with("memories.vacia-"))
        .collect();
    assert!(
        apartadas.iter().any(|n| n.ends_with(".db")),
        "la base vacía queda apartada junto a la nueva: {apartadas:?}"
    );
    assert!(stdout_de(&o).contains("apartada"), "{}", texto_de(&o));
    assert_eq!(huella_arbol(&c.nodo()), antes, "Node intacto");
    // La línea que dejó la instalación dice esa verdad.
    assert!(
        salida.contains("mientras la instalación nueva siga sin memorias"),
        "{salida}"
    );
}

#[test]
fn trasladar_y_trasladar_desde_dan_el_mismo_resultado_que_engram_relevo() {
    // La referencia: el relevo a mano.
    let r = Cajon::nuevo("traslado-d-ref", "4.22.1");
    let o = r.relevo();
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let referencia = forma_de(&r.destino());

    for (nombre, trasladar) in [("auto", false), ("desde", true)] {
        let c = Cajon::nuevo(&format!("traslado-d-{nombre}"), "4.22.1");
        c.dejar_rastro(&c.nodo());
        let antes = huella_arbol(&c.nodo());
        let nodo = c.nodo();
        let o = if trasladar {
            c.instalar(&["--apply", "--trasladar-desde", nodo.to_str().unwrap()])
        } else {
            c.instalar(&["--apply", "--trasladar"])
        };
        // Si la instalación relanzada volviera a preguntar o a proponer, no habría terminado en 0.
        assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
        assert_eq!(
            huella_arbol(&c.nodo()),
            antes,
            "Node intacto y marca retirada: {}",
            texto_de(&o)
        );
        let raiz = c.destino();
        assert_eq!(memorias(&raiz.join("data").join("memories.db")), MEMORIAS);
        assert!(raiz.join("data").join("pre-5.0.0").is_dir());
        assert_eq!(forma_de(&raiz), referencia, "{}", texto_de(&o));
        assert_eq!(
            stdout_de(&o).matches("relevo desde Node").count(),
            1,
            "un solo relevo: {}",
            texto_de(&o)
        );
    }
}

#[test]
fn sin_terminal_no_se_instala_nada_y_pide_la_opcion() {
    let c = Cajon::nuevo("traslado-e-sin-terminal", "4.23.0");
    c.dejar_rastro(&c.nodo());
    let antes = huella_arbol(&c.nodo());
    let o = c.instalar(&["--apply"]);
    assert_eq!(o.status.code(), Some(2), "{}", texto_de(&o));
    let salida = stdout_de(&o);
    assert!(
        salida.contains("--trasladar") && salida.contains("--sin-trasladar"),
        "{salida}"
    );
    assert!(!c.destino().exists());
    assert_eq!(huella_arbol(&c.nodo()), antes);
}

#[test]
fn varias_4x_no_se_eligen_y_trasladar_desde_elige_una_sin_volver_a_pedirlo() {
    let c = Cajon::nuevo("traslado-f-varias", "4.23.0");
    c.dejar_rastro(&c.nodo());
    let otro = c.segunda_nodo();
    for extra in [&["--apply"][..], &["--apply", "--trasladar"]] {
        let o = c.instalar(extra);
        assert_eq!(o.status.code(), Some(2), "{}", texto_de(&o));
        let salida = stdout_de(&o);
        assert!(
            salida.contains("4.23.0") && salida.contains("4.24.0"),
            "{salida}"
        );
        assert!(salida.contains("--trasladar-desde <carpeta>"), "{salida}");
        assert!(!c.destino().exists());
    }
    // Elegida una, el relevo no vuelve a ver «varias» aunque la otra siga señalada: la indicada
    // manda y la otra solo se nombra en un aviso.
    let nodo = c.nodo();
    let antes = (huella_arbol(&nodo), huella_arbol(&otro));
    let o = c.instalar(&["--apply", "--trasladar-desde", nodo.to_str().unwrap()]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let salida = stdout_de(&o);
    assert!(
        salida.contains("Hay otras instalaciones de Node") && salida.contains("4.24.0"),
        "{salida}"
    );
    assert_eq!(
        memorias(&c.destino().join("data").join("memories.db")),
        MEMORIAS
    );
    assert_eq!((huella_arbol(&nodo), huella_arbol(&otro)), antes);
}

#[test]
fn hallar_imprime_el_json_descrito_y_no_modifica_nada() {
    let c = Cajon::nuevo("traslado-hallar", "4.22.1");
    c.dejar_rastro(&c.nodo());
    let quinta = c.base.cajon.join("quinta");
    fabricar_nodo(&quinta, "5.0.0");
    let antes = huella_arbol(&c.base.cajon);

    let o = c.lanzar(&c.suelto, &["relevo", "--hallar"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let j = leer(stdout_de(&o).trim()).unwrap();
    let enc = j.campo("encontradas").and_then(Valor::como_lista).unwrap();
    assert_eq!(enc.len(), 1);
    let raiz = enc[0].campo("raiz").and_then(Valor::como_texto).unwrap();
    assert!(raiz.ends_with("nodo"), "{raiz}");
    assert_eq!(
        enc[0].campo("version").and_then(Valor::como_texto),
        Some("4.22.1")
    );
    // Sin suelo de versión no hay veredicto por instalación en el JSON.
    assert!(enc[0].campo("trasladable").is_none() && enc[0].campo("motivo").is_none());
    assert!(j
        .campo("descartadas")
        .and_then(Valor::como_lista)
        .unwrap()
        .is_empty());

    // `--desde` acepta carpetas y las descarta con su motivo.
    let o = c.lanzar(
        &c.suelto,
        &["relevo", "--hallar", "--desde", quinta.to_str().unwrap()],
    );
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let j = leer(stdout_de(&o).trim()).unwrap();
    assert!(j
        .campo("encontradas")
        .and_then(Valor::como_lista)
        .unwrap()
        .is_empty());
    let des = j.campo("descartadas").and_then(Valor::como_lista).unwrap();
    assert!(des[0]
        .campo("motivo")
        .and_then(Valor::como_texto)
        .unwrap()
        .contains("5.0.0"));

    // Es de solo lectura y no se combina con --apply.
    assert_eq!(huella_arbol(&c.base.cajon), antes);
    let o = c.lanzar(&c.suelto, &["relevo", "--hallar", "--apply"]);
    assert_eq!(o.status.code(), Some(2), "{}", texto_de(&o));
}

#[test]
fn la_instalacion_normal_sin_en_solo_anade_la_linea_del_relevo() {
    let c = Cajon::nuevo("traslado-normal", "4.23.0");
    c.dejar_rastro(&c.nodo());
    let o = c.instalar(&["--apply", "--sin-trasladar"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    // Ya con raíz: `instalar --apply` a secas desde el ejecutable instalado.
    let instalado = c.destino().join("bin").join(nombre_exe());
    let o = c.lanzar(&instalado, &["instalar", "--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let salida = stdout_de(&o);
    assert!(salida.contains("engram relevo --desde"), "{salida}");
    assert!(!salida.contains("[s/n]"), "{salida}");
}

#[test]
fn la_ayuda_de_instalar_ofrece_las_tres_opciones_y_solo_valen_con_en() {
    let c = Cajon::nuevo("traslado-ayuda", "4.23.0");
    let o = c.lanzar(&c.suelto, &["instalar", "--help"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let ayuda = stdout_de(&o);
    for opcion in [
        "--trasladar",
        "--trasladar-desde <carpeta>",
        "--sin-trasladar",
    ] {
        assert!(ayuda.contains(opcion), "{opcion}: {ayuda}");
    }
    for mala in [
        &["instalar", "--trasladar"][..],
        &["instalar", "--en", "x", "--trasladar", "--sin-trasladar"],
    ] {
        let o = c.lanzar(&c.suelto, mala);
        assert_eq!(o.status.code(), Some(2), "{mala:?}: {}", texto_de(&o));
    }
}
