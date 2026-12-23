//! Declaración y lectura de las opciones de `engram instalar` (que cubre también `--detectar`,
//! `--en` y `--ruta-por-defecto`). La gramática es la de `crate::argumentos`; de aquí salen la
//! ayuda y el rechazo de lo desconocido (Node lo ignoraba: «como en Node» ocultaba un `--dryrun` mal
//! escrito, que aplicaba de verdad).
//!
//! Mismos modos que el instalador de Node:
//! - `-y`/`--yes`: no interactivo con los valores por defecto; MUESTRA el plan pero no aplica.
//! - `-a`/`--apply`: no interactivo y APLICA (instalación scripteada). Implica `--yes`.
//! - `-n`/`--dry-run`: muestra el plan sin escribir nada. NO implica no interactivo (rareza R-1 de
//!   Node, conservada: sin `--yes` sigue haciendo las preguntas).
//! - `--agents-md`: opt-in del bloque en el `AGENTS.md` del workspace aunque Antigravity ya reciba
//!   las mismas reglas por `~/.gemini/GEMINI.md`. Es el ÚNICO que también se acepta por entorno
//!   (`ENGRAM_AGENTS_MD=1`, solo el literal `1`): una actualización reejecuta el instalador sin
//!   opciones adicionales y un opt-in solo de línea de comandos se perdería en la siguiente
//!   actualización, retirando el bloque otra vez.
//!
//! `--apply` con `--dry-run` es una contradicción (antes `--dry-run` ganaba en silencio) y se
//! rechaza con el código de uso: quien automatiza no debe creer que aplicó.
//!
//! Puerta pública: [`GRAMATICA`], [`Opciones`].

use crate::argumentos::{Gramatica, Leidos, Opcion};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "instalar",
    "cablea los clientes y genera los ficheros de configuración",
)
.con_detalle(
    "Sin --apply solo se enseña el plan; --yes no pregunta (usa los valores por defecto) pero tampoco aplica, y --apply implica --yes. Otros modos:\n  --detectar          informe de qué cliente corre este proceso (no instala nada)\n  --en <carpeta>      primera instalación desde un ejecutable suelto: crea la raíz, sigue con\n                      `instalar --apply` y prepara el modelo; sale con 4 si queda instalado pero\n                      falta el modelo\n  --ruta-por-defecto  imprime la carpeta que sugiere para instalar\n\nSi con --en hay una instalación 4.x de Engram (Node), con --apply se te pregunta si trasladas sus memorias, modelos y configuración; su carpeta no se modifica. Para no preguntar: --trasladar, --trasladar-desde o --sin-trasladar. Si el traslado se detiene porque hay clientes de la 4.x abiertos y ya los has cerrado, repite con --cerrar-clientes.\n\nCon --apply también pone (o sustituye por la de este ejecutable) la extensión de VS Code en tus editores; para repetir solo ese paso: `engram instalar-extension` (con --vsix <fichero> si no tienes conexión).",
)
.con_opciones(&[
    Opcion::YES,
    Opcion::APPLY,
    Opcion::DRY_RUN,
    Opcion::bandera(
        "agents-md",
        "Escribe el bloque SLE en el AGENTS.md del workspace aunque Antigravity ya reciba las mismas reglas por ~/.gemini/GEMINI.md (úsalo si otro cliente lee AGENTS.md y el detector no lo ve). Persistente: ENGRAM_AGENTS_MD=1.",
    ),
    Opcion::bandera("detectar", "Informe del cliente que corre este proceso."),
    Opcion::bandera("json", "Con --detectar: salida JSON."),
    Opcion::bandera("verbose", "Con --detectar: traza de la detección."),
    Opcion::valor(
        "en",
        "carpeta",
        "Primera instalación en esa carpeta desde un ejecutable suelto.",
    ),
    Opcion::bandera(
        "sin-modelo",
        "Con --en: no prepara el modelo al terminar.",
    ),
    Opcion::bandera(
        "ruta-por-defecto",
        "Imprime la carpeta que sugiere para instalar y sale.",
    ),
    Opcion::bandera(
        "trasladar",
        "Con --en: traslada la instalación 4.x hallada sin preguntar.",
    ),
    Opcion::valor(
        "trasladar-desde",
        "carpeta",
        "Con --en: traslada esa instalación 4.x en concreto sin preguntar.",
    ),
    Opcion::bandera(
        "sin-trasladar",
        "Con --en: instala sin trasladar nada y sin preguntar.",
    ),
    Opcion::bandera(
        "cerrar-clientes",
        "Con --trasladar (o --trasladar-desde) y --apply: el traslado cierra los procesos de clientes de la 4.x en vez de detenerse (si ya has cerrado tus clientes y siguen ahí).",
    ),
    Opcion::valor(
        "desde",
        "carpeta",
        "Uso interno: directorio desde el que se lanzó `instalar --en`, para que la detección vea el proyecto del usuario.",
    ),
    Opcion::bandera(
        "recien-colocado",
        "Uso interno: `instalar --en` acaba de poner este ejecutable, así que un demonio en marcha aún es el anterior.",
    ),
])
.con_excluyentes(&[
    &["apply", "dry-run"],
    &["detectar", "en", "ruta-por-defecto"],
    &["trasladar", "trasladar-desde", "sin-trasladar"],
])
.con_requiere(&[
    ("json", &["detectar"]),
    ("verbose", &["detectar"]),
    ("sin-modelo", &["en"]),
    ("trasladar", &["en"]),
    ("trasladar-desde", &["en"]),
    ("sin-trasladar", &["en"]),
    // Las dos condiciones a la vez: el cierre solo lo hace un traslado que se aplica.
    ("cerrar-clientes", &["trasladar", "trasladar-desde"]),
    ("cerrar-clientes", &["apply"]),
]);

