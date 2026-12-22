//! Los tratos de aval: la memoria de qué entregas recibió el nodo y puede avalar el usuario.
//!
//! Dueña de la ventana de aval ([`VENTANA_DE_AVAL`]) y de su tope ([`MAX_TRATOS_DE_AVAL`]): el
//! aval llega minutos después de la entrega, cuando la pregunta ya murió, por eso el trato es una
//! memoria propia y no cuelga de la pregunta. Un trato se avala una sola vez (el bróker acepta como
//! mucho un aval por trato, 4.4).

use crate::colmena::protocolo::{milisegundos, MAX_TRATOS_DE_AVAL, VENTANA_DE_AVAL};
use crate::saneado::sanear_origen;

/// Qué pasó al pedir un aval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultadoDelAval {
    /// Se mandó el `usage endorsed:true` por `n` Sparks.
    Avalado {
        /// Sparks con forma válida de la entrega.
        n: u32,
    },
    /// No hay trato vivo: la ventana de aval ya pasó (o nunca existió).
    FueraDeVentana,
    /// Esa entrega ya se avaló: no se manda otro aval.
    YaAvalado,
    /// No hay conexión con el bróker.
    SinConexion,
}

struct Trato {
    ask_id: String,
    owner: String,
    n: u32,
    creado_ms: u64,
    avalado: bool,
}

#[derive(Default)]
pub(super) struct Tratos {
    lista: Vec<Trato>,
}

impl Tratos {
    pub(super) fn len(&self) -> usize {
        self.lista.len()
    }

    /// Recuerda la entrega de `owner` en `ask_id`. Devuelve `true` si hubo que expulsar el trato
    /// más antiguo por el tope (el llamante lo cuenta: nada falla en silencio).
    pub(super) fn recordar(&mut self, ask_id: &str, owner: &str, n: u32, ahora_ms: u64) -> bool {
        if let Some(t) = self
            .lista
            .iter_mut()
            .find(|t| t.ask_id == ask_id && t.owner == owner)
        {
            t.n = n;
            t.creado_ms = ahora_ms;
            return false;
        }
        let expulsa = self.lista.len() >= MAX_TRATOS_DE_AVAL;
        if expulsa {
            // Los tratos entran en orden de creación: el más antiguo es el primero.
            self.lista.remove(0);
        }
        self.lista.push(Trato {
            ask_id: ask_id.to_owned(),
            owner: owner.to_owned(),
            n,
            creado_ms: ahora_ms,
            avalado: false,
        });
        expulsa
    }

    /// Olvida los tratos cuya ventana pasó.
    pub(super) fn podar(&mut self, ahora_ms: u64) {
        self.lista
            .retain(|t| ahora_ms.saturating_sub(t.creado_ms) < milisegundos(VENTANA_DE_AVAL));
    }

    /// Avala el trato (`ask_id`, `owner`) si vive. Devuelve el resultado y, si se avala, el dueño
    /// tal como va en su carnet, que es el que conoce el bróker.
    ///
    /// `owner` llega como se enseñó, ya saneado: si no coincide tal cual, vale el trato cuyo dueño
    /// se enseña así, y solo si es uno (con dos no se sabe a quién se quiere avalar).
    pub(super) fn avalar(
        &mut self,
        ask_id: &str,
        owner: &str,
        ahora_ms: u64,
    ) -> (ResultadoDelAval, Option<String>) {
        self.podar(ahora_ms);
        let de_la_pregunta = || {
            self.lista
                .iter()
                .enumerate()
                .filter(|(_, t)| t.ask_id == ask_id)
        };
        let puesto = de_la_pregunta()
            .find(|(_, t)| t.owner == owner)
            .or_else(|| {
                let mut parecidos =
                    de_la_pregunta().filter(|(_, t)| sanear_origen(&t.owner) == owner);
                parecidos.next().filter(|_| parecidos.next().is_none())
            })
            .map(|(i, _)| i);
        match puesto.and_then(|i| self.lista.get_mut(i)) {
            None => (ResultadoDelAval::FueraDeVentana, None),
            Some(t) if t.avalado => (ResultadoDelAval::YaAvalado, None),
            Some(t) => {
                t.avalado = true;
                (ResultadoDelAval::Avalado { n: t.n }, Some(t.owner.clone()))
            }
        }
    }
}
