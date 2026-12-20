//! URL de red: el ÚNICO sitio que parte una dirección `http(s)://` o `ws(s)://` en esquema, nombre,
//! puerto y ruta, y que resuelve una referencia relativa (`Location` de una redirección).
//!
//! Alcance a propósito estrecho: solo los cuatro esquemas que usa el motor; sin usuario ni
//! contraseña en la URL (se rechazan: no deben viajar credenciales en la dirección), sin nombres
//! internacionalizados (un nombre no ASCII se rechaza; no hay punycode) y con la ruta en ASCII
//! visible tal cual la escribe quien llama (los clientes codifican sus segmentos). El fragmento
//! (`#...`) se descarta: no viaja nunca al servidor.
//!
//! También es el dueño de CODIFICAR un componente con `%` ([`codificar_componente`]): una sola regla
//! para el segmento de una ruta, el identificador de un nodo y la carpeta de un fragmento.
//!
//! Puerta pública: [`Url`], [`Esquema`], [`ErrorUrl`], [`codificar_componente`].

use std::fmt;

/// Esquema de una URL de red. Decide el puerto por defecto y si la conexión va cifrada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Esquema {
    /// `http://` (TCP llano).
    Http,
    /// `https://` (TLS del sistema).
    Https,
    /// `ws://` (WebSocket sobre TCP llano).
    Ws,
    /// `wss://` (WebSocket sobre TLS del sistema).
    Wss,
}

impl Esquema {
    /// Nombre del esquema en minúsculas, sin `://`.
    pub fn nombre(self) -> &'static str {
        match self {
            Esquema::Http => "http",
            Esquema::Https => "https",
            Esquema::Ws => "ws",
            Esquema::Wss => "wss",
        }
    }

    /// Puerto por defecto del esquema.
    pub fn puerto_por_defecto(self) -> u16 {
        match self {
            Esquema::Http | Esquema::Ws => 80,
            Esquema::Https | Esquema::Wss => 443,
        }
    }

    /// ¿La conexión de este esquema va cifrada con TLS?
    pub fn es_cifrado(self) -> bool {
        match self {
            Esquema::Http | Esquema::Ws => false,
            Esquema::Https | Esquema::Wss => true,
        }
    }

    fn desde_texto(texto: &str) -> Option<Esquema> {
        match texto.to_ascii_lowercase().as_str() {
            "http" => Some(Esquema::Http),
            "https" => Some(Esquema::Https),
            "ws" => Some(Esquema::Ws),
            "wss" => Some(Esquema::Wss),
            _ => None,
        }
    }
}

/// Por qué no se pudo leer una URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorUrl {
    /// Falta `esquema://` o el esquema no es `http`, `https`, `ws` ni `wss`.
    EsquemaNoSoportado {
        /// El texto que se leyó como esquema (vacío si no había).
        esquema: String,
    },
    /// La URL lleva `usuario@` o `usuario:clave@`: no se admite.
    ConCredenciales,
    /// El nombre del servidor está vacío, no es ASCII o lleva caracteres no válidos.
    NombreInvalido {
        /// El nombre tal cual llegó.
        nombre: String,
    },
    /// El puerto no es un número entre 1 y 65535.
    PuertoInvalido {
        /// El texto del puerto.
        puerto: String,
    },
    /// La ruta lleva espacios, caracteres de control o no ASCII.
    RutaInvalida,
}

impl fmt::Display for ErrorUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorUrl::EsquemaNoSoportado { esquema } => {
                write!(f, "esquema de URL no soportado: «{esquema}»")
            }
            ErrorUrl::ConCredenciales => write!(f, "la URL no puede llevar usuario ni contraseña"),
            ErrorUrl::NombreInvalido { nombre } => {
                write!(f, "nombre de servidor no válido en la URL: «{nombre}»")
            }
            ErrorUrl::PuertoInvalido { puerto } => {
                write!(f, "puerto no válido en la URL: «{puerto}»")
            }
            ErrorUrl::RutaInvalida => write!(
                f,
                "la ruta de la URL lleva espacios, controles o caracteres no ASCII"
            ),
        }
    }
}

impl std::error::Error for ErrorUrl {}

/// URL de red ya validada. Invariante: el nombre está en minúsculas y no vacío, el puerto es
/// distinto de cero y la ruta empieza por `/` y solo lleva ASCII visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    esquema: Esquema,
    nombre: String,
    puerto: u16,
    ruta: String,
}

