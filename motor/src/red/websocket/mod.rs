//! Cliente WebSocket propio (RFC 6455), genérico sobre un [`Flujo`]: `ws://` sobre TCP llano y
//! `wss://` sobre el TLS del sistema, con el mismo código.
//!
//! El lado SERVIDOR (`WebSocket::aceptar`) existe solo para pruebas, con la característica
//! `servidor-ws-de-pruebas` (el bróker de prueba de la Colmena): es la misma sesión con el otro
//! `trama::Extremo`, así que tramas, fragmentos, control y cierre tienen un solo dueño. El
//! producto es solo cliente y no lo compila.
//!
//! Lo que garantiza: apretón `Upgrade` con `Sec-WebSocket-Accept` comprobado; tramas del cliente
//! con máscara aleatoria nueva en cada una; texto (UTF-8 validado) y binario; mensajes
//! fragmentados; respuesta automática a cada ping; cierre con código (los de aplicación 3000-4999,
//! como el 4001 y el 4003 del bróker de la colmena, pasan tal cual); topes de trama y de mensaje
//! comprobados antes de reservar memoria. Cualquier violación del otro extremo se le contesta con el
//! cierre que toca (1002, 1007 o 1009) y es un error.
//!
//! Lectura con plazo: [`WebSocket::leer`] espera como mucho hasta `limite` y devuelve
//! [`Lectura::PlazoVencido`] sin perder nada de lo recibido (una trama a medias se conserva). Así el
//! dueño de la conexión manda su latido o sus mensajes salientes desde el mismo hilo, sin un hilo
//! lector por conexión. Lo que envía no se trocea (una trama por mensaje) ni usa extensiones.
//!
//! Puerta pública: [`WebSocket`], [`OpcionesWs`], [`Lectura`], [`Cierre`], [`CodigoCierre`],
//! [`ErrorWebSocket`].

#![warn(clippy::wildcard_enum_match_arm)]

use std::time::{Duration, Instant};

use crate::cifra::bytes_aleatorios;
use crate::plazos::limite_tras;
use crate::red::conexion::{Conexion, Plazos};
use crate::red::flujo::Flujo;
use crate::red::http::{agente_por_defecto, leer_cabeza, validar_cabecera};
use crate::red::lector::Lector;
use crate::red::url::{Esquema, Url};

mod apreton;
mod error;
#[cfg(test)]
mod pruebas;
mod trama;

pub use error::ErrorWebSocket;

use trama::{Analisis, Extremo, Opcode, Trama, Violacion};

/// Código de cierre WebSocket válido para enviarse o recibirse (RFC 6455 §7.4): 1000-1003,
/// 1007-1014 y los de aplicación y bibliotecas 3000-4999.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodigoCierre(u16);

impl CodigoCierre {
    /// 1000: cierre normal.
    pub const NORMAL: CodigoCierre = CodigoCierre(1000);
    /// 1001: el extremo se va.
    pub const SALIENDO: CodigoCierre = CodigoCierre(1001);
    /// 1002: error de protocolo.
    pub const PROTOCOLO: CodigoCierre = CodigoCierre(1002);
    /// 1007: datos incoherentes con el tipo (texto que no es UTF-8).
    pub const DATOS_INCOHERENTES: CodigoCierre = CodigoCierre(1007);
    /// 1009: mensaje demasiado grande.
    pub const DEMASIADO_GRANDE: CodigoCierre = CodigoCierre(1009);

    /// El código `valor`, si es válido en una trama de cierre.
    pub fn nuevo(valor: u16) -> Option<CodigoCierre> {
        match valor {
            1000..=1003 | 1007..=1014 | 3000..=4999 => Some(CodigoCierre(valor)),
            _ => None,
        }
    }

    /// Valor numérico.
    pub fn valor(self) -> u16 {
        self.0
    }
}

/// Cierre recibido del otro extremo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cierre {
    /// Código, si el otro extremo lo mandó (un cierre sin cuerpo no lleva).
    pub codigo: Option<CodigoCierre>,
    /// Motivo en texto (puede ir vacío).
    pub motivo: String,
}

