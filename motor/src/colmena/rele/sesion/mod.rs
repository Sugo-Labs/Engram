//! La sesión del relé de extremo a extremo (2.4 a 2.8 y 3.5 de la especificación): la máquina de
//! estados de UNA sesión, en cualquiera de los dos roles.
//!
//! Pura: entran tramas ya decodificadas, `relay_error` y el paso del tiempo, con el momento
//! inyectado ([`Momento`]); salen tramas que enviar y sucesos ([`SalidaDeSesion`]). Sin sockets,
//! sin hilos, sin disco y sin leer el reloj: quien la aloja (el nodo) pone todo eso.
//!
//! Es dueña del ESTADO de una sesión y del ORDEN de las comprobaciones, y de nada más. El cifrado
//! es de [`crate::cifra`] (`ApretonXX`, `CanalNoise`); el formato del cable, de [`super::trama`] y
//! [`super::registro`]; «¿vale este carnet?», de [`crate::colmena::pares`]; los topes y plazos, de
//! [`crate::colmena::protocolo`]; qué suite gana, el prólogo y lo que se firma, de
//! [`super::suite`]; el documento de entrega, de [`super::documento`]. Aquí solo se llaman en el
//! orden que exige la especificación.
//!
//! Fail-closed: ante cualquier duda se aborta; nada se entrega ni se adopta hasta verificar el
//! mensaje que lo autoriza. Tras cualquier fallo la sesión queda inservible (estado terminado) y
//! todo lo que llegue después se ignora. Un fallo propio se avisa al otro extremo: con un
//! `CIERRE` autenticado si el canal sigue sano y con un `aborto` en claro si no (apretón sin
//! terminar o canal roto por un registro que no descifra). Lo que llega del otro extremo como
//! `aborto` en claro o `relay_error` termina SIEMPRE como fallo, jamás como entrega.
//!
//! Troceo por responsabilidad:
//! - `apreton`: los tres mensajes y la verificación del par en el orden de 2.5.
//! - `carga`: la carga cifrada de los mensajes 2 y 3, escrita y leída de forma estricta.
//! - `transporte`: los registros cifrados con sus contadores, la entrega y el acuse.
//! - `plazos`: las fechas límite (vida, fase y caducidad del carnet del par).
//!
//! Puerta pública: [`SesionRele`], [`EntradaDeSesion`], [`SalidaDeSesion`], [`FinDeSesion`],
//! [`FalloDeSesion`], [`EntregaRecibida`], [`Etapa`], [`Momento`], [`ContextoDeSesion`],
//! [`CredencialPropia`], [`ClavesDeSesion`], [`DatosDelIniciador`], [`DatosDelRespondedor`] y
//! [`aborto_en_respuesta`].

#![warn(clippy::wildcard_enum_match_arm)]

mod apreton;
mod carga;
mod plazos;
mod transporte;

// `pub(crate)` porque el arnés (panel, nodos y carnets de 7.2) lo reutilizan las pruebas del nodo.
#[cfg(test)]
pub(crate) mod pruebas;

use std::fmt;

use self::apreton::{EsperaDelIniciador, EsperaDelRespondedor};
use self::plazos::{milisegundos, Plazos};
use self::transporte::{PasoDeLaRecepcion, PasoDelAcuse, Recepcion, Transporte};
use super::registro::CodigoDeCierreRele;
use super::suite::{
    decidir_como_respondedor, prologo, DecisionDelRespondedor, EtiquetaDePregunta,
    HuellaDePregunta, ListaDeSuites, NombreDeSuite, SecretoDePregunta, Suite,
};
use super::trama::{
    AskId, CodigoDeAborto, CodigoErrorRelay, CuerpoRele, DatosRele, IdDePar, RelayError, SesionId,
    TramaRele,
};
use super::ErrorRele;
use crate::almacen::id::IdMemoria;
use crate::cifra::{ClavePrivadaX25519, FirmaEd25519, RolNoise};
use crate::colmena::emparejar::SparkCompartido;
use crate::colmena::pares::VerificadorDePares;
use crate::colmena::protocolo::{PLAZO_ACUSE, PLAZO_APRETON, TTL_DE_PREGUNTA};
use crate::json::Valor;

// ---------------------------------------------------------------------------------------------
// Lo que entra de fuera
// ---------------------------------------------------------------------------------------------