impl Url {
    /// Lee una URL absoluta.
    ///
    /// # Errors
    ///
    /// [`ErrorUrl`] si el esquema no es de red, lleva credenciales, el nombre, el puerto o la
    /// ruta no son válidos.
    pub fn leer(texto: &str) -> Result<Url, ErrorUrl> {
        let texto = texto.trim();
        let Some((esquema, resto)) = texto.split_once("://") else {
            return Err(ErrorUrl::EsquemaNoSoportado {
                esquema: String::new(),
            });
        };
        let esquema =
            Esquema::desde_texto(esquema).ok_or_else(|| ErrorUrl::EsquemaNoSoportado {
                esquema: esquema.to_string(),
            })?;
        let fin_autoridad = resto.find(['/', '?', '#']).unwrap_or(resto.len());
        let (autoridad, cola) = resto.split_at(fin_autoridad);
        let (nombre, puerto) = partir_autoridad(autoridad, esquema)?;
        let ruta = normalizar_ruta(cola)?;
        Ok(Url {
            esquema,
            nombre,
            puerto,
            ruta,
        })
    }

    /// Resuelve `referencia` (el valor de una cabecera `Location`) contra esta URL, según el
    /// RFC 3986 §5.2: absoluta, sin esquema (`//nombre/...`), ruta absoluta (`/...`), solo
    /// consulta (`?...`) o ruta relativa (con `.` y `..` resueltos).
    ///
    /// # Errors
    ///
    /// [`ErrorUrl`] si la referencia resultante no es una URL válida.
    pub fn unir(&self, referencia: &str) -> Result<Url, ErrorUrl> {
        let referencia = referencia.trim();
        if tiene_esquema(referencia) {
            return Url::leer(referencia);
        }
        if let Some(sin_esquema) = referencia.strip_prefix("//") {
            return Url::leer(&format!("{}://{sin_esquema}", self.esquema.nombre()));
        }
        let referencia = referencia.split('#').next().unwrap_or("");
        let ruta = if referencia.is_empty() {
            self.ruta.clone()
        } else if referencia.starts_with('/') {
            quitar_puntos(referencia)
        } else if referencia.starts_with('?') {
            format!("{}{referencia}", self.solo_ruta())
        } else {
            let base = self.solo_ruta();
            let directorio = &base[..base.rfind('/').map_or(0, |i| i + 1)];
            quitar_puntos(&format!("{directorio}{referencia}"))
        };
        Ok(Url {
            esquema: self.esquema,
            nombre: self.nombre.clone(),
            puerto: self.puerto,
            ruta: normalizar_ruta(&ruta)?,
        })
    }

    /// Esquema de la URL.
    pub fn esquema(&self) -> Esquema {
        self.esquema
    }

    /// Nombre del servidor en minúsculas (una dirección IPv6 va SIN corchetes).
    pub fn nombre(&self) -> &str {
        &self.nombre
    }

    /// Puerto efectivo (el explícito o el del esquema).
    pub fn puerto(&self) -> u16 {
        self.puerto
    }

    /// Ruta con la consulta (`/a/b?c=d`), lista para la línea de petición HTTP.
    pub fn ruta(&self) -> &str {
        &self.ruta
    }

    /// Valor de la cabecera `Host`: el nombre (IPv6 entre corchetes) y el puerto solo si no es el
    /// del esquema.
    pub fn cabecera_host(&self) -> String {
        let nombre = if self.nombre.contains(':') {
            format!("[{}]", self.nombre)
        } else {
            self.nombre.clone()
        };
        if self.puerto == self.esquema.puerto_por_defecto() {
            nombre
        } else {
            format!("{nombre}:{}", self.puerto)
        }
    }

    /// ¿Mismo origen (esquema, nombre y puerto)? Al cambiar de origen en una redirección se
    /// retiran las cabeceras con credenciales.
    pub fn mismo_origen(&self, otra: &Url) -> bool {
        self.esquema == otra.esquema && self.nombre == otra.nombre && self.puerto == otra.puerto
    }

    /// ¿Apunta a la propia máquina (`localhost`, `127.0.0.0/8` o `::1`)? Lo usa quien decide si
    /// admite un transporte sin cifrar (solo en bucle local).
    pub fn es_bucle_local(&self) -> bool {
        if self.nombre == "localhost" {
            return true;
        }
        self.nombre
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
    }

    fn solo_ruta(&self) -> &str {
        self.ruta.split('?').next().unwrap_or("/")
    }
}

/// `encodeURIComponent`: deja tal cual las letras y cifras ASCII y `-_.!~*'()`, y el resto va en
/// `%XX` (mayúsculas) de sus bytes UTF-8. Un solo dueño porque lo leen con `decodeURIComponent` el
/// panel web y los servidores: si dos copias divergieran en un byte, una ruta con caracteres raros
/// dejaría de coincidir en un lado y no en el otro.
pub fn codificar_componente(texto: &str) -> String {
    let mut fuera = String::with_capacity(texto.len());
    for b in texto.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            fuera.push(char::from(b));
        } else {
            fuera.push_str(&format!("%{b:02X}"));
        }
    }
    fuera
}

