//! Errores de la cifra: firmas, claves, AEAD, Noise y JWT.
//!
//! Una sola familia porque se encadenan por `From` (Noise absorbe a Cifra y Aead) y comparten
//! la regla de no llevar nunca bytes de mensajes ni de claves, pues un error puede acabar en un
//! registro. Los consume el módulo `cifra` y quien verifica tokens de emisor.

use std::fmt;

/// Fallo del módulo de cifra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCifra {
    /// Un texto hexadecimal con longitud impar.
    HexLongitudImpar {
        /// Longitud impar encontrada, en caracteres.
        longitud: usize,
    },
    /// Un carácter no hexadecimal en la posición indicada (en bytes).
    HexCaracterInvalido {
        /// Posición del carácter, en bytes desde 0.
        posicion: usize,
    },
    /// El sistema operativo no pudo dar bytes aleatorios.
    Aleatorio {
        /// Texto del sistema operativo (solo para mostrar).
        detalle: String,
    },
    /// El acuerdo X25519 dio un secreto nulo: la otra parte mandó un punto de orden pequeño.
    SecretoCompartidoNulo,
    /// Base64 con una longitud imposible (sin relleno completo, o un grupo final de un símbolo).
    Base64Longitud {
        /// Longitud recibida, en caracteres.
        longitud: usize,
    },
    /// Símbolo fuera del alfabeto (o relleno fuera de sitio) en la posición indicada, en bytes.
    Base64Invalido {
        /// Posición del símbolo, en bytes desde 0.
        posicion: usize,
    },
    /// Los bits sobrantes del último símbolo no son cero: no es la codificación canónica.
    Base64NoCanonico,
    /// HKDF no puede sacar esa cantidad de bytes: 0, o más de 255 bloques del resumen (RFC 5869).
    HkdfLongitud {
        /// Bytes pedidos.
        pedida: usize,
        /// Tope admitido: 255 bloques del resumen.
        maxima: usize,
    },
}

impl fmt::Display for ErrorCifra {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorCifra::HexLongitudImpar { longitud } => {
                write!(f, "hexadecimal de longitud impar ({longitud})")
            }
            ErrorCifra::HexCaracterInvalido { posicion } => {
                write!(f, "carácter no hexadecimal en la posición {posicion}")
            }
            ErrorCifra::Aleatorio { detalle } => {
                write!(f, "el sistema no pudo dar bytes aleatorios: {detalle}")
            }
            ErrorCifra::Base64Longitud { longitud } => {
                write!(f, "base64 con una longitud imposible ({longitud})")
            }
            ErrorCifra::Base64Invalido { posicion } => {
                write!(f, "símbolo base64 inválido en la posición {posicion}")
            }
            ErrorCifra::Base64NoCanonico => {
                write!(f, "base64 no canónico (bits sobrantes distintos de cero)")
            }
            ErrorCifra::HkdfLongitud { pedida, maxima } => {
                write!(f, "HKDF no puede derivar {pedida} bytes (de 1 a {maxima})")
            }
            ErrorCifra::SecretoCompartidoNulo => write!(
                f,
                "acuerdo X25519 con un punto de orden pequeño (secreto compartido nulo)"
            ),
        }
    }
}

impl std::error::Error for ErrorCifra {}

/// Por qué una firma Ed25519 no se acepta. Las cuatro primeras causas siguen las comprobaciones
/// de OpenSSL, que es quien verifica en el bróker y en los nodos 4.x; las cuatro últimas solo las
/// da la verificación ESTRICTA (`ClavePublicaEd25519::verificar_estricta`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorFirma {
    /// La firma no mide 64 bytes.
    Longitud {
        /// Longitud recibida, en bytes.
        longitud: usize,
    },
    /// S >= L: firma maleable, rechazada como en RFC 8032 §5.1.7.
    EscalarNoCanonico,
    /// La clave pública no es un punto de la curva.
    ClavePublicaInvalida,
    /// La firma no corresponde al mensaje y a la clave.
    NoCoincide,
    /// Estricta: la clave pública es un punto, pero no en su codificación canónica.
    ClavePublicaNoCanonica,
    /// Estricta: la clave pública es de orden pequeño o no está en el subgrupo primo.
    ClavePublicaDebil,
    /// Estricta: R no es un punto o no está en su codificación canónica.
    RNoCanonico,
    /// Estricta: R es de orden pequeño.
    RDeOrdenPequeno,
}

