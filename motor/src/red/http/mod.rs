//! Cliente HTTP/1.1 propio: GET y POST con respuesta a memoria ([`pedir`]) y descarga en flujo
//! hacia un escritor con reanudación por rango ([`descargar`]).
//!
//! Lo que garantiza:
//! - Cuerpos con `Content-Length`, `chunked` o hasta el cierre; un corte a mitad es error.
//! - Redirecciones (301, 302, 303, 307, 308) con tope, SIN bajar nunca de `https` a `http`, y sin
//!   arrastrar credenciales (`Authorization`, `Cookie`) a otro origen.
//! - Tope de la respuesta en memoria, plazos de conexión, de inactividad y total.
//! - Una petición por conexión (`Connection: close`) y sin compresión (`Accept-Encoding:
//!   identity`): lo que llega es lo que se guarda.
//!
//! Sus clientes previstos (sin cablear aquí): la descarga del modelo GGUF del instalador (con
//! redirección a otro servidor, cientos de MB y reanudación), la consulta y descarga de versión
//! del actualizador (JSON pequeño con `User-Agent` y descarga de un ejecutable) y las peticiones
//! de la colmena al panel (`POST` JSON de alta y renovación, `GET` del JWKS; 4xx y 5xx se
//! distinguen leyendo el estado).
//!
//! El lado SERVIDOR (loopback, para el panel local) vive en [`servidor`] y comparte con el cliente
//! el analizador de cabeceras.
//!
//! Puerta pública: [`pedir`], [`descargar`], [`Peticion`], [`Metodo`], [`Opciones`],
//! [`Respuesta`], [`Cabeceras`], [`Progreso`], [`Descarga`], [`ErrorHttp`].

use std::io::Write;
use std::time::{Duration, Instant};

use crate::actualizador::Version;
use crate::plazos::limite_tras;
use crate::red::conexion::{Conexion, Plazos};
use crate::red::flujo::Flujo;
use crate::red::lector::Lector;
use crate::red::url::{Esquema, Url};

mod cabeza;
mod cuerpo;
mod error;
#[cfg(test)]
mod pruebas;
pub mod servidor;

pub use cabeza::Cabeceras;
pub use error::ErrorHttp;

pub(crate) use cabeza::{cabeza_de_peticion, leer_cabeza, validar_cabecera, Cabeza};

/// `User-Agent` por defecto: `engram/<versión>`. Función y no constante porque la versión tiene un
/// solo dueño ([`Version::texto_del_ejecutable`]) y no se puede pedir en tiempo de compilación.
pub fn agente_por_defecto() -> String {
    format!("engram/{}", Version::texto_del_ejecutable())
}

/// Cabeceras que pone el propio cliente (o que cambiarían cómo se delimita el mensaje): no se
/// pueden fijar desde fuera.
const RESERVADAS: [&str; 12] = [
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "expect",
    "range",
    "accept-encoding",
    "user-agent",
];

/// Cabeceras con credenciales: no se reenvían a otro origen tras una redirección.
const CON_CREDENCIALES: [&str; 3] = ["authorization", "cookie", "proxy-authorization"];

/// Cada cuántos bytes avisa del progreso una descarga.
const AVISO_CADA: u64 = 1024 * 1024;

/// Método de la petición.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metodo {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
}

impl Metodo {
    fn nombre(self) -> &'static str {
        match self {
            Metodo::Get => "GET",
            Metodo::Post => "POST",
        }
    }
}

/// Petición HTTP. Invariante: la URL es `http(s)` y las cabeceras ya están validadas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peticion {
    metodo: Metodo,
    url: Url,
    cabeceras: Vec<(String, String)>,
    cuerpo: Vec<u8>,
}

impl Peticion {
    /// `GET url`.
    ///
    /// # Errors
    ///
    /// [`ErrorHttp::EsquemaNoHttp`] si la URL no es `http://` ni `https://`.
    pub fn get(url: Url) -> Result<Peticion, ErrorHttp> {
        exigir_http(&url)?;
        Ok(Peticion {
            metodo: Metodo::Get,
            url,
            cabeceras: Vec::new(),
            cuerpo: Vec::new(),
        })
    }