/// El instante de una entrada, leído UNA vez por quien aloja la sesión. Los plazos se miden con
/// el reloj monotónico; el de pared solo sirve para juzgar el `exp` de un carnet (que es una fecha
/// de pared) y se traduce a plazo monotónico en el momento de verificarlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Momento {
    /// Milisegundos de un reloj monotónico (origen arbitrario).
    pub monotono_ms: u64,
    /// Milisegundos de reloj de pared desde la época Unix.
    pub pared_ms: i64,
}

/// La identidad propia, tal como la necesita la sesión: quién es este nodo, su carnet vigente y su
/// firma. La implementa quien aloja la sesión (el nodo, con `CarnetVigente` y la identidad en
/// disco); las pruebas, con valores fijos. Capa fría: una llamada por mensaje firmado.
pub trait CredencialPropia {
    /// `sub` del carnet propio.
    fn node_id(&self) -> &str;

    /// Tenant del carnet PROPIO, leído una vez al crear el nodo e inmutable durante la conexión
    /// (nunca el del `welcome`: es palabra del bróker).
    fn tenant(&self) -> &str;

    /// El carnet propio con al menos `VIDA_MINIMA_DE_FIRMA` por delante
    /// (`CarnetVigente::vigente(VidaExigida::AlMenos(..))`). La sesión lo pide UNA vez, justo
    /// antes de escribir el mensaje que lo lleva, y no lo guarda más allá de esa firma.
    ///
    /// # Errors
    /// El motivo, en texto, si no se pudo obtener (sin alta, panel inalcanzable...). Sin
    /// secretos: acaba en el registro.
    fn carnet_para_firmar(&mut self, momento: Momento) -> Result<String, String>;

    /// Firma `mensaje` con la clave privada Ed25519 del carnet (la de su `cnf.pem`).
    fn firmar(&self, mensaje: &[u8]) -> FirmaEd25519;
}

/// Lo que cada entrada necesita del exterior: el momento, el verificador de carnets de par (con su
/// JWKS y su refetch) y la credencial propia.
pub struct ContextoDeSesion<'a> {
    /// El instante de la entrada.
    pub momento: Momento,
    /// Quien dice si un carnet de par vale ahora.
    pub verificador: &'a mut VerificadorDePares,
    /// La identidad propia.
    pub credencial: &'a mut dyn CredencialPropia,
}

/// Las dos claves X25519 de una sesión, NUEVAS en cada una (en producción,
/// `ClavePrivadaX25519::generar`; en las pruebas, fijas). La estática es por sesión a propósito:
/// la identidad la prueba la firma con la clave del carnet, no esta clave (2.1).
#[derive(Debug)]
pub struct ClavesDeSesion {
    /// Clave «estática» de Noise (ficha `s`).
    pub estatica: ClavePrivadaX25519,
    /// Clave efímera de Noise (ficha `e`).
    pub efimera: ClavePrivadaX25519,
}

/// Lo que el iniciador (el *asker*) sabe al abrir una sesión con un par que ofreció.
#[derive(Debug)]
pub struct DatosDelIniciador {
    /// `peer_id` del par, según `offers` (solo sirve para direccionar).
    pub par: IdDePar,
    /// La pregunta.
    pub ask_id: AskId,
    /// La sesión: 16 bytes aleatorios nuevos.
    pub sesion: SesionId,
    /// La suite con la que se abre (la mejor propia, o la común tras un `suite_desconocida`).
    pub suite: Suite,
    /// Huella del vector de la pregunta.
    pub huella: HuellaDePregunta,
    /// Secreto de la pregunta (`t`), que solo viaja cifrado en el mensaje 3.
    pub secreto: SecretoDePregunta,
    /// `owner` que anunció el bróker en `offers`: se compara con el del carnet (paso 8) y nunca
    /// se usa para atribuir la entrega.
    pub owner_anunciado: String,
    /// Plazo concedido a esta oferta por el presupuesto de la pregunta, en el reloj monotónico
    /// (5.3). Recorta la vida de la sesión.
    pub plazo_de_la_oferta_ms: u64,
}

/// Lo que el respondedor tiene preparado para la pregunta de una sesión entrante.
#[derive(Debug)]
pub struct DatosDelRespondedor {
    /// Huella del vector que llegó en el `probe` (el mismo que se usó para emparejar).
    pub huella: HuellaDePregunta,
    /// `ask_tag` que llegó en el `probe`.
    pub etiqueta: EtiquetaDePregunta,
    /// Los Sparks preparados para esa pregunta.
    pub sparks: Vec<SparkCompartido>,
}

