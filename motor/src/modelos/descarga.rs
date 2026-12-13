//! Descarga de los GGUF del producto: dueño de «qué modelos necesita Engram, de dónde sale cada
//! uno y cuál es su sitio» (lo que en Node hacían `resolveModelFile` + `ipull` desde `setup.js`,
//! `use-embedder.js` y la carga perezosa de `reranker.js`). El cómo se descarga (parcial
//! reanudable, huella, redirecciones) es de [`crate::red::descarga`]; aquí solo se decide qué
//! fichero y de qué URL.
//!
//! Los dos modelos ([`Modelo`]) comparten UNA sola secuencia ([`asegurar`]) y una sola regla de
//! «variable de ruta, variable de URI y valor por defecto del catálogo»: un tercer sitio que
//! las escribiera por su cuenta podría bajar a una ruta distinta de la que luego carga el
//! proveedor.
//!
//! Qué garantiza (por delegación en `red::descarga`):
//! - Un modelo ya presente NO se descarga ni se toca (`skipExisting` de Node): la red no se abre.
//! - El destino nunca queda a medias y un corte se REANUDA con un rango.
//! - No fija huella: Node no verificaba el fichero y el catálogo no trae la de los GGUF oficiales
//!   (D-251, D-258). Fijarlas es decisión pendiente del dueño del producto.
//! - La URL sale de la URI `hf:<usuario>/<repo>/<fichero>[#rama]` con las reglas de
//!   `node-llama-cpp` ([`url_de_uri`]); el servidor base lo cambian `MODEL_ENDPOINT` o
//!   `HF_ENDPOINT` (en ese orden, solo si son URL válidas), como en Node.
//!
//! Puerta pública: [`url_de_uri`], [`ErrorDescarga`], [`Modelo`] (con su ruta y su URI según la
//! configuración) y [`asegurar`], que deja el modelo pedido «como lo pide la configuración»
//! (`engram preparar`, `engram cambiar-embebedor` y el demonio para el reranker).

use crate::catalogo::buscar_entrada;
use crate::config::Config;
use crate::red::descarga::{self, Resultado};
use crate::red::http::{Opciones, Progreso};
use crate::red::url::Url;
use crate::rutas::Rutas;
use std::fmt;
use std::path::{Path, PathBuf};

/// Servidor de modelos por defecto de las URI `hf:`.
const ENDPOINT_POR_DEFECTO: &str = "https://huggingface.co";

/// Fallo al dejar el modelo en su sitio.
#[derive(Debug)]
pub enum ErrorDescarga {
    /// La URI no es `hf:<usuario>/<repo>/<fichero>` ni una URL `http(s)`.
    UriNoValida(String),
    /// Fallo al descargar el fichero (red, disco o huella): el detalle es de `red::descarga`.
    Fichero(descarga::ErrorDescarga),
}

impl fmt::Display for ErrorDescarga {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UriNoValida(u) => write!(f, "URI de modelo no válida: «{u}»"),
            Self::Fichero(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ErrorDescarga {}

/// Codifica un segmento de ruta como `encodeURIComponent`: solo quedan sin tocar las letras y
/// cifras ASCII y `-_.!~*'()`.
fn codificar_segmento(s: &str) -> String {
    let mut fuera = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            fuera.push(char::from(b));
        } else {
            fuera.push_str(&format!("%{b:02X}"));
        }
    }
    fuera
}

/// Servidor base según `MODEL_ENDPOINT` y `HF_ENDPOINT` (en ese orden; la primera que sea una URL
/// válida), sin barra final.
fn endpoint(config: &Config) -> String {
    ["MODEL_ENDPOINT", "HF_ENDPOINT"]
        .iter()
        .filter_map(|k| config.texto(k))
        .find(|v| Url::leer(v).is_ok())
        .unwrap_or(ENDPOINT_POR_DEFECTO)
        .trim_end_matches('/')
        .to_string()
}

/// URL de descarga de una URI de modelo.
///
/// `hf:<usuario>/<repo>/<fichero>[#rama]` da `<servidor>/<usuario>/<repo>/resolve/<rama>/<fichero>?download=true`
/// (rama `main` si falta; el fichero puede llevar subcarpetas). Una URL `http(s)` se usa tal cual.
///
/// # Errors
/// [`ErrorDescarga::UriNoValida`] si no tiene la forma esperada.
pub fn url_de_uri(uri: &str, config: &Config) -> Result<String, ErrorDescarga> {
    let uri = uri.trim();
    if uri.starts_with("http://") || uri.starts_with("https://") {
        return Ok(uri.to_string());
    }
    let malo = || ErrorDescarga::UriNoValida(uri.to_string());
    let resto = uri.strip_prefix("hf:").ok_or_else(malo)?;
    let resto = resto.trim_start_matches('/');
    let (ruta, rama) = resto.split_once('#').unwrap_or((resto, "main"));
    let mut partes = ruta.splitn(3, '/');
    let (Some(usuario), Some(repo), Some(fichero)) = (partes.next(), partes.next(), partes.next())
    else {
        return Err(malo());
    };
    if usuario.is_empty() || repo.is_empty() || fichero.is_empty() || rama.is_empty() {
        return Err(malo());
    }
    let fichero = fichero
        .split('/')
        .map(codificar_segmento)
        .collect::<Vec<_>>()
        .join("/");
    Ok(format!(
        "{}/{}/{}/resolve/{}/{}?download=true",
        endpoint(config),
        codificar_segmento(usuario),
        codificar_segmento(repo),
        codificar_segmento(rama),
        fichero
    ))
}