    /// `POST url` con un cuerpo de tipo `tipo_contenido` (por ejemplo, `application/json`).
    ///
    /// # Errors
    ///
    /// [`ErrorHttp::EsquemaNoHttp`] si la URL no es `http(s)`; [`ErrorHttp::CabeceraNoValida`]
    /// si el tipo de contenido no vale como cabecera.
    pub fn post(url: Url, tipo_contenido: &str, cuerpo: Vec<u8>) -> Result<Peticion, ErrorHttp> {
        exigir_http(&url)?;
        validar_cabecera("Content-Type", tipo_contenido)?;
        Ok(Peticion {
            metodo: Metodo::Post,
            url,
            cabeceras: vec![("Content-Type".to_string(), tipo_contenido.to_string())],
            cuerpo,
        })
    }

    /// Añade una cabecera.
    ///
    /// # Errors
    ///
    /// [`ErrorHttp::CabeceraNoValida`] si el nombre o el valor no valen;
    /// [`ErrorHttp::CabeceraReservada`] si la pone el propio cliente.
    pub fn con_cabecera(mut self, nombre: &str, valor: &str) -> Result<Peticion, ErrorHttp> {
        validar_cabecera(nombre, valor)?;
        if RESERVADAS.iter().any(|r| r.eq_ignore_ascii_case(nombre)) {
            return Err(ErrorHttp::CabeceraReservada {
                nombre: nombre.to_string(),
            });
        }
        self.cabeceras.push((nombre.to_string(), valor.to_string()));
        Ok(self)
    }

    /// Método.
    pub fn metodo(&self) -> Metodo {
        self.metodo
    }

    /// URL de destino.
    pub fn url(&self) -> &Url {
        &self.url
    }

    /// La petición que toca tras una redirección `estado` hacia `destino` (RFC 9110 §15.4).
    ///
    /// # Errors
    /// [`ErrorHttp::RedireccionConCuerpoAOtroOrigen`] si hay que conservar el método (307/308) con
    /// un cuerpo y el destino es de otro origen. Causa raíz: solo se filtraban las cabeceras de
    /// credencial y el cuerpo viajaba entero, así que una redirección abierta del servidor
    /// contactado desviaba a un tercero el cuerpo (clave de alta, firma) que llevaba el secreto.
    fn redirigida(&self, estado: u16, destino: Url) -> Result<Peticion, ErrorHttp> {
        let a_get = estado == 303 || (matches!(estado, 301 | 302) && self.metodo == Metodo::Post);
        let mismo_origen = self.url.mismo_origen(&destino);
        if !a_get && !mismo_origen && !self.cuerpo.is_empty() {
            return Err(ErrorHttp::RedireccionConCuerpoAOtroOrigen {
                destino: destino.to_string(),
            });
        }
        let cabeceras = self
            .cabeceras
            .iter()
            .filter(|(n, _)| !(a_get && n.eq_ignore_ascii_case("content-type")))
            .filter(|(n, _)| {
                mismo_origen || !CON_CREDENCIALES.iter().any(|c| c.eq_ignore_ascii_case(n))
            })
            .cloned()
            .collect();
        Ok(Peticion {
            metodo: if a_get { Metodo::Get } else { self.metodo },
            url: destino,
            cabeceras,
            cuerpo: if a_get {
                Vec::new()
            } else {
                self.cuerpo.clone()
            },
        })
    }
}

/// Opciones de una petición.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opciones {
    /// Plazos de conexión y de inactividad.
    pub plazos: Plazos,
    /// Plazo total de [`pedir`] (ninguna lectura empieza después). [`descargar`] lo ignora: una
    /// descarga larga solo la acota la inactividad.
    pub plazo_total: Option<Duration>,
    /// Tope de redirecciones seguidas.
    pub max_redirecciones: u8,
    /// Tope en bytes del cuerpo que [`pedir`] guarda en memoria.
    pub tope_respuesta: usize,
    /// Valor de `User-Agent`.
    pub agente: String,
}