impl fmt::Display for ErrorFirma {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorFirma::Longitud { longitud } => {
                write!(f, "la firma Ed25519 mide {longitud} bytes y no 64")
            }
            ErrorFirma::EscalarNoCanonico => write!(f, "firma Ed25519 no canónica (S >= L)"),
            ErrorFirma::ClavePublicaInvalida => {
                write!(f, "la clave pública Ed25519 no es un punto de la curva")
            }
            ErrorFirma::NoCoincide => write!(f, "la firma Ed25519 no corresponde al mensaje"),
            ErrorFirma::ClavePublicaNoCanonica => {
                write!(f, "la clave pública Ed25519 no está en forma canónica")
            }
            ErrorFirma::ClavePublicaDebil => write!(
                f,
                "la clave pública Ed25519 es de orden pequeño o está fuera del subgrupo primo"
            ),
            ErrorFirma::RNoCanonico => write!(
                f,
                "la R de la firma Ed25519 no es un punto en forma canónica"
            ),
            ErrorFirma::RDeOrdenPequeno => {
                write!(f, "la R de la firma Ed25519 es de orden pequeño")
            }
        }
    }
}

impl std::error::Error for ErrorFirma {}

/// Por qué no se acepta una clave Ed25519 serializada (DER o PEM).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorClave {
    /// El PEM no tiene exactamente la cabecera, la línea única y el pie de la forma canónica.
    PemNoCanonico,
    /// El cuerpo del PEM no es base64 canónico.
    Base64(ErrorCifra),
    /// El DER no mide lo que mide esa forma (44 bytes SPKI, 48 PKCS#8 v1).
    DerLongitud {
        /// Longitud recibida, en bytes.
        longitud: usize,
        /// Longitud que exige esa forma, en bytes.
        esperada: usize,
    },
    /// El DER no es una clave Ed25519 en la codificación fija de RFC 8410.
    DerNoEd25519,
}

impl fmt::Display for ErrorClave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorClave::PemNoCanonico => write!(f, "PEM de clave Ed25519 no canónico"),
            ErrorClave::Base64(e) => write!(f, "PEM de clave Ed25519 ilegible: {e}"),
            ErrorClave::DerLongitud { longitud, esperada } => write!(
                f,
                "DER de clave Ed25519 de {longitud} bytes (se esperaban {esperada})"
            ),
            ErrorClave::DerNoEd25519 => write!(f, "el DER no es una clave Ed25519"),
        }
    }
}

impl std::error::Error for ErrorClave {}

/// Fallo del cifrado autenticado (ChaCha20-Poly1305).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorAead {
    /// El texto pasa del tope del contador de bloques (2^32 - 1 bloques de 64 bytes).
    DemasiadoLargo {
        /// Longitud del texto, en bytes.
        longitud: usize,
    },
    /// El mensaje recibido es más corto que la etiqueta.
    Truncado {
        /// Longitud del mensaje recibido, en bytes.
        longitud: usize,
    },
    /// La etiqueta no coincide: el mensaje, los datos asociados, el nonce o la clave no son los
    /// que se autenticaron. No se descifra nada.
    EtiquetaInvalida,
}

impl fmt::Display for ErrorAead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorAead::DemasiadoLargo { longitud } => {
                write!(
                    f,
                    "texto demasiado largo para ChaCha20-Poly1305 ({longitud} bytes)"
                )
            }
            ErrorAead::Truncado { longitud } => {
                write!(
                    f,
                    "mensaje cifrado truncado ({longitud} bytes, sin etiqueta completa)"
                )
            }
            ErrorAead::EtiquetaInvalida => write!(f, "etiqueta de autenticación inválida"),
        }
    }
}

impl std::error::Error for ErrorAead {}

/// Fallo del núcleo Noise (`cifra::noise`). Ninguna variante lleva bytes del mensaje ni de las
/// claves: un error puede acabar en un registro. Tras cualquiera de ellos el apretón o el canal
/// que lo dio queda inservible y todas sus llamadas posteriores devuelven
/// [`ErrorNoise::FueraDeTurno`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorNoise {
    /// No toca esa operación: escribir cuando toca leer (o al revés), un mensaje de más,
    /// `terminar` antes del tercer mensaje, o un apretón o canal que ya falló antes.
    FueraDeTurno,
    /// El mensaje no llega ni a lo que exigen sus fichas o su etiqueta.
    MensajeCorto,
    /// El mensaje pasa de [`crate::cifra::MAX_MENSAJE_NOISE`] bytes.
    MensajeLargo,
    /// Un acuerdo X25519 dio el secreto nulo: el otro extremo mandó un punto de orden pequeño.
    SecretoNulo,
    /// La etiqueta de autenticación no coincide: mensaje alterado, fuera de orden o de otra sesión.
    Etiqueta,
    /// El contador de nonces llegó a `2^64 - 1`, valor que Noise reserva.
    NoncesAgotados,
    /// Otro fallo de una primitiva de `cifra`.
    Cifra(ErrorCifra),
}

impl fmt::Display for ErrorNoise {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorNoise::FueraDeTurno => write!(f, "operación Noise fuera de turno"),
            ErrorNoise::MensajeCorto => write!(f, "mensaje Noise demasiado corto"),
            ErrorNoise::MensajeLargo => write!(f, "mensaje Noise de más de 65535 bytes"),
            ErrorNoise::SecretoNulo => {
                write!(f, "acuerdo Noise con un punto de orden pequeño")
            }
            ErrorNoise::Etiqueta => write!(f, "etiqueta de autenticación Noise inválida"),
            ErrorNoise::NoncesAgotados => write!(f, "nonces de Noise agotados"),
            ErrorNoise::Cifra(e) => write!(f, "fallo de cifra en Noise: {e}"),
        }
    }
}

