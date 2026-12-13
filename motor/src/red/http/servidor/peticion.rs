//! Petición HTTP/1.1 entrante: análisis de la línea de petición, las cabeceras y el cuerpo con
//! `Content-Length`, y las reglas de URL (normalización de la ruta y consulta) que el enrutador
//! necesita. Reutiliza el analizador de cabeceras del cliente (`cabeza`): la sintaxis de HTTP/1.1
//! tiene UN dueño.
//!
//! Todo lo que llega del socket es hostil: cada lectura lleva tope y plazo, y nada aquí entra en
//! pánico ni espera sin cota.

use std::io;

use super::super::cabeza::{leer_cabecera, leer_linea, Cabeceras, ErrorLongitud};
use super::super::ErrorHttp;
use super::error::ErrorPeticion;
use crate::red::flujo::Flujo;
use crate::red::lector::Lector;

/// Método de la petición. Los que el producto no usa se conservan con su nombre para que el 404
/// pueda citarlos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetodoHttp {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
    /// `PUT`.
    Put,
    /// `OPTIONS`.
    Options,
    /// Cualquier otro (`HEAD`, `DELETE`...), tal cual llegó.
    Otro(String),
}

impl MetodoHttp {
    /// El nombre en el cable.
    pub fn nombre(&self) -> &str {
        match self {
            MetodoHttp::Get => "GET",
            MetodoHttp::Post => "POST",
            MetodoHttp::Put => "PUT",
            MetodoHttp::Options => "OPTIONS",
            MetodoHttp::Otro(n) => n,
        }
    }

    fn desde(nombre: &str) -> MetodoHttp {
        match nombre {
            "GET" => MetodoHttp::Get,
            "POST" => MetodoHttp::Post,
            "PUT" => MetodoHttp::Put,
            "OPTIONS" => MetodoHttp::Options,
            otro => MetodoHttp::Otro(otro.to_string()),
        }
    }
}

/// Parámetros de la consulta (`?a=1&b=2`) con la decodificación de `URLSearchParams`: `+` es un
/// espacio y `%XX` se decodifica (una secuencia inválida se deja tal cual).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Consulta(Vec<(String, String)>);

impl Consulta {
    /// Analiza el texto de la consulta (sin el `?`).
    pub fn analizar(texto: &str) -> Consulta {
        let pares = texto
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (n, v) = p.split_once('=').unwrap_or((p, ""));
                (decodificar_formulario(n), decodificar_formulario(v))
            })
            .collect();
        Consulta(pares)
    }

    /// Valor del primer parámetro `nombre` (`searchParams.get`).
    pub fn obtener(&self, nombre: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| n == nombre)
            .map(|(_, v)| v.as_str())
    }
}

/// Una petición ya analizada y acotada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeticionHttp {
    /// Método.
    pub metodo: MetodoHttp,
    /// Ruta NORMALIZADA como lo hace una URL (`..` y `.` resueltos antes de enrutar).
    pub ruta: String,
    /// Parámetros de la consulta.
    pub consulta: Consulta,
    /// Cabeceras.
    pub cabeceras: Cabeceras,
    /// Cuerpo (vacío si no hubo).
    pub cuerpo: Vec<u8>,
    /// ¿Debe mantenerse viva la conexión tras responder?
    pub persistente: bool,
}

#[cfg(test)]
impl PeticionHttp {
    /// Petición armada a mano para las pruebas de quien enruta (sin pasar por el socket). `ruta`
    /// se da ya normalizada y sin consulta.
    pub fn de_prueba(metodo: MetodoHttp, ruta: &str, cabeceras: &[(&str, &str)]) -> PeticionHttp {
        PeticionHttp {
            metodo,
            ruta: ruta.to_string(),
            consulta: Consulta::analizar(""),
            cabeceras: Cabeceras(
                cabeceras
                    .iter()
                    .map(|(n, v)| (n.to_string(), v.to_string()))
                    .collect(),
            ),
            cuerpo: Vec::new(),
            persistente: true,
        }
    }
}

/// Topes de lo que se acepta de una petición.
#[derive(Debug, Clone, Copy)]
pub struct LimitesPeticion {
    /// Bytes de la línea de petición.
    pub linea: usize,
    /// Bytes de todas las cabeceras juntas.
    pub bytes_cabeceras: usize,
    /// Cantidad de cabeceras.
    pub max_cabeceras: usize,
    /// Bytes del cuerpo.
    pub cuerpo: usize,
}

impl Default for LimitesPeticion {
    /// El panel manda JSON de unos cientos de bytes: 1 MiB de cuerpo es holgado y acota la
    /// memoria que un cliente hostil puede hacer reservar.
    fn default() -> Self {
        LimitesPeticion {
            linea: 8 * 1024,
            bytes_cabeceras: 32 * 1024,
            max_cabeceras: 100,
            cuerpo: 1024 * 1024,
        }
    }
}