impl Default for Opciones {
    /// Plazos por defecto, 60 s de total, 5 redirecciones, 8 MiB de respuesta y
    /// [`agente_por_defecto`].
    fn default() -> Opciones {
        Opciones {
            plazos: Plazos::default(),
            plazo_total: Some(Duration::from_secs(60)),
            max_redirecciones: 5,
            tope_respuesta: 8 * 1024 * 1024,
            agente: agente_por_defecto(),
        }
    }
}

/// Respuesta con el cuerpo en memoria.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Respuesta {
    /// Código de estado.
    pub estado: u16,
    /// Cabeceras.
    pub cabeceras: Cabeceras,
    /// Cuerpo entero.
    pub cuerpo: Vec<u8>,
    /// URL que respondió (la final si hubo redirecciones).
    pub url: Url,
}

impl Respuesta {
    /// ¿Estado 2xx?
    pub fn es_exito(&self) -> bool {
        (200..300).contains(&self.estado)
    }
}

/// Progreso de una descarga.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progreso {
    /// Bytes del recurso que ya tiene el destino (contando los de antes de reanudar).
    pub recibidos: u64,
    /// Tamaño total del recurso, si el servidor lo dijo.
    pub total: Option<u64>,
}

/// Resultado de una descarga.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Descarga {
    /// Bytes escritos en el destino en esta llamada.
    pub escritos: u64,
    /// Tamaño total del recurso, si el servidor lo dijo.
    pub total: Option<u64>,
    /// URL que sirvió el recurso (la final si hubo redirecciones).
    pub url: Url,
}

/// Hace la petición y devuelve la respuesta con el cuerpo en memoria. Un 4xx o 5xx NO es error:
/// llega en [`Respuesta::estado`].
///
/// # Errors
///
/// [`ErrorHttp`]: conexión (TLS incluido), plazos, respuesta mal formada o ambigua, cuerpo
/// cortado o mayor que [`Opciones::tope_respuesta`], redirecciones de más o inseguras.
pub fn pedir(peticion: &Peticion, opciones: &Opciones) -> Result<Respuesta, ErrorHttp> {
    let limite_total = opciones.plazo_total.map(|d| limite_tras(Instant::now(), d));
    intercambio(peticion, opciones, limite_total, |url, cabeza, lector| {
        let marco = cuerpo::marco(cabeza.estado, &cabeza.cabeceras)?;
        let tope = opciones.tope_respuesta;
        let mut datos = Vec::new();
        cuerpo::leer(lector, marco, &mut |trozo| {
            if datos.len() + trozo.len() > tope {
                return Err(ErrorHttp::RespuestaDemasiadoGrande { tope });
            }
            datos.extend_from_slice(trozo);
            Ok(())
        })?;
        Ok(Respuesta {
            estado: cabeza.estado,
            cabeceras: cabeza.cabeceras,
            cuerpo: datos,
            url,
        })
    })
}

