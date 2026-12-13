//! La conexión con el bróker vista desde el nodo: saludo (`challenge`, `hello` con la prueba de
//! posesión de 3.8, `welcome`), re-saludo ante `reauth` y vigilancia del silencio.
//!
//! Es dueña de EN QUÉ FASE está la conexión y de nada más: qué carnet se presenta lo da la
//! credencial propia (`CredencialPropia`), lo que se firma es de `rele::suite`, y la forma de los
//! mensajes, de `cable`. Fail-closed: sin reto del bróker no hay `hello` y sin `welcome` en plazo
//! la conexión se da por fallida; el nodo Rust no degrada a ningún otro transporte.

use super::cable::{self, Welcome};
use super::contadores::{Contadores, Cuenta};
use super::diario::linea;
use super::{ConfigDelNodo, ContextoDelNodo, Salida, SucesoDelNodo};
use crate::colmena::protocolo::{
    milisegundos, CICLOS_DE_SILENCIO, LATIDO, MARGEN_DE_REAUTENTICACION, PLAZO_RETO_NODO,
    PLAZO_WELCOME,
};
use crate::colmena::rele::suite::mensaje_de_prueba_de_posesion;
use crate::json::Valor;

/// Por qué el nodo pide cerrar la conexión por su cuenta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoDeCierreLocal {
    /// No llegó el `challenge` en [`PLAZO_RETO_NODO`]: bróker anterior al contrato 0.6.0.
    BrokerSinRele,
    /// El `challenge` no traía un reto válido.
    RetoInvalido,
    /// No se pudo obtener el carnet propio para el `hello`.
    SaludoSinCarnet,
    /// No llegó el `welcome` en [`PLAZO_WELCOME`].
    WelcomeNoLlego,
    /// El `welcome` no traía lo mínimo.
    WelcomeInvalido,
    /// Un bróker que ya latía se quedó mudo [`CICLOS_DE_SILENCIO`] ciclos.
    SilencioDelBroker,
    /// El `hello` de una re-autenticación no tuvo su `welcome` en [`MARGEN_DE_REAUTENTICACION`].
    ReautenticacionSinAcuse,
}

impl MotivoDeCierreLocal {
    /// El texto para el registro y `admin.status`.
    pub fn como_texto(self) -> &'static str {
        match self {
            MotivoDeCierreLocal::BrokerSinRele => "broker_sin_rele",
            MotivoDeCierreLocal::RetoInvalido => "reto_invalido",
            MotivoDeCierreLocal::SaludoSinCarnet => "saludo_sin_carnet",
            MotivoDeCierreLocal::WelcomeNoLlego => "welcome_no_llego",
            MotivoDeCierreLocal::WelcomeInvalido => "welcome_invalido",
            MotivoDeCierreLocal::SilencioDelBroker => "silencio_del_broker",
            MotivoDeCierreLocal::ReautenticacionSinAcuse => "reautenticacion_sin_acuse",
        }
    }
}

/// En qué fase va la conexión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaseDeConexion {
    /// Sin socket.
    Desconectada,
    /// Socket abierto, esperando el `challenge` hasta `limite_ms` (reloj monotónico).
    EsperandoReto {
        /// Límite del plazo.
        limite_ms: u64,
    },
    /// `hello` enviado, esperando el `welcome` hasta `limite_ms`.
    EsperandoWelcome {
        /// Límite del plazo.
        limite_ms: u64,
    },
    /// Saludo completo: se atiende todo.
    Conectada,
    /// El nodo pidió cerrar: no se atiende nada hasta que el enlace confirme la desconexión.
    Cerrada,
}

impl FaseDeConexion {
    /// El texto para `admin.status`.
    pub fn como_texto(self) -> &'static str {
        match self {
            FaseDeConexion::Desconectada => "desconectada",
            FaseDeConexion::EsperandoReto { .. } => "esperando_reto",
            FaseDeConexion::EsperandoWelcome { .. } => "esperando_welcome",
            FaseDeConexion::Conectada => "conectada",
            FaseDeConexion::Cerrada => "cerrada",
        }
    }
}

pub(super) struct Conexion {
    fase: FaseDeConexion,
    peer_id: Option<String>,
    owner: String,
    /// Re-autenticación en curso: el límite (reloj monotónico) para recibir el `welcome` de su
    /// `hello`. Con plazo y no una bandera (auditoría 09/12, M2-05): una bandera sin límite, si el
    /// acuse no llegaba, dejaba la conexión ignorando todo `reauth` posterior para siempre.
    reautenticando: Option<u64>,
    ultima_senal_ms: u64,
    /// Solo se vigila el silencio de un bróker que YA latía: uno que nunca latió no debe provocar
    /// reconexiones en bucle.
    latido_visto: bool,
}

impl Conexion {
    pub(super) fn nueva() -> Conexion {
        Conexion {
            fase: FaseDeConexion::Desconectada,
            peer_id: None,
            owner: String::new(),
            reautenticando: None,
            ultima_senal_ms: 0,
            latido_visto: false,
        }
    }

    pub(super) fn fase(&self) -> FaseDeConexion {
        self.fase
    }

