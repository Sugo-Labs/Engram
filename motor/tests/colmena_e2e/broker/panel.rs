//! El panel falso: claves de firma (con rotación), nodos dados de alta, carnets JWT y su
//! verificación, y las tres rutas HTTP (alta, renovación y JWKS) con las formas que espera el nodo.
//!
//! Firma los carnets con el Ed25519 del motor y los verifica con su `verificar_jwt` más las
//! reclamaciones que juzgaría el bróker real (`iss`, `aud`, `exp` sin tolerancia): el JWT no tiene
//! emisor en el producto (lo emite el panel real), así que el emisor vive aquí.

use std::collections::HashMap;
use std::sync::Arc;

use engram_motor::cifra::{
    base64_decodificar, base64url_codificar, uuid_v4, verificar_jwt, ClavePrivadaEd25519,
    ClavePublicaEd25519, FirmaEd25519, Jwks,
};
use engram_motor::compat_js::ahora_ms;
use engram_motor::json::{escribir, leer, numero_a_texto, objeto, Objeto, Valor};
use engram_motor::red::http::servidor::{
    decodificar_componente, ContextoConexion, Manejador, MetodoHttp, PeticionHttp, RespuestaHttp,
    Suceso,
};
use engram_motor::sincro::bloquear;

use super::forma::t;
use super::sucesos::Sucesos;
use super::{Nucleo, AUD, ISS};

/// Tolerancia de reloj de la renovación por prueba de posesión.
const TOLERANCIA_TS_MS: f64 = 300_000.0;

/// Un nodo dado de alta.
struct NodoDeAlta {
    owner: String,
    tenant: String,
    /// La pública del nodo en PEM (la que viaja en `cnf.pem` del carnet).
    pem: String,
    revocado: bool,
}

/// El estado del panel.
pub struct Panel {
    /// Claves por `kid`, en orden de creación; la última firma los carnets nuevos. Rotar AÑADE.
    claves: Vec<(String, ClavePrivadaEd25519)>,
    nodos: HashMap<String, NodoDeAlta>,
    ttl_carnet_s: i64,
}

impl Panel {
    /// Panel con su primera clave.
    pub fn nuevo(ttl_carnet_s: i64) -> Panel {
        let mut p = Panel {
            claves: Vec::new(),
            nodos: HashMap::new(),
            ttl_carnet_s,
        };
        p.rotar_clave();
        p
    }

    /// Estrena una clave de firma y devuelve su `kid`.
    pub fn rotar_clave(&mut self) -> String {
        let kid = format!("kid-prueba-{}", self.claves.len() + 1);
        let clave = ClavePrivadaEd25519::generar().expect("azar del sistema");
        self.claves.push((kid.clone(), clave));
        kid
    }

    /// Marca el nodo como revocado (si existe).
    pub fn revocar(&mut self, node_id: &str) {
        if let Some(n) = self.nodos.get_mut(node_id) {
            n.revocado = true;
        }
    }

    /// El JWKS con todas las públicas, en el orden de campos del `export({format:'jwk'})` de Node.
    fn jwks(&self) -> Valor {
        let claves = self
            .claves
            .iter()
            .map(|(kid, clave)| {
                objeto([
                    ("crv", t("Ed25519")),
                    ("x", t(&base64url_codificar(clave.publica().bytes()))),
                    ("kty", t("OKP")),
                    ("kid", t(kid)),
                    ("use", t("sig")),
                    ("alg", t("EdDSA")),
                ])
            })
            .collect();
        objeto([("keys", Valor::Lista(claves))])
    }