/// Lo que devuelve una lectura.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lectura {
    /// Mensaje de texto completo.
    Texto(String),
    /// Mensaje binario completo.
    Binario(Vec<u8>),
    /// Llegó un ping (ya contestado con su pong).
    Ping(Vec<u8>),
    /// Llegó un pong.
    Pong(Vec<u8>),
    /// Venció el plazo sin un mensaje completo; la conexión sigue intacta.
    PlazoVencido,
    /// El otro extremo cerró (ya se le devolvió el cierre); la sesión queda cerrada.
    Cerrado(Cierre),
}

/// Opciones de un WebSocket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpcionesWs {
    /// Plazos de conexión y de inactividad de cada lectura o escritura.
    pub plazos: Plazos,
    /// Plazo total del apretón HTTP de apertura.
    pub plazo_apreton: Duration,
    /// Tope de la carga de una trama.
    pub tope_trama: usize,
    /// Tope de un mensaje (suma de sus fragmentos).
    pub tope_mensaje: usize,
    /// Valor de `User-Agent` del apretón.
    pub agente: String,
}

impl Default for OpcionesWs {
    /// Plazos por defecto, 10 s de apretón, 1 MiB de trama y de mensaje y
    /// [`agente_por_defecto`].
    fn default() -> OpcionesWs {
        OpcionesWs {
            plazos: Plazos::default(),
            plazo_apreton: Duration::from_secs(10),
            tope_trama: 1024 * 1024,
            tope_mensaje: 1024 * 1024,
            agente: agente_por_defecto(),
        }
    }
}

/// Fase de la sesión.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fase {
    Abierta,
    /// Se mandó el cierre y se espera el del otro extremo.
    CierreEnviado,
    Cerrada,
}

/// Sesión WebSocket (de cliente; de servidor, solo en pruebas). Un solo dueño la lee y la escribe.
#[derive(Debug)]
pub struct WebSocket<F> {
    lector: Lector<F>,
    extremo: Extremo,
    fase: Fase,
    /// Mensaje fragmentado en curso: tipo (texto o binario) y lo acumulado.
    fragmentado: Option<(Opcode, Vec<u8>)>,
    tope_trama: usize,
    tope_mensaje: usize,
}

impl WebSocket<Conexion> {
    /// Conecta con `url` (`ws://` o `wss://`) y hace el apretón.
    ///
    /// # Errors
    ///
    /// [`ErrorWebSocket`]: esquema, conexión (TLS incluido), apretón rechazado o inválido.
    pub fn conectar(
        url: &Url,
        opciones: &OpcionesWs,
    ) -> Result<WebSocket<Conexion>, ErrorWebSocket> {
        match url.esquema() {
            Esquema::Ws | Esquema::Wss => {}
            Esquema::Http | Esquema::Https => {
                return Err(ErrorWebSocket::EsquemaNoWs {
                    url: url.to_string(),
                })
            }
        }
        let conexion = Conexion::abrir(url, &opciones.plazos).map_err(ErrorWebSocket::Conexion)?;
        WebSocket::sobre(conexion, url, opciones)
    }
}

impl<F: Flujo> WebSocket<F> {
    /// Hace el apretón sobre un flujo ya abierto hacia el servidor de `url`.
    ///
    /// # Errors
    ///
    /// [`ErrorWebSocket`]: apretón rechazado, inválido o fuera de plazo; E/S.
    pub fn sobre(
        flujo: F,
        url: &Url,
        opciones: &OpcionesWs,
    ) -> Result<WebSocket<F>, ErrorWebSocket> {
        validar_cabecera("User-Agent", &opciones.agente).map_err(ErrorWebSocket::Apreton)?;
        let mut lector = Lector::nuevo(
            flujo,
            Some(limite_tras(Instant::now(), opciones.plazo_apreton)),
        );
        let clave = apreton::clave()?;
        let peticion = apreton::peticion(url, &clave, &opciones.agente);
        let flujo = lector.flujo();
        flujo.write_all(&peticion).map_err(ErrorWebSocket::de_io)?;
        flujo.flush().map_err(ErrorWebSocket::de_io)?;
        let cabeza = leer_cabeza(&mut lector).map_err(ErrorWebSocket::Apreton)?;
        apreton::comprobar(&cabeza, &clave)?;
        Ok(WebSocket::abierta(lector, Extremo::Cliente, opciones))
    }

