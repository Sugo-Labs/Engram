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
//! [`leer_conjunto`], `almacen::cosecha`, `vocabulario::topics`); aquí no hay SQL.
//!
//! Puerta pública (del módulo padre): [`HechosCorpus`].

use super::informe::{Estado, Informe, Remedio};
use super::mundo::Mundo;
use crate::almacen::colmena::compartidos_que_sustituyen_a_uno_privado;
use crate::almacen::cosecha::resumir;
use crate::almacen::estadisticas::{
    contar_aristas, conteos_de_topics, estadisticas, memorias_sin_vector, preferencias_con_vector,
};
use crate::almacen::memorias::contar_filas;
use crate::almacen::preferencias::{
    leer_conjunto, medida_de_capa, nombre_visible, Conjunto, TOPE_DE_CAPA,
};
use crate::almacen::{meta, IdMemoria, Lectura};
use crate::colmena::OCULTAR_NO_BORRA_COPIAS;
use crate::error::ErrorAlmacen;
use crate::espejo_preferencias::{leer_dueno, render, Espejo};
use crate::lectura_acotada::{leer_texto_laxo, TOPE_FICHERO_DE_USUARIO};
use crate::vocabulario::topics::detectar_clusters_de_topics;

/// Porcentaje del tope de una capa a partir del cual `salud` avisa.
const AVISO_DE_TOPE_PORCENTAJE: usize = 90;

/// Ids que caben en la orden que se propone: una línea que se pueda copiar.
const TOPE_DE_IDS_EN_LA_ORDEN: usize = 50;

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
    /// El conjunto de preferencias (capas y entradas), para contarlas, rehacer el espejo y
    /// compararlo, y medir cada capa frente a su tope.
    conjunto: Result<Conjunto, String>,
    /// Clústeres de topics casi duplicados (`detectar_clusters_de_topics`).
    topics_duplicados: Result<usize, String>,
    /// Sparks que parecen memoria mal guardada (`resumir` de la cosecha).
    mal_guardados: Result<usize, String>,
    /// Sparks compartidos que sustituyen a uno que su dueño tenía oculto.
    compartidos_sobre_privado: Result<Vec<IdMemoria>, String>,
}

fn mensaje<T>(r: Result<T, ErrorAlmacen>) -> Result<T, String> {
    r.map_err(|e| e.mensaje_cliente())
}