/// Lo que puede pasarle a una sesión.
#[derive(Debug)]
pub enum EntradaDeSesion {
    /// Una trama `relay` de esta sesión, ya decodificada (`par` es el emisor puesto por el bróker).
    Trama(TramaRele),
    /// Un `relay_error` del bróker sobre esta sesión.
    ErrorDelBroker(RelayError),
    /// Solo el paso del tiempo: comprueba los plazos.
    Vencimiento,
}

// ---------------------------------------------------------------------------------------------
// Lo que sale
// ---------------------------------------------------------------------------------------------

/// En qué etapa estaba la sesión cuando llegó algo del otro extremo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Etapa {
    /// Antes de terminar el apretón (sin canal cifrado).
    Apreton,
    /// Con el canal de transporte abierto.
    Transporte,
}

/// Una entrega recibida y completa (iniciador).
#[derive(Debug, Clone, PartialEq)]
pub struct EntregaRecibida {
    /// `node_id` del carnet VERIFICADO del par: distingue a un nodo de otro del mismo dueño.
    pub nodo: String,
    /// Dueño VERIFICADO del carnet del par: el único al que se atribuye la entrega.
    pub dueno: String,
    /// `peer_id` del par.
    pub par: IdDePar,
    /// Los Sparks tal como llegaron (los sanea [`crate::colmena::ajeno`]).
    pub sparks: Vec<Valor>,
    /// Cuántos tienen forma válida (el `n` del acuse y del `usage`).
    pub sparks_validos: u32,
}

/// Por qué terminó mal una sesión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FalloDeSesion {
    /// Lo detectó este extremo (y ya avisó al otro).
    Local(ErrorRele),
    /// El otro extremo (o alguien en su nombre: no está autenticado) mandó un `aborto` en claro.
    /// `suites` solo viene con [`CodigoDeAborto::SuiteDesconocida`]. Con la etapa, quien aloja la
    /// sesión decide si reintenta (2.7 y 2.8).
    AbortoDelPar {
        /// Código del aborto.
        codigo: CodigoDeAborto,
        /// Las suites que admite el otro extremo.
        suites: Option<ListaDeSuites>,
        /// Dónde estaba la sesión.
        etapa: Etapa,
    },
    /// El otro extremo cerró con un `CIERRE` autenticado antes de completar.
    CierreDelPar(CodigoDeCierreRele),
    /// El bróker no pudo aceptar o entregar una trama de la sesión (`relay_error`).
    Broker(CodigoErrorRelay),
}

/// Cómo terminó una sesión.
#[derive(Debug, Clone, PartialEq)]
pub enum FinDeSesion {
    /// Iniciador: entrega completa, verificada y acusada.
    Entregada(EntregaRecibida),
    /// Respondedor: el iniciador acusó recibo.
    Acusada {
        /// Sparks válidos según el iniciador.
        sparks_validos: u32,
    },
    /// Cualquier otro final. Nada se adopta.
    Fallida(FalloDeSesion),
}

/// Lo que la sesión pide hacer a quien la aloja, en orden.
#[derive(Debug, Clone, PartialEq)]
pub enum SalidaDeSesion {
    /// Mandar esta trama al bróker.
    Enviar(TramaRele),
    /// Llegó otra vez el mensaje 1 de una sesión ya abierta: se ignora (contador
    /// `tramas_duplicadas`).
    TramaDuplicada,
    /// Respondedor: la entrega salió entera tras verificar el mensaje 3 (registrar `hive_serves`
    /// y la línea `delivered`).
    Servida {
        /// Dueño VERIFICADO del carnet del iniciador.
        dueno: String,
        /// Los Sparks servidos (ids locales).
        spark_ids: Vec<IdMemoria>,
    },
    /// La sesión terminó. Después de esto no produce nada más.
    Fin(FinDeSesion),
}

// ---------------------------------------------------------------------------------------------
// La sesión
// ---------------------------------------------------------------------------------------------

/// Por dónde va la sesión. Cada estado guarda solo lo que su paso necesita.
enum Estado {
    /// Iniciador: mensaje 1 enviado, espera el 2.
    EsperandoMensaje2(EsperaDelIniciador),
    /// Respondedor: mensaje 2 enviado, espera el 3.
    EsperandoMensaje3(EsperaDelRespondedor),
    /// Iniciador: canal abierto, recibe la entrega.
    Recibiendo(Recepcion),
    /// Respondedor: entrega enviada, espera el acuse.
    EsperandoAcuse(Transporte),
    /// Terminada (bien o mal): inservible.
    Terminada,
}