    /// Lado servidor (solo pruebas): lee la petición de apertura de un flujo recién aceptado y, si
    /// es válida, contesta `101`. Una petición inválida se contesta `400` y es un error.
    ///
    /// # Errors
    ///
    /// [`ErrorWebSocket::AceptacionInvalida`] si la petición no es una apertura WebSocket;
    /// [`ErrorWebSocket::ConexionPerdida`] si el cliente se fue; plazo ([`OpcionesWs::plazo_apreton`])
    /// o E/S.
    #[cfg(any(test, feature = "servidor-ws-de-pruebas"))]
    pub fn aceptar(flujo: F, opciones: &OpcionesWs) -> Result<WebSocket<F>, ErrorWebSocket> {
        use crate::red::http::servidor::{
            leer_peticion, ErrorPeticion, LimitesPeticion, RespuestaHttp,
        };

        let mut lector = Lector::nuevo(
            flujo,
            Some(limite_tras(Instant::now(), opciones.plazo_apreton)),
        );
        let clave = match leer_peticion(&mut lector, &LimitesPeticion::default()) {
            Ok(peticion) => apreton::clave_de_la_peticion(&peticion),
            Err(ErrorPeticion::Cerrada | ErrorPeticion::Interrumpida) => {
                return Err(ErrorWebSocket::ConexionPerdida)
            }
            Err(ErrorPeticion::PlazoVencido) => return Err(ErrorWebSocket::PlazoVencido),
            Err(ErrorPeticion::Io(e)) => return Err(ErrorWebSocket::de_io(e)),
            Err(
                e @ (ErrorPeticion::Malformada(_)
                | ErrorPeticion::UriDemasiadoLarga
                | ErrorPeticion::CabecerasDemasiadoGrandes
                | ErrorPeticion::VersionNoSoportada
                | ErrorPeticion::CodificacionNoSoportada
                | ErrorPeticion::CuerpoDemasiadoGrande { .. }),
            ) => Err(ErrorWebSocket::AceptacionInvalida {
                detalle: e.to_string(),
            }),
        };
        let respuesta = match &clave {
            Ok(clave) => apreton::respuesta(clave),
            Err(_) => {
                RespuestaHttp::texto(400, "Apertura WebSocket no válida.").serializar(false, false)
            }
        };
        let flujo = lector.flujo();
        let escrito = flujo.write_all(&respuesta).and_then(|()| flujo.flush());
        // Si la petición no valía, ese es el error que importa (el 400 era cortesía).
        clave?;
        escrito.map_err(ErrorWebSocket::de_io)?;
        Ok(WebSocket::abierta(lector, Extremo::Servidor, opciones))
    }

    /// La sesión recién abierta. Lo que sobró tras el apretón (tramas pegadas a él) se queda en el
    /// lector, que pierde el plazo total: la sesión vive lo que dure.
    fn abierta(mut lector: Lector<F>, extremo: Extremo, opciones: &OpcionesWs) -> WebSocket<F> {
        lector.sin_plazo_total();
        WebSocket {
            lector,
            extremo,
            fase: Fase::Abierta,
            fragmentado: None,
            tope_trama: opciones.tope_trama,
            tope_mensaje: opciones.tope_mensaje,
        }
    }

    /// ¿Se puede seguir enviando?
    pub fn esta_abierto(&self) -> bool {
        self.fase == Fase::Abierta
    }