/// Un GGUF que el producto puede necesitar en disco.
///
/// `enum` cerrado: añadir un modelo no compila hasta decidir sus dos variables y su sitio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modelo {
    /// Embebedor de documentos y consultas (`ENGRAM_QWEN_GGUF`, `ENGRAM_QWEN_GGUF_URI`).
    Embebedor,
    /// Reranker del recall (`ENGRAM_RERANKER_GGUF`, `ENGRAM_RERANKER_GGUF_URI`).
    Reranker,
}

impl Modelo {
    /// Variable que fija la ruta del fichero.
    fn variable_de_ruta(self) -> &'static str {
        match self {
            Modelo::Embebedor => "ENGRAM_QWEN_GGUF",
            Modelo::Reranker => "ENGRAM_RERANKER_GGUF",
        }
    }

    /// Variable que fija de dónde se baja.
    fn variable_de_uri(self) -> &'static str {
        match self {
            Modelo::Embebedor => "ENGRAM_QWEN_GGUF_URI",
            Modelo::Reranker => "ENGRAM_RERANKER_GGUF_URI",
        }
    }

    /// Ruta del GGUF según la configuración: la variable de ruta o el sitio de siempre bajo
    /// `raiz` (la misma regla del dueño de rutas). Es exactamente la que carga el proveedor, así
    /// que lo que se descarga es lo que luego se carga.
    pub fn ruta(self, config: &Config, raiz: &Path) -> PathBuf {
        let rutas = Rutas::desde_raiz(raiz);
        let valor = config.texto(self.variable_de_ruta());
        match self {
            Modelo::Embebedor => rutas.modelo_embebedor(valor),
            Modelo::Reranker => rutas.modelo_reranker(valor),
        }
    }

    /// URI del GGUF: la variable de URI o, si falta o está vacía, el valor por defecto del
    /// catálogo (la misma fuente que el panel y que la siembra del `.env`).
    pub fn uri(self, config: &Config) -> String {
        let clave = self.variable_de_uri();
        config
            .texto(clave)
            .filter(|u| !u.is_empty())
            .map(str::to_string)
            .or_else(|| {
                buscar_entrada(clave).and_then(|e| e.por_defecto.como_texto().map(str::to_string))
            })
            .unwrap_or_default()
    }
}

/// Progreso de una descarga como líneas de texto: una por tramo del 10 % (o cada 64 MiB si el
/// servidor no dijo el total), sin barra, para que una salida capturada (la extensión, un
/// fichero) siga legible.
fn progreso_por_lineas<'a>(linea: &'a mut dyn FnMut(&str)) -> impl FnMut(Progreso) + 'a {
    let mut ultimo: u64 = u64::MAX;
    move |pr: Progreso| {
        let tramo = match pr.total {
            Some(t) if t > 0 => pr.recibidos.saturating_mul(10) / t,
            _ => pr.recibidos / (64 * 1024 * 1024),
        };
        if tramo == ultimo {
            return;
        }
        ultimo = tramo;
        let mib = pr.recibidos / (1024 * 1024);
        match pr.total {
            Some(t) if t > 0 => linea(&format!(
                "  … {} % ({mib} de {} MiB)",
                pr.recibidos.saturating_mul(100) / t,
                t / (1024 * 1024)
            )),
            _ => linea(&format!("  … {mib} MiB")),
        }
    }
}

/// Deja el GGUF de `modelo` en su sitio según `config` (bajo `raiz` salvo la variable de ruta) y
/// cuenta por `linea` lo que hace: la descarga, su progreso y el resultado. Devuelve la ruta del
/// modelo y qué pasó. Dueño único de esa secuencia para el instalador, el cambio de embebedor y
/// la descarga de fondo del reranker en el demonio.
///
/// La URL se comprueba aunque el fichero ya esté: una URI mal escrita se descubre al instalar y no
/// el día que haga falta descargar. No fija huella: Node no verificaba el fichero y el catálogo no
/// trae la de los GGUF oficiales (D-258). El destino solo aparece con su nombre final cuando está
/// entero (parcial + renombrado de `red::descarga`), de modo que un cargador que lo vea nunca lee
/// medio modelo.
///
/// # Errors
/// [`ErrorDescarga`]: URI inválida, red, disco o huella.
pub fn asegurar(
    modelo: Modelo,
    config: &Config,
    raiz: &Path,
    red: &Opciones,
    linea: &mut dyn FnMut(&str),
) -> Result<(PathBuf, Resultado), ErrorDescarga> {
    let destino = modelo.ruta(config, raiz);
    let uri = modelo.uri(config);
    let url = url_de_uri(&uri, config)?;
    if !destino.is_file() {
        linea(&format!(
            "  Descargando {uri} → {} (una vez)…",
            destino.display()
        ));
    }
    let resultado = {
        let mut aviso = progreso_por_lineas(linea);
        // Sin tope: el GGUF lo elige el usuario y el catálogo no declara su tamaño (D-258).
        descarga::asegurar_fichero(&destino, &url, None, &mut aviso, red, None)
            .map_err(ErrorDescarga::Fichero)?
    };
    if let Resultado::Descargado { bytes, reanudados } = resultado {
        let nota = if reanudados > 0 {
            format!(" (reanudada desde {} MiB)", reanudados / (1024 * 1024))
        } else {
            String::new()
        };
        linea(&format!(
            "  ✓ Modelo descargado: {} ({} MiB){nota}",
            destino.display(),
            bytes / (1024 * 1024)
        ));
    }
    Ok((destino, resultado))
}

#[cfg(test)]
pub(crate) mod pruebas;