impl Estado {
    fn nombre(&self) -> &'static str {
        match self {
            Estado::EsperandoMensaje2(_) => "esperando_mensaje_2",
            Estado::EsperandoMensaje3(_) => "esperando_mensaje_3",
            Estado::Recibiendo(_) => "recibiendo",
            Estado::EsperandoAcuse(_) => "esperando_acuse",
            Estado::Terminada => "terminada",
        }
    }
}

/// Una sesión del relé, de un solo uso.
pub struct SesionRele {
    rol: RolNoise,
    par: IdDePar,
    ask_id: AskId,
    sesion: SesionId,
    /// El nombre de la suite tal como viaja en cada trama de la sesión.
    suite: NombreDeSuite,
    /// Respondedor: el primer mensaje, para reconocer su repetición.
    primera: Option<TramaRele>,
    plazos: Plazos,
    estado: Estado,
}

/// Sin claves, secretos ni material del apretón.
impl fmt::Debug for SesionRele {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SesionRele")
            .field("rol", &self.rol)
            .field("par", &self.par.como_texto())
            .field("sesion", &self.sesion.a_texto())
            .field("estado", &self.estado.nombre())
            .finish()
    }
}

/// Un `aborto` en claro con los datos de direccionamiento dados. `suites` va solo con
/// [`CodigoDeAborto::SuiteDesconocida`] (la lista propia), como exige la trama.
fn aborto(
    par: &IdDePar,
    ask_id: &AskId,
    sesion: SesionId,
    suite: &NombreDeSuite,
    codigo: CodigoDeAborto,
) -> TramaRele {
    let suites = match codigo {
        CodigoDeAborto::SuiteDesconocida => Some(ListaDeSuites::admitidas()),
        CodigoDeAborto::Degradacion
        | CodigoDeAborto::CarnetCaducado
        | CodigoDeAborto::Abortado
        | CodigoDeAborto::Ocupado
        | CodigoDeAborto::Caducada
        | CodigoDeAborto::Formato => None,
    };
    TramaRele {
        par: par.clone(),
        ask_id: ask_id.clone(),
        sesion,
        suite: suite.clone(),
        cuerpo: CuerpoRele::Aborto {
            codigo,
            suites,
            mensaje: None,
        },
    }
}

/// El `aborto` en claro con el que se contesta a una trama que no llega a abrir sesión (sin
/// candidatos preparados: `caducada`; sin sitio: `ocupado`). Lo usa quien aloja las sesiones,
/// para que el aborto tenga un solo constructor.
pub fn aborto_en_respuesta(recibida: &TramaRele, codigo: CodigoDeAborto) -> TramaRele {
    aborto(
        &recibida.par,
        &recibida.ask_id,
        recibida.sesion,
        &recibida.suite,
        codigo,
    )
}

/// Qué código de `aborto` en claro corresponde a un fallo propio (antes del canal, o con el
/// canal roto). Los motivos de admisión van todos como `abortado`: sin oráculo sobre la política;
/// solo `carnet_caducado` y `suite_desconocida` dan el motivo, porque el otro puede arreglarlos.
/// No hay `aborto demasiado_grande` en el contrato: un tope superado antes del canal es `formato`.
fn codigo_de_aborto(error: &ErrorRele) -> CodigoDeAborto {
    match error {
        ErrorRele::Formato(_) | ErrorRele::DemasiadoGrande(_) => CodigoDeAborto::Formato,
        ErrorRele::SuiteDesconocida => CodigoDeAborto::SuiteDesconocida,
        ErrorRele::Degradacion => CodigoDeAborto::Degradacion,
        ErrorRele::CarnetCaducado => CodigoDeAborto::CarnetCaducado,
        ErrorRele::CarnetRechazado(_)
        | ErrorRele::Admision(_)
        | ErrorRele::Plazo
        | ErrorRele::CarnetDelParVencido
        | ErrorRele::Agotado
        | ErrorRele::CarnetPropio(_)
        | ErrorRele::Interno(_) => CodigoDeAborto::Abortado,
    }
}

/// Qué código de `CIERRE` autenticado corresponde a un fallo propio con el canal abierto.
fn codigo_de_cierre(error: &ErrorRele) -> CodigoDeCierreRele {
    match error {
        ErrorRele::Formato(_) => CodigoDeCierreRele::Formato,
        ErrorRele::DemasiadoGrande(_) => CodigoDeCierreRele::DemasiadoGrande,
        ErrorRele::Plazo => CodigoDeCierreRele::Plazo,
        ErrorRele::CarnetDelParVencido => CodigoDeCierreRele::CarnetCaducado,
        ErrorRele::Agotado => CodigoDeCierreRele::Agotado,
        // Los de la negociación y la admisión no pueden darse con el canal abierto: si se dieran,
        // es un fallo propio.
        ErrorRele::SuiteDesconocida
        | ErrorRele::Degradacion
        | ErrorRele::CarnetCaducado
        | ErrorRele::CarnetRechazado(_)
        | ErrorRele::Admision(_)
        | ErrorRele::CarnetPropio(_)
        | ErrorRele::Interno(_) => CodigoDeCierreRele::Interno,
    }
}

