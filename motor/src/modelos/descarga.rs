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
//! - El modelo por defecto se verifica contra su huella y tamaño oficiales ([`crate::modelos::oficial`]):
//!   al descargarlo, si no cuadra, es fallo y se descarta; si lo puso el usuario a mano, se comprueba
//!   una vez y, si no cuadra, solo se avisa y sigue. Un origen propio no se verifica y se dice.
//! - Un fallo de conexión con un proxy en el entorno se explica (no se usa proxy): [`ErrorDescarga::Proxy`].
//! - La URL sale de la URI `hf:<usuario>/<repo>/<fichero>[#rama]` con las reglas de
//!   `node-llama-cpp` ([`url_de_uri`]); el servidor base lo cambian `MODEL_ENDPOINT` o
//!   `HF_ENDPOINT` (en ese orden, solo si son URL válidas), como en Node.
//!
//! Puerta pública: [`url_de_uri`], [`ErrorDescarga`], [`Modelo`] (con su ruta y su URI según la
//! configuración) y [`asegurar`], que deja el modelo pedido «como lo pide la configuración»
//! (`engram preparar`, `engram cambiar-embebedor` y el demonio para el reranker).

use crate::catalogo::buscar_entrada;
use crate::cifra::{ErrorHuella, Huella};
use crate::config::Config;
use crate::modelos::oficial::{oficial_de, Oficial};
use crate::modelos::sello;
use crate::red::descarga::{self, Resultado};
use crate::red::http::{ErrorHttp, Opciones, Progreso};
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
    /// Se descargó el modelo por defecto y su huella no es la oficial: el parcial se descartó.
    DescargaDistinta {
        /// Huella oficial.
        esperada: Huella,
        /// Huella de lo descargado.
        obtenida: Huella,
    },
    /// La huella oficial guardada en el programa no es una huella válida: es un defecto del
    /// programa y no se descarga sin verificar.
    HuellaOficialInvalida {
        /// URI del modelo oficial afectado.
        uri: &'static str,
        /// Por qué el texto no es una huella.
        causa: ErrorHuella,
    },
    /// La descarga falló por conexión y hay un proxy en el entorno, que Engram no usa.
    Proxy {
        /// El fallo original.
        fuente: descarga::ErrorDescarga,
        /// Dónde debe quedar el fichero si se descarga a mano.
        destino: PathBuf,
        /// Variable donde dar la dirección completa de un espejo.
        variable_uri: &'static str,
    },
}

