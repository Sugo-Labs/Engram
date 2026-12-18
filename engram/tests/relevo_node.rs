// Código de prueba: un pánico ES el fallo del test. clippy.toml solo exime a las `#[test]`, no a sus ayudantes.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! `engram relevo` como PROCESO en un cajón aislado (`comun::entorno`: hogar, temporal y base
//! propios; ni el `.env`, ni el demonio, ni la configuración de ningún cliente reales) sobre una
//! instalación de Node DE JUGUETE fabricada aquí: clon mínimo, `.env`, un corpus con el esquema
//! antiguo (sin las columnas que añadió Node después), dos GGUF falsos y la identidad de la
//! Colmena.
//!
//! Lo que demuestra de punta a punta (el detalle fino está en las pruebas del módulo): la carpeta
//! de Node queda IDÉNTICA byte a byte, el corpus llega entero y se migra conservando su copia
//! previa, los modelos llegan con su huella, el `.env` no conserva rutas a Node, el ejecutable y
//! el cableado salen del `instalar` de siempre y repetir el relevo no cambia nada.
//!
//! Ninguna prueba descarga un modelo ni sale a la red, y `--sin-arranque` impide que el relevo
//! mire el registro del sistema real: el arranque automático solo se prueba con dobles.

#[path = "../../motor/tests/comun/mod.rs"]
mod comun;

use comun::nodo::{claude_json_con_nodo, fabricar_nodo, MODELOS};
use comun::proceso::{nombre_exe, texto_de};
use engram_motor::almacen::esquema::VERSION_MAXIMA;
use engram_motor::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use engram_motor::cifra::Huella;
use engram_motor::rutas::instalacion;
use std::path::{Path, PathBuf};
use std::process::Output;

const EXE: &str = env!("CARGO_BIN_EXE_engram");

/// Cajón con el ejecutable SUELTO y una instalación de Node de juguete.
struct Cajon {
    base: comun::cajon::Cajon,
    suelto: PathBuf,
}

impl Cajon {
    fn nuevo(nombre: &str) -> Self {
        let base = comun::cajon::Cajon::nuevo(nombre);
        let suelto = base.colocar(EXE, "descargas");
        let c = Self { base, suelto };
        c.fabricar_nodo();
        // Como en una máquina real, Claude Code conoce la carpeta de la 4.x (`projects`): por ahí
        // el instalador lee sus ajustes de VS Code, que el repositorio de la 4.x siempre trae.
        let hogar = comun::entorno::hogar_de(&c.base.cajon);
        std::fs::create_dir_all(&hogar).unwrap();
        std::fs::write(
            hogar.join(".claude.json"),
            claude_json_con_nodo(&c.nodo(), false),
        )
        .unwrap();
        c
    }

    /// Un relevo que termina bien no deja avisos falsos sobre la propia 4.x: el repositorio de la 4.x
    /// trae unos ajustes de VS Code con `${workspaceFolder}` y, mal leídos, salían como «otra
    /// instalación» y como cliente que sigue en la 4.x, para siempre.
    fn sin_avisos_de_la_4x(salida: &Output) {
        let texto = texto_de(salida);
        for falso in ["que no es la trasladada", "Quedan", "workspaceFolder"] {
            assert!(!texto.contains(falso), "{falso}: {texto}");
        }
        assert!(
            !texto
                .lines()
                .any(|l| l.contains("Clientes que siguen usando la 4.x")),
            "{texto}"
        );
    }

    fn nodo(&self) -> PathBuf {
        self.base.cajon.join("nodo")
    }

    fn destino(&self) -> PathBuf {
        self.base.cajon.join("instalada")
    }

    /// Una instalación de Node de juguete de la 4.22 (sin suelo de versión: cualquier 4.x se
    /// traslada): ver `comun::nodo`.
    fn fabricar_nodo(&self) {
        fabricar_nodo(&self.nodo(), "4.22.1");
    }

    fn lanzar(&self, args: &[&str]) -> Output {
        // Un relevo real a la vez por binario: ver `comun::serie`.
        let _serie = comun::serie::un_relevo_a_la_vez();
        // Sin `MCP_MEMORY_DB`: el relevo calcula la base de la instalación destino él mismo.
        let mut orden = self.base.orden(&self.suelto);
        orden.args(args);
        self.base.ejecutar(orden, None)
    }

    fn relevo(&self, extra: &[&str]) -> Output {
        let (nodo, destino) = (self.nodo(), self.destino());
        let mut args = vec![
            "relevo",
            "--desde",
            nodo.to_str().unwrap(),
            "--en",
            destino.to_str().unwrap(),
            "--sin-arranque",
            "--sin-modelo",
        ];
        args.extend_from_slice(extra);
        self.lanzar(&args)
    }
}

/// Primera columna entera de la primera fila de `sql` sobre `base`, abierta de solo lectura.
fn consulta_entera(base: &Path, sql: &'static str) -> i64 {
    let c = Conexion::abrir(base, ModoApertura::SoloLectura, Sincronizacion::Completa).unwrap();
    // `let n` y no la expresión final: la sentencia preparada toma prestada la conexión y debe
    // soltarse antes que ella.
    let n = c
        .preparar(sql)
        .unwrap()
        .una(&[], |f| f.entero(0))
        .unwrap()
        .unwrap();
    n
}

