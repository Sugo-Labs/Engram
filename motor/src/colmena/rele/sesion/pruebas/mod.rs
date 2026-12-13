//! Pruebas internas de la sesión del relé: el arnés compartido (panel, nodos A, B y C con sus
//! carnets, credenciales fijas y un bróker que solo reetiqueta el emisor) y, por responsabilidad,
//! el flujo normal con sus plazos (`flujo`) y los casos adversos de 7.4 que el oráculo no puede
//! expresar como bytes o que necesitan un extremo hecho a mano (`adversos`).
//!
//! Las entradas son las mismas que fija 7.2 para el oráculo de Node, para que un fallo aquí y uno
//! en el diferencial hablen de los mismos bytes.

mod adversos;
mod flujo;

use super::*;
use crate::cifra::{base64url_codificar, ApretonXX, ClavePrivadaEd25519, Jwks};
use crate::colmena::rele::suite::{etiqueta_de_pregunta, huella_de_pregunta};
use crate::json::{escribir, leer, Objeto};

/// El reloj de pared con el que se verifican los carnets (7.2): `iat` + 100 s.
pub(crate) const PARED_MS: i64 = 1_780_000_100_000;

/// El momento inicial de las pruebas: monotónico arbitrario y la pared de 7.2.
pub(crate) const INICIO: Momento = Momento {
    monotono_ms: 1_000,
    pared_ms: PARED_MS,
};

/// `iat` y `exp` de los carnets de 7.2.
pub(crate) const IAT: i64 = 1_780_000_000;
pub(crate) const EXP: i64 = 1_780_001_800;

/// El secreto de la pregunta (`t`) de 7.2.
pub(crate) const T: [u8; 32] = [0x5a; 32];

/// El vector de la pregunta de 7.2.
pub(crate) const VECTOR: [f32; 8] = [0.5, -0.25, 1.0, 0.0, 0.125, -1.0, 0.75, 0.0625];

pub(crate) const ASK_ID: &str = "00000000-0000-4000-8000-000000000001";

/// Un nodo de las pruebas: la semilla de la clave de su carnet (`cnf.pem`) y lo que atestigua.
pub(crate) struct Nodo {
    pub(crate) semilla: u8,
    pub(crate) sub: &'static str,
    pub(crate) owner: &'static str,
    pub(crate) tenant: &'static str,
    /// `peer_id` con el que lo nombra el bróker.
    pub(crate) peer: &'static str,
}

pub(crate) static A: Nodo = Nodo {
    semilla: 0xa1,
    sub: "nodo-a",
    owner: "a@ejemplo.test",
    tenant: "7",
    peer: "peer-a",
};

pub(crate) static B: Nodo = Nodo {
    semilla: 0xb2,
    sub: "nodo-b",
    owner: "b@ejemplo.test",
    tenant: "7",
    peer: "peer-b",
};

/// De otro tenant.
pub(crate) static C: Nodo = Nodo {
    semilla: 0xc3,
    sub: "nodo-c",
    owner: "c@ejemplo.test",
    tenant: "8",
    peer: "peer-c",
};

impl Nodo {
    pub(crate) fn clave(&self) -> ClavePrivadaEd25519 {
        ClavePrivadaEd25519::desde_semilla([self.semilla; 32])
    }

    pub(crate) fn id(&self) -> IdDePar {
        IdDePar::nuevo(self.peer).unwrap()
    }
}

fn panel() -> ClavePrivadaEd25519 {
    ClavePrivadaEd25519::desde_semilla([1; 32])
}

pub(crate) fn jwks() -> Jwks {
    let x = base64url_codificar(panel().publica().bytes());
    let texto = format!(
        r#"{{"keys":[{{"kty":"OKP","crv":"Ed25519","x":"{x}","kid":"kid-vectores","use":"sig","alg":"EdDSA"}}]}}"#
    );
    Jwks::desde_valor(&leer(&texto).unwrap()).unwrap()
}