    /// Carnet nuevo del nodo, firmado con la clave vigente. `jti`: dos carnets del mismo segundo no
    /// son el mismo texto (como en un panel real).
    fn emitir_carnet(&self, node_id: &str, n: &NodoDeAlta) -> String {
        let (kid, clave) = self.claves.last().expect("el panel nace con una clave");
        let ahora = ahora_ms().div_euclid(1000);
        let parte = |v: &Valor| base64url_codificar(escribir(v).expect("JSON").as_bytes());
        let cabecera = parte(&objeto([("alg", t("EdDSA")), ("kid", t(kid))]));
        let cuerpo = parte(&objeto([
            ("iss", t(ISS)),
            ("aud", t(AUD)),
            ("sub", t(node_id)),
            ("owner", t(&n.owner)),
            ("tenant", t(&n.tenant)),
            ("grupos", Valor::Lista(Vec::new())),
            ("cnf", objeto([("pem", t(&n.pem))])),
            ("iat", Valor::Numero(ahora as f64)),
            ("exp", Valor::Numero((ahora + self.ttl_carnet_s) as f64)),
            ("jti", t(&uuid_v4().expect("azar del sistema"))),
        ]));
        let entrada = format!("{cabecera}.{cuerpo}");
        let firma = clave.firmar(entrada.as_bytes());
        format!("{entrada}.{}", base64url_codificar(firma.bytes()))
    }

    /// Las reclamaciones del carnet si es válido como lo juzga el bróker real (`WebAuth.verify`):
    /// EdDSA con una clave del panel, `iss`, `aud` y `exp` sin tolerancia.
    pub fn verificar_carnet(&self, jwt: Option<&Valor>) -> Option<Objeto> {
        let jwks = Jwks::desde_valor(&self.jwks()).ok()?;
        let r = verificar_jwt(jwt?.como_texto()?, &jwks).ok()?;
        let es =
            |campo: &str, valor: &str| r.obtener(campo).and_then(Valor::como_texto) == Some(valor);
        let vigente = r
            .obtener("exp")
            .and_then(Valor::como_numero)
            .is_some_and(|exp| exp * 1000.0 > ahora_ms() as f64);
        (es("iss", ISS) && es("aud", AUD) && vigente).then_some(r)
    }

    /// `POST /api/v1/nodes/redeem`. La clave de alta de prueba es `owner|tenant` (grupos vacíos).
    fn alta(&mut self, sucesos: &Sucesos, d: &Valor) -> RespuestaHttp {
        let pubkey = d.campo("pubkey").and_then(Valor::como_texto).unwrap_or("");
        let Ok(publica) = ClavePublicaEd25519::desde_pem(pubkey) else {
            return json(400, &objeto([("error", t("pubkey"))]));
        };
        let clave = d.campo("clave").and_then(Valor::como_texto).unwrap_or("");
        let mut partes = clave.split('|');
        let (owner, tenant) = (partes.next().unwrap_or(""), partes.next().unwrap_or(""));
        if owner.is_empty() || tenant.is_empty() {
            return json(400, &objeto([("error", t("clave"))]));
        }
        let node_id = format!("nodo-{}", uuid_v4().expect("azar del sistema"));
        let n = NodoDeAlta {
            owner: owner.to_owned(),
            tenant: tenant.to_owned(),
            pem: publica.a_pem(),
            revocado: false,
        };
        let carnet = self.emitir_carnet(&node_id, &n);
        self.nodos.insert(node_id.clone(), n);
        sucesos.emitir(
            "panel",
            objeto([
                ("ruta", t("redeem")),
                ("node_id", t(&node_id)),
                ("estado", Valor::Numero(200.0)),
            ]),
        );
        json(
            200,
            &objeto([
                ("node_id", t(&node_id)),
                ("carnet", t(&carnet)),
                ("panel_jwks", self.jwks()),
            ]),
        )
    }

    /// `POST /api/v1/nodes/{id}/carnet/refresh`: prueba de posesión con `sig` en base64 ESTÁNDAR
    /// sobre `${node_id}.${ts}`.
    fn renovar(&self, sucesos: &Sucesos, node_id: &str, d: &Valor) -> RespuestaHttp {
        let estado = match self.nodos.get(node_id) {
            None => 404,
            Some(n) if n.revocado => 403,
            Some(n) => match d.campo("ts").and_then(Valor::como_numero) {
                Some(ts)
                    if (ahora_ms() as f64 - ts).abs() <= TOLERANCIA_TS_MS
                        && posesion_probada(n, node_id, ts, d.campo("sig")) =>
                {
                    200
                }
                _ => 401,
            },
        };
        sucesos.emitir(
            "panel",
            objeto([
                ("ruta", t("refresh")),
                ("node_id", t(node_id)),
                ("estado", Valor::Numero(f64::from(estado))),
            ]),
        );
        match self.nodos.get(node_id) {
            Some(n) if estado == 200 => json(
                200,
                &objeto([
                    ("carnet", t(&self.emitir_carnet(node_id, n))),
                    ("panel_jwks", self.jwks()),
                ]),
            ),
            _ => json(
                estado,
                &objeto([("error", t(if estado == 403 { "revocado" } else { "firma" }))]),
            ),
        }
    }