fn version(base: &Path) -> i64 {
    consulta_entera(base, "PRAGMA user_version")
}

fn memorias(base: &Path) -> i64 {
    consulta_entera(base, "SELECT COUNT(*) FROM memories")
}

#[test]
fn la_simulacion_enseña_el_plan_y_no_crea_nada() {
    let c = Cajon::nuevo("relevo-simula");
    let antes = comun::proceso::huella_arbol(&c.nodo());
    let o = c.relevo(&[]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    let salida = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(
        salida.contains("--apply") && salida.contains("no se borran ni se cambian"),
        "{salida}"
    );
    assert!(!c.destino().exists());
    assert_eq!(comun::proceso::huella_arbol(&c.nodo()), antes);
}

#[test]
fn el_relevo_completo_deja_node_intacto_migra_la_copia_y_es_idempotente() {
    let c = Cajon::nuevo("relevo-completo");
    let antes = comun::proceso::huella_arbol(&c.nodo());
    let o = c.relevo(&["--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    Cajon::sin_avisos_de_la_4x(&o);

    // Regla 1: la carpeta de Node, idéntica byte a byte (ni un fichero nuevo, ni un -wal).
    assert_eq!(
        comun::proceso::huella_arbol(&c.nodo()),
        antes,
        "{}",
        texto_de(&o)
    );

    let raiz = c.destino();
    assert!(instalacion::es_raiz(&raiz));
    assert_eq!(
        Huella::de_fichero(&raiz.join("bin").join(nombre_exe())).unwrap(),
        Huella::de_fichero(&c.suelto).unwrap(),
        "el ejecutable sale del instalar de siempre"
    );
    // Corpus: entero y migrado (la copia previa la deja la migración junto a la base).
    let base = raiz.join("data").join("memories.db");
    assert_eq!(memorias(&base), 6, "{}", texto_de(&o));
    assert!(
        raiz.join("data").join("pre-5.0.0").is_dir(),
        "la migración conserva su copia previa: {}",
        texto_de(&o)
    );
    // Regla 2 y 3: modelos copiados con la misma huella.
    for m in MODELOS {
        assert_eq!(
            Huella::de_fichero(&raiz.join("data").join("models").join(m)).unwrap(),
            Huella::de_fichero(&c.nodo().join("data").join("models").join(m)).unwrap()
        );
    }
    // `.env` sin rutas activas a Node y con las claves del usuario; la identidad viaja, el token no.
    let env = std::fs::read_to_string(raiz.join(".env")).unwrap();
    assert!(env.contains("GEMINI_API_KEY=clave-de-prueba"));
    let nodo_txt = c.nodo().to_string_lossy().replace('\\', "/").to_lowercase();
    assert!(
        !env.lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .any(|l| l.replace('\\', "/").to_lowercase().contains(&nodo_txt)),
        "{env}"
    );
    assert!(raiz.join("data").join("hive-identity.json").is_file());
    assert!(!raiz.join("data").join("daemon.token").exists());

    assert_eq!(
        version(&base),
        i64::from(VERSION_MAXIMA),
        "la primera apertura migró la copia al esquema vigente"
    );
    // Idempotente: repetir no toca Node, no duplica la copia previa ni pisa el corpus.
    let pre = comun::proceso::huella_arbol(&raiz.join("data").join("pre-5.0.0"));
    let o = c.relevo(&["--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", texto_de(&o));
    Cajon::sin_avisos_de_la_4x(&o);
    assert_eq!(comun::proceso::huella_arbol(&c.nodo()), antes);
    assert_eq!(memorias(&base), 6);
    assert_eq!(
        comun::proceso::huella_arbol(&raiz.join("data").join("pre-5.0.0")),
        pre
    );
}

#[test]
fn un_corpus_ilegible_para_con_codigo_1_sin_tocar_node_ni_dejar_corpus_en_el_destino() {
    let c = Cajon::nuevo("relevo-ilegible");
    std::fs::write(
        c.nodo().join("data").join("memories.db"),
        "esto no es una base de datos ".repeat(30),
    )
    .unwrap();
    let antes = comun::proceso::huella_arbol(&c.nodo());
    let o = c.relevo(&["--apply"]);
    assert_eq!(o.status.code(), Some(1), "{}", texto_de(&o));
    // La marca «traslado en curso» la puso el propio relevo y
    // la quita al fallar: Node queda idéntico byte a byte y no se queda sin memoria.
    assert_eq!(comun::proceso::huella_arbol(&c.nodo()), antes);
    assert!(!c.destino().join("data").join("memories.db").exists());
    assert!(String::from_utf8_lossy(&o.stdout).contains("no se ha tocado"));
}

#[test]
fn sin_instalacion_de_node_sale_con_2_y_dice_como_indicarla() {
    let c = Cajon::nuevo("relevo-sin-nodo");
    let o = c.lanzar(&[
        "relevo",
        "--desde",
        c.base.cajon.join("no-hay").to_str().unwrap(),
        "--en",
        c.destino().to_str().unwrap(),
        "--sin-arranque",
    ]);
    assert_eq!(o.status.code(), Some(2), "{}", texto_de(&o));
    assert!(String::from_utf8_lossy(&o.stdout).contains("--desde"));
    assert!(!c.destino().exists());
}