impl fmt::Display for Url {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}://{}{}",
            self.esquema.nombre(),
            self.cabecera_host(),
            self.ruta
        )
    }
}

/// ¿Empieza por `esquema:` (RFC 3986 §3.1: letra y luego letras, dígitos, `+`, `-` o `.`)? Así
/// `?siguiente=http://x` no se toma por absoluta.
fn tiene_esquema(referencia: &str) -> bool {
    let Some((esquema, _)) = referencia.split_once(':') else {
        return false;
    };
    esquema
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_alphabetic())
        && esquema
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn partir_autoridad(autoridad: &str, esquema: Esquema) -> Result<(String, u16), ErrorUrl> {
    if autoridad.contains('@') {
        return Err(ErrorUrl::ConCredenciales);
    }
    let (nombre, puerto) = if let Some(resto) = autoridad.strip_prefix('[') {
        let Some((ip6, tras)) = resto.split_once(']') else {
            return Err(ErrorUrl::NombreInvalido {
                nombre: autoridad.to_string(),
            });
        };
        if ip6.parse::<std::net::Ipv6Addr>().is_err() {
            return Err(ErrorUrl::NombreInvalido {
                nombre: autoridad.to_string(),
            });
        }
        let puerto = match tras {
            "" => None,
            otro => Some(
                otro.strip_prefix(':')
                    .ok_or_else(|| ErrorUrl::NombreInvalido {
                        nombre: autoridad.to_string(),
                    })?,
            ),
        };
        (ip6.to_ascii_lowercase(), puerto)
    } else {
        match autoridad.rsplit_once(':') {
            Some((nombre, puerto)) => (nombre.to_ascii_lowercase(), Some(puerto)),
            None => (autoridad.to_ascii_lowercase(), None),
        }
    };
    let es_ip6 = nombre.contains(':');
    let valido = !nombre.is_empty()
        && (es_ip6
            || nombre
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_'));
    if !valido {
        return Err(ErrorUrl::NombreInvalido {
            nombre: nombre.to_string(),
        });
    }
    let puerto = match puerto {
        None | Some("") => esquema.puerto_por_defecto(),
        Some(texto) => match texto.parse::<u16>() {
            Ok(p) if p != 0 && texto.bytes().all(|b| b.is_ascii_digit()) => p,
            Ok(_) | Err(_) => {
                return Err(ErrorUrl::PuertoInvalido {
                    puerto: texto.to_string(),
                })
            }
        },
    };
    Ok((nombre, puerto))
}

/// Ruta lista para la línea de petición: sin fragmento, con `/` inicial y solo ASCII visible.
fn normalizar_ruta(cola: &str) -> Result<String, ErrorUrl> {
    let sin_fragmento = cola.split('#').next().unwrap_or("");
    if !sin_fragmento.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(ErrorUrl::RutaInvalida);
    }
    Ok(if sin_fragmento.is_empty() {
        "/".to_string()
    } else if sin_fragmento.starts_with('?') {
        format!("/{sin_fragmento}")
    } else {
        sin_fragmento.to_string()
    })
}

