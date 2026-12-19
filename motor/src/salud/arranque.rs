//! El arranque automático del demonio en Windows: avisa si falta el programa que ejecuta su
//! lanzador.
//!
//! Por qué: el arranque por sesión es `HKCU\…\Run` → `wscript.exe "<lanzador>.vbs"` y
//! `engram servicio start` lanza por el mismo programa ([`PROGRAMA_LANZADOR`]). Windows está
//! retirando VBScript de forma progresiva; cuando falte, el arranque automático fallaría en
//! silencio. Solo es aviso: el demonio sigue arrancando cuando un cliente lo usa (auto-arranque de
//! la tubería), así que nada deja de funcionar, solo el arranque al iniciar sesión.
//!
//! Qué es puro y qué no: la comprobación [`arranque`] y [`veredicto`] (el orden: lo barato primero,
//! para no consultar el registro en cada diagnóstico de una máquina sana, y el texto) no tocan el
//! sistema; el mundo las alimenta por la costura [`LectorDeArranque`]. Lo que SÍ toca el sistema es
//! el lector de producción ([`del_sistema`]): lee `SystemRoot`, `PATH` y `PATHEXT` directamente del
//! entorno del proceso (no de la configuración del mundo ni de un doble) y consulta el registro por
//! el servicio. Por eso las pruebas inyectan el lector entero y no sus piezas. La pregunta «¿hay
//! arranque registrado?» la responde el servicio y la búsqueda del programa la del PATH
//! ([`en_path`]).
//!
//! Puerta pública (del módulo padre): `arranque`, [`Arranque`], [`LectorDeArranque`].

use super::informe::{Estado, Informe};
use super::mundo::Mundo;
use crate::instalador::ejecutables::en_path;
use crate::servicio::entorno::montaje_para;
use crate::servicio::windows::PROGRAMA_LANZADOR;
use crate::tuberia::Plataforma;
use std::path::Path;
use std::sync::Arc;

/// Lo que el sistema dice del arranque automático.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arranque {
    /// Nada que avisar: no es Windows, no hay arranque registrado o el programa del lanzador existe.
    SinProblema,
    /// Hay arranque automático registrado pero falta el programa que ejecuta su lanzador.
    LanzadorAusente,
}

/// Quien mira el sistema. Costura: en producción es [`del_sistema`] y las pruebas inyectan el
/// veredicto que quieran, sin registro ni disco.
pub type LectorDeArranque = Arc<dyn Fn() -> Arranque + Send + Sync>;

/// El lector del proceso: `real`, salvo que `config` traiga `ENGRAM_DEMONIO_PRUEBAS` (la puerta de
/// pruebas del demonio, solo con la característica `canal-de-pruebas`, que el producto no activa).
///
/// Por qué: esa variable ya significa «no toques el supervisor real del usuario». Sin ella, la
/// salida de la validación del instalador dependería de que el equipo tenga o no `wscript.exe` y
/// una entrada de arranque registrada, y los vectores cambiarían de una máquina a otra.
pub(super) fn lector_del_proceso(
    config: &crate::config::Config,
    real: LectorDeArranque,
) -> LectorDeArranque {
    #[cfg(any(test, feature = "canal-de-pruebas"))]
    if config.definida("ENGRAM_DEMONIO_PRUEBAS").is_some() {
        return Arc::new(|| Arranque::SinProblema);
    }
    #[cfg(not(any(test, feature = "canal-de-pruebas")))]
    let _ = config;
    real
}

/// La comprobación del arranque automático (solo añade una línea si hay algo que avisar).
pub(super) fn arranque(mundo: &Mundo, informe: &mut Informe) {
    if (mundo.arranque)() == Arranque::SinProblema {
        return;
    }
    // Aviso y no fallo: nada deja de funcionar, solo el arranque al iniciar sesión. Sin remedio
    // ejecutable: lo que falta es un componente de Windows, no algo que `instalar` pueda poner.
    informe.anadir(
        "arranque_lanzador",
        "Arranque automático del demonio (Windows)",
        Estado::Aviso,
        format!(
            "el arranque automático no funcionará en este equipo porque Windows no tiene el componente de guiones ({PROGRAMA_LANZADOR}); Engram seguirá arrancando solo cuando un cliente lo use"
        ),
        None,
    );
}

/// Decide el veredicto con el sistema reducido a dos preguntas, para que el orden sea comprobable
/// sin Windows: primero la barata (¿existe el programa?) y solo si falta, la cara (¿hay arranque
/// registrado?). Fuera de Windows no hay lanzador que mirar.
fn veredicto(
    plataforma: Plataforma,
    lanzador_presente: impl FnOnce() -> bool,
    arranque_registrado: impl FnOnce() -> bool,
) -> Arranque {
    if plataforma != Plataforma::Windows || lanzador_presente() || !arranque_registrado() {
        Arranque::SinProblema
    } else {
        Arranque::LanzadorAusente
    }
}