    pub(super) fn esta_conectada(&self) -> bool {
        matches!(self.fase, FaseDeConexion::Conectada)
    }

    pub(super) fn peer_id(&self) -> Option<&str> {
        self.peer_id.as_deref()
    }

    /// El dueño propio según el `welcome` (solo para el `to` del `usage`; el bróker lo comprueba).
    pub(super) fn owner(&self) -> &str {
        &self.owner
    }

    pub(super) fn al_conectar(&mut self, ahora_ms: u64) {
        *self = Conexion::nueva();
        self.ultima_senal_ms = ahora_ms;
        self.fase = FaseDeConexion::EsperandoReto {
            limite_ms: ahora_ms.saturating_add(milisegundos(PLAZO_RETO_NODO)),
        };
    }

    pub(super) fn al_desconectar(&mut self) {
        *self = Conexion::nueva();
    }

    /// Cualquier mensaje del bróker, también uno que no se sepa leer, es señal de vida.
    pub(super) fn senal(&mut self, ahora_ms: u64) {
        self.ultima_senal_ms = ahora_ms;
    }

    /// Un ping del bróker: además de señal de vida, arma la vigilancia del silencio.
    pub(super) fn latido(&mut self, ahora_ms: u64) {
        self.ultima_senal_ms = ahora_ms;
        self.latido_visto = true;
    }

    fn cerrar(&mut self, motivo: MotivoDeCierreLocal, fuera: &mut Vec<Salida>) {
        self.fase = FaseDeConexion::Cerrada;
        fuera.push(linea(
            motivo.como_texto(),
            vec![("fase", Valor::Texto(self.fase.como_texto().to_owned()))],
        ));
        fuera.push(Salida::CerrarConexion(motivo));
    }

    /// Construye el `hello` con la prueba de 3.8 para `nonce`. El carnet se pide UNA vez y es el
    /// mismo que se firma y se presenta: la prueba va atada a ESE carnet.
    fn presentarse(
        cfg: &ConfigDelNodo,
        nonce: &[u8; 32],
        ctx: &mut ContextoDelNodo<'_>,
    ) -> Result<String, String> {
        let carnet = ctx.credencial.carnet_para_firmar(ctx.momento)?;
        let firma = ctx
            .credencial
            .firmar(&mensaje_de_prueba_de_posesion(nonce, &carnet));
        let sobre = cable::hello(
            &carnet,
            &cfg.embedder_id,
            cfg.engram_version.as_deref(),
            firma.bytes(),
        );
        sobre.codificar().map_err(|e| e.to_string())
    }

    pub(super) fn reto(
        &mut self,
        payload: &Valor,
        cfg: &ConfigDelNodo,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
        cuentas: &mut Contadores,
    ) {
        if !matches!(self.fase, FaseDeConexion::EsperandoReto { .. }) {
            // Un segundo reto en la misma conexión no es del contrato: el bróker emite UNO.
            cuentas.sumar(Cuenta::MensajesDeConexionInvalidos);
            return;
        }
        let Ok(nonce) = cable::leer_reto(payload) else {
            cuentas.sumar(Cuenta::MensajesDeConexionInvalidos);
            self.cerrar(MotivoDeCierreLocal::RetoInvalido, fuera);
            return;
        };
        match Conexion::presentarse(cfg, &nonce, ctx) {
            Ok(texto) => {
                fuera.push(Salida::Enviar(texto));
                self.fase = FaseDeConexion::EsperandoWelcome {
                    limite_ms: ctx
                        .momento
                        .monotono_ms
                        .saturating_add(milisegundos(PLAZO_WELCOME)),
                };
            }
            Err(motivo) => {
                fuera.push(linea(
                    "hello_fallido",
                    vec![("error", Valor::Texto(motivo))],
                ));
                self.cerrar(MotivoDeCierreLocal::SaludoSinCarnet, fuera);
            }
        }
    }

    pub(super) fn welcome(
        &mut self,
        payload: &Valor,
        fuera: &mut Vec<Salida>,
        cuentas: &mut Contadores,
    ) {
        let Ok(Welcome {
            peer_id,
            owner,
            tenant,
        }) = cable::leer_welcome(payload)
        else {
            cuentas.sumar(Cuenta::MensajesDeConexionInvalidos);
            if matches!(self.fase, FaseDeConexion::EsperandoWelcome { .. }) {
                self.cerrar(MotivoDeCierreLocal::WelcomeInvalido, fuera);
            }
            return;
        };
        match self.fase {
            FaseDeConexion::EsperandoWelcome { .. } => {
                self.fase = FaseDeConexion::Conectada;
                self.peer_id = Some(peer_id.clone());
                self.owner.clone_from(&owner);
                fuera.push(linea(
                    "welcome",
                    vec![("peer_id", Valor::Texto(peer_id.clone()))],
                ));
                fuera.push(Salida::Suceso(SucesoDelNodo::Saludado {
                    peer_id,
                    owner,
                    tenant,
                }));
            }
            FaseDeConexion::Conectada if self.reautenticando.is_some() => {
                // Acuse de la re-autenticación: la sesión sigue y con el mismo `peer_id`.
                self.reautenticando = None;
                self.peer_id = Some(peer_id.clone());
                self.owner.clone_from(&owner);
                fuera.push(linea("reauth_ok", vec![("peer_id", Valor::Texto(peer_id))]));
                fuera.push(Salida::Suceso(SucesoDelNodo::Reautenticado));
            }
            FaseDeConexion::Desconectada
            | FaseDeConexion::EsperandoReto { .. }
            | FaseDeConexion::Conectada
            | FaseDeConexion::Cerrada => cuentas.sumar(Cuenta::MensajesDeConexionInvalidos),
        }
    }