impl HechosCorpus {
    /// Lee los hechos. No falla: cada consulta guarda su error. `ahora` y el plazo del handoff
    /// (de `config`) son los que la cosecha necesita para juzgar qué está rancio.
    pub fn leer(l: &Lectura<'_>, ahora: i64, config: &crate::config::Config) -> HechosCorpus {
        HechosCorpus {
            totales: mensaje(estadisticas(l, false).map(|e| (e.total, e.total_active))),
            sin_vector: mensaje(memorias_sin_vector(l)),
            preferencias_con_vector: mensaje(preferencias_con_vector(l)),
            aristas: mensaje(contar_aristas(l)),
            sello: mensaje(contar_filas(l).and_then(|n| Ok((n, meta::leer(l, "embed_backend")?)))),
            conjunto: mensaje(leer_conjunto(l)),
            topics_duplicados: mensaje(
                conteos_de_topics(l).map(|c| detectar_clusters_de_topics(&c).len()),
            ),
            mal_guardados: mensaje(
                resumir(
                    l,
                    ahora,
                    crate::herramientas::entorno::ttl_handoff_ms(config),
                )
                .map(|r| r.total),
            ),
            compartidos_sobre_privado: mensaje(compartidos_que_sustituyen_a_uno_privado(l)),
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
            .leer(|l| Ok(HechosCorpus::leer(l, reloj(), config)))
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
            conjunto: Err(error.to_string()),
            topics_duplicados: Err(error.to_string()),
            mal_guardados: Err(error.to_string()),
            compartidos_sobre_privado: Err(error.to_string()),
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

    /// Tareas de mantenimiento del corpus que el arranque no empuja al modelo: son del dueño. Solo
    /// informan (estado `Ok`, sin remedio): no son un fallo ni un aviso de integración, y un
    /// corpus al día no añade nada. Un error de lectura se omite aquí porque la misma base ilegible
    /// ya sale en la comprobación `bd`.
    pub(super) fn comprobar_mantenimiento(&self, informe: &mut Informe) {
        if let Ok(n @ 1..) = self.topics_duplicados {
            informe.anadir(
                "topics_duplicados",
                "Topics casi duplicados",
                Estado::Ok,
                format!(
                    "{n} grupo{} de temas casi duplicados → `engram almacen topics`",
                    if n == 1 { "" } else { "s" }
                ),
                None,
            );
        }
        if let Ok(n @ 1..) = self.mal_guardados {
            informe.anadir(
                "sparks_mal_guardados",
                "Sparks que parecen memoria mal guardada",
                Estado::Ok,
                format!(
                    "{n} Spark{} que parece{} memoria mal guardada → `engram almacen cosecha`",
                    if n == 1 { "" } else { "s" },
                    if n == 1 { "" } else { "n" }
                ),
                None,
            );
        }
    }

    /// Sparks que se ofrecen a la Colmena aunque sustituyen a uno oculto. Solo avisa: quien los
    /// compartió a propósito no debe verlos cambiar. Sale también con la Colmena apagada, que es
    /// cuando ocultarlos llega a tiempo.
    pub(super) fn comprobar_privacidad(&self, informe: &mut Informe) {
        let ids = match &self.compartidos_sobre_privado {
            Ok(ids) if !ids.is_empty() => ids,
            // Sin ninguno no hay nada que decir, y una base ilegible ya sale en `bd`.
            _ => return,
        };
        let lista: Vec<String> = ids
            .iter()
            .take(TOPE_DE_IDS_EN_LA_ORDEN)
            .map(ToString::to_string)
            .collect();
        let resto = ids.len() - lista.len();
        let mas = if resto > 0 {
            format!(" (y {resto} más: al repetir `engram verificar` salen los siguientes)")
        } else {
            String::new()
        };
        informe.anadir(
            "compartidos_sobre_privado",
            "Sparks compartidos que sustituyen a uno privado",
            Estado::Aviso,
            format!(
                "{} Spark{} de los que ofreces a la Colmena sustituye{} a uno que tenías oculto. Si también quieres ocultarlos: `engram colmena ocultar {}`{mas}. {OCULTAR_NO_BORRA_COPIAS}",
                ids.len(),
                if ids.len() == 1 { "" } else { "s" },
                if ids.len() == 1 { "" } else { "n" },
                lista.join(" "),
            ),
            None,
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
        let n = self.conjunto.as_ref().map_or(0, |c| c.entradas.len());
        informe.anadir(
            "preferencias",
            "Preferencias del usuario",
            if n > 0 { Estado::Ok } else { Estado::Aviso },
            if n > 0 {
                format!("{n} preferencias activas (las generales se cargan siempre; las demás, por capas)")
            } else {
                concat!(
                    "aún SIN preferencias → captura alguna para que el agente te conozca y personalice. ",
                    "Ej.: dile \"recuerda que me llamo <tu nombre>\" (el agente lo guarda con set_preference), ",
                    "o set_preference(trigger:\"cómo dirigirse al usuario\", lesson:\"Llámame <tu nombre>\"). ",
                    "Las preferencias generales se cargan en cada sesión; las demás, cuando hace falta su capa."
                )
                .to_string()
            },
            None,
        );
        self.tope_de_capas(informe);
        self.espejo(mundo, informe);
    }

    /// Avisa de cada capa (la base incluida) que llega al [`AVISO_DE_TOPE_PORCENTAJE`] % del tope o
    /// lo pasa: por encima, Claude Code desvía la respuesta de `get_preferences` a un fichero y el
    /// modelo no la lee (por eso se entrega en partes), y la base además viaja entera en cada arranque. Sin aviso por debajo.
    fn tope_de_capas(&self, informe: &mut Informe) {
        let Ok(c) = &self.conjunto else {
            return;
        };
        let mut capas = vec![None];
        capas.extend(c.capas.iter().map(|x| Some(x.nombre.clone())));
        let avisos: Vec<String> = capas
            .iter()
            .filter_map(|capa| {
                let medida = medida_de_capa(&c.entradas, capa.as_ref());
                let nombre = nombre_visible(capa.as_ref());
                if medida > TOPE_DE_CAPA {
                    Some(format!(
                        "la capa «{nombre}» PASA del tope: {medida} de {TOPE_DE_CAPA} caracteres"
                    ))
                } else if medida.saturating_mul(100) >= TOPE_DE_CAPA.saturating_mul(AVISO_DE_TOPE_PORCENTAJE) {
                    Some(format!(
                        "la capa «{nombre}» está al {} % del tope: {medida} de {TOPE_DE_CAPA} caracteres",
                        medida.saturating_mul(100) / TOPE_DE_CAPA
                    ))
                } else {
                    None
                }
            })
            .collect();
        if !avisos.is_empty() {
            informe.anadir(
                "preferencias_tope",
                "Tamaño de las capas de preferencias",
                Estado::Aviso,
                format!(
                    "{}; reparte reglas entre capas o recórtalas antes de llegar al tope (por encima, la capa no puede crecer y leerla exige varias llamadas)",
                    avisos.join("; ")
                ),
                None,
            );
        }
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
        let (estado, detalle) = match &self.conjunto {
            Err(e) => (Estado::Aviso, format!("no se pudo comprobar: {e}")),
            Ok(c) if actual == render(c, corpus) => (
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

#[cfg(test)]
mod pruebas_privacidad {
    use super::*;
    use crate::salud::informe::Informe;

    fn detalle(ids: impl IntoIterator<Item = i64>) -> Option<String> {
        let mut hechos = HechosCorpus::ilegible("x");
        hechos.compartidos_sobre_privado =
            Ok(ids.into_iter().map(crate::almacen::id::idm).collect());
        let mut informe = Informe::default();
        hechos.comprobar_privacidad(&mut informe);
        let c = informe.comprobaciones.into_iter().next()?;
        assert_eq!(c.id, "compartidos_sobre_privado");
        Some(c.detalle)
    }

    #[test]
    fn da_la_orden_para_ocultarlos_y_dice_que_no_borra_copias() {
        let d = detalle([4, 9]).unwrap();
        assert!(d.contains("`engram colmena ocultar 4 9`"), "{d}");
        assert!(d.contains("no borra las copias"), "{d}");
        assert_eq!(detalle([]), None);
    }

    #[test]
    fn una_lista_larga_se_corta_y_dice_cuantos_quedan() {
        let d = detalle(1..=60).unwrap();
        assert!(
            d.contains(" 50`") && !d.contains(" 51") && d.contains("10 más"),
            "{d}"
        );
    }
}

#[cfg(test)]
mod pruebas_tope {
    use super::*;
    use crate::formato::preferencias::pruebas::{conjunto_en_capas, FilaDePrueba};
    use crate::salud::informe::Informe;

    /// Aviso de tope para un conjunto cuya base mide `base` caracteres y cuya capa `rust` mide
    /// `rust` (cada entrada pesa trigger + lesson + el sobrecoste fijo de la medida).
    fn informe_de(base: usize, rust: usize) -> Informe {
        let relleno = |medida: usize| {
            "x".repeat(medida - crate::almacen::preferencias::SOBRECOSTE_POR_ENTRADA - 1)
        };
        let (b, r) = (relleno(base), relleno(rust));
        let filas: Vec<FilaDePrueba<'_>> =
            vec![(1, None, None, "t", &b), (2, Some("rust"), None, "t", &r)];
        let capa = crate::formato::preferencias::pruebas::capa_de("rust", "c", &[]);
        let mut hechos = HechosCorpus::ilegible("x");
        hechos.conjunto = Ok(conjunto_en_capas(vec![capa], &filas));
        let mut informe = Informe::default();
        hechos.tope_de_capas(&mut informe);
        informe
    }

    #[test]
    fn sin_aviso_por_debajo_del_noventa_por_ciento() {
        let i = informe_de(TOPE_DE_CAPA * 89 / 100, 1_000);
        assert!(!i.avisa("preferencias_tope"));
    }

    #[test]
    fn avisa_al_noventa_por_ciento_y_dice_cual_y_cuanto() {
        let i = informe_de(1_000, TOPE_DE_CAPA * 90 / 100);
        assert!(i.avisa("preferencias_tope"));
        let d = &i.comprobaciones[0].detalle;
        assert!(
            d.contains("«rust»") && d.contains("90 %") && !d.contains("«base»"),
            "{d}"
        );
    }

    #[test]
    fn avisa_por_encima_del_tope_incluida_la_base() {
        let i = informe_de(TOPE_DE_CAPA + 500, 1_000);
        let d = &i.comprobaciones[0].detalle;
        assert!(
            d.contains("«base» PASA del tope") && d.contains(&format!("{}", TOPE_DE_CAPA + 500)),
            "{d}"
        );
    }
}