impl fmt::Display for ErrorDescarga {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UriNoValida(u) => write!(f, "URI de modelo no válida: «{u}»"),
            Self::Fichero(e) => write!(f, "{e}"),
            Self::DescargaDistinta { esperada, obtenida } => write!(
                f,
                "el fichero descargado no es el esperado (huella {obtenida} en lugar de {esperada}); se ha descartado. Vuelve a intentarlo y, si se repite, revisa la red o el espejo que usas"
            ),
            Self::HuellaOficialInvalida { uri, causa } => write!(
                f,
                "la huella oficial de {uri} está mal escrita en este programa ({causa:?}): no se descarga sin verificar. Es un defecto de esta versión de Engram; actualiza o avisa"
            ),
            Self::Proxy {
                fuente,
                destino,
                variable_uri,
            } => write!(
                f,
                "{fuente}\n  Hay un proxy en el entorno y Engram no descarga a través de proxy. Dos salidas:\n  a) apunta a un espejo accesible con MODEL_ENDPOINT (o HF_ENDPOINT), o da la dirección completa en {variable_uri};\n  b) descarga el fichero con el navegador, déjalo como {} y vuelve a lanzar `engram preparar`: lo reconocerá y comprobará.",
                destino.display()
            ),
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
    pub(crate) fn variable_de_uri(self) -> &'static str {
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

/// Variables de entorno que indican un proxy. Engram no descarga a través de proxy: solo se
/// consultan para explicar el fallo de conexión (su valor puede llevar credenciales y NUNCA se
/// imprime).
const VARIABLES_DE_PROXY: [&str; 6] = [
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
];

/// ¿Hay alguna variable de proxy definida? Se lee por la [`Config`] inyectada y no por `std::env`,
/// para que la regla sea comprobable y la misma en el demonio y en la consola.
fn hay_proxy(config: &Config) -> bool {
    VARIABLES_DE_PROXY
        .iter()
        .any(|v| config.definida(v).is_some())
}

/// ¿Es un fallo de CONEXIÓN (no de huella, disco ni de protocolo a mitad de cuerpo)? Solo ese caso
/// se explica con el proxy: un corte a media descarga o un 404 no lo causa el proxy.
fn es_fallo_de_conexion(e: &descarga::ErrorDescarga) -> bool {
    matches!(
        e,
        descarga::ErrorDescarga::Red(ErrorHttp::Conexion(_) | ErrorHttp::PlazoVencido)
    )
}

/// Comprueba un fichero presente que no descargó Engram contra el oficial, o se fía del sello si
/// ya se comprobó. Nunca falla por «no coincide» y nunca lo borra: quien actualiza (de la 5.0.0 o
/// de la 4.x con los modelos copiados) tiene vectores calculados con ESE fichero; bloquearle la
/// preparación rompería una instalación que funcionaba y cambiárselo dejaría el corpus incoherente
/// con el modelo. Solo se AVISA, en cada pasada, y el aviso dice cómo cambiar de modelo o callarlo.
///
/// El tamaño se compara antes de leer: un GGUF de otro modelo casi nunca mide lo mismo y así no se
/// lee en vano medio gigabyte. Por eso el «hallado» de ese caso es el tamaño y no se sella (no
/// cuesta nada repetirlo).
fn comprobar_a_mano(
    destino: &Path,
    oficial: &Oficial,
    esperada: &Huella,
    variable_uri: &'static str,
    linea: &mut dyn FnMut(&str),
) -> Result<(), ErrorDescarga> {
    let disco = |causa| {
        ErrorDescarga::Fichero(descarga::ErrorDescarga::Disco {
            ruta: destino.to_path_buf(),
            causa,
        })
    };
    let meta = std::fs::metadata(destino).map_err(disco)?;
    let distinto = |hallado: &str, linea: &mut dyn FnMut(&str)| {
        linea(&format!(
            "  ⚠️  El modelo que hay en {} no es el oficial que Engram espera ({}; hallado {hallado}). Engram seguirá usándolo. Si no lo pusiste tú a propósito, bórralo y vuelve a lanzar `engram preparar` para bajar el oficial (si después el recall empeora, ejecuta `engram almacen reindexar`). Si es tuyo, declara su origen en {variable_uri} y dejará de avisar.",
            destino.display(),
            esperado(esperada, oficial)
        ));
    };
    match sello::vigente(destino, &meta, esperada) {
        Some(sello::Resultado::Verificado) => return Ok(()),
        Some(sello::Resultado::Distinto { hallado }) => {
            distinto(&hallado, linea);
            return Ok(());
        }
        None => {}
    }
    if meta.len() != oficial.bytes {
        distinto(&format!("{} bytes", meta.len()), linea);
        return Ok(());
    }
    linea(&format!(
        "  Comprobando la huella de {} (solo esta vez)…",
        destino.display()
    ));
    let obtenida = Huella::de_fichero(destino).map_err(disco)?;
    if &obtenida == esperada {
        sellar(
            destino,
            &meta,
            esperada,
            &sello::Resultado::Verificado,
            linea,
        );
    } else {
        let hallado = format!("huella {obtenida}");
        distinto(&hallado, linea);
        sellar(
            destino,
            &meta,
            esperada,
            &sello::Resultado::Distinto { hallado },
            linea,
        );
    }
    Ok(())
}

/// Lo que se espera del oficial, para los avisos.
fn esperado(huella: &Huella, oficial: &Oficial) -> String {
    format!("huella {huella}, {} bytes", oficial.bytes)
}

/// Sella `destino` con el `resultado` de compararlo con la huella oficial. Un sello que no se puede
/// escribir (carpeta de solo lectura) no invalida el modelo: solo se volverá a comprobar la próxima
/// vez, y se dice.
fn sellar(
    destino: &Path,
    meta: &std::fs::Metadata,
    esperada: &Huella,
    resultado: &sello::Resultado,
    linea: &mut dyn FnMut(&str),
) {
    if let Err(e) = sello::grabar(destino, meta, esperada, resultado) {
        linea(&format!(
            "  (no se pudo guardar el sello de verificación: {e})"
        ));
    }
}

/// Deja el GGUF de `modelo` en su sitio según `config` (bajo `raiz` salvo la variable de ruta) y
/// cuenta por `linea` lo que hace: la descarga, su progreso y el resultado. Devuelve la ruta del
/// modelo y qué pasó. Dueño único de esa secuencia para el instalador, el cambio de embebedor y
/// la descarga de fondo del reranker en el demonio.
///
/// La URL se comprueba aunque el fichero ya esté: una URI mal escrita se descubre al instalar y no
/// el día que haga falta descargar. El destino solo aparece con su nombre final cuando está entero
/// (parcial + renombrado de `red::descarga`), de modo que un cargador que lo vea nunca lee medio
/// modelo.
///
/// Verificación: si la URI resuelta ES la oficial del modelo ([`oficial_de`]) se exige su huella y
/// su tamaño exacto, también con un espejo (`MODEL_ENDPOINT`/`HF_ENDPOINT`): el fichero debe ser el
/// mismo y un espejo que sirva otra cosa es justo lo que hay que detectar. Con una URI propia no se
/// verifica y se dice. Un fichero ya presente en el sitio por defecto se comprueba UNA vez
/// ([`sello`]) y, si no es el oficial, solo se AVISA (sigue en uso: su corpus se calculó con él); si
/// el usuario fijó la ruta con la variable de ruta, el fichero es elección suya y no se juzga.
///
/// # Errors
/// [`ErrorDescarga`]: URI inválida, red, disco, huella de lo descargado, o
/// fallo de conexión con un proxy en el entorno (que se explica).
pub fn asegurar(
    modelo: Modelo,
    config: &Config,
    raiz: &Path,
    red: &Opciones,
    linea: &mut dyn FnMut(&str),
) -> Result<(PathBuf, Resultado), ErrorDescarga> {
    asegurar_contra(modelo, oficial_de(modelo), config, raiz, red, linea)
}

/// [`asegurar`] contra un [`Oficial`] explícito (las pruebas inyectan uno pequeño).
pub(crate) fn asegurar_contra(
    modelo: Modelo,
    oficial: &Oficial,
    config: &Config,
    raiz: &Path,
    red: &Opciones,
    linea: &mut dyn FnMut(&str),
) -> Result<(PathBuf, Resultado), ErrorDescarga> {
    let destino = modelo.ruta(config, raiz);
    let uri = modelo.uri(config);
    let url = url_de_uri(&uri, config)?;
    let variable_uri = modelo.variable_de_uri();
    // Invariante: con la URI oficial la huella es obligatoria. Si el texto constante estuviera mal
    // escrito, seguir como «origen propio» degradaría en silencio a «sin verificar» y daría por
    // bueno cualquier fichero: se corta aquí, antes de tocar red o disco.
    let huella = if uri.trim() == oficial.uri {
        Some(
            oficial
                .huella()
                .map_err(|causa| ErrorDescarga::HuellaOficialInvalida {
                    uri: oficial.uri,
                    causa,
                })?,
        )
    } else {
        None
    };
    let presente = descarga::esta_presente(&destino);
    if presente {
        // Causa raíz de verificar solo en la ruta por defecto: con la variable de ruta el usuario
        // señala SU fichero, y juzgarlo contra el modelo oficial lo dejaría sin arrancar.
        if let (Some(esperada), None) = (&huella, config.texto(modelo.variable_de_ruta())) {
            comprobar_a_mano(&destino, oficial, esperada, variable_uri, linea)?;
        }
        return Ok((destino, Resultado::YaPresente));
    }
    linea(&format!(
        "  Descargando {uri} → {} (una vez)…",
        destino.display()
    ));
    let resultado = {
        let mut aviso = progreso_por_lineas(linea);
        // El tope solo existe con el oficial: el GGUF de un origen propio no tiene tamaño
        // conocido. Con el oficial, un servidor que sirva más no llena el disco.
        let tope = huella.map(|_| oficial.bytes);
        descarga::asegurar_fichero(&destino, &url, huella.as_ref(), &mut aviso, red, tope).map_err(
            |e| match e {
                descarga::ErrorDescarga::HuellaDistinta { esperada, obtenida } => {
                    ErrorDescarga::DescargaDistinta { esperada, obtenida }
                }
                e if es_fallo_de_conexion(&e) && hay_proxy(config) => ErrorDescarga::Proxy {
                    fuente: e,
                    destino: destino.clone(),
                    variable_uri,
                },
                e => ErrorDescarga::Fichero(e),
            },
        )?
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
        match &huella {
            // La huella ya se comprobó al bajar: se sella para que la siguiente pasada no relea.
            Some(h) => {
                if let Ok(meta) = std::fs::metadata(&destino) {
                    sellar(&destino, &meta, h, &sello::Resultado::Verificado, linea);
                }
            }
            None => linea("  Sin verificar: origen elegido por ti."),
        }
    }
    Ok((destino, resultado))
}

#[cfg(test)]
pub(crate) mod pruebas;