    /// `reauth`: el carnet de la sesión venció; se presenta un `hello` fresco SIN cortar la
    /// conexión (ni las sesiones en vuelo). Una ráfaga de `reauth` produce un solo `hello`. Sin reto
    /// nuevo en el `reauth` no se contesta: un `hello` sin prueba lo rechazaría el bróker.
    pub(super) fn reauth(
        &mut self,
        payload: &Valor,
        cfg: &ConfigDelNodo,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
        cuentas: &mut Contadores,
    ) {
        if !self.esta_conectada() || self.reautenticando.is_some() {
            cuentas.sumar(Cuenta::MensajesDeConexionInvalidos);
            return;
        }
        let (nonce, plazo_ms) = cable::leer_reauth(payload);
        let Ok(nonce) = nonce else {
            cuentas.sumar(Cuenta::MensajesDeConexionInvalidos);
            fuera.push(linea("reauth_sin_reto", Vec::new()));
            return;
        };
        fuera.push(linea(
            "reauth_pedido",
            vec![("plazo_ms", plazo_ms.map_or(Valor::Nulo, Valor::Numero))],
        ));
        match Conexion::presentarse(cfg, &nonce, ctx) {
            Ok(texto) => {
                fuera.push(Salida::Enviar(texto));
                // El mismo margen que el bróker da al `hello`: si su acuse no llega en ese
                // tiempo, la sesión ya no vale para el bróker y se cierra (ver `vencimiento`).
                self.reautenticando = Some(
                    ctx.momento
                        .monotono_ms
                        .saturating_add(milisegundos(MARGEN_DE_REAUTENTICACION)),
                );
            }
            Err(error) => fuera.push(linea(
                "reauth_fallido",
                vec![("error", Valor::Texto(error))],
            )),
        }
    }

    pub(super) fn vencimiento(&mut self, ahora_ms: u64, fuera: &mut Vec<Salida>) {
        match self.fase {
            FaseDeConexion::EsperandoReto { limite_ms } if ahora_ms >= limite_ms => {
                self.cerrar(MotivoDeCierreLocal::BrokerSinRele, fuera);
            }
            FaseDeConexion::EsperandoWelcome { limite_ms } if ahora_ms >= limite_ms => {
                self.cerrar(MotivoDeCierreLocal::WelcomeNoLlego, fuera);
            }
            FaseDeConexion::EsperandoReto { .. }
            | FaseDeConexion::EsperandoWelcome { .. }
            | FaseDeConexion::Desconectada
            | FaseDeConexion::Conectada
            | FaseDeConexion::Cerrada => {}
        }
        if self.esta_conectada() && self.reautenticando.is_some_and(|l| ahora_ms >= l) {
            self.reautenticando = None;
            self.cerrar(MotivoDeCierreLocal::ReautenticacionSinAcuse, fuera);
        }
        if self.silencio_vencido(ahora_ms) {
            self.cerrar(MotivoDeCierreLocal::SilencioDelBroker, fuera);
        }
    }

    fn silencio_vencido(&self, ahora_ms: u64) -> bool {
        self.latido_visto
            && self.conectado_o_en_saludo()
            && ahora_ms.saturating_sub(self.ultima_senal_ms)
                >= self.silencio_tolerado_milisegundos()
    }

    fn conectado_o_en_saludo(&self) -> bool {
        match self.fase {
            FaseDeConexion::EsperandoReto { .. }
            | FaseDeConexion::EsperandoWelcome { .. }
            | FaseDeConexion::Conectada => true,
            FaseDeConexion::Desconectada | FaseDeConexion::Cerrada => false,
        }
    }

    fn silencio_tolerado_milisegundos(&self) -> u64 {
        milisegundos(LATIDO).saturating_mul(u64::from(CICLOS_DE_SILENCIO))
    }

    /// El próximo instante en que `vencimiento` tendría algo que hacer.
    pub(super) fn proximo_vencimiento(&self) -> Option<u64> {
        let de_fase = match self.fase {
            FaseDeConexion::EsperandoReto { limite_ms }
            | FaseDeConexion::EsperandoWelcome { limite_ms } => Some(limite_ms),
            FaseDeConexion::Conectada => self.reautenticando,
            FaseDeConexion::Desconectada | FaseDeConexion::Cerrada => None,
        };
        let de_silencio = (self.latido_visto && self.conectado_o_en_saludo()).then(|| {
            self.ultima_senal_ms
                .saturating_add(self.silencio_tolerado_milisegundos())
        });
        match (de_fase, de_silencio) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        }
    }
}