/// Opciones del instalador ya leídas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Opciones {
    /// `--yes`.
    pub yes: bool,
    /// `--apply`.
    pub apply: bool,
    /// `--dry-run`.
    pub dry_run: bool,
    /// `--agents-md` o `ENGRAM_AGENTS_MD=1`.
    pub agents_md: bool,
    /// `--recien-colocado`: el ejecutable de `bin/` lo acaba de poner quien lanza esta orden.
    pub recien_colocado: bool,
}

impl Opciones {
    /// Lee las banderas del instalador de lo ya analizado. `entorno_agents_md` es el valor de
    /// `ENGRAM_AGENTS_MD`.
    pub fn de(l: &Leidos, entorno_agents_md: Option<&str>) -> Opciones {
        Opciones {
            yes: l.hay("yes"),
            apply: l.hay("apply"),
            dry_run: l.hay("dry-run"),
            agents_md: l.hay("agents-md") || entorno_agents_md == Some("1"),
            recien_colocado: l.hay("recien-colocado"),
        }
    }

    /// ¿Modo no interactivo? (`--apply` lo implica.)
    pub fn sin_preguntas(&self) -> bool {
        self.yes || self.apply
    }

    /// ¿Se escribe de verdad? Solo con `--apply`: la gramática ya impide `--dry-run` a la vez.
    pub fn aplica(&self) -> bool {
        self.apply && !self.dry_run
    }

