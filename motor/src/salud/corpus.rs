//! Comprobaciones del CORPUS: base y memorias, integridad (vectores y grafo), coherencia del
//! backend sellado, preferencias y su espejo.
//!
//! Dos tiempos, a propósito: [`HechosCorpus::leer`] toma TODO lo que hace falta de la base en una
//! sola lectura (dentro del cerrojo del almacén en el demonio) y las comprobaciones lo juzgan
//! después, fuera, junto con los ficheros del disco. Así el cerrojo no espera a ninguna E/S ajena
//! a la base. Cada consulta guarda su propio resultado porque en Node cada bloque tenía su
//! `try`: un fallo en una no tapa a las demás.
//!
//! Las cuentas son de sus dueños (`almacen::estadisticas`, `almacen::memorias`, `almacen::meta`,
//! [`Preferencia::activas`]); aquí no hay SQL.
//!
//! Puerta pública (del módulo padre): [`HechosCorpus`].

use super::informe::{Estado, Informe, Remedio};
use super::mundo::Mundo;
use crate::almacen::estadisticas::{
    contar_aristas, contar_preferencias_activas, estadisticas, memorias_sin_vector,
    preferencias_con_vector,
};
use crate::almacen::memorias::contar_filas;
use crate::almacen::{meta, Lectura};
use crate::error::ErrorAlmacen;
use crate::espejo_preferencias::{leer_dueno, render, Espejo};
use crate::formato::preferencias::Preferencia;
use crate::lectura_acotada::{leer_texto_laxo, TOPE_FICHERO_DE_USUARIO};

/// Lo que `health` necesita de la base, leído de una vez. Un `Err` lleva el mensaje del almacén.
#[derive(Debug, Clone, PartialEq)]
pub struct HechosCorpus {
    /// `(total, activas)` de `Stats.getStats`.
    totales: Result<(i64, i64), String>,
    /// Memorias activas embebibles sin vector.
    sin_vector: Result<i64, String>,
    /// Preferencias con vector residual.
    preferencias_con_vector: Result<i64, String>,
    /// Aristas `(PMI, semánticas)`.
    aristas: Result<(i64, i64), String>,
    /// Filas de `memories` y sello del embebedor (`corpus_meta.embed_backend`).
    sello: Result<(i64, Option<String>), String>,
    /// Preferencias activas (0 si no se pudo contar, como Node).
    preferencias: i64,
    /// Las preferencias activas, para rehacer el espejo y compararlo.
    lista_preferencias: Result<Vec<Preferencia>, String>,
}

fn mensaje<T>(r: Result<T, ErrorAlmacen>) -> Result<T, String> {
    r.map_err(|e| e.mensaje_cliente())
}

impl HechosCorpus {
    /// Lee los hechos. No falla: cada consulta guarda su error.
    pub fn leer(l: &Lectura<'_>) -> HechosCorpus {
        HechosCorpus {
            totales: mensaje(estadisticas(l, false).map(|e| (e.total, e.total_active))),
            sin_vector: mensaje(memorias_sin_vector(l)),
            preferencias_con_vector: mensaje(preferencias_con_vector(l)),
            aristas: mensaje(contar_aristas(l)),
            sello: mensaje(contar_filas(l).and_then(|n| Ok((n, meta::leer(l, "embed_backend")?)))),
            preferencias: contar_preferencias_activas(l).unwrap_or(0),
            lista_preferencias: mensaje(Preferencia::activas(l)),
        }
    }

    /// Abre la base de `ruta` en `modo` y lee los hechos en UNA lectura. Es el único sitio que
    /// sabe abrir para diagnosticar: `engram verificar` (solo lectura) y la verificación posterior
    /// del instalador (abre como Node: crea y migra) piden lo mismo y cada una decide qué hace con
    /// el error (el texto es el de la apertura o el de la lectura, como siempre).
    ///
    /// # Errors
    /// El texto del fallo al abrir o al leer.
    pub fn abrir(
        ruta: &std::path::Path,
        modo: crate::almacen::ModoAlmacen,
        reloj: fn() -> i64,
        config: &crate::config::Config,
    ) -> Result<HechosCorpus, String> {
        let (mut almacen, _) = crate::almacen::consola::abrir_con(ruta, modo, reloj, config)
            .map_err(|e| e.to_string())?;
        almacen
            .leer(|l| Ok(HechosCorpus::leer(l)))
            .map_err(|e| e.mensaje_cliente())
    }