    /// Bytes recibidos y aún sin consumir (solo pruebas). Un lector que reparte la sesión con otros
    /// hilos lee con `limite` ya vencido y, si [`WebSocket::leer`] vuelve con
    /// [`Lectura::PlazoVencido`] habiendo cambiado esta cifra, sabe que hubo progreso (puede haber
    /// ya una trama entera esperando) y vuelve a leer en vez de esperar al socket.
    #[cfg(any(test, feature = "servidor-ws-de-pruebas"))]
    pub fn bytes_pendientes(&self) -> usize {
        self.lector.pendiente().len()
    }

    /// Envía un mensaje de texto.
    ///
    /// # Errors
    ///
    /// [`ErrorWebSocket::Cerrado`] si la sesión no está abierta; E/S o plazo (y la sesión se
    /// cierra).
    pub fn enviar_texto(&mut self, texto: &str) -> Result<(), ErrorWebSocket> {
        self.enviar_dato(Opcode::Texto, texto.as_bytes())
    }

    /// Lee hasta tener algo que entregar o hasta `limite`. Los pings se contestan solos y se
    /// informan; los fragmentos se acumulan hasta el mensaje entero.
    ///
    /// # Errors
    ///
    /// [`ErrorWebSocket::Protocolo`] si el otro extremo rompe el protocolo (ya se le cerró);
    /// [`ErrorWebSocket::ConexionPerdida`] si el TCP se corta sin cierre;
    /// [`ErrorWebSocket::Cerrado`] si la sesión ya estaba cerrada; E/S o plazo de inactividad.
    pub fn leer(&mut self, limite: Instant) -> Result<Lectura, ErrorWebSocket> {
        match self.fase {
            Fase::Cerrada => return Err(ErrorWebSocket::Cerrado),
            Fase::Abierta | Fase::CierreEnviado => {}
        }
        // Cota: cada vuelta consume una trama o bytes del otro extremo; el plazo corta el lazo
        // aunque no pare de mandar tramas sin mensaje (fragmentos vacíos, pongs...).
        loop {
            match trama::analizar(self.lector.pendiente(), self.tope_trama, self.extremo) {
                Err(v) => return Err(self.violacion(v)),
                Ok(Analisis::Completa(t, n)) => {
                    self.lector.consumir(n);
                    if let Some(lectura) = self.atender(t)? {
                        return Ok(lectura);
                    }
                }
                Ok(Analisis::Incompleta) => {
                    let hay = self.lector.flujo().esperar_datos(limite);
                    match hay {
                        Ok(true) => {}
                        Ok(false) => return Ok(Lectura::PlazoVencido),
                        Err(e) => return Err(self.romper(ErrorWebSocket::de_io(e))),
                    }
                    match self.lector.rellenar() {
                        Ok(0) => return Err(self.romper(ErrorWebSocket::ConexionPerdida)),
                        Ok(_) => {}
                        Err(e) => return Err(self.romper(ErrorWebSocket::de_io(e))),
                    }
                }
            }
            if Instant::now() >= limite {
                return Ok(Lectura::PlazoVencido);
            }
        }
    }

    /// Cierra la sesión: manda el cierre con `codigo` y `motivo` (recortado a 123 bytes en un
    /// límite de carácter), espera el del otro extremo hasta `limite` descartando lo que llegue antes,
    /// y avisa del cierre al transporte (el `close_notify` de `wss://`). Devuelve el cierre del
    /// otro extremo si llegó a tiempo.
    ///
    /// # Errors
    ///
    /// E/S al enviar el cierre u otro extremo que rompa el protocolo mientras se espera.
    pub fn cerrar(
        &mut self,
        codigo: CodigoCierre,
        motivo: &str,
        limite: Instant,
    ) -> Result<Option<Cierre>, ErrorWebSocket> {
        match self.fase {
            Fase::Cerrada => return Ok(None),
            Fase::CierreEnviado => {}
            Fase::Abierta => {
                self.enviar_trama(Opcode::Cierre, &cuerpo_de_cierre(Some(codigo), motivo))?;
                self.fase = Fase::CierreEnviado;
            }
        }
        // Cota: cada vuelta es una lectura acotada por `limite`.
        let cierre = loop {
            match self.leer(limite) {
                Ok(Lectura::Cerrado(c)) => break Some(c),
                Ok(Lectura::PlazoVencido) | Err(ErrorWebSocket::ConexionPerdida) => break None,
                Ok(
                    Lectura::Texto(_) | Lectura::Binario(_) | Lectura::Ping(_) | Lectura::Pong(_),
                ) => {}
                Err(e) => return Err(e),
            }
        };
        self.fase = Fase::Cerrada;
        // El aviso del transporte es cortesía: el otro extremo ya cerró o lo hará al soltarse.
        let _ = self.lector.flujo().cerrar_aviso();
        Ok(cierre)
    }