/// En qué parte de la cabeza se produjo un fallo de lectura.
#[derive(Clone, Copy)]
enum Fase {
    Linea,
    Cabeceras,
}

/// Lee UNA petición entera del lector. El llamante fija antes el plazo total del lector.
///
/// # Errors
///
/// [`ErrorPeticion`]: `Cerrada` si el cliente cerró limpiamente antes de empezar; el resto según
/// el fallo (ver el tipo).
pub(crate) fn leer_peticion<F: Flujo>(
    lector: &mut Lector<F>,
    limites: &LimitesPeticion,
) -> Result<PeticionHttp, ErrorPeticion> {
    // Sin esto, un cierre limpio entre dos peticiones se confundiría con una petición cortada.
    if lector.pendiente().is_empty() {
        match lector.rellenar() {
            Ok(0) => return Err(ErrorPeticion::Cerrada),
            Ok(_) => {}
            Err(e) => return Err(de_io(e)),
        }
    }
    let linea = leer_linea(lector, limites.linea).map_err(|e| de_lectura(e, Fase::Linea))?;
    // `leer_linea` solo corta si aún no ha visto el salto de línea: con la petición entera ya en
    // el búfer, el tope se comprueba aquí.
    if linea.len() > limites.linea {
        return Err(ErrorPeticion::UriDemasiadoLarga);
    }
    let (metodo, objetivo, version_11) = analizar_linea(&linea)?;
    let mut restante = limites.bytes_cabeceras;
    let mut pares = Vec::new();
    // Cota: cada vuelta consume una línea de las cabeceras o sale; los topes de bytes y de
    // cantidad la cortan.
    loop {
        let l = leer_linea(lector, restante).map_err(|e| de_lectura(e, Fase::Cabeceras))?;
        restante = restante
            .checked_sub(l.len() + 2)
            .ok_or(ErrorPeticion::CabecerasDemasiadoGrandes)?;
        if l.is_empty() {
            break;
        }
        if pares.len() >= limites.max_cabeceras {
            return Err(ErrorPeticion::CabecerasDemasiadoGrandes);
        }
        pares.push(leer_cabecera(&l).map_err(|_| ErrorPeticion::Malformada("cabecera no válida"))?);
    }
    let cabeceras = Cabeceras(pares);
    if version_11 && cabeceras.todas("host").count() != 1 {
        return Err(ErrorPeticion::Malformada("falta Host o está repetido"));
    }
    let longitud = longitud_del_cuerpo(&cabeceras, limites.cuerpo)?;
    let cuerpo = leer_cuerpo(lector, longitud)?;
    let (ruta_cruda, consulta_cruda) = objetivo.split_once('?').unwrap_or((objetivo.as_str(), ""));
    // `Connection` es una lista de fichas: se busca `close` entre ellas.
    let pide_cierre = cabeceras
        .todas("connection")
        .flat_map(|v| v.split(','))
        .any(|t| t.trim().eq_ignore_ascii_case("close"));
    Ok(PeticionHttp {
        metodo: MetodoHttp::desde(&metodo),
        ruta: normalizar_ruta(ruta_cruda),
        consulta: Consulta::analizar(consulta_cruda),
        cabeceras,
        cuerpo,
        persistente: version_11 && !pide_cierre,
    })
}

/// `METODO SP objetivo SP HTTP/1.x`. Devuelve método, objetivo y si es 1.1.
fn analizar_linea(linea: &[u8]) -> Result<(String, String, bool), ErrorPeticion> {
    let texto = std::str::from_utf8(linea)
        .map_err(|_| ErrorPeticion::Malformada("línea de petición no UTF-8"))?;
    let partes: Vec<&str> = texto.split(' ').collect();
    let [metodo, objetivo, version] = partes.as_slice() else {
        return Err(ErrorPeticion::Malformada("línea de petición"));
    };
    let es_ficha = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    if metodo.is_empty() || metodo.len() > 32 || !metodo.bytes().all(es_ficha) {
        return Err(ErrorPeticion::Malformada("método"));
    }
    // Solo forma de origen: `/ruta?consulta`. Sin controles ni espacios (el `split` ya quitó estos).
    if !objetivo.starts_with('/') || objetivo.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(ErrorPeticion::Malformada("objetivo de la petición"));
    }
    let version_11 = match *version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        _ => return Err(ErrorPeticion::VersionNoSoportada),
    };
    Ok((metodo.to_string(), objetivo.to_string(), version_11))
}