/// El carnet de `nodo` firmado por el panel, con las reclamaciones de 7.2 en su orden y `exp`
/// sustituido por `exp`.
pub(crate) fn carnet_con_exp(nodo: &Nodo, exp: i64) -> String {
    let mut cnf = Objeto::new();
    cnf.insertar("pem", Valor::Texto(nodo.clave().publica().a_pem()));
    let mut r = Objeto::new();
    r.insertar("iss", Valor::Texto("colmena-panel".into()));
    r.insertar("aud", Valor::Texto("colmena-broker".into()));
    r.insertar("sub", Valor::Texto(nodo.sub.into()));
    r.insertar("owner", Valor::Texto(nodo.owner.into()));
    r.insertar("tenant", Valor::Texto(nodo.tenant.into()));
    r.insertar("grupos", Valor::Lista(Vec::new()));
    r.insertar("cnf", Valor::Objeto(cnf));
    r.insertar("iat", Valor::Numero(IAT as f64));
    r.insertar("exp", Valor::Numero(exp as f64));
    let entrada = format!(
        "{}.{}",
        base64url_codificar(br#"{"alg":"EdDSA","kid":"kid-vectores"}"#),
        base64url_codificar(escribir(&Valor::Objeto(r)).unwrap().as_bytes())
    );
    let firma = panel().firmar(entrada.as_bytes());
    format!("{entrada}.{}", base64url_codificar(firma.bytes()))
}

pub(crate) fn carnet(nodo: &Nodo) -> String {
    carnet_con_exp(nodo, EXP)
}

/// Una credencial fija. Cada campo se puede trucar para los casos adversos (firmar con otra clave,
/// presentar otro carnet, decir ser otro nodo).
pub(crate) struct Credencial {
    pub(crate) node_id: String,
    pub(crate) tenant: String,
    pub(crate) carnet: Result<String, String>,
    pub(crate) clave: ClavePrivadaEd25519,
    /// Cuántas veces se pidió el carnet.
    pub(crate) pedidos: u32,
}

impl Credencial {
    pub(crate) fn de(nodo: &Nodo) -> Credencial {
        Credencial {
            node_id: nodo.sub.into(),
            tenant: nodo.tenant.into(),
            carnet: Ok(carnet(nodo)),
            clave: nodo.clave(),
            pedidos: 0,
        }
    }
}

impl CredencialPropia for Credencial {
    fn node_id(&self) -> &str {
        &self.node_id
    }

    fn tenant(&self) -> &str {
        &self.tenant
    }

    fn carnet_para_firmar(&mut self, _momento: Momento) -> Result<String, String> {
        self.pedidos += 1;
        self.carnet.clone()
    }

    fn firmar(&self, mensaje: &[u8]) -> FirmaEd25519 {
        self.clave.firmar(mensaje)
    }
}

/// Un extremo: su credencial y su verificador de carnets de par.
pub(crate) struct Extremo {
    pub(crate) credencial: Credencial,
    pub(crate) verificador: VerificadorDePares,
}

impl Extremo {
    pub(crate) fn de(nodo: &Nodo) -> Extremo {
        Extremo {
            credencial: Credencial::de(nodo),
            verificador: VerificadorDePares::nuevo(Some(jwks()), None),
        }
    }

    pub(crate) fn ctx(&mut self, momento: Momento) -> ContextoDeSesion<'_> {
        ContextoDeSesion {
            momento,
            verificador: &mut self.verificador,
            credencial: &mut self.credencial,
        }
    }
}

pub(crate) fn sesion_id() -> SesionId {
    SesionId::desde_bytes(std::array::from_fn(|i| i as u8))
}

pub(crate) fn ask_id() -> AskId {
    AskId::nuevo(ASK_ID).unwrap()
}

pub(crate) fn huella() -> HuellaDePregunta {
    huella_de_pregunta(&VECTOR)
}

pub(crate) fn claves(efimera: u8, estatica: u8) -> ClavesDeSesion {
    ClavesDeSesion {
        estatica: ClavePrivadaX25519::desde_bytes([estatica; 32]),
        efimera: ClavePrivadaX25519::desde_bytes([efimera; 32]),
    }
}

/// `e_A` y `s_A` de 7.2.
pub(crate) fn claves_de_a() -> ClavesDeSesion {
    claves(0x10, 0x11)
}

/// `e_B` y `s_B` de 7.2.
pub(crate) fn claves_de_b() -> ClavesDeSesion {
    claves(0x20, 0x21)
}