    /// Atiende una trama; `Some` si hay algo que entregar.
    fn atender(&mut self, t: Trama) -> Result<Option<Lectura>, ErrorWebSocket> {
        match t.opcode {
            Opcode::Ping => {
                if self.fase == Fase::Abierta {
                    self.enviar_trama(Opcode::Pong, &t.carga)?;
                }
                Ok(Some(Lectura::Ping(t.carga)))
            }
            Opcode::Pong => Ok(Some(Lectura::Pong(t.carga))),
            Opcode::Cierre => {
                let cierre = leer_cierre(&t.carga).map_err(|v| self.violacion(v))?;
                if self.fase == Fase::Abierta {
                    // Se devuelve el mismo código (RFC 6455 §5.5.1); si falla, el otro extremo ya se va.
                    let _ = self.enviar_trama(Opcode::Cierre, &cuerpo_de_cierre(cierre.codigo, ""));
                }
                self.fase = Fase::Cerrada;
                Ok(Some(Lectura::Cerrado(cierre)))
            }
            Opcode::Texto | Opcode::Binario => {
                if self.fragmentado.is_some() {
                    return Err(self.violacion(Violacion {
                        codigo: CodigoCierre::PROTOCOLO,
                        detalle: "mensaje nuevo a mitad de uno fragmentado".to_string(),
                    }));
                }
                self.acumular(t.opcode, Vec::new(), t.carga, t.fin)
            }
            Opcode::Continuacion => {
                let Some((tipo, previo)) = self.fragmentado.take() else {
                    return Err(self.violacion(Violacion {
                        codigo: CodigoCierre::PROTOCOLO,
                        detalle: "continuación sin mensaje empezado".to_string(),
                    }));
                };
                self.acumular(tipo, previo, t.carga, t.fin)
            }
        }
    }

    /// Suma un fragmento al mensaje en curso y lo entrega si era el último.
    fn acumular(
        &mut self,
        tipo: Opcode,
        mut previo: Vec<u8>,
        carga: Vec<u8>,
        fin: bool,
    ) -> Result<Option<Lectura>, ErrorWebSocket> {
        if previo.len().saturating_add(carga.len()) > self.tope_mensaje {
            return Err(self.violacion(Violacion {
                codigo: CodigoCierre::DEMASIADO_GRANDE,
                detalle: "mensaje mayor que el tope".to_string(),
            }));
        }
        previo.extend_from_slice(&carga);
        if !fin {
            self.fragmentado = Some((tipo, previo));
            return Ok(None);
        }
        match tipo {
            Opcode::Texto => match String::from_utf8(previo) {
                Ok(texto) => Ok(Some(Lectura::Texto(texto))),
                Err(_) => Err(self.violacion(Violacion {
                    codigo: CodigoCierre::DATOS_INCOHERENTES,
                    detalle: "mensaje de texto que no es UTF-8".to_string(),
                })),
            },
            Opcode::Binario => Ok(Some(Lectura::Binario(previo))),
            otro @ (Opcode::Continuacion | Opcode::Cierre | Opcode::Ping | Opcode::Pong) => {
                Err(self.violacion(Violacion {
                    codigo: CodigoCierre::PROTOCOLO,
                    detalle: format!("tipo de mensaje imposible: {otro:?}"),
                }))
            }
        }
    }