    /// Las banderas que `instalar --en` traspasa al `instalar` que relanza desde la raíz nueva:
    /// las mismas menos lo propio de la primera instalación (`--en`, `--sin-modelo`).
    pub fn para_el_relevo(&self) -> Vec<String> {
        [
            (self.yes, "--yes"),
            (self.apply, "--apply"),
            (self.dry_run, "--dry-run"),
            (self.agents_md, "--agents-md"),
        ]
        .into_iter()
        .filter(|(puesta, _)| *puesta)
        .map(|(_, nombre)| nombre.to_owned())
        .collect()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::argumentos::Lectura;

    fn leer(v: &[&str]) -> Leidos {
        let args: Vec<String> = v.iter().map(|s| (*s).to_string()).collect();
        match GRAMATICA.analizar(&args) {
            Lectura::Leidos(l) => l,
            otra => panic!("{otra:?}"),
        }
    }

    fn opciones(v: &[&str], entorno: Option<&str>) -> Opciones {
        Opciones::de(&leer(v), entorno)
    }

    fn rechaza(v: &[&str]) -> bool {
        let args: Vec<String> = v.iter().map(|s| (*s).to_string()).collect();
        matches!(GRAMATICA.analizar(&args), Lectura::Uso { .. })
    }

    #[test]
    fn opciones_vector_21() {
        assert!(!opciones(&["--apply"], None).agents_md);
        assert!(opciones(&["--agents-md"], None).agents_md);
        assert!(opciones(&[], Some("1")).agents_md);
        assert!(!opciones(&[], Some("true")).agents_md);
        let o = opciones(&["-a"], None);
        assert!(o.apply && !o.dry_run && !o.yes && o.sin_preguntas() && o.aplica());
        assert!(opciones(&["-y"], None).sin_preguntas());
        assert!(!opciones(&["-n"], None).sin_preguntas());
        assert!(!opciones(&["-n"], None).aplica());
    }

    #[test]
    fn lo_desconocido_y_lo_contradictorio_se_rechazan() {
        // Antes `--dryrun` mal escrito se ignoraba y `--apply` aplicaba de verdad.
        assert!(rechaza(&["--apply", "--dryrun"]));
        assert!(rechaza(&["--apply", "--dry-run"]));
        assert!(rechaza(&["-a", "-n"]));
        assert!(rechaza(&["--json"]), "--json solo vale con --detectar");
        assert!(
            rechaza(&["--sin-modelo"]),
            "--sin-modelo solo vale con --en"
        );
        assert!(rechaza(&["--detectar", "--en", "x"]));
        assert!(rechaza(&["--en"]), "--en exige carpeta");
        assert!(
            rechaza(&["--en", "--apply"]),
            "--en no se come la opción siguiente"
        );
        assert!(!rechaza(&["--en", "x", "--apply", "--sin-modelo"]));
        // Las tres formas de decidir el traslado se excluyen y solo valen con --en.
        for sola in [
            &["--trasladar"][..],
            &["--trasladar-desde", "n"],
            &["--sin-trasladar"],
        ] {
            assert!(rechaza(sola), "{sola:?} necesita --en");
        }
        assert!(rechaza(&["--en", "x", "--trasladar", "--sin-trasladar"]));
        assert!(rechaza(&[
            "--en",
            "x",
            "--trasladar-desde",
            "n",
            "--trasladar"
        ]));
        assert!(rechaza(&["--en", "x", "--trasladar-desde"]));
        for ok in ["--trasladar", "--sin-trasladar"] {
            assert!(!rechaza(&["--en", "x", "--apply", ok]));
        }
        assert!(!rechaza(&["--en", "x", "--trasladar-desde", "n"]));
        assert!(!rechaza(&["--detectar", "--json", "--verbose"]));
        // `--cerrar-clientes` solo con un traslado que se aplica.
        for sin in [
            &["--en", "x", "--apply", "--cerrar-clientes"][..],
            &["--en", "x", "--trasladar", "--cerrar-clientes"],
            &[
                "--en",
                "x",
                "--apply",
                "--sin-trasladar",
                "--cerrar-clientes",
            ],
        ] {
            assert!(rechaza(sin), "{sin:?}");
        }
        assert!(!rechaza(&[
            "--en",
            "x",
            "--apply",
            "--trasladar",
            "--cerrar-clientes"
        ]));
        assert!(!rechaza(&[
            "--en",
            "x",
            "--apply",
            "--trasladar-desde",
            "n",
            "--cerrar-clientes"
        ]));
    }

    #[test]
    fn el_relevo_lleva_las_banderas_del_instalador_y_nada_mas() {
        let o = opciones(
            &["--en", "x", "--apply", "--agents-md", "--sin-modelo"],
            None,
        );
        assert_eq!(o.para_el_relevo(), ["--apply", "--agents-md"]);
        assert_eq!(opciones(&["-y"], None).para_el_relevo(), ["--yes"]);
        assert!(opciones(&[super::super::primera::OPCION_RECIEN_COLOCADO], None).recien_colocado);
    }

    #[test]
    fn la_ayuda_se_genera_de_la_declaracion() {
        let t = GRAMATICA.ayuda();
        for esperado in [
            "-y, --yes",
            "-a, --apply",
            "-n, --dry-run",
            "--agents-md",
            "--en <carpeta>",
            "--desde <carpeta>",
            "--trasladar",
            "--trasladar-desde <carpeta>",
            "--sin-trasladar",
            "--cerrar-clientes",
        ] {
            assert!(t.contains(esperado), "falta {esperado}:\n{t}");
        }
    }
}