impl SesionRele {
    /// Abre una sesión como INICIADOR: escribe el mensaje 1 (efímera, carga vacía) con la lista
    /// COMPLETA de suites propias, que entra en el prólogo.
    ///
    /// Si no se pudiera ni escribir el mensaje 1 (fallo propio), la sesión nace terminada y la
    /// salida es solo su [`FinDeSesion::Fallida`]: nada se ha enviado, así que no hay a quién
    /// avisar.
    pub fn iniciar(
        datos: DatosDelIniciador,
        claves: ClavesDeSesion,
        momento: Momento,
    ) -> (SesionRele, Vec<SalidaDeSesion>) {
        let DatosDelIniciador {
            par,
            ask_id,
            sesion,
            suite,
            huella,
            secreto,
            owner_anunciado,
            plazo_de_la_oferta_ms,
        } = datos;
        let vida = momento
            .monotono_ms
            .saturating_add(milisegundos(TTL_DE_PREGUNTA))
            .min(plazo_de_la_oferta_ms);
        let mut s = SesionRele {
            rol: RolNoise::Iniciador,
            par,
            ask_id,
            sesion,
            suite: NombreDeSuite::from(suite),
            primera: None,
            plazos: Plazos::nuevos(vida),
            estado: Estado::Terminada,
        };
        // El orden lo manda siempre el iniciador: su lista entera, también en un reintento.
        let ofrecidas = ListaDeSuites::admitidas();
        let abierto = prologo(suite, &ofrecidas, &s.sesion, &s.ask_id, &huella)
            .map_err(|_| ErrorRele::Interno("prólogo del apretón"))
            .and_then(|p| apreton::abrir(&p, claves));
        match abierto {
            Ok((apreton, mensaje1)) => {
                s.estado = Estado::EsperandoMensaje2(EsperaDelIniciador::nueva(
                    apreton,
                    owner_anunciado,
                    secreto,
                ));
                let trama = s.trama(CuerpoRele::Apreton {
                    suites: Some(ofrecidas),
                    datos: mensaje1,
                });
                (s, vec![SalidaDeSesion::Enviar(trama)])
            }
            Err(e) => (
                s,
                vec![SalidaDeSesion::Fin(FinDeSesion::Fallida(
                    FalloDeSesion::Local(e),
                ))],
            ),
        }
    }

