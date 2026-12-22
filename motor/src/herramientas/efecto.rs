//! Qué hace cada herramienta MCP con el almacén y qué se sigue de ello: ÚNICO dueño de ese dato.
//!
//! Dos consecuencias cuelgan de él y nadie más las decide: cuánto espera el cliente la respuesta
//! (las que escriben esperan más, ver `tuberia::cliente`) y qué consejo se da cuando el demonio no
//! contesta a tiempo (ver `mcp::rele`). CAUSA RAÍZ que lo motivó: con la máquina muy cargada un
//! `remember` agotó los 30 s del cliente, pero el demonio, que no se entera de que el cliente dejó
//! de esperar, terminó y guardó; el mensaje decía «el daemon puede estar reiniciándose», que era
//! falso, y la memoria ya estaba guardada. Invariante: escribir y esperar más van de la mano, y el
//! consejo tras un tiempo agotado sale del mismo dato que el tope.
//!
//! La clasificación es un `match` sin comodín sobre [`Herramienta`]: una herramienta nueva no
//! compila hasta que alguien decide qué efecto tiene. Las que el demonio sirve sin pasar por el
//! marco (`get_adn`) o no conoce son lecturas. Una prueba cierra el catálogo anunciado.
//!
//! Puerta pública: [`Efecto`], [`efecto_de`] y [`Herramienta::efecto`].

use super::Herramienta;
use crate::compat_js::es_verdadero_js;
use crate::json::Valor;

/// Herramienta anunciada que el demonio sirve sin el marco ni el almacén (lee el genoma del disco):
/// la única que [`efecto_de`] trata como lectura por no estar en [`Herramienta`]. Solo la nombra el
/// cerrojo de la prueba del catálogo.
#[cfg(test)]
const SIN_ALMACEN: &str = "get_adn";

/// Qué hace una llamada a una herramienta con el almacén.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Efecto {
    /// No escribe: repetirla es siempre inocuo.
    Lectura,
    /// Escribe, pero repetirla es seguro: la segunda vez se detecta el duplicado o se pisa con lo
    /// mismo.
    EscrituraRepetible,
    /// Escribe y repetirla no es inocua (da error porque ya está hecha, o se aplicaría dos veces):
    /// hay que comprobar antes.
    EscrituraAComprobar,
}

impl Efecto {
    /// Cierto si la llamada puede cambiar el almacén (y por tanto merece el tope largo).
    pub fn escribe(self) -> bool {
        !matches!(self, Efecto::Lectura)
    }

    /// Qué decirle a quien llama cuando el demonio no contestó dentro del tope: lo que de verdad
    /// se sabe (la operación pudo completarse) y qué hacer según el efecto.
    pub fn al_agotarse(self) -> String {
        self.consejo("El daemon no contestó a tiempo")
    }

    /// Qué decirle cuando la conexión murió con la llamada en vuelo (entrega ambigua): el mismo
    /// riesgo que un tiempo agotado —el demonio pudo ejecutarla antes de caer la conexión—, así que
    /// el mismo consejo según el efecto. Antes decía «puede estar reiniciándose», que no responde
    /// a si la operación se hizo.
    pub fn al_caer_la_conexion(self) -> String {
        self.consejo("Se cortó la conexión con el daemon con la operación en curso")
    }

    /// El consejo común a toda interrupción sin respuesta: `hecho` cuenta qué pasó y el resto sale
    /// del efecto, único dueño de si repetir es seguro.
    fn consejo(self, hecho: &str) -> String {
        match self {
            Efecto::Lectura => format!("{hecho}; puedes repetir la consulta sin más."),
            Efecto::EscrituraRepetible => format!(
                "{hecho} y la operación puede haberse completado. \
                 Reintentarla es seguro: si ya estaba hecha, no se duplica ni se estropea nada."
            ),
            Efecto::EscrituraAComprobar => format!(
                "{hecho} y la operación puede haberse completado. \
                 Comprueba su estado antes de repetirla: un segundo intento podría dar error \
                 porque ya estaba hecha."
            ),
        }
    }
}

/// Efecto de la herramienta `nombre` con esos argumentos (`args` de `tool.call`). Un nombre que el
/// marco no conoce (`get_adn`, que sirve el demonio sin almacén) es una lectura.
pub fn efecto_de(nombre: &str, args: Option<&Valor>) -> Efecto {
    match Herramienta::desde_nombre(nombre) {
        Some(h) => h.efecto(args),
        None => Efecto::Lectura,
    }
}

/// `op` de `pending` y `handoff`, que son varias herramientas en una.
fn op(args: Option<&Valor>) -> Option<&str> {
    args.and_then(|a| a.campo("op")).and_then(Valor::como_texto)
}

/// `pending`: `add` se deduplica (repetible, también con `force`: el título idéntico no se duplica) y
/// `snooze` deja la misma fecha; `list` y `review` no escriben; `edit`, `done`, `cancel` y `reopen` se
/// comprueban (la segunda `done` ya no encuentra la fila).
fn efecto_de_pending(args: Option<&Valor>) -> Efecto {
    match op(args) {
        Some("add" | "snooze") => Efecto::EscrituraRepetible,
        Some("list" | "review") => Efecto::Lectura,
        _ => Efecto::EscrituraAComprobar,
    }
}