/// Los tres Sparks de la entrega; el segundo con una evidencia de 20 000 caracteres (con `ñ`, dos
/// bytes) para que el documento necesite dos `TROZO`.
pub(crate) fn sparks() -> Vec<SparkCompartido> {
    let spark = |id: i64, trigger: &str, evidence: Option<String>, sim: f64| SparkCompartido {
        id: IdMemoria::nuevo(id).unwrap(),
        trigger: trigger.into(),
        lesson: format!("lección de {trigger}"),
        evidence,
        created_at: 1_779_000_000_000 + id,
        sim,
    };
    let larga: String = "ñandú ".repeat(3_333) + "ok";
    vec![
        spark(11, "primero", Some("evidencia corta".into()), 0.9375),
        spark(22, "segundo", Some(larga), 0.875),
        spark(33, "tercero", None, 0.75),
    ]
}

/// Lo que sabe A al abrir sesión con B.
pub(crate) fn datos_del_iniciador() -> DatosDelIniciador {
    DatosDelIniciador {
        par: B.id(),
        ask_id: ask_id(),
        sesion: sesion_id(),
        suite: Suite::ColmenaRele1,
        huella: huella(),
        secreto: SecretoDePregunta::desde_bytes(T),
        owner_anunciado: B.owner.into(),
        plazo_de_la_oferta_ms: u64::MAX,
    }
}

/// Lo que B tiene preparado para la pregunta.
pub(crate) fn datos_del_respondedor() -> DatosDelRespondedor {
    DatosDelRespondedor {
        huella: huella(),
        etiqueta: etiqueta_de_pregunta(&SecretoDePregunta::desde_bytes(T)),
        sparks: sparks(),
    }
}

/// Lo que hace el bróker con una trama: la entrega al destino con `par` = el emisor.
pub(crate) fn por_el_broker(t: TramaRele, emisor: &Nodo) -> TramaRele {
    TramaRele {
        par: emisor.id(),
        ..t
    }
}

/// Las tramas que una salida pide enviar, en orden.
pub(crate) fn enviadas(salidas: &[SalidaDeSesion]) -> Vec<TramaRele> {
    salidas
        .iter()
        .filter_map(|s| match s {
            SalidaDeSesion::Enviar(t) => Some(t.clone()),
            SalidaDeSesion::TramaDuplicada
            | SalidaDeSesion::Servida { .. }
            | SalidaDeSesion::Fin(_) => None,
        })
        .collect()
}

/// La única trama que una salida pide enviar.
pub(crate) fn la_enviada(salidas: &[SalidaDeSesion]) -> TramaRele {
    let mut t = enviadas(salidas);
    assert_eq!(t.len(), 1, "{salidas:?}");
    t.remove(0)
}

/// El fin que trae una salida, si lo trae.
pub(crate) fn fin(salidas: &[SalidaDeSesion]) -> Option<FinDeSesion> {
    salidas.iter().find_map(|s| match s {
        SalidaDeSesion::Fin(f) => Some(f.clone()),
        SalidaDeSesion::Enviar(_)
        | SalidaDeSesion::TramaDuplicada
        | SalidaDeSesion::Servida { .. } => None,
    })
}

/// ¿La salida sirvió algo?
pub(crate) fn servida(salidas: &[SalidaDeSesion]) -> bool {
    salidas
        .iter()
        .any(|s| matches!(s, SalidaDeSesion::Servida { .. }))
}

/// El fallo local con el que terminó una salida.
pub(crate) fn fallo_local(salidas: &[SalidaDeSesion]) -> ErrorRele {
    match fin(salidas) {
        Some(FinDeSesion::Fallida(FalloDeSesion::Local(e))) => e,
        otro => panic!("se esperaba un fallo local y llegó {otro:?}"),
    }
}

/// El código del `aborto` en claro de una trama.
pub(crate) fn codigo_del_aborto(t: &TramaRele) -> CodigoDeAborto {
    let CuerpoRele::Aborto { codigo, .. } = &t.cuerpo else {
        panic!("se esperaba un aborto y llegó {:?}", t.cuerpo)
    };
    *codigo
}

/// Los bytes de una trama de `apreton` o `datos`.
pub(crate) fn datos_de(t: &TramaRele) -> DatosRele {
    match &t.cuerpo {
        CuerpoRele::Apreton { datos, .. } | CuerpoRele::Datos { datos } => datos.clone(),
        CuerpoRele::Aborto { .. } => panic!("un aborto no lleva datos"),
    }
}

