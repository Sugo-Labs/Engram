//! Mitad de ESCRITURA de `remember`: los argumentos ya convertidos ([`Peticion`]), la transacción
//! única del alta (DH-2: alta, olfato de obsolescencia y supersesión o enlace de hermanas, o nada)
//! y el texto de la respuesta según cómo acabó. Separada de la orquestación (`remember.rs`) para
//! que cada fichero tenga un solo cometido.

use super::super::contexto::{Base, Contexto};
use crate::almacen::ciclo::{enlazar_hermanas, superseder, ResultadoHermanas};
use crate::almacen::memorias::{
    alta, fuera_de_rango, fuera_de_unidad, por_id_ligera, NuevaMemoria,
};
use crate::almacen::recuperacion::{hermanas_obsoletas, HermanaObsoleta, OpcionesObsoletas};
use crate::almacen::IdMemoria;
use crate::compat_js::a_cadena_js;
use crate::formato::captura::{guardada, olfato, ya_existia, Destino, Guardada};
use crate::json::Valor;

/// Volatilidad mínima para oler a desfasado (defecto de `findStaleSiblings`).
const VOLATILIDAD_OLFATO: f64 = 0.5;
/// Tope de hermanos que huelen (defecto de `findStaleSiblings`).
const MAXIMO_OLFATO: usize = 5;

/// `importance` o `volatility` tal como llegan: Node solo validaba si `!== undefined`, así que un
/// `null` o un texto fallaban con `insertMemory: <campo>=<String(valor)> fuera de [0, 1]`.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Rango {
    /// No viene.
    Ausente,
    /// Un número (lo valida el almacén).
    Numero(f64),
    /// Cualquier otro tipo, como `String(valor)`.
    Otro(String),
}

/// El valor de `campo` como [`Rango`].
pub(super) fn rango(args: &Valor, campo: &str) -> Rango {
    match args.campo(campo) {
        None => Rango::Ausente,
        Some(Valor::Numero(x)) => Rango::Numero(*x),
        Some(otro) => Rango::Otro(a_cadena_js(otro)),
    }
}

/// Los argumentos ya convertidos.
pub(super) struct Peticion {
    pub(super) nueva: NuevaMemoria,
    pub(super) importancia: Rango,
    pub(super) volatilidad: Rango,
    pub(super) supersedes: Option<IdMemoria>,
    pub(super) relacionada: Option<IdMemoria>,
    pub(super) force: bool,
    pub(super) umbral: f64,
    pub(super) motivo: Option<String>,
    pub(super) reparada: bool,
}

/// Lo que sale de la transacción.
pub(super) enum Alta {
    /// Mismo contenido que una existente: no se inserta.
    Duplicada(IdMemoria),
    /// Insertada.
    Nueva {
        id: IdMemoria,
        olfato: Vec<HermanaObsoleta>,
        destino: DestinoAlta,
    },
}

/// Qué se hizo además de insertar.
pub(super) enum DestinoAlta {
    Simple,
    Sustituye(IdMemoria),
    Hermana(ResultadoHermanas),
}

/// Paso 6: una sola transacción (DH-2).
pub(super) fn escribir<B: Base>(
    cx: &Contexto<'_, B>,
    p: &Peticion,
) -> Result<Alta, crate::error::ErrorAlmacen> {
    // `insertMemory` valida importance y volatility en ese orden, después del vector: un tipo
    // ajeno da el error aquí; un número fuera de rango lo da `alta` en su sitio.
    for (campo, valor) in [
        ("importance", &p.importancia),
        ("volatility", &p.volatilidad),
    ] {
        match valor {
            Rango::Otro(texto) => return Err(fuera_de_rango(campo, texto)),
            Rango::Numero(x) if fuera_de_unidad(*x) => break,
            _ => {}
        }
    }
    let mut nueva = p.nueva.clone();
    let numero = |r: &Rango| match r {
        Rango::Numero(x) => Some(*x),
        _ => None,
    };
    nueva.importance = numero(&p.importancia);
    nueva.volatility = numero(&p.volatilidad);
    let e = cx.entorno;
    cx.base.con(|a| {
        a.escribir(|t| {
            let r = alta(t, &nueva)?;
            if r.duplicada {
                return Ok(Alta::Duplicada(r.id));
            }
            let mut olor = Vec::new();
            if let Some(topic) = nueva.topic.as_deref().filter(|t| e.olfato && !t.is_empty()) {
                let creada = por_id_ligera(&t.lectura(), r.id)?.map(|m| m.created_at as f64);
                let mut excluir = vec![r.id];
                excluir.extend(p.supersedes);
                olor = hermanas_obsoletas(
                    &t.lectura(),
                    &nueva.vector,
                    &OpcionesObsoletas {
                        topic: Some(topic),
                        creada_referencia: creada,
                        excluir: &excluir,
                        umbral: e.umbral_mismo_topic,
                        volatilidad_minima: VOLATILIDAD_OLFATO,
                        maximo: MAXIMO_OLFATO,
                    },
                )?;
            }
            let destino = if let Some(vieja) = p.supersedes {
                let s = superseder(
                    t,
                    vieja.valor() as f64,
                    r.id.valor() as f64,
                    p.motivo.as_deref(),
                    "manual",
                )?;
                DestinoAlta::Sustituye(s.id_vieja)
            } else if let Some(otra) = p.relacionada {
                DestinoAlta::Hermana(enlazar_hermanas(
                    t,
                    r.id.valor() as f64,
                    otra.valor() as f64,
                    None,
                    None,
                )?)
            } else {
                DestinoAlta::Simple
            };
            Ok(Alta::Nueva {
                id: r.id,
                olfato: olor,
                destino,
            })
        })
    })
}

/// El texto final según cómo acabó el alta.
pub(super) fn responder(
    p: &Peticion,
    alta: Alta,
    ajuste: Option<(Option<String>, String)>,
    avisos_lint: &[String],
) -> String {
    let (id, olor, destino) = match alta {
        Alta::Duplicada(id) => return ya_existia(id),
        Alta::Nueva {
            id,
            olfato: olor,
            destino,
        } => (id, olor, destino),
    };
    let topic = p.nueva.topic.as_deref();
    let aviso_olor = (!olor.is_empty()).then(|| {
        let ids: Vec<IdMemoria> = olor.iter().map(|h| h.id).collect();
        olfato(topic.unwrap_or(""), &ids)
    });
    let destino = match destino {
        DestinoAlta::Simple => Destino::Simple {
            ancla: p.nueva.anchor.is_some(),
            reparada: p.reparada,
        },
        DestinoAlta::Sustituye(vieja) => Destino::Sustituye(vieja),
        DestinoAlta::Hermana(h) => {
            let otra = if h.id_a == id { h.id_b } else { h.id_a };
            Destino::Hermana(otra, h.similitud)
        }
    };
    guardada(&Guardada {
        id,
        trigger: &p.nueva.trigger,
        topic,
        destino,
        ajuste: ajuste.as_ref().map(|(de, a)| (de.as_deref(), a.as_str())),
        avisos_lint,
        olfato: aviso_olor.as_deref(),
    })
}
