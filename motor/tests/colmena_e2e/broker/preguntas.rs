//! Preguntas, ofertas y consumo (4.1 y 4.4): `ask` con su audiencia, `match` con sus ofertas y el
//! `usage` validado contra la pregunta, la oferta, la entrega y el trato de aval.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use engram_motor::json::{objeto, Valor};

use super::estado::{Estado, Peer, Sesion};
use super::forma::{campos, es_base64url_de, es_texto, t, texto_o_vacio, MapaEnOrden};
use super::{Modo, CAPACIDAD_RELE, MAX_DIMENSIONES_ASK, VENTANA_AVAL_BROKER};

/// Lo que se sabe de un ofertante de una pregunta.
pub struct Oferta {
    pub owner: String,
    pub rele: bool,
}

/// Una pregunta pendiente (4.1 a).
pub struct Pendiente {
    pub asker_id: String,
    pub at: Instant,
    /// Los peers de la audiencia que aún no contestaron.
    pub esperados: HashSet<String>,
    pub ofertantes: MapaEnOrden<Oferta>,
}

/// Un trato de aval (4.4): el `usage` de recibo aceptado, a la espera del aval.
pub struct Trato {
    n: f64,
    to: String,
    avalado: bool,
    creado: Instant,
}

impl Estado {
    /// Audiencia (4.0 y 4.5): mismo tenant y embedder, otro peer y otro nodo, mismo transporte.
    fn audiencia(&self, yo: &Peer) -> Vec<Peer> {
        self.peers
            .valores()
            .filter(|o| {
                o.peer_id != yo.peer_id
                    && o.node_id != yo.node_id
                    && (self.modo == Modo::RutaCruzada || o.tenant == yo.tenant)
                    && o.embedder_id == yo.embedder_id
                    && o.rele == yo.rele
            })
            .cloned()
            .collect()
    }

    /// `ask` validado (4.1 a): forma, `ask_tag` si declara relé y sin `ask_id` duplicado.
    pub fn pregunta(&mut self, yo: &Peer, p: &Valor) {
        let q = p.campo("q_embedding").and_then(Valor::como_lista);
        let forma = es_texto(p.campo("ask_id"), 128)
            && q.is_some_and(|q| {
                !q.is_empty()
                    && q.len() <= MAX_DIMENSIONES_ASK
                    && q.iter()
                        .all(|x| x.como_numero().is_some_and(f64::is_finite))
            })
            && es_texto(p.campo("embedder_id"), 255)
            && (!yo.rele || es_base64url_de(p.campo("ask_tag"), 43));
        let (true, Some(q)) = (forma, q) else {
            return self.error_a(&yo.conexion, "bad_message", None);
        };
        let ask_id = texto_o_vacio(p.campo("ask_id")).to_owned();
        if self.pendientes.obtener(&ask_id).is_some() {
            return self.error_a(&yo.conexion, "ask_duplicado", None);
        }
        let quienes = self.audiencia(yo);
        let n = Valor::Numero(quienes.len() as f64);
        self.pendientes.poner(
            ask_id.clone(),
            Pendiente {
                asker_id: yo.peer_id.clone(),
                at: Instant::now(),
                esperados: quienes.iter().map(|o| o.peer_id.clone()).collect(),
                ofertantes: MapaEnOrden::nuevo(),
            },
        );
        self.suceso(
            "ask",
            objeto([
                ("ask_id", t(&ask_id)),
                ("de", t(&yo.peer_id)),
                ("audiencia", n.clone()),
            ]),
        );
        self.enviar(
            &yo.conexion,
            "ask_ack",
            objeto([("ask_id", t(&ask_id)), ("audiencia", n)]),
        );
        let vector: Vec<Valor> = q
            .iter()
            .enumerate()
            .map(|(i, x)| match (self.modo, x.como_numero()) {
                (Modo::CambiaVector, Some(x)) if i == 0 => Valor::Numero(x + 0.5),
                _ => x.clone(),
            })
            .collect();
        for o in quienes {
            let con_tag = o.rele && self.modo != Modo::SinAskTag;
            let probe = campos([
                ("ask_id", Some(t(&ask_id))),
                ("q_embedding", Some(Valor::Lista(vector.clone()))),
                ("embedder_id", p.campo("embedder_id").cloned()),
                ("ask_tag", p.campo("ask_tag").filter(|_| con_tag).cloned()),
            ]);
            self.enviar(&o.conexion, "probe", probe);
        }
    }