/// `handoff`: `set` pisa el hueco único con lo mismo (repetible); `get` no escribe; `clear` se
/// comprueba por prudencia.
fn efecto_de_handoff(args: Option<&Valor>) -> Efecto {
    match op(args) {
        Some("set") => Efecto::EscrituraRepetible,
        Some("get") => Efecto::Lectura,
        _ => Efecto::EscrituraAComprobar,
    }
}

/// `remember` se deduplica por similitud, salvo con `force`, que inserta sin mirar: forzada, una
/// repetición duplicaría la memoria.
fn efecto_de_remember(args: Option<&Valor>) -> Efecto {
    if args
        .and_then(|a| a.campo("force"))
        .is_some_and(es_verdadero_js)
    {
        Efecto::EscrituraAComprobar
    } else {
        Efecto::EscrituraRepetible
    }
}

impl Herramienta {
    /// Efecto de esta herramienta con esos argumentos. `match` sin comodín: una herramienta nueva
    /// no compila hasta quedar clasificada.
    #[warn(clippy::wildcard_enum_match_arm)]
    pub fn efecto(self, args: Option<&Valor>) -> Efecto {
        match self {
            Herramienta::Recall
            | Herramienta::ListMemories
            | Herramienta::Stats
            | Herramienta::Health
            | Herramienta::ProposeReflection
            | Herramienta::GetPreferences => Efecto::Lectura,
            Herramienta::Remember => efecto_de_remember(args),
            // `correct` fija valores (la segunda vez dice «sin cambios») y `repair` es idempotente
            // por diseño.
            Herramienta::Correct | Herramienta::Repair => Efecto::EscrituraRepetible,
            // Borrados y cambios de estado: la segunda vez da error o se aplica dos veces
            // (`mark_useful` suma). `set_preference` va aquí desde las capas: su paso `confirmar`
            // CONSUME la propuesta, así que tras un tiempo agotado no se sabe si se aplicó y repetir
            // a ciegas daría «propuesta inexistente» o duplicaría la revisión; hay que mirar el
            // historial de `get_preferences` antes.
            Herramienta::Forget
            | Herramienta::Supersede
            | Herramienta::Unsupersede
            | Herramienta::MarkUseful
            | Herramienta::SetPreference => Efecto::EscrituraAComprobar,
            Herramienta::Pending => efecto_de_pending(args),
            Herramienta::Handoff => efecto_de_handoff(args),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::demonio::herramientas;
    use crate::json::objeto;

    fn con_op(op: &str) -> Valor {
        objeto([("op", Valor::Texto(op.to_string()))])
    }

    /// Cerrojo: toda herramienta anunciada por el demonio está clasificada. Una nueva que el
    /// marco no conozca ni sea la de `get_adn` hace fallar esta prueba, en vez de heredar en
    /// silencio el tope corto de las lecturas.
    #[test]
    fn toda_herramienta_anunciada_esta_clasificada() {
        for t in herramientas::lista().unwrap() {
            let nombre = t.campo("name").and_then(Valor::como_texto).unwrap();
            assert!(
                nombre == SIN_ALMACEN || Herramienta::desde_nombre(nombre).is_some(),
                "{nombre} anunciada pero sin clasificar en herramientas::efecto"
            );
        }
    }

    #[test]
    fn la_tabla_de_efectos_es_la_acordada() {
        let sin = None;
        for n in [
            "recall",
            "list_memories",
            "stats",
            "health",
            "propose_reflection",
            "get_preferences",
            "get_adn",
        ] {
            assert_eq!(efecto_de(n, sin), Efecto::Lectura, "{n}");
        }
        for n in ["remember", "correct", "repair"] {
            assert_eq!(efecto_de(n, sin), Efecto::EscrituraRepetible, "{n}");
        }
        for n in [
            "forget",
            "supersede",
            "unsupersede",
            "mark_useful",
            "set_preference",
        ] {
            assert_eq!(efecto_de(n, sin), Efecto::EscrituraAComprobar, "{n}");
        }
    }

    #[test]
    fn pending_y_handoff_dependen_de_la_operacion() {
        let c = |n: &str, o: &str| efecto_de(n, Some(&con_op(o)));
        assert_eq!(c("pending", "add"), Efecto::EscrituraRepetible);
        assert_eq!(c("pending", "list"), Efecto::Lectura);
        assert_eq!(c("pending", "done"), Efecto::EscrituraAComprobar);
        assert_eq!(c("pending", "edit"), Efecto::EscrituraAComprobar);
        assert_eq!(c("pending", "reopen"), Efecto::EscrituraAComprobar);
        assert_eq!(c("pending", "snooze"), Efecto::EscrituraRepetible);
        assert_eq!(c("pending", "review"), Efecto::Lectura);
        assert_eq!(c("handoff", "set"), Efecto::EscrituraRepetible);
        assert_eq!(c("handoff", "get"), Efecto::Lectura);
        assert_eq!(c("handoff", "clear"), Efecto::EscrituraAComprobar);
    }

    #[test]
    fn remember_forzado_ya_no_es_repetible() {
        let forzado = objeto([("force", Valor::Booleano(true))]);
        assert_eq!(
            efecto_de("remember", Some(&forzado)),
            Efecto::EscrituraAComprobar
        );
    }

    #[test]
    fn solo_las_lecturas_no_escriben() {
        assert!(!Efecto::Lectura.escribe());
        assert!(Efecto::EscrituraRepetible.escribe());
        assert!(Efecto::EscrituraAComprobar.escribe());
    }
}