/// `Content-Length` (único, en dígitos y dentro del tope), o 0 si no hay. `Transfer-Encoding` se
/// rechaza: con los dos a la vez es el vector clásico del contrabando de peticiones.
fn longitud_del_cuerpo(cabeceras: &Cabeceras, tope: usize) -> Result<usize, ErrorPeticion> {
    if cabeceras.obtener("transfer-encoding").is_some() {
        return Err(ErrorPeticion::CodificacionNoSoportada);
    }
    // La regla de la longitud única es de `Cabeceras` (la misma que aplica el cliente).
    match cabeceras.longitud_unica() {
        Ok(None) => Ok(0),
        // Un número que no cabe en `usize` también pasa del tope.
        Ok(Some(n)) => usize::try_from(n)
            .ok()
            .filter(|n| *n <= tope)
            .ok_or(ErrorPeticion::CuerpoDemasiadoGrande { tope }),
        Err(ErrorLongitud::Contradictoria) => {
            Err(ErrorPeticion::Malformada("Content-Length contradictorio"))
        }
        Err(ErrorLongitud::NoValida(_)) => {
            Err(ErrorPeticion::Malformada("Content-Length no válido"))
        }
        Err(ErrorLongitud::FueraDeRango(_)) => Err(ErrorPeticion::CuerpoDemasiadoGrande { tope }),
    }
}

/// Lee exactamente `n` bytes del cuerpo.
fn leer_cuerpo<F: Flujo>(lector: &mut Lector<F>, n: usize) -> Result<Vec<u8>, ErrorPeticion> {
    let mut cuerpo = Vec::with_capacity(n.min(64 * 1024));
    // Cota: cada vuelta copia al menos un byte o lee; el fin del flujo y el plazo la cortan.
    while cuerpo.len() < n {
        if lector.pendiente().is_empty() {
            match lector.rellenar() {
                Ok(0) => return Err(ErrorPeticion::Interrumpida),
                Ok(_) => {}
                Err(e) => return Err(de_io(e)),
            }
        }
        let pendiente = lector.pendiente();
        let k = pendiente.len().min(n - cuerpo.len());
        cuerpo.extend_from_slice(pendiente.get(..k).unwrap_or(&[]));
        lector.consumir(k);
    }
    Ok(cuerpo)
}

fn de_io(e: io::Error) -> ErrorPeticion {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ErrorPeticion::PlazoVencido,
        _ => ErrorPeticion::Io(e),
    }
}

/// Traduce un fallo del analizador de líneas del cliente al de la petición.
fn de_lectura(e: ErrorHttp, fase: Fase) -> ErrorPeticion {
    match e {
        ErrorHttp::CabezaDemasiadoGrande => match fase {
            Fase::Linea => ErrorPeticion::UriDemasiadoLarga,
            Fase::Cabeceras => ErrorPeticion::CabecerasDemasiadoGrandes,
        },
        ErrorHttp::PlazoVencido => ErrorPeticion::PlazoVencido,
        ErrorHttp::Io(e) => ErrorPeticion::Io(e),
        // El fin del flujo a mitad de la cabeza llega con este nombre.
        ErrorHttp::RespuestaMalFormada { .. } | ErrorHttp::CuerpoCortado { .. } => {
            ErrorPeticion::Interrumpida
        }
        ErrorHttp::Url(_)
        | ErrorHttp::EsquemaNoHttp { .. }
        | ErrorHttp::Conexion(_)
        | ErrorHttp::CabeceraNoValida { .. }
        | ErrorHttp::CabeceraReservada { .. }
        | ErrorHttp::CuerpoAmbiguo
        | ErrorHttp::CodificacionNoSoportada { .. }
        | ErrorHttp::RespuestaDemasiadoGrande { .. }
        | ErrorHttp::DescargaDemasiadoGrande { .. }
        | ErrorHttp::DemasiadasRedirecciones { .. }
        | ErrorHttp::RedireccionInsegura { .. }
        | ErrorHttp::RedireccionConCuerpoAOtroOrigen { .. }
        | ErrorHttp::RedireccionSinDestino { .. }
        | ErrorHttp::EstadoNoExitoso { .. }
        | ErrorHttp::RangoNoValido { .. }
        | ErrorHttp::Destino(_) => ErrorPeticion::Malformada("lectura de la cabeza"),
    }
}