    fn enviar_dato(&mut self, opcode: Opcode, carga: &[u8]) -> Result<(), ErrorWebSocket> {
        match self.fase {
            Fase::Abierta => self.enviar_trama(opcode, carga),
            Fase::CierreEnviado | Fase::Cerrada => Err(ErrorWebSocket::Cerrado),
        }
    }

    /// Compone la trama (el cliente, con una máscara aleatoria nueva en cada una) y la escribe
    /// entera. Un fallo cierra la sesión: una trama a medias rompe el flujo.
    fn enviar_trama(&mut self, opcode: Opcode, carga: &[u8]) -> Result<(), ErrorWebSocket> {
        let mascara = if self.extremo.enmascara() {
            let azar = bytes_aleatorios(4).map_err(ErrorWebSocket::Aleatorio)?;
            let mut mascara = [0u8; 4];
            mascara.copy_from_slice(azar.get(..4).unwrap_or(&[0; 4]));
            Some(mascara)
        } else {
            None
        };
        let bytes = trama::codificar(opcode, carga, mascara);
        let flujo = self.lector.flujo();
        let escrito = flujo.write_all(&bytes).and_then(|()| flujo.flush());
        escrito.map_err(|e| self.romper(ErrorWebSocket::de_io(e)))
    }

    /// El otro extremo rompió el protocolo: se le manda el cierre con el código (si aún se puede) y
    /// la sesión queda cerrada.
    fn violacion(&mut self, v: Violacion) -> ErrorWebSocket {
        if self.fase == Fase::Abierta {
            let _ = self.enviar_trama(Opcode::Cierre, &cuerpo_de_cierre(Some(v.codigo), ""));
        }
        self.fase = Fase::Cerrada;
        ErrorWebSocket::Protocolo {
            codigo: v.codigo,
            detalle: v.detalle,
        }
    }

    /// Un fallo del transporte deja la sesión cerrada.
    fn romper(&mut self, e: ErrorWebSocket) -> ErrorWebSocket {
        self.fase = Fase::Cerrada;
        e
    }
}

/// Cuerpo de una trama de cierre: código en 2 bytes y motivo UTF-8 recortado a 123 bytes.
fn cuerpo_de_cierre(codigo: Option<CodigoCierre>, motivo: &str) -> Vec<u8> {
    let Some(codigo) = codigo else {
        return Vec::new();
    };
    let mut corte = motivo.len().min(123);
    while !motivo.is_char_boundary(corte) {
        corte -= 1;
    }
    let mut cuerpo = codigo.valor().to_be_bytes().to_vec();
    cuerpo.extend_from_slice(motivo.get(..corte).unwrap_or("").as_bytes());
    cuerpo
}

/// Lee el cuerpo de una trama de cierre (RFC 6455 §5.5.1 y §7.4).
fn leer_cierre(carga: &[u8]) -> Result<Cierre, Violacion> {
    let (codigo, motivo) = match carga {
        [] => {
            return Ok(Cierre {
                codigo: None,
                motivo: String::new(),
            })
        }
        [_] => {
            return Err(Violacion {
                codigo: CodigoCierre::PROTOCOLO,
                detalle: "cierre de un solo byte".to_string(),
            })
        }
        [a, b, resto @ ..] => (u16::from_be_bytes([*a, *b]), resto),
    };
    let codigo = CodigoCierre::nuevo(codigo).ok_or_else(|| Violacion {
        codigo: CodigoCierre::PROTOCOLO,
        detalle: format!("código de cierre no válido: {codigo}"),
    })?;
    let motivo = String::from_utf8(motivo.to_vec()).map_err(|_| Violacion {
        codigo: CodigoCierre::DATOS_INCOHERENTES,
        detalle: "motivo de cierre que no es UTF-8".to_string(),
    })?;
    Ok(Cierre {
        codigo: Some(codigo),
        motivo,
    })
}