    /// Enruta una petición al panel.
    fn atender(&mut self, sucesos: &Sucesos, peticion: &PeticionHttp) -> RespuestaHttp {
        let ruta = peticion.ruta.as_str();
        let refresh = ruta
            .strip_prefix("/api/v1/nodes/")
            .and_then(|r| r.strip_suffix("/carnet/refresh"))
            .filter(|id| !id.is_empty() && !id.contains('/'))
            .and_then(decodificar_componente);
        match (&peticion.metodo, ruta, refresh) {
            (MetodoHttp::Post, "/api/v1/nodes/redeem", _) => {
                self.alta(sucesos, &cuerpo_json(&peticion.cuerpo))
            }
            (MetodoHttp::Post, _, Some(node_id)) => {
                self.renovar(sucesos, &node_id, &cuerpo_json(&peticion.cuerpo))
            }
            (MetodoHttp::Get, "/api/v1/jwks", _) => {
                sucesos.emitir(
                    "panel",
                    objeto([("ruta", t("jwks")), ("estado", Valor::Numero(200.0))]),
                );
                json(200, &self.jwks())
            }
            _ => json(404, &objeto([("error", t("ruta"))])),
        }
    }
}

/// ¿Firmó `sig` (base64 estándar) el mensaje `${node_id}.${ts}` con la clave del nodo?
fn posesion_probada(n: &NodoDeAlta, node_id: &str, ts: f64, sig: Option<&Valor>) -> bool {
    let Ok(publica) = ClavePublicaEd25519::desde_pem(&n.pem) else {
        return false;
    };
    let firma = sig
        .and_then(Valor::como_texto)
        .and_then(|s| base64_decodificar(s).ok())
        .and_then(|b| FirmaEd25519::desde_slice(&b).ok());
    let mensaje = format!("{node_id}.{}", numero_a_texto(ts));
    firma.is_some_and(|f| publica.verificar(mensaje.as_bytes(), &f).is_ok())
}

/// El cuerpo como JSON, como `leerCuerpo` del `.mjs`: vacío es `{}` y lo que no es JSON, `null`.
fn cuerpo_json(cuerpo: &[u8]) -> Valor {
    if cuerpo.is_empty() {
        return Valor::Objeto(Objeto::new());
    }
    std::str::from_utf8(cuerpo)
        .ok()
        .and_then(|texto| leer(texto).ok())
        .unwrap_or(Valor::Nulo)
}

fn json(estado: u16, cuerpo: &Valor) -> RespuestaHttp {
    RespuestaHttp::nueva(
        estado,
        "application/json",
        escribir(cuerpo).expect("JSON").into_bytes(),
    )
}

/// El manejador HTTP del panel: cada petición se atiende bajo el cerrojo del estado del bróker.
pub struct ManejadorDelPanel(pub Arc<Nucleo>);

impl Manejador for ManejadorDelPanel {
    fn atender(&self, _conexion: &ContextoConexion, peticion: &PeticionHttp) -> RespuestaHttp {
        let mut estado = bloquear(&self.0.estado);
        let estado = &mut *estado;
        estado.panel.atender(&estado.sucesos, peticion)
    }

    /// Un pánico en el panel (que el servidor ya convirtió en `500`) hace fallar la prueba al
    /// soltar el bróker, como los de sus propios hilos.
    fn suceso(&self, suceso: &Suceso) {
        match suceso {
            Suceso::ManejadorEnPanico { mensaje }
            | Suceso::AceptadorEnPanico { mensaje }
            | Suceso::ConexionEnPanico { mensaje } => self.0.sucesos.emitir(
                "panico",
                objeto([("donde", t("panel")), ("mensaje", t(mensaje))]),
            ),
            Suceso::RechazadaPorTope { .. }
            | Suceso::FalloAlAceptar { .. }
            | Suceso::FalloAlCrearHilo { .. }
            | Suceso::ConexionDescartada { .. } => {}
        }
    }
}
