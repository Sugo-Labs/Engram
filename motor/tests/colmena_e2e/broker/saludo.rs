//! El saludo (3.8): reto de cada conexión nueva, `hello` con carnet y prueba de posesión, re-
//! autenticación con reto nuevo (`reauth`) y los plazos de ambos (los `setTimeout` del `.mjs`).

use std::sync::Arc;
use std::time::Instant;

use engram_motor::cifra::{
    base64url_codificar, base64url_decodificar, bytes_aleatorios, sha256, uuid_v4,
    ClavePublicaEd25519, FirmaEd25519,
};
use engram_motor::json::{objeto, Objeto, Valor};

use super::estado::{Enchufe, Estado, Peer};
use super::forma::{es_texto, t, texto_o_vacio};
use super::red::Conexion;
use super::{Modo, CAPACIDAD_RELE, ETIQUETA_HELLO, PLAZO_HELLO};

/// El reto vigente de una conexión (3.8): se consume en el primer `hello` que lo usa.
pub struct Reto {
    nonce: [u8; 32],
    emitido: Instant,
}

impl Estado {
    /// Conexión nueva: reto, suceso y `challenge`.
    pub fn al_abrir(&mut self, c: &Arc<Conexion>) {
        let nonce = nonce();
        self.enchufes.insert(
            c.id,
            Enchufe {
                reto: Some(Reto {
                    nonce,
                    emitido: Instant::now(),
                }),
                peer: None,
                sin_hello_hasta: Some(Instant::now() + PLAZO_HELLO),
            },
        );
        self.suceso("conexion", Valor::Objeto(Objeto::new()));
        self.enviar(
            c,
            "challenge",
            objeto([("nonce", t(&base64url_codificar(&nonce)))]),
        );
    }

    /// Los plazos de la conexión (los `setTimeout` del `.mjs`): sin `hello` en 10 s, 4002; sin
    /// re-`hello` en el plazo del `reauth`, 4001.
    pub fn vigilar(&mut self, c: &Conexion, ahora: Instant) {
        let Some(e) = self.enchufes.get_mut(&c.id) else {
            return;
        };
        if e.sin_hello_hasta.is_some_and(|h| ahora >= h) {
            e.sin_hello_hasta = None;
            if e.peer.is_none() {
                return self.cerrar(c, 4002, "sin_hello");
            }
        }
        let Some(peer_id) = e.peer.clone() else {
            return;
        };
        let Some(yo) = self.peers.obtener_mut(&peer_id) else {
            return;
        };
        if yo.plazo_reauth.is_some_and(|h| ahora >= h) {
            yo.plazo_reauth = None;
            if yo.reautenticando {
                self.cerrar(c, 4001, "reauth_vencido");
            }
        }
    }