impl std::error::Error for ErrorNoise {}

/// El secreto nulo tiene variante propia porque es un ataque del otro extremo, no un fallo local.
impl From<ErrorCifra> for ErrorNoise {
    fn from(e: ErrorCifra) -> Self {
        match e {
            ErrorCifra::SecretoCompartidoNulo => ErrorNoise::SecretoNulo,
            otro => ErrorNoise::Cifra(otro),
        }
    }
}

/// Un cifrado sin etiqueta completa es un mensaje corto; uno más largo que el tope del AEAD no
/// puede darse por debajo de [`crate::cifra::MAX_MENSAJE_NOISE`], pero se trata como largo.
impl From<ErrorAead> for ErrorNoise {
    fn from(e: ErrorAead) -> Self {
        match e {
            ErrorAead::EtiquetaInvalida => ErrorNoise::Etiqueta,
            ErrorAead::Truncado { .. } => ErrorNoise::MensajeCorto,
            ErrorAead::DemasiadoLargo { .. } => ErrorNoise::MensajeLargo,
        }
    }
}

/// Por qué no se acepta un JWT o un JWKS. Se distinguen las causas que el llamador trata distinto:
/// un `kid` desconocido puede pedir un JWKS fresco (rotación de clave del emisor); el resto no.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorJwt {
    /// El token pasa del tope ([`crate::cifra::LIMITE_JWT`]); se rechaza antes de decodificar.
    DemasiadoLargo {
        /// Longitud del token recibido, en bytes.
        longitud: usize,
        /// Tope admitido, en bytes.
        maximo: usize,
    },
    /// No tiene exactamente tres partes separadas por punto.
    Partes {
        /// Partes encontradas (se exigen tres).
        partes: usize,
    },
    /// Una parte (`cabecera`, `reclamaciones` o `firma`) no es `base64url` canónico sin relleno.
    Base64 {
        /// Parte afectada: `cabecera`, `reclamaciones` o `firma`.
        parte: &'static str,
        /// Fallo de la decodificación base64url.
        error: ErrorCifra,
    },
    /// La cabecera o las reclamaciones no son un objeto JSON en UTF-8 válido.
    NoEsObjetoJson {
        /// Parte afectada: `cabecera` o `reclamaciones`.
        parte: &'static str,
    },
    /// `alg` no es exactamente `EdDSA` (ausente, `none`, otro algoritmo o no texto).
    AlgNoPermitido,
    /// La cabecera declara extensiones críticas (`crit`): no se soporta ninguna.
    ExtensionCritica,
    /// La cabecera no trae `kid` de texto.
    SinKid,
    /// Ninguna clave del JWKS sirve para ese `kid`.
    KidDesconocido {
        /// `kid` pedido.
        kid: String,
    },
    /// Varias claves del JWKS sirven para ese `kid`: no se elige por azar.
    KidAmbiguo {
        /// `kid` pedido.
        kid: String,
    },
    /// La clave de ese `kid` no es una pública Ed25519 válida (material mal codificado, privada).
    ClaveInvalida {
        /// `kid` de la clave rechazada.
        kid: String,
    },
    /// La firma no se acepta.
    Firma(ErrorFirma),
    /// El JWKS no es un objeto con una lista `keys` de objetos.
    JwksInvalido,
}

impl fmt::Display for ErrorJwt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorJwt::DemasiadoLargo { longitud, maximo } => {
                write!(f, "JWT de {longitud} bytes (máximo {maximo})")
            }
            ErrorJwt::Partes { partes } => write!(f, "JWT con {partes} partes en vez de 3"),
            ErrorJwt::Base64 { parte, error } => write!(f, "JWT: {parte} mal codificada ({error})"),
            ErrorJwt::NoEsObjetoJson { parte } => write!(f, "JWT: {parte} no es un objeto JSON"),
            ErrorJwt::AlgNoPermitido => write!(f, "JWT: algoritmo no permitido (solo EdDSA)"),
            ErrorJwt::ExtensionCritica => write!(f, "JWT: extensiones críticas no soportadas"),
            ErrorJwt::SinKid => write!(f, "JWT sin kid"),
            ErrorJwt::KidDesconocido { kid } => write!(f, "JWT con kid desconocido: {kid}"),
            ErrorJwt::KidAmbiguo { kid } => write!(f, "JWKS con varias claves para el kid {kid}"),
            ErrorJwt::ClaveInvalida { kid } => {
                write!(f, "JWKS con clave inválida para el kid {kid}")
            }
            ErrorJwt::Firma(e) => write!(f, "JWT con firma inválida: {e}"),
            ErrorJwt::JwksInvalido => write!(f, "JWKS mal formado"),
        }
    }
}

impl std::error::Error for ErrorJwt {}