    /// Los hechos de una base que no se pudo ni leer: todas las consultas con ese error.
    pub fn ilegible(error: &str) -> HechosCorpus {
        HechosCorpus {
            totales: Err(error.to_string()),
            sin_vector: Err(error.to_string()),
            preferencias_con_vector: Err(error.to_string()),
            aristas: Err(error.to_string()),
            sello: Err(error.to_string()),
            preferencias: 0,
            lista_preferencias: Err(error.to_string()),
        }
    }

    /// Base y memorias, integridad (vectores y grafo) y coherencia del backend `activo`.
    pub(super) fn comprobar_almacen(&self, activo: &str, informe: &mut Informe) {
        self.base(informe);
        self.integridad(informe);
        self.backend(activo, informe);
    }

    fn base(&self, informe: &mut Informe) {
        let etiqueta = "Base de datos / memorias";
        match &self.totales {
            Ok((total, activas)) => informe.anadir(
                "bd",
                etiqueta,
                if *activas > 0 {
                    Estado::Ok
                } else {
                    Estado::Aviso
                },
                format!("{activas} memorias activas ({total} totales)"),
                None,
            ),
            Err(e) => informe.anadir(
                "bd",
                etiqueta,
                Estado::Fallo,
                format!("no se pudo leer: {e}"),
                None,
            ),
        }
    }

    /// Por GRAVEDAD, para no dar un falso rojo: una memoria semántica sin vector es un problema
    /// real (el recall no la encuentra: fallo); una preferencia CON vector es un residuo que la
    /// purga al abrir la base debería haber limpiado (aviso; el estado sano de una preferencia es
    /// sin vector, #1054). Lo que no embebe por diseño (preferencias, pendientes, handoff) lo
    /// excluye el MISMO dueño que usa `repair`: health y repair miran por la misma rendija o el
    /// arreglo sería «imposible» (fix de Node del 2026-07-15).
    fn integridad(&self, informe: &mut Informe) {
        // Un solo bloque en Node: el primer fallo corta lo que quede y deja este aviso.
        let fallo = |e: &str, informe: &mut Informe| {
            informe.anadir(
                "grafo",
                "Integridad del corpus",
                Estado::Aviso,
                format!("no se pudo comprobar: {e}"),
                None,
            );
        };
        let (sin_vector, con_vector) = match (&self.sin_vector, &self.preferencias_con_vector) {
            (Ok(a), Ok(b)) => (*a, *b),
            (Err(e), _) | (_, Err(e)) => return fallo(e, informe),
        };
        let completa = sin_vector == 0;
        informe.anadir(
            "embeddings",
            "Cobertura de embeddings (memorias)",
            if completa { Estado::Ok } else { Estado::Fallo },
            if completa {
                "toda memoria semántica tiene vector".to_string()
            } else {
                format!(
                    "{sin_vector} memorias SIN vector (recall no las encuentra) → {}",
                    Remedio::reparar().orden_manual()
                )
            },
            (!completa).then(Remedio::reparar),
        );
        if con_vector > 0 {
            informe.anadir(
                "preferencias_vec",
                "Preferencias fuera del espacio de similitud",
                Estado::Aviso,
                format!("{con_vector} preferencia(s) CON vector residual en memories_vec: deben quedar FUERA del KNN (#1054) — reabre la BD o corre {} para purgarlas", Remedio::reparar().orden_manual()),
                Some(Remedio::reparar()),
            );
        }
        let (pmi, semanticas) = match &self.aristas {
            Ok(a) => *a,
            Err(e) => return fallo(e, informe),
        };
        let tejido = pmi + semanticas > 0;
        informe.anadir(
            "grafo",
            "Grafo (aristas PMI + semánticas)",
            if tejido { Estado::Ok } else { Estado::Aviso },
            if tejido {
                format!("{pmi} PMI + {semanticas} semánticas")
            } else {
                "sin aristas: el grafo no está tejido → repair".to_string()
            },
            (!tejido).then(Remedio::reparar),
        );
    }