/// Normaliza la ruta como el analizador de URL de WHATWG (el que usa `new URL(...).pathname`):
/// `\` cuenta como `/`, los segmentos `.` y `..` (también como `%2e`) se resuelven sin salir de la
/// raíz y, si el último segmento era `.` o `..`, la ruta acaba en `/`.
///
/// Por qué aquí y antes de enrutar: así `/panel/../../x` llega al enrutador como `/x` (404 del
/// enrutador) y la guarda de la tabla estática solo ve nombres ya resueltos.
pub fn normalizar_ruta(cruda: &str) -> String {
    let t = cruda.replace('\\', "/");
    let partes: Vec<&str> = t.split('/').collect();
    let n = partes.len();
    let mut segmentos: Vec<&str> = Vec::new();
    for (i, p) in partes.iter().enumerate().skip(1) {
        let ultimo = i + 1 == n;
        match clase_de_segmento(p) {
            ClaseSegmento::DosPuntos => {
                segmentos.pop();
                if ultimo {
                    segmentos.push("");
                }
            }
            ClaseSegmento::UnPunto => {
                if ultimo {
                    segmentos.push("");
                }
            }
            ClaseSegmento::Normal => segmentos.push(p),
        }
    }
    format!("/{}", segmentos.join("/"))
}

enum ClaseSegmento {
    DosPuntos,
    UnPunto,
    Normal,
}

fn clase_de_segmento(p: &str) -> ClaseSegmento {
    match p.to_ascii_lowercase().as_str() {
        ".." | ".%2e" | "%2e." | "%2e%2e" => ClaseSegmento::DosPuntos,
        "." | "%2e" => ClaseSegmento::UnPunto,
        _ => ClaseSegmento::Normal,
    }
}

/// Decodifica `%XX` a bytes. En modo estricto (`decodeURIComponent`) una secuencia inválida es un
/// fallo (`None`); en modo laxo (consulta) el `%` se conserva tal cual.
fn decodificar_bytes(texto: &str, estricto: bool) -> Option<Vec<u8>> {
    let b = texto.as_bytes();
    let mut fuera = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let byte = b.get(i).copied().unwrap_or(0);
        if byte == b'%' {
            let hex = b
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok());
            match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(v) if hex.is_some_and(|h| h.bytes().all(|c| c.is_ascii_hexdigit())) => {
                    fuera.push(v);
                    i += 3;
                    continue;
                }
                Some(_) | None => {
                    if estricto {
                        return None;
                    }
                }
            }
        }
        fuera.push(byte);
        i += 1;
    }
    Some(fuera)
}

/// `decodeURIComponent`: estricto, y el resultado debe ser UTF-8. `None` si falla (`URIError`).
pub fn decodificar_componente(texto: &str) -> Option<String> {
    String::from_utf8(decodificar_bytes(texto, true)?).ok()
}

/// Decodificación de un parámetro de consulta: `+` es espacio y lo inválido se conserva.
fn decodificar_formulario(texto: &str) -> String {
    let con_espacios = texto.replace('+', " ");
    let bytes = decodificar_bytes(&con_espacios, false).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_ruta_se_normaliza_como_una_url() {
        for (cruda, esperada) in [
            ("/", "/"),
            ("/mcp/stats", "/mcp/stats"),
            ("/panel/../../.env", "/.env"),
            ("/panel/./panel.js", "/panel/panel.js"),
            ("/a/b/..", "/a/"),
            ("/a/b/.", "/a/b/"),
            ("/a/%2e%2e/b", "/b"),
            ("/a/%2E./b", "/b"),
            ("/a/..%2f..%2f.env", "/a/..%2f..%2f.env"),
            ("/a\\..\\b", "/b"),
            ("/../../x", "/x"),
            ("/a//b", "/a//b"),
        ] {
            assert_eq!(normalizar_ruta(cruda), esperada, "{cruda}");
        }
    }

    #[test]
    fn la_consulta_decodifica_como_url_search_params() {
        let c = Consulta::analizar("limit=2&sector=a+b%20c&x&vacio=&raro=%zz&u=%C3%B1");
        assert_eq!(c.obtener("limit"), Some("2"));
        assert_eq!(c.obtener("sector"), Some("a b c"));
        assert_eq!(c.obtener("x"), Some(""));
        assert_eq!(c.obtener("vacio"), Some(""));
        assert_eq!(c.obtener("raro"), Some("%zz"));
        assert_eq!(c.obtener("u"), Some("ñ"));
        assert_eq!(c.obtener("no"), None);
        // El primero gana, como `searchParams.get`.
        assert_eq!(Consulta::analizar("a=1&a=2").obtener("a"), Some("1"));
    }

    #[test]
    fn decodificar_componente_es_estricto() {
        assert_eq!(decodificar_componente("a%20b").as_deref(), Some("a b"));
        assert_eq!(
            decodificar_componente("..%2f..%2f").as_deref(),
            Some("../../")
        );
        assert_eq!(decodificar_componente("%zz"), None);
        assert_eq!(decodificar_componente("%"), None);
        assert_eq!(decodificar_componente("%C3"), None);
        assert_eq!(decodificar_componente("%+1"), None);
    }
}