/// Una trama de la sesión de las pruebas con `cuerpo` (el bróker pondrá el emisor).
pub(crate) fn trama_con(cuerpo: CuerpoRele) -> TramaRele {
    TramaRele {
        par: B.id(),
        ask_id: ask_id(),
        sesion: sesion_id(),
        suite: NombreDeSuite::from(Suite::ColmenaRele1),
        cuerpo,
    }
}

/// El momento `ms` milisegundos (monotónicos y de pared) después del inicio.
pub(crate) fn tras(ms: u64) -> Momento {
    Momento {
        monotono_ms: INICIO.monotono_ms + ms,
        pared_ms: INICIO.pared_ms + ms as i64,
    }
}

/// A (iniciador) y B (respondedor) con una sesión entre ellos, para llevarla paso a paso.
pub(crate) struct Escena {
    pub(crate) a: Extremo,
    pub(crate) b: Extremo,
}

impl Escena {
    pub(crate) fn nueva() -> Escena {
        Escena {
            a: Extremo::de(&A),
            b: Extremo::de(&B),
        }
    }

    /// A abre; devuelve su sesión y el mensaje 1 tal como le llega a B.
    pub(crate) fn abrir(datos: DatosDelIniciador) -> (SesionRele, TramaRele) {
        let (sa, salidas) = SesionRele::iniciar(datos, claves_de_a(), INICIO);
        let m1 = la_enviada(&salidas);
        (sa, por_el_broker(m1, &A))
    }

    /// B responde al mensaje 1 con lo preparado.
    pub(crate) fn responder(
        &mut self,
        m1: TramaRele,
        datos: DatosDelRespondedor,
    ) -> (SesionRele, Vec<SalidaDeSesion>) {
        SesionRele::responder(m1, datos, claves_de_b(), &mut self.b.ctx(INICIO))
    }

    /// A recibe una trama que mandó B.
    pub(crate) fn a_recibe(
        &mut self,
        sa: &mut SesionRele,
        t: TramaRele,
        momento: Momento,
    ) -> Vec<SalidaDeSesion> {
        sa.entrada(
            EntradaDeSesion::Trama(por_el_broker(t, &B)),
            &mut self.a.ctx(momento),
        )
    }

    /// B recibe una trama que mandó A.
    pub(crate) fn b_recibe(
        &mut self,
        sb: &mut SesionRele,
        t: TramaRele,
        momento: Momento,
    ) -> Vec<SalidaDeSesion> {
        sb.entrada(
            EntradaDeSesion::Trama(por_el_broker(t, &A)),
            &mut self.b.ctx(momento),
        )
    }

    /// El apretón completo con las entradas por defecto: devuelve las dos sesiones y lo que B
    /// produjo al verificar el mensaje 3 (los trozos y el `Servida`).
    pub(crate) fn apreton_completo(&mut self) -> (SesionRele, SesionRele, Vec<SalidaDeSesion>) {
        let (mut sa, m1) = Escena::abrir(datos_del_iniciador());
        let (mut sb, s2) = self.responder(m1, datos_del_respondedor());
        let m3 = la_enviada(&self.a_recibe(&mut sa, la_enviada(&s2), INICIO));
        let entrega = self.b_recibe(&mut sb, m3, INICIO);
        (sa, sb, entrega)
    }
}

/// Un extremo hecho a mano con el núcleo Noise, para mandar mensajes que una sesión honrada nunca
/// escribiría. Usa el prólogo de las entradas por defecto.
pub(crate) fn prologo_por_defecto() -> Vec<u8> {
    prologo(
        Suite::ColmenaRele1,
        &ListaDeSuites::admitidas(),
        &sesion_id(),
        &ask_id(),
        &huella(),
    )
    .unwrap()
}

/// Un apretón crudo del lado `rol` con las claves dadas y el prólogo por defecto.
pub(crate) fn apreton_crudo(rol: RolNoise, claves: ClavesDeSesion) -> ApretonXX {
    ApretonXX::nuevo(rol, &prologo_por_defecto(), claves.estatica, claves.efimera)
}