/// Quita los segmentos `.` y `..` de una ruta absoluta (RFC 3986 §5.2.4), conservando la consulta.
fn quitar_puntos(ruta_y_consulta: &str) -> String {
    let (ruta, consulta) = match ruta_y_consulta.split_once('?') {
        Some((r, c)) => (r, Some(c)),
        None => (ruta_y_consulta, None),
    };
    let mut salida: Vec<&str> = Vec::new();
    let segmentos: Vec<&str> = ruta.split('/').skip(1).collect();
    let ultimo = segmentos.len().saturating_sub(1);
    for (i, segmento) in segmentos.iter().enumerate() {
        match *segmento {
            "." => {
                if i == ultimo {
                    salida.push("");
                }
            }
            ".." => {
                salida.pop();
                if i == ultimo {
                    salida.push("");
                }
            }
            otro => salida.push(otro),
        }
    }
    let mut resultado = format!("/{}", salida.join("/"));
    if let Some(c) = consulta {
        resultado.push('?');
        resultado.push_str(c);
    }
    resultado
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn codifica_como_encode_uri_component() {
        assert_eq!(codificar_componente("nodo-1_a.b~c"), "nodo-1_a.b~c");
        assert_eq!(codificar_componente("a/b c?d"), "a%2Fb%20c%3Fd");
        assert_eq!(codificar_componente("ñ"), "%C3%B1");
        assert_eq!(codificar_componente("!*'()"), "!*'()");
        assert_eq!(codificar_componente("a&b#c%"), "a%26b%23c%25");
    }

    #[test]
    fn lee_las_formas_habituales() {
        let u = Url::leer("https://Panel.Ejemplo.test/api/v1/jwks?x=1#frag").unwrap();
        assert_eq!(u.esquema(), Esquema::Https);
        assert_eq!(u.nombre(), "panel.ejemplo.test");
        assert_eq!(u.puerto(), 443);
        assert_eq!(u.ruta(), "/api/v1/jwks?x=1");
        assert_eq!(u.cabecera_host(), "panel.ejemplo.test");
        assert_eq!(u.to_string(), "https://panel.ejemplo.test/api/v1/jwks?x=1");

        let u = Url::leer("ws://127.0.0.1:8787").unwrap();
        assert_eq!((u.puerto(), u.ruta()), (8787, "/"));
        assert_eq!(u.cabecera_host(), "127.0.0.1:8787");
        assert!(u.es_bucle_local());

        let u = Url::leer("wss://[::1]:9000?q").unwrap();
        assert_eq!((u.nombre(), u.puerto(), u.ruta()), ("::1", 9000, "/?q"));
        assert_eq!(u.cabecera_host(), "[::1]:9000");
        assert!(u.es_bucle_local());

        assert!(Url::leer("http://localhost:80/").unwrap().es_bucle_local());
        assert_eq!(
            Url::leer("http://localhost:80/").unwrap().cabecera_host(),
            "localhost"
        );
    }

    #[test]
    fn rechaza_lo_que_no_es_de_red_o_es_peligroso() {
        assert!(matches!(
            Url::leer("ftp://x/"),
            Err(ErrorUrl::EsquemaNoSoportado { .. })
        ));
        assert!(matches!(
            Url::leer("ejemplo.test/x"),
            Err(ErrorUrl::EsquemaNoSoportado { .. })
        ));
        assert_eq!(
            Url::leer("https://usuario:clave@x.test/"),
            Err(ErrorUrl::ConCredenciales)
        );
        assert!(matches!(
            Url::leer("https://:443/"),
            Err(ErrorUrl::NombreInvalido { .. })
        ));
        assert!(matches!(
            Url::leer("https://ejémplo.test/"),
            Err(ErrorUrl::NombreInvalido { .. })
        ));
        assert!(matches!(
            Url::leer("https://x.test:0/"),
            Err(ErrorUrl::PuertoInvalido { .. })
        ));
        assert!(matches!(
            Url::leer("https://x.test:+80/"),
            Err(ErrorUrl::PuertoInvalido { .. })
        ));
        assert!(matches!(
            Url::leer("https://x.test:70000/"),
            Err(ErrorUrl::PuertoInvalido { .. })
        ));
        assert_eq!(Url::leer("https://x.test/a b"), Err(ErrorUrl::RutaInvalida));
        assert_eq!(
            Url::leer("https://x.test/a\r\nInyectada: 1"),
            Err(ErrorUrl::RutaInvalida)
        );
        assert!(matches!(
            Url::leer("https://[zz]/"),
            Err(ErrorUrl::NombreInvalido { .. })
        ));
    }

    #[test]
    fn une_referencias_del_rfc_3986() {
        let base = Url::leer("http://a.test/b/c/d;p?q").unwrap();
        let casos = [
            ("g", "http://a.test/b/c/g"),
            ("./g", "http://a.test/b/c/g"),
            ("g/", "http://a.test/b/c/g/"),
            ("/g", "http://a.test/g"),
            ("//g.test/x", "http://g.test/x"),
            ("?y", "http://a.test/b/c/d;p?y"),
            ("g?y", "http://a.test/b/c/g?y"),
            ("#s", "http://a.test/b/c/d;p?q"),
            ("..", "http://a.test/b/"),
            ("../g", "http://a.test/b/g"),
            ("../..", "http://a.test/"),
            ("../../g", "http://a.test/g"),
            ("../../../g", "http://a.test/g"),
            ("https://otro.test:8443/z", "https://otro.test:8443/z"),
            (
                "?siguiente=http://x",
                "http://a.test/b/c/d;p?siguiente=http://x",
            ),
        ];
        for (referencia, esperado) in casos {
            assert_eq!(
                base.unir(referencia).unwrap().to_string(),
                esperado,
                "{referencia}"
            );
        }
    }

    #[test]
    fn mismo_origen() {
        let a = Url::leer("https://a.test/x").unwrap();
        assert!(a.mismo_origen(&Url::leer("https://a.test:443/y").unwrap()));
        assert!(!a.mismo_origen(&Url::leer("http://a.test/x").unwrap()));
        assert!(!a.mismo_origen(&Url::leer("https://b.test/x").unwrap()));
        assert!(!a.mismo_origen(&Url::leer("https://a.test:8443/x").unwrap()));
    }
}