    /// Abre una sesión como RESPONDEDOR con la primera trama de una (`par`, `sesion`)
    /// desconocida, cuando hay candidatos preparados para su `ask_id` (sin ellos, quien aloja
    /// contesta [`aborto_en_respuesta`] con `caducada` y no crea sesión).
    ///
    /// Orden (2.8 y 2.4): la trama ha de ser el mensaje 1 con la lista de suites; la suite se
    /// negocia ANTES de mirar los datos (`suite_desconocida` o `degradacion`); el mensaje 1 ha de
    /// medir exactamente 32 bytes; y solo entonces se escribe el mensaje 2 con la firma propia.
    /// Si algo falla, la sesión nace terminada y la salida lleva el `aborto` y el fin. Una primera
    /// trama de `datos` o un `aborto` no se contestan (no hay sesión que avisar).
    pub fn responder(
        primera: TramaRele,
        datos: DatosDelRespondedor,
        claves: ClavesDeSesion,
        ctx: &mut ContextoDeSesion<'_>,
    ) -> (SesionRele, Vec<SalidaDeSesion>) {
        let ahora = ctx.momento.monotono_ms;
        let mut plazos = Plazos::nuevos(ahora.saturating_add(milisegundos(TTL_DE_PREGUNTA)));
        plazos.fijar_fase(ahora.saturating_add(milisegundos(PLAZO_APRETON)));
        let mut s = SesionRele {
            rol: RolNoise::Respondedor,
            par: primera.par.clone(),
            ask_id: primera.ask_id.clone(),
            sesion: primera.sesion,
            suite: primera.suite.clone(),
            primera: None,
            plazos,
            estado: Estado::Terminada,
        };
        let resultado = match &primera.cuerpo {
            CuerpoRele::Apreton {
                suites: Some(ofrecidas),
                datos: mensaje1,
            } => match decidir_como_respondedor(&primera.suite, ofrecidas) {
                DecisionDelRespondedor::Continuar(suite) => {
                    let DatosDelRespondedor {
                        huella,
                        etiqueta,
                        sparks,
                    } = datos;
                    prologo(suite, ofrecidas, &s.sesion, &s.ask_id, &huella)
                        .map_err(|_| ErrorRele::Interno("prólogo del apretón"))
                        .and_then(|p| {
                            apreton::contestar(&p, mensaje1, etiqueta, sparks, claves, ctx)
                        })
                }
                DecisionDelRespondedor::SuiteDesconocida => Err(ErrorRele::SuiteDesconocida),
                DecisionDelRespondedor::Degradacion => Err(ErrorRele::Degradacion),
            },
            CuerpoRele::Apreton { suites: None, .. } => Err(ErrorRele::Formato(
                "el primer mensaje no trae la lista de suites del iniciador",
            )),
            CuerpoRele::Datos { .. } => {
                let salidas = s.terminar(FalloDeSesion::Local(ErrorRele::Formato(
                    "la sesión no empieza por el apretón",
                )));
                return (s, salidas);
            }
            CuerpoRele::Aborto { codigo, suites, .. } => {
                let fallo = FalloDeSesion::AbortoDelPar {
                    codigo: *codigo,
                    suites: suites.clone(),
                    etapa: Etapa::Apreton,
                };
                let salidas = s.terminar(fallo);
                return (s, salidas);
            }
        };
        match resultado {
            Ok((espera, mensaje2)) => {
                s.estado = Estado::EsperandoMensaje3(espera);
                s.primera = Some(primera);
                let trama = s.trama(CuerpoRele::Apreton {
                    suites: None,
                    datos: mensaje2,
                });
                (s, vec![SalidaDeSesion::Enviar(trama)])
            }
            Err(e) => {
                let salidas = s.fallar(e);
                (s, salidas)
            }
        }
    }

    /// Atiende una entrada. Primero los plazos (una trama que llega tarde no cuenta); después la
    /// entrada. Una sesión terminada no produce nada.
    pub fn entrada(
        &mut self,
        entrada: EntradaDeSesion,
        ctx: &mut ContextoDeSesion<'_>,
    ) -> Vec<SalidaDeSesion> {
        if self.terminada() {
            return Vec::new();
        }
        if let Some(error) = self.plazos.vencido(ctx.momento.monotono_ms) {
            return self.fallar(error);
        }
        match entrada {
            EntradaDeSesion::Vencimiento => Vec::new(),
            EntradaDeSesion::ErrorDelBroker(e) if e.sesion == self.sesion => {
                self.terminar(FalloDeSesion::Broker(e.codigo))
            }
            EntradaDeSesion::ErrorDelBroker(_) => Vec::new(),
            EntradaDeSesion::Trama(t) => self.trama_recibida(t, ctx),
        }
    }

    /// Una trama de esta sesión llegó pero no se pudo leer (formato, tope del cable): quien aloja
    /// no puede dársela a la sesión, así que la termina por ella con el aborto de formato. Sin
    /// esto, una trama ilegible dejaría la sesión colgada hasta su plazo.
    pub fn rechazar_trama_ilegible(&mut self) -> Vec<SalidaDeSesion> {
        if self.terminada() {
            return Vec::new();
        }
        self.fallar(ErrorRele::Formato("trama de la sesión que no se pudo leer"))
    }

    /// El rol de este extremo.
    pub fn rol(&self) -> RolNoise {
        self.rol
    }

    /// El `peer_id` del otro extremo.
    pub fn par(&self) -> &IdDePar {
        &self.par
    }

    /// La sesión.
    pub fn sesion(&self) -> SesionId {
        self.sesion
    }

    /// La pregunta.
    pub fn ask_id(&self) -> &AskId {
        &self.ask_id
    }

    /// ¿Ha terminado (bien o mal)?
    pub fn terminada(&self) -> bool {
        matches!(self.estado, Estado::Terminada)
    }

    /// Cuándo (reloj monotónico) hay que volver a llamar con [`EntradaDeSesion::Vencimiento`];
    /// `None` si ya terminó.
    pub fn proximo_vencimiento(&self) -> Option<u64> {
        (!self.terminada()).then(|| self.plazos.proximo())
    }