/// ¿Hay un [`PROGRAMA_LANZADOR`] donde Windows lo buscaría? Lo lanzan el shell (clave `Run`) y
/// `servicio start`, y ambos lo resuelven por la carpeta del sistema y luego el `PATH`: se mira
/// `<SystemRoot>\System32` y el `PATH` con la búsqueda única del instalador ([`en_path`]), que
/// descarta las entradas relativas (dependen de la carpeta actual). Las variables se leen del
/// entorno del proceso con `std::env::var`, sin costura: no es comprobable con un doble.
fn lanzador_en_el_sistema() -> bool {
    let sistema = std::env::var("SystemRoot")
        .ok()
        .map(|r| format!("{}\\System32", r.trim_end_matches(['\\', '/'])));
    let buscar_en = [sistema, std::env::var("PATH").ok()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(";");
    // `en_path` quiere el nombre sin extensión: añade las de `PATHEXT` que sabe lanzar.
    let nombre = Path::new(PROGRAMA_LANZADOR)
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or(PROGRAMA_LANZADOR);
    en_path(
        Plataforma::Windows,
        Some(&buscar_en),
        std::env::var("PATHEXT").ok().as_deref(),
        nombre,
    )
    .is_some()
}

/// ¿Hay arranque automático registrado en el sistema para la instalación `raiz`? Lo contesta el
/// dueño del servicio; si la consulta no pudo hacerse no se avisa (sin dato no se acusa).
fn arranque_registrado(raiz: &Path) -> bool {
    let Some((servicio, sistema)) = montaje_para(raiz) else {
        return false;
    };
    let registro = servicio.esta_registrado(sistema.as_ref());
    registro.registrado && !registro.sin_comprobar
}

/// El veredicto con el sistema real (lo que usa [`Mundo::del_proceso`]).
pub(super) fn del_sistema(raiz: &Path) -> Arranque {
    veredicto(Plataforma::actual(), lanzador_en_el_sistema, || {
        arranque_registrado(raiz)
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::cell::Cell;

    /// Lo único que cambia en el mundo de la prueba es lo que dice el sistema.
    fn linea(dice: Arranque) -> Option<(Estado, String)> {
        let base = std::env::temp_dir().join("engram-salud-arranque");
        let mut mundo = Mundo::de_prueba(&base);
        mundo.arranque = Arc::new(move || dice);
        let mut informe = Informe::default();
        arranque(&mundo, &mut informe);
        informe
            .comprobaciones
            .into_iter()
            .find(|c| c.id == "arranque_lanzador")
            .map(|c| (c.estado, c.detalle))
    }

    /// Sin problema no sale ninguna línea; con el lanzador ausente sale un AVISO (no fallo) en
    /// llano, sin remedio que ejecutar y diciendo que Engram sigue arrancando con el cliente.
    #[test]
    fn el_lanzador_ausente_avisa_y_sin_problema_calla() {
        assert_eq!(linea(Arranque::SinProblema), None);
        let (estado, detalle) = linea(Arranque::LanzadorAusente).unwrap();
        assert_eq!(estado, Estado::Aviso);
        assert!(
            detalle.contains("arranque automático no funcionará")
                && detalle.contains("componente de guiones")
                && detalle.contains("seguirá arrancando solo cuando un cliente lo use"),
            "{detalle}"
        );
    }

    /// Con la puerta de pruebas del demonio en el entorno el veredicto es siempre «sin problema»,
    /// tenga o no el equipo el programa; sin ella manda el sistema.
    #[test]
    fn la_puerta_de_pruebas_fija_el_veredicto_sin_mirar_el_sistema() {
        use crate::config::Config;
        let ausente: LectorDeArranque = Arc::new(|| Arranque::LanzadorAusente);
        let con = Config::desde_pares([("ENGRAM_DEMONIO_PRUEBAS", "ninguno")]);
        let sin = Config::desde_pares(Vec::<(String, String)>::new());
        assert_eq!(
            lector_del_proceso(&con, ausente.clone())(),
            Arranque::SinProblema
        );
        assert_eq!(
            lector_del_proceso(&sin, ausente)(),
            Arranque::LanzadorAusente
        );
    }

    /// Lo barato primero: con el programa presente no se pregunta por el registro; fuera de
    /// Windows no se pregunta nada; ausente y sin arranque registrado no hay nada que avisar.
    #[test]
    fn el_veredicto_pregunta_lo_barato_primero() {
        let contador = Cell::new(0);
        let registro = &contador;
        let consulta = |respuesta: bool| {
            move || {
                registro.set(registro.get() + 1);
                respuesta
            }
        };
        assert_eq!(
            veredicto(Plataforma::Windows, || true, consulta(true)),
            Arranque::SinProblema
        );
        assert_eq!(
            registro.get(),
            0,
            "el programa existe: no se mira el registro"
        );
        assert_eq!(
            veredicto(Plataforma::Windows, || false, consulta(true)),
            Arranque::LanzadorAusente
        );
        assert_eq!(registro.get(), 1);
        assert_eq!(
            veredicto(Plataforma::Windows, || false, consulta(false)),
            Arranque::SinProblema
        );
        assert_eq!(
            veredicto(
                Plataforma::Posix,
                || panic!("fuera de Windows no se mira el disco"),
                || panic!("ni el registro")
            ),
            Arranque::SinProblema
        );
    }
}