    /// `hello` o re-`hello`: carnet, reto (consumido en el acto) y prueba, en orden fail-closed.
    pub fn saludo(&mut self, c: &Arc<Conexion>, p: &Valor) {
        let reto = self.enchufes.get_mut(&c.id).and_then(|e| e.reto.take());
        let Some(r) = self.panel.verificar_carnet(p.campo("id_token")) else {
            self.error_a(c, "bad_carnet", None);
            return self.cerrar(c, 4003, "bad_carnet");
        };
        let rc = |campo: &str| texto_o_vacio(r.obtener(campo)).to_owned();
        let (sub, owner, tenant) = (rc("sub"), rc("owner"), rc("tenant"));
        let rele = p
            .campo("capacidades")
            .and_then(Valor::como_lista)
            .is_some_and(|caps| caps.iter().any(|c| c.como_texto() == Some(CAPACIDAD_RELE)));
        let exige = rele || p.campo("prueba").is_some();
        let pem = r
            .obtener("cnf")
            .and_then(|cnf| cnf.campo("pem"))
            .and_then(Valor::como_texto);
        let id_token = texto_o_vacio(p.campo("id_token"));
        let valida = reto.as_ref().is_some_and(|reto| {
            reto.emitido.elapsed() <= PLAZO_HELLO
                && prueba_valida(id_token, &reto.nonce, p.campo("prueba"), pem)
        });
        if exige && !valida {
            self.suceso(
                "hello",
                objeto([
                    ("ok", Valor::Booleano(false)),
                    ("motivo", t("prueba_invalida")),
                    ("node_id", t(&sub)),
                ]),
            );
            self.error_a(c, "prueba_invalida", None);
            return self.cerrar(c, 4004, "prueba_invalida");
        }
        let ya_saludado = self.enchufes.get(&c.id).and_then(|e| e.peer.clone());
        if let Some(peer_id) = ya_saludado {
            // Re-autenticación: misma identidad o fuera.
            let Some(yo) = self.peers.obtener_mut(&peer_id) else {
                return;
            };
            if yo.node_id != sub || yo.owner != owner || yo.tenant != tenant {
                self.error_a(c, "identidad_distinta", None);
                return self.cerrar(c, 4003, "identidad_distinta");
            }
            yo.plazo_reauth = None;
            yo.reautenticando = false;
            let welcome = objeto([
                ("peer_id", t(&yo.peer_id)),
                ("owner", t(&yo.owner)),
                ("tenant", t(&yo.tenant)),
            ]);
            self.suceso(
                "rehello",
                objeto([("ok", Valor::Booleano(true)), ("peer_id", t(&peer_id))]),
            );
            return self.enviar(c, "welcome", welcome);
        }
        if !es_texto(p.campo("embedder_id"), 255) {
            self.error_a(c, "no_embedder", None);
            return self.cerrar(c, 4002, "no_embedder");
        }
        let peer = Peer {
            conexion: Arc::clone(c),
            peer_id: uuid_v4().expect("azar del sistema"),
            node_id: sub,
            owner,
            tenant,
            embedder_id: texto_o_vacio(p.campo("embedder_id")).to_owned(),
            rele,
            reautenticando: false,
            plazo_reauth: None,
        };
        if let Some(e) = self.enchufes.get_mut(&c.id) {
            e.peer = Some(peer.peer_id.clone());
        }
        let welcome = objeto([
            ("peer_id", t(&peer.peer_id)),
            ("owner", t(&peer.owner)),
            ("tenant", t(&peer.tenant)),
        ]);
        self.suceso(
            "hello",
            objeto([
                ("ok", Valor::Booleano(true)),
                ("peer_id", t(&peer.peer_id)),
                ("node_id", t(&peer.node_id)),
            ]),
        );
        let peer_id = peer.peer_id.clone();
        self.peers.poner(peer_id.clone(), peer);
        self.enviar(c, "welcome", welcome);
        if self.modo == Modo::Mudo {
            // Bróker MUDO de verdad: deja de leer el socket (ni mensajes ni el cierre obtienen
            // respuesta), como un proceso colgado con la conexión TCP aún abierta.
            c.enmudecer();
            self.suceso("mudo", objeto([("peer_id", t(&peer_id))]));
        }
    }

    /// `reauth` con reto nuevo; sin re-`hello` válido en plazo, cierre 4001 (ver [`Self::vigilar`]).
    pub fn pedir_reauth(&mut self, peer_id: &str) {
        let nonce = nonce();
        let plazo = self.plazo_reauth;
        let Some(yo) = self.peers.obtener_mut(peer_id) else {
            return;
        };
        yo.reautenticando = true;
        yo.plazo_reauth = Some(Instant::now() + plazo);
        let c = Arc::clone(&yo.conexion);
        if let Some(e) = self.enchufes.get_mut(&c.id) {
            e.reto = Some(Reto {
                nonce,
                emitido: Instant::now(),
            });
        }
        self.suceso("reauth_enviado", objeto([("a", t(peer_id))]));
        self.enviar(
            &c,
            "reauth",
            objeto([
                ("nonce", t(&base64url_codificar(&nonce))),
                ("plazo_ms", Valor::Numero(plazo.as_millis() as f64)),
            ]),
        );
    }
}

/// 32 bytes aleatorios para un reto.
fn nonce() -> [u8; 32] {
    let b = bytes_aleatorios(32).expect("azar del sistema");
    let mut n = [0u8; 32];
    n.copy_from_slice(&b);
    n
}

/// La prueba de posesión de 3.8, con el mensaje escrito AQUÍ con su etiqueta literal (ver la
/// cabecera de `broker`): `colmena-hello/1\0 || nonce || sha256(id_token)`, firmado con `cnf.pem`.
fn prueba_valida(
    id_token: &str,
    nonce: &[u8; 32],
    prueba: Option<&Valor>,
    pem: Option<&str>,
) -> bool {
    let firma = prueba
        .and_then(|p| p.campo("firma"))
        .and_then(Valor::como_texto)
        .and_then(|f| base64url_decodificar(f).ok())
        .filter(|f| f.len() == 64)
        .and_then(|f| FirmaEd25519::desde_slice(&f).ok());
    let publica = pem.and_then(|pem| ClavePublicaEd25519::desde_pem(pem).ok());
    let (Some(firma), Some(publica)) = (firma, publica) else {
        return false;
    };
    let mut mensaje = ETIQUETA_HELLO.to_vec();
    mensaje.extend_from_slice(nonce);
    mensaje.extend_from_slice(&sha256(id_token.as_bytes()));
    publica.verificar(&mensaje, &firma).is_ok()
}