/// Descarga el recurso en flujo hacia `destino`, que ya tiene los primeros `desde` bytes (0 para
/// empezar). Con `desde > 0` pide el resto con `Range`; si el servidor lo ignora y manda el
/// recurso entero, se saltan los `desde` primeros bytes. `aviso` recibe el progreso al empezar,
/// cada MiB y al terminar.
///
/// Si el recurso ya estaba completo (`416` con el total igual a `desde`), no escribe nada.
///
/// `tope` es el tamaño máximo del recurso COMPLETO (`desde` incluido), si quien llama lo conoce:
/// se rechaza antes de escribir si el servidor declara más, y se corta al superarlo durante el
/// flujo (un servidor que miente en la longitud o manda hasta cierre no puede llenar el disco).
///
/// # Errors
///
/// Los de [`pedir`] (salvo el tope de memoria y el plazo total, que aquí no aplican), además de
/// [`ErrorHttp::EstadoNoExitoso`], [`ErrorHttp::RangoNoValido`], [`ErrorHttp::Destino`] y
/// [`ErrorHttp::DescargaDemasiadoGrande`]. Si la
/// longitud anunciada no se completa, [`ErrorHttp::CuerpoCortado`]: lo ya escrito vale para
/// reanudar.
pub fn descargar(
    peticion: &Peticion,
    desde: u64,
    destino: &mut dyn Write,
    aviso: &mut dyn FnMut(Progreso),
    opciones: &Opciones,
    tope: Option<u64>,
) -> Result<Descarga, ErrorHttp> {
    let mut peticion = peticion.clone();
    if desde > 0 {
        peticion
            .cabeceras
            .push(("Range".to_string(), format!("bytes={desde}-")));
    }
    intercambio(&peticion, opciones, None, |url, cabeza, lector| {
        let (mut saltar, total) = match cabeza.estado {
            206 => {
                let rango = rango_de(&cabeza.cabeceras)?;
                if rango.inicio != Some(desde) {
                    return Err(ErrorHttp::RangoNoValido {
                        detalle: format!("se pidió desde {desde} y llegó {:?}", rango.inicio),
                    });
                }
                (0, rango.total)
            }
            200 => {
                let total = match cuerpo::marco(200, &cabeza.cabeceras)? {
                    cuerpo::Marco::Longitud(n) => Some(n),
                    cuerpo::Marco::Vacio | cuerpo::Marco::Troceado | cuerpo::Marco::HastaCierre => {
                        None
                    }
                };
                (desde, total)
            }
            416 if desde > 0 => {
                let rango = rango_de(&cabeza.cabeceras)?;
                if rango.total == Some(desde) {
                    aviso(Progreso {
                        recibidos: desde,
                        total: Some(desde),
                    });
                    return Ok(Descarga {
                        escritos: 0,
                        total: Some(desde),
                        url,
                    });
                }
                return Err(ErrorHttp::RangoNoValido {
                    detalle: format!("416 con total {:?} y {desde} bytes locales", rango.total),
                });
            }
            estado => return Err(ErrorHttp::EstadoNoExitoso { estado }),
        };
        let marco = cuerpo::marco(cabeza.estado, &cabeza.cabeceras)?;
        if let (Some(tope), Some(total)) = (tope, total) {
            if total > tope {
                return Err(ErrorHttp::DescargaDemasiadoGrande { tope });
            }
        }
        aviso(Progreso {
            recibidos: desde,
            total,
        });
        let mut escritos = 0u64;
        let mut ultimo_aviso = 0u64;
        cuerpo::leer(lector, marco, &mut |trozo| {
            let omitir = usize::try_from(saltar)
                .unwrap_or(usize::MAX)
                .min(trozo.len());
            saltar -= omitir as u64;
            let util = trozo.get(omitir..).unwrap_or(&[]);
            // Antes de escribir: el exceso no debe llegar a disco (el parcial se conserva).
            if let Some(tope) = tope {
                if (desde + escritos).saturating_add(util.len() as u64) > tope {
                    return Err(ErrorHttp::DescargaDemasiadoGrande { tope });
                }
            }
            destino.write_all(util).map_err(ErrorHttp::Destino)?;
            escritos += util.len() as u64;
            if escritos - ultimo_aviso >= AVISO_CADA {
                ultimo_aviso = escritos;
                aviso(Progreso {
                    recibidos: desde + escritos,
                    total,
                });
            }
            Ok(())
        })?;
        if saltar > 0 || total.is_some_and(|t| desde + escritos != t) {
            return Err(ErrorHttp::CuerpoCortado {
                recibidos: escritos,
            });
        }
        aviso(Progreso {
            recibidos: desde + escritos,
            total,
        });
        Ok(Descarga {
            escritos,
            total,
            url,
        })
    })
}

/// Lazo de redirecciones: abre la conexión, intercambia, sigue `Location` si toca y entrega la
/// respuesta final a `atender` con el lector listo para leer el cuerpo.
fn intercambio<T>(
    peticion: &Peticion,
    opciones: &Opciones,
    limite_total: Option<Instant>,
    atender: impl FnOnce(Url, Cabeza, &mut Lector<Conexion>) -> Result<T, ErrorHttp>,
) -> Result<T, ErrorHttp> {
    validar_cabecera("User-Agent", &opciones.agente)?;
    let mut actual = peticion.clone();
    for _ in 0..=opciones.max_redirecciones {
        let conexion =
            Conexion::abrir(&actual.url, &opciones.plazos).map_err(ErrorHttp::Conexion)?;
        let mut lector = Lector::nuevo(conexion, limite_total);
        let cabeza = intercambiar(&mut lector, &actual, &opciones.agente)?;
        match destino_de_redireccion(&cabeza, &actual.url)? {
            Some(destino) => actual = actual.redirigida(cabeza.estado, destino)?,
            None => return atender(actual.url, cabeza, &mut lector),
        }
    }
    Err(ErrorHttp::DemasiadasRedirecciones {
        tope: opciones.max_redirecciones,
    })
}

