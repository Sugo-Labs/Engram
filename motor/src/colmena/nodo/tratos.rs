//! Los tratos de aval: la memoria de qué entregas recibió el nodo y puede avalar el usuario.
//!
//! Dueña de la ventana de aval ([`VENTANA_DE_AVAL`]) y de su tope ([`MAX_TRATOS_DE_AVAL`]): el
//! aval llega minutos después de la entrega, cuando la pregunta ya murió, por eso el trato es una
//! memoria propia y no cuelga de la pregunta. Un trato se avala una sola vez (el bróker acepta como
//! mucho un aval por trato, 4.4).

use crate::colmena::protocolo::{milisegundos, MAX_TRATOS_DE_AVAL, VENTANA_DE_AVAL};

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

    /// Avala el trato (`ask_id`, `owner`) si vive. Devuelve el resultado y, si se avala, los
    /// Sparks que acredita.
    pub(super) fn avalar(&mut self, ask_id: &str, owner: &str, ahora_ms: u64) -> ResultadoDelAval {
        self.podar(ahora_ms);
        match self
            .lista
            .iter_mut()
            .find(|t| t.ask_id == ask_id && t.owner == owner)
        {
            None => ResultadoDelAval::FueraDeVentana,
            Some(t) if t.avalado => ResultadoDelAval::YaAvalado,
            Some(t) => {
                t.avalado = true;
                ResultadoDelAval::Avalado { n: t.n }
            }
        }
    }
}