    /// `match` (4.1 b): solo cuenta quien seguía esperado.
    pub fn coincidencia(&mut self, yo: &Peer, p: &Valor) {
        let tengo = p.campo("tengo").and_then(Valor::como_booleano) == Some(true);
        self.suceso(
            "match",
            campos([
                ("ask_id", p.campo("ask_id").cloned()),
                ("de", Some(t(&yo.peer_id))),
                ("tengo", Some(Valor::Booleano(tengo))),
            ]),
        );
        let ask_id = texto_o_vacio(p.campo("ask_id")).to_owned();
        let Some(pend) = self.pendientes.obtener_mut(&ask_id) else {
            return;
        };
        if !pend.esperados.remove(&yo.peer_id) {
            return;
        }
        let asker_id = pend.asker_id.clone();
        if tengo {
            pend.ofertantes.poner(
                yo.peer_id.clone(),
                Oferta {
                    owner: yo.owner.clone(),
                    rele: yo.rele,
                },
            );
        }
        let Some(asker) = self.peers.obtener(&asker_id) else {
            return;
        };
        let c = Arc::clone(&asker.conexion);
        if tengo {
            let owner = if self.modo == Modo::OwnerFalso {
                "falso@ejemplo.test"
            } else {
                &yo.owner
            };
            let capacidades = if yo.rele {
                vec![t(CAPACIDAD_RELE)]
            } else {
                Vec::new()
            };
            let offers = campos([
                ("ask_id", Some(t(&ask_id))),
                ("peer_id", Some(t(&yo.peer_id))),
                ("owner", Some(t(owner))),
                ("n", p.campo("n").cloned()),
                ("best_sim", p.campo("best_sim").cloned()),
                ("capacidades", Some(Valor::Lista(capacidades))),
            ]);
            self.enviar(&c, "offers", offers);
        } else {
            let no_offer = objeto([
                ("ask_id", t(&ask_id)),
                ("peer_id", t(&yo.peer_id)),
                ("owner", t(&yo.owner)),
            ]);
            self.enviar(&c, "no_offer", no_offer);
        }
    }

    /// `usage` validado (4.4).
    pub fn consumo(&mut self, yo: &Peer, p: &Valor) {
        let n = p
            .campo("n")
            .and_then(Valor::como_numero)
            .filter(|n| n.fract() == 0.0 && (0.0..=20.0).contains(n));
        let endorsed = p.campo("endorsed").and_then(Valor::como_booleano);
        let forma = p.campo("ask_id").and_then(Valor::como_texto).is_some()
            && es_texto(p.campo("from"), 255)
            && es_texto(p.campo("to"), 255)
            && n.is_some()
            && endorsed.is_some();
        let veredicto = match (forma, n, endorsed) {
            (true, Some(n), Some(endorsed)) if texto_o_vacio(p.campo("to")) == yo.owner => {
                self.tratar_usage(yo, p, n, endorsed)
            }
            _ => Err("forma"),
        };
        let motivo = veredicto.err();
        self.suceso(
            "usage",
            campos([
                ("de", Some(t(&yo.peer_id))),
                ("ask_id", p.campo("ask_id").cloned()),
                ("from", p.campo("from").cloned()),
                ("to", p.campo("to").cloned()),
                ("n", p.campo("n").cloned()),
                ("endorsed", p.campo("endorsed").cloned()),
                ("aceptado", Some(Valor::Booleano(motivo.is_none()))),
                ("motivo", Some(motivo.map_or(Valor::Nulo, t))),
            ]),
        );
        if let Some(motivo) = motivo {
            self.error_a(&yo.conexion, "bad_message", Some(motivo));
        }
    }

    /// El juicio de un `usage` con forma válida: `Err(motivo)` si se rechaza.
    fn tratar_usage(
        &mut self,
        yo: &Peer,
        p: &Valor,
        n: f64,
        endorsed: bool,
    ) -> Result<(), &'static str> {
        let ask_id = texto_o_vacio(p.campo("ask_id"));
        let from = texto_o_vacio(p.campo("from"));
        let to = texto_o_vacio(p.campo("to"));
        let clave = format!("{ask_id}|{from}");
        if endorsed {
            return match self.tratos.get_mut(&clave) {
                Some(trato)
                    if !trato.avalado
                        && trato.to == to
                        && trato.n == n
                        && trato.creado.elapsed() <= VENTANA_AVAL_BROKER =>
                {
                    trato.avalado = true;
                    Ok(())
                }
                _ => Err("aval_sin_trato"),
            };
        }
        let pend = self
            .pendientes
            .obtener(ask_id)
            .filter(|pend| pend.asker_id == yo.peer_id)
            .ok_or("sin_pregunta")?;
        let (ofertante, oferta) = pend
            .ofertantes
            .iter()
            .find(|(_, o)| o.owner == from)
            .ok_or("from_no_ofertante")?;
        if self.tratos.contains_key(&clave) {
            return Err("repetido");
        }
        if oferta.rele {
            let con_datos = |s: &Sesion| {
                s.ask_id == ask_id
                    && s.iniciador == yo.peer_id
                    && s.respondedor == ofertante
                    && s.datos_de_r > 0
            };
            let hubo_entrega = self.sesiones.valores().any(con_datos)
                || self.cerradas_con_datos.iter().any(|(s, _)| con_datos(s));
            if !hubo_entrega {
                return Err("sin_entrega");
            }
        }
        self.tratos.insert(
            clave,
            Trato {
                n,
                to: to.to_owned(),
                avalado: false,
                creado: Instant::now(),
            },
        );
        Ok(())
    }
}