/// Escribe la petición y lee la cabeza de la respuesta sobre cualquier flujo.
fn intercambiar<F: Flujo>(
    lector: &mut Lector<F>,
    peticion: &Peticion,
    agente: &str,
) -> Result<Cabeza, ErrorHttp> {
    let longitud = peticion.cuerpo.len().to_string();
    let mut cabeceras: Vec<(&str, &str)> = vec![
        ("User-Agent", agente),
        ("Accept-Encoding", "identity"),
        ("Connection", "close"),
    ];
    if peticion.metodo == Metodo::Post {
        cabeceras.push(("Content-Length", &longitud));
    }
    cabeceras.extend(
        peticion
            .cabeceras
            .iter()
            .map(|(n, v)| (n.as_str(), v.as_str())),
    );
    let mut bytes = cabeza_de_peticion(peticion.metodo.nombre(), &peticion.url, &cabeceras);
    bytes.extend_from_slice(&peticion.cuerpo);
    let flujo = lector.flujo();
    flujo.write_all(&bytes).map_err(ErrorHttp::de_io)?;
    flujo.flush().map_err(ErrorHttp::de_io)?;
    leer_cabeza(lector)
}

/// Destino de una redirección, o `None` si la respuesta no lo es.
fn destino_de_redireccion(cabeza: &Cabeza, actual: &Url) -> Result<Option<Url>, ErrorHttp> {
    if !matches!(cabeza.estado, 301 | 302 | 303 | 307 | 308) {
        return Ok(None);
    }
    let Some(ubicacion) = cabeza.cabeceras.obtener("location") else {
        return Err(ErrorHttp::RedireccionSinDestino {
            estado: cabeza.estado,
        });
    };
    let destino = actual.unir(ubicacion)?;
    if actual.esquema().es_cifrado() && !destino.esquema().es_cifrado() {
        return Err(ErrorHttp::RedireccionInsegura {
            destino: destino.to_string(),
        });
    }
    exigir_http(&destino)?;
    Ok(Some(destino))
}

fn exigir_http(url: &Url) -> Result<(), ErrorHttp> {
    match url.esquema() {
        Esquema::Http | Esquema::Https => Ok(()),
        Esquema::Ws | Esquema::Wss => Err(ErrorHttp::EsquemaNoHttp {
            url: url.to_string(),
        }),
    }
}

/// `Content-Range: bytes A-B/T` o `bytes */T`.
struct RangoContenido {
    inicio: Option<u64>,
    total: Option<u64>,
}

fn rango_de(cabeceras: &Cabeceras) -> Result<RangoContenido, ErrorHttp> {
    let malo = |detalle: &str| ErrorHttp::RangoNoValido {
        detalle: detalle.to_string(),
    };
    let valor = cabeceras
        .obtener("content-range")
        .ok_or_else(|| malo("falta Content-Range"))?;
    let resto = valor
        .trim()
        .strip_prefix("bytes ")
        .ok_or_else(|| malo(valor))?;
    let (tramo, total) = resto.split_once('/').ok_or_else(|| malo(valor))?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse::<u64>().map_err(|_| malo(valor))?),
    };
    let inicio = match tramo.trim() {
        "*" => None,
        t => {
            let (a, b) = t.split_once('-').ok_or_else(|| malo(valor))?;
            let a = a.parse::<u64>().map_err(|_| malo(valor))?;
            let b = b.parse::<u64>().map_err(|_| malo(valor))?;
            if b < a || total.is_some_and(|t| b >= t) {
                return Err(malo(valor));
            }
            Some(a)
        }
    };
    Ok(RangoContenido { inicio, total })
}