    /// Embebedor ACTIVO frente al SELLADO en el corpus: consultar un espacio de vectores con otro
    /// embebedor da un recall basura SIN error (el fallo silencioso del cambio e5↔qwen,
    /// 2026-06-15). Barato: no carga el modelo. Un corpus vacío o anterior al sello no falla.
    fn backend(&self, activo: &str, informe: &mut Informe) {
        let etiqueta = "Coherencia de backend (embebedor↔corpus)";
        let (estado, detalle, remedio) = match &self.sello {
            Err(e) => (Estado::Aviso, format!("no se pudo comprobar: {e}"), None),
            Ok((0, _)) => (
                Estado::Ok,
                format!("corpus vacío; activo={activo} (se sella al primer remember)"),
                None,
            ),
            // `!sealed` de Node: un sello vacío cuenta como ausente.
            Ok((total, sello)) => match sello.as_deref().filter(|s| !s.is_empty()) {
                None => (
                    Estado::Aviso,
                    format!(
                        "{total} memorias sin sello de embebedor (corpus legacy); activo={activo}"
                    ),
                    None,
                ),
                Some(s) if s == activo => (
                    Estado::Ok,
                    format!("corpus y env coinciden en {activo}"),
                    None,
                ),
                Some(s) => {
                    // Una sola decisión para el texto y para el remedio ejecutable (orden de `engram`,
                    // sin `npm`): no pueden discrepar.
                    let remedio = if activo == crate::recall::anclajes::BACKEND_POR_DEFECTO {
                        Remedio::usar_qwen()
                    } else {
                        Remedio::reindexar()
                    };
                    let orden = remedio.orden_manual();
                    (
                        Estado::Fallo,
                        format!("corpus sellado en {s} pero env activo {activo} → recall BASURA. Reindexa al activo: {orden}"),
                        Some(remedio),
                    )
                }
            },
        };
        informe.anadir("backend", etiqueta, estado, detalle, remedio);
    }

    /// Preferencias del usuario y, con el interruptor del espejo encendido, su espejo.
    pub(super) fn comprobar_preferencias(&self, mundo: &Mundo, informe: &mut Informe) {
        let n = self.preferencias;
        informe.anadir(
            "preferencias",
            "Preferencias del usuario",
            if n > 0 { Estado::Ok } else { Estado::Aviso },
            if n > 0 {
                format!("{n} preferencias activas (se inyectan cada sesión + afloran por similitud)")
            } else {
                concat!(
                    "aún SIN preferencias → captura alguna para que el agente te conozca y personalice. ",
                    "Ej.: dile \"recuerda que me llamo <tu nombre>\" (el agente lo guarda con set_preference), ",
                    "o set_preference(trigger:\"cómo dirigirse al usuario\", lesson:\"Llámame <tu nombre>\"). ",
                    "Las preferencias se inyectan en CADA sesión."
                )
                .to_string()
            },
            None,
        );
        self.espejo(mundo, informe);
    }

    /// El espejo que importa el `CLAUDE.md` global debe EXISTIR y estar AL DÍA: uno desfasado
    /// miente en cada arranque, el fallo silencioso exacto de esa vía (#726). Sin interruptor el
    /// arranque es PULL y no hay nada que auditar. Con dueño (4.18.1) el render esperado lleva la
    /// línea `Corpus:` de ESTA base; un espejo de OTRO corpus no lo reconcilia el arranque (guarda
    /// de dueño) y decir «se reconcilia solo» mentiría para siempre.
    fn espejo(&self, mundo: &Mundo, informe: &mut Informe) {
        let Some(espejo) = Espejo::desde_config(&mundo.config).filter(Espejo::activo) else {
            return;
        };
        let id = "espejo_prefs";
        let etiqueta = "Espejo de preferencias (~/.claude)";
        let ruta = espejo.ruta();
        if !ruta.exists() {
            return informe.anadir(
                id,
                etiqueta,
                Estado::Aviso,
                format!("falta {} → las prefs no entran por CLAUDE.md; se crea en el próximo arranque (o reinstala: {})", ruta.display(), Remedio::hooks().orden_manual()),
                None,
            );
        }
        let actual = match leer_texto_laxo(ruta, TOPE_FICHERO_DE_USUARIO) {
            Ok(t) => t,
            Err(e) => {
                return informe.anadir(
                    id,
                    etiqueta,
                    Estado::Aviso,
                    format!("no se pudo comprobar: {e}"),
                    None,
                )
            }
        };
        let corpus = mundo.corpus.as_deref();
        if let Some(dueno) = leer_dueno(&actual).filter(|d| Some(*d) != corpus) {
            return informe.anadir(
                id,
                etiqueta,
                Estado::Aviso,
                format!("el espejo pertenece a OTRO corpus ({dueno}) y este no lo actualiza; si esta es tu base, reinstala: {}", Remedio::hooks().orden_manual()),
                None,
            );
        }
        let (estado, detalle) = match &self.lista_preferencias {
            Err(e) => (Estado::Aviso, format!("no se pudo comprobar: {e}")),
            Ok(p) if actual == render(p, corpus) => (
                Estado::Ok,
                "espejo al día con el corpus (lo importa el CLAUDE.md global)".to_string(),
            ),
            Ok(_) => (
                Estado::Aviso,
                "espejo DESFASADO respecto al corpus: se reconcilia solo en el próximo arranque (write-if-changed del BOOT)".to_string(),
            ),
        };
        informe.anadir(id, etiqueta, estado, detalle, None);
    }
}