    /// Una trama de esta sesión con `cuerpo`.
    fn trama(&self, cuerpo: CuerpoRele) -> TramaRele {
        TramaRele {
            par: self.par.clone(),
            ask_id: self.ask_id.clone(),
            sesion: self.sesion,
            suite: self.suite.clone(),
            cuerpo,
        }
    }

    fn etapa(&self) -> Etapa {
        match self.estado {
            Estado::EsperandoMensaje2(_) | Estado::EsperandoMensaje3(_) | Estado::Terminada => {
                Etapa::Apreton
            }
            Estado::Recibiendo(_) | Estado::EsperandoAcuse(_) => Etapa::Transporte,
        }
    }

    /// Termina sin avisar a nadie (lo que acaba la sesión vino de fuera).
    fn terminar(&mut self, fallo: FalloDeSesion) -> Vec<SalidaDeSesion> {
        self.estado = Estado::Terminada;
        vec![SalidaDeSesion::Fin(FinDeSesion::Fallida(fallo))]
    }

    /// Termina por un fallo propio y avisa al otro extremo: `CIERRE` autenticado si el canal sigue
    /// sano; `aborto` en claro si no hay canal o se rompió (tras un registro que no descifra, el
    /// canal no cifra nada más: no se puede autenticar el cierre).
    fn fallar(&mut self, error: ErrorRele) -> Vec<SalidaDeSesion> {
        let estado = std::mem::replace(&mut self.estado, Estado::Terminada);
        let cierre = match estado {
            Estado::Recibiendo(Recepcion { mut transporte, .. })
            | Estado::EsperandoAcuse(mut transporte) => {
                transporte.cerrar(codigo_de_cierre(&error)).ok()
            }
            Estado::EsperandoMensaje2(_) | Estado::EsperandoMensaje3(_) | Estado::Terminada => None,
        };
        let aviso = match cierre {
            Some(datos) => self.trama(CuerpoRele::Datos { datos }),
            None => aborto(
                &self.par,
                &self.ask_id,
                self.sesion,
                &self.suite,
                codigo_de_aborto(&error),
            ),
        };
        vec![
            SalidaDeSesion::Enviar(aviso),
            SalidaDeSesion::Fin(FinDeSesion::Fallida(FalloDeSesion::Local(error))),
        ]
    }

    fn trama_recibida(
        &mut self,
        t: TramaRele,
        ctx: &mut ContextoDeSesion<'_>,
    ) -> Vec<SalidaDeSesion> {
        // Quien aloja enruta por (`par`, `sesion`); el `ask_id` lo pone el bróker y el prólogo lo
        // liga: uno distinto es una trama que no es de esta sesión.
        if t.par != self.par || t.sesion != self.sesion || t.ask_id != self.ask_id {
            return self.fallar(ErrorRele::Formato(
                "trama de otra sesión o de otra pregunta",
            ));
        }
        if self.primera.as_ref() == Some(&t) {
            return vec![SalidaDeSesion::TramaDuplicada];
        }
        let misma_suite = t.suite == self.suite;
        match t.cuerpo {
            // En claro y sin autenticar: solo puede terminar la sesión como fallo.
            CuerpoRele::Aborto { codigo, suites, .. } => {
                let etapa = self.etapa();
                self.terminar(FalloDeSesion::AbortoDelPar {
                    codigo,
                    suites,
                    etapa,
                })
            }
            CuerpoRele::Apreton { .. } | CuerpoRele::Datos { .. } if !misma_suite => self.fallar(
                ErrorRele::Formato("trama con otra suite que la de su sesión"),
            ),
            CuerpoRele::Apreton { suites, datos } => self.apreton(suites, &datos, ctx),
            CuerpoRele::Datos { datos } => self.datos(&datos),
        }
    }

    /// Un mensaje del apretón con la sesión ya abierta: el 2 (iniciador) o el 3 (respondedor).
    fn apreton(
        &mut self,
        suites: Option<ListaDeSuites>,
        mensaje: &DatosRele,
        ctx: &mut ContextoDeSesion<'_>,
    ) -> Vec<SalidaDeSesion> {
        // La lista de suites solo viaja en el primer mensaje (2.8, D-307).
        if suites.is_some() {
            return self.fallar(ErrorRele::Formato("lista de suites fuera del mensaje 1"));
        }
        match std::mem::replace(&mut self.estado, Estado::Terminada) {
            Estado::EsperandoMensaje2(espera) => {
                match apreton::completar_como_iniciador(espera, mensaje, ctx) {
                    Ok((canal, par, mensaje3)) => {
                        self.plazos.fijar_carnet(ctx.momento, par.caduca_en_ms);
                        self.estado = Estado::Recibiendo(Recepcion::nueva(
                            Transporte::nuevo(canal),
                            par.node_id,
                            par.owner,
                        ));
                        vec![SalidaDeSesion::Enviar(self.trama(CuerpoRele::Apreton {
                            suites: None,
                            datos: mensaje3,
                        }))]
                    }
                    Err(e) => self.fallar(e),
                }
            }
            Estado::EsperandoMensaje3(espera) => {
                match apreton::completar_como_respondedor(espera, mensaje, ctx) {
                    Ok((canal, par, sparks)) => {
                        self.plazos.fijar_carnet(ctx.momento, par.caduca_en_ms);
                        self.servir(Transporte::nuevo(canal), par.owner, &sparks, ctx.momento)
                    }
                    Err(e) => self.fallar(e),
                }
            }
            otro @ (Estado::Recibiendo(_) | Estado::EsperandoAcuse(_)) => {
                self.estado = otro;
                self.fallar(ErrorRele::Formato(
                    "mensaje del apretón con el canal abierto",
                ))
            }
            Estado::Terminada => Vec::new(),
        }
    }

    /// Respondedor, mensaje 3 verificado: la entrega entera, troceada, y `Servida` justo tras el
    /// trozo final (paridad con `hive_serves` de Node). Nada de esto ocurre sin verificar el
    /// mensaje 3: es lo que lo autoriza.
    fn servir(
        &mut self,
        mut transporte: Transporte,
        dueno: String,
        sparks: &[SparkCompartido],
        momento: Momento,
    ) -> Vec<SalidaDeSesion> {
        let mut trozos = Vec::new();
        let resultado = transporte::servir(&mut transporte, sparks, &mut trozos);
        let mut salidas: Vec<SalidaDeSesion> = trozos
            .into_iter()
            .map(|datos| SalidaDeSesion::Enviar(self.trama(CuerpoRele::Datos { datos })))
            .collect();
        self.estado = Estado::EsperandoAcuse(transporte);
        match resultado {
            Ok(()) => {
                self.plazos.fijar_fase(
                    momento
                        .monotono_ms
                        .saturating_add(milisegundos(PLAZO_ACUSE)),
                );
                salidas.push(SalidaDeSesion::Servida {
                    dueno,
                    spark_ids: sparks.iter().map(|s| s.id).collect(),
                });
            }
            Err(e) => salidas.extend(self.fallar(e)),
        }
        salidas
    }

    /// Un registro cifrado.
    fn datos(&mut self, datos: &DatosRele) -> Vec<SalidaDeSesion> {
        match &mut self.estado {
            Estado::Recibiendo(recepcion) => match recepcion.recibir(datos) {
                Ok(PasoDeLaRecepcion::Sigue) => Vec::new(),
                Ok(PasoDeLaRecepcion::Completa {
                    documento,
                    acuse,
                    nodo,
                    dueno,
                }) => {
                    let entrega = EntregaRecibida {
                        nodo,
                        dueno,
                        par: self.par.clone(),
                        sparks: documento.sparks,
                        sparks_validos: documento.validos,
                    };
                    let trama = self.trama(CuerpoRele::Datos { datos: acuse });
                    // Tras enviar el acuse, el iniciador olvida la sesión (3.5).
                    self.estado = Estado::Terminada;
                    vec![
                        SalidaDeSesion::Enviar(trama),
                        SalidaDeSesion::Fin(FinDeSesion::Entregada(entrega)),
                    ]
                }
                Ok(PasoDeLaRecepcion::CierreDelPar(codigo)) => {
                    self.terminar(FalloDeSesion::CierreDelPar(codigo))
                }
                Err(e) => self.fallar(e),
            },
            Estado::EsperandoAcuse(transporte) => {
                match transporte::recibir_acuse(transporte, datos) {
                    Ok(PasoDelAcuse::Acuse(sparks_validos)) => {
                        self.estado = Estado::Terminada;
                        vec![SalidaDeSesion::Fin(FinDeSesion::Acusada { sparks_validos })]
                    }
                    Ok(PasoDelAcuse::CierreDelPar(codigo)) => {
                        self.terminar(FalloDeSesion::CierreDelPar(codigo))
                    }
                    Err(e) => self.fallar(e),
                }
            }
            Estado::EsperandoMensaje2(_) | Estado::EsperandoMensaje3(_) => {
                self.fallar(ErrorRele::Formato("datos antes de terminar el apretón"))
            }
            Estado::Terminada => Vec::new(),
        }
    }
}
