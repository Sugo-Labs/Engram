//! Acción del `.env` del servidor: siembra desde el catálogo y fusión sin pisar.
//!
//! El catálogo de variables (`recursos/env-catalog.json`) es la fuente ÚNICA de qué se siembra,
//! con qué valor y con qué explicación: es lo mismo que lee la pestaña Config del panel. Aquí no
//! hay ninguna lista a mano (antes sí, y una función podía estar sembrada y no aparecer en
//! ninguna superficie de estado).
//!
//! Reglas de la fusión (el `.env` de un usuario es suyo):
//! - NUNCA se cambia el valor de una clave existente: solo se añaden las que faltan.
//! - Una línea COMENTADA (`# CLAVE=…`) no cuenta como presente, así que se vuelve a sembrar al
//!   reinstalar (comportamiento de Node, conservado: es como el panel «retira» una clave).
//! - La GPU NVIDIA se activa sola SOLO si el sondeo del motor la da por utilizable y el usuario no
//!   ha elegido nada (ni `ENGRAM_GPU` ni `ENGRAM_DEVICE`, ni en el `.env` ni en su entorno): una
//!   elección suya, incluida «apagado», no se pisa nunca.
//! - Se migra el espacio de nombres viejo (`MIURA_*` pasa a `ENGRAM_*`) y se COMENTAN las
//!   variables obsoletas conocidas en vez de perderlas.
//!
//! Rarezas de Node conservadas a sabiendas: una migración deja DOS copias del `.env` (la
//! explícita y la de la escritura segura) y reescribe un `.env` con CRLF con LF.
//!
//! Al desinstalar el `.env` se conserva (es del usuario y no se puede separar lo sembrado de lo
//! editado): [`planificar_retirada`] solo lo borra con `--borrar-datos`.
//!
//! Puerta pública: [`planificar`], [`aplicar`], [`migrar_env`], [`entradas_env`],
//! [`generar_env`], [`planificar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::respaldo::{escribir_texto_con, leer_texto, leer_texto_laxo, Privacidad};
use crate::catalogo::{catalogo, entradas_sembradas, Sembrar, Tipo as TipoVariable};
use crate::compat_js::{es_espacio_js, iso_desde_ms};
use crate::config::Config;
use crate::error::ErrorRecursos;
use crate::inferencia::dispositivo::{elegir, preferencia, Eleccion, Plataforma};
use std::collections::HashSet;
use std::path::Path;

/// Una variable que el `.env` debería tener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntradaEnv {
    /// Nombre.
    pub clave: String,
    /// Valor que se escribe.
    pub valor: String,
    /// Comentario que la precede.
    pub comentario: Option<String>,
}

/// Variable que enciende la GPU del reordenador, con los valores que el motor ya entiende
/// (`inferencia::dispositivo::preferencia`). Se enciende con `cuda` y se apaga con `off`.
const VAR_GPU: &str = "ENGRAM_GPU";
const VALOR_GPU_ENCENDIDA: &str = "cuda";
const VALOR_GPU_APAGADA: &str = "off";
/// La otra variable que decide el dispositivo y que, si manda (`gpu`, `auto`...), anula a
/// `ENGRAM_GPU`: quien la tiene escrita ya ha elegido y no se le añade nada.
const VAR_DISPOSITIVO: &str = "ENGRAM_DEVICE";

/// Frase del plan para el usuario: qué se hace con la GPU y cómo apagarlo.
fn frase_gpu_plan() -> String {
    format!(
        "GPU NVIDIA detectada: el reordenador la usará (≈700 MB de memoria de vídeo). Para apagarlo: {VAR_GPU}={VALOR_GPU_APAGADA} en el .env"
    )
}

/// ¿Ha elegido ya el usuario el dispositivo? Sí si cualquiera de las dos variables está definida
/// (con el valor que sea, apagado incluido) en su `.env` o en su entorno. El motor lee el `.env`
/// junto con el entorno del proceso, así que ambos sitios son una elección suya.
fn dispositivo_elegido(entorno: &Entorno, claves_env: &HashSet<String>) -> bool {
    [VAR_GPU, VAR_DISPOSITIVO]
        .iter()
        .any(|c| claves_env.contains(*c) || entorno.variable(c).is_some())
}

/// ¿Debe sembrarse la GPU? Solo si el usuario no ha elegido y el sondeo (costura
/// [`Entorno::sonda_gpu`], perezosa: no se llama si ya hay elección) da por utilizable la
/// gráfica con la MISMA decisión que tomará el reordenador al arrancar con el valor que se va a
/// escribir; sin esa coincidencia el `.env` prometería una GPU que luego no se usa.
fn sembrar_gpu(entorno: &Entorno, claves_env: &HashSet<String>) -> bool {
    if dispositivo_elegido(entorno, claves_env) {
        return false;
    }
    let pedido = preferencia(&Config::desde_pares([(VAR_GPU, VALOR_GPU_ENCENDIDA)]));
    let sondeo = (entorno.sonda_gpu)();
    matches!(
        elegir(&pedido, Plataforma::actual(), &sondeo, false),
        Eleccion::Gpu { .. }
    )
}

/// Sufijos del espacio de nombres viejo que quedaron MUERTOS tras pasar al embebedor Qwen: la GPU
/// la decide ahora el motor de inferencia y los de modelo y dtype eran de otro backend. Se
/// COMENTAN al migrar (renombrarlos dejaría una `ENGRAM_*` viva pero inerte que confundiría).
const SUFIJOS_OBSOLETOS: [&str; 3] = ["DEVICE", "EMBEDDING_MODEL", "EMBEDDING_DTYPE"];

/// Variables que el `.env` del servidor debería tener, derivadas del catálogo.
///
/// La clave de API abre el bloque y es la ÚNICA cuyo valor no sale del catálogo sino de lo que
/// aporta el usuario (el catálogo la marca `ConClaveApi`); sin clave no se siembra. Los
/// interruptores sembrados a `1` llevan además cómo apagarlos: borrar la clave NO los apaga (la
/// dejaría al default del código y el instalador la volvería a sembrar).
///
/// `gpu` añade la activación de la GPU (decidida antes por `sembrar_gpu`): no sale del catálogo
/// porque no es un valor fijo sino una decisión sobre la máquina.
///
/// # Errors
///
/// [`ErrorRecursos`] si el catálogo incrustado no tiene la forma esperada.
pub fn entradas_env(api_key: Option<&str>, gpu: bool) -> Result<Vec<EntradaEnv>, ErrorRecursos> {
    // `entradas_sembradas` devuelve vacío si el catálogo no carga: se comprueba antes para que un
    // catálogo roto sea un error y no una instalación que no siembra nada en silencio.
    catalogo()?;
    let sembradas = entradas_sembradas();
    let mut salida = Vec::new();
    if let Some(clave_api) = api_key.filter(|k| !k.is_empty()) {
        for e in sembradas
            .iter()
            .filter(|e| e.sembrar == Sembrar::ConClaveApi)
        {
            salida.push(EntradaEnv {
                clave: e.clave.clone(),
                valor: clave_api.to_string(),
                comentario: Some(e.descripcion.clone()),
            });
        }
    }
    for e in sembradas.iter().filter(|e| e.sembrar == Sembrar::Si) {
        let apagable = e.tipo == TipoVariable::Bool && e.valor_sembrado.as_deref() == Some("1");
        let comentario = if apagable {
            format!("{} Ponlo =0 para desactivarlo.", e.descripcion)
        } else {
            e.descripcion.clone()
        };
        salida.push(EntradaEnv {
            clave: e.clave.clone(),
            valor: e.valor_sembrado.clone().unwrap_or_default(),
            comentario: Some(comentario),
        });
    }
    if gpu {
        salida.push(EntradaEnv {
            clave: VAR_GPU.to_string(),
            valor: VALOR_GPU_ENCENDIDA.to_string(),
            comentario: Some(format!(
                "GPU NVIDIA detectada: el reordenador la usa (≈700 MB de memoria de vídeo). Para apagarla: {VAR_GPU}={VALOR_GPU_APAGADA}."
            )),
        });
    }
    Ok(salida)
}

/// Resultado de migrar el espacio de nombres viejo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MigracionEnv {
    /// Texto resultante (las líneas se unen con `\n`: un `.env` con CRLF queda con LF).
    pub texto: String,
    /// Variables renombradas (`MIURA_X → ENGRAM_X`).
    pub renombradas: Vec<String>,
    /// Variables obsoletas comentadas.
    pub comentadas: Vec<String>,
}

/// Divide en líneas como `texto.split(/\r?\n/)`.
fn lineas(texto: &str) -> Vec<&str> {
    texto
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect()
}

/// Intenta casar `^(\s*)(MIURA_RECALL_|MIURA_)([A-Z0-9_]+)(\s*=.*)$` sobre una línea y devuelve
/// (sangría, prefijo, sufijo, resto).
fn casar_miura(linea: &str) -> Option<(&str, &'static str, &str, &str)> {
    let sin_sangria = linea.trim_start_matches(es_espacio_js);
    let sangria = &linea[..linea.len() - sin_sangria.len()];
    // `.*$` no atraviesa los separadores de línea que JavaScript reconoce además de \n y \r.
    if linea.contains(['\u{2028}', '\u{2029}']) {
        return None;
    }
    for prefijo in ["MIURA_RECALL_", "MIURA_"] {
        let Some(tras) = sin_sangria.strip_prefix(prefijo) else {
            continue;
        };
        let n = tras
            .bytes()
            .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
            .count();
        if n == 0 {
            continue;
        }
        let (sufijo, resto) = tras.split_at(n);
        if resto.trim_start_matches(es_espacio_js).starts_with('=') {
            return Some((sangria, prefijo, sufijo, resto));
        }
    }
    None
}

/// Migra un `.env` del espacio de nombres viejo: renombra las claves ACTIVAS `MIURA_RECALL_*` y
/// `MIURA_*` a `ENGRAM_*` (conserva el valor) y COMENTA las obsoletas. No toca `MCP_MEMORY_*`
/// (espacio de nombres del protocolo, nunca cambió de marca), ni comentarios, ni secretos, ni las
/// `ENGRAM_*` ya correctas. Idempotente.
pub fn migrar_env(texto: &str) -> MigracionEnv {
    let mut renombradas = Vec::new();
    let mut comentadas = Vec::new();
    let nuevas: Vec<String> = lineas(texto)
        .into_iter()
        .map(|linea| {
            let Some((sangria, prefijo, sufijo, resto)) = casar_miura(linea) else {
                return linea.to_string();
            };
            if SUFIJOS_OBSOLETOS.contains(&sufijo) {
                comentadas.push(format!("{prefijo}{sufijo}"));
                format!(
                    "{sangria}# {prefijo}{sufijo}{resto}  # (obsoleta tras V2 qwen — ignorada; migración SLE)"
                )
            } else {
                renombradas.push(format!("{prefijo}{sufijo} → ENGRAM_{sufijo}"));
                format!("{sangria}ENGRAM_{sufijo}{resto}")
            }
        })
        .collect();
    MigracionEnv {
        texto: nuevas.join("\n"),
        renombradas,
        comentadas,
    }
}

/// Claves ya definidas en un `.env` (`^\s*([A-Z_][A-Z0-9_]*)\s*=`, sin distinguir mayúsculas).
fn claves_presentes(texto: &str) -> HashSet<String> {
    let mut claves = HashSet::new();
    for linea in lineas(texto) {
        let sin_sangria = linea.trim_start_matches(es_espacio_js);
        let bytes = sin_sangria.as_bytes();
        if !bytes
            .first()
            .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            continue;
        }
        let n = bytes
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_')
            .count();
        if sin_sangria[n..]
            .trim_start_matches(es_espacio_js)
            .starts_with('=')
        {
            claves.insert(sin_sangria[..n].to_string());
        }
    }
    claves
}

/// Lo que hay que hacer con un `.env` existente.
struct Analisis {
    migracion: MigracionEnv,
    faltan: Vec<EntradaEnv>,
}

impl Analisis {
    fn hay_migracion(&self) -> bool {
        !self.migracion.renombradas.is_empty() || !self.migracion.comentadas.is_empty()
    }
}

/// `gpu`: la decisión del plan de sembrar la GPU; aquí solo se anula si el `.env` de ahora ya
/// trae una de las dos variables del dispositivo (pudo editarse entre el plan y la aplicación).
fn analizar(actual: &str, api_key: Option<&str>, gpu: bool) -> Result<Analisis, ErrorRecursos> {
    let migracion = migrar_env(actual);
    // Las claves ya MIGRADAS cuentan como presentes: no se vuelven a añadir las renombradas.
    let existentes = claves_presentes(&migracion.texto);
    let gpu = gpu
        && ![VAR_GPU, VAR_DISPOSITIVO]
            .iter()
            .any(|c| existentes.contains(*c));
    let faltan = entradas_env(api_key, gpu)?
        .into_iter()
        .filter(|e| !existentes.contains(&e.clave))
        .collect();
    Ok(Analisis { migracion, faltan })
}

/// Ruta del `.env` del servidor: el de la INSTALACIÓN, no el del workspace (ahí lo lee el servidor).
fn ruta_env(entorno: &Entorno) -> String {
    entorno.unir(&[&entorno.raiz, ".env"])
}

/// Planifica la acción del `.env`.
///
/// # Errors
///
/// [`ErrorRecursos`] si el catálogo incrustado no tiene la forma esperada.
pub fn planificar(entorno: &Entorno, api_key: Option<&str>) -> Result<Accion, ErrorRecursos> {
    let ruta = ruta_env(entorno);
    let titulo = ".env del servidor".to_string();
    if !Path::new(&ruta).exists() {
        let gpu = sembrar_gpu(entorno, &HashSet::new());
        let mut descripcion = "crear .env nuevo y comentado".to_string();
        if gpu {
            descripcion = format!("{descripcion} · {}", frase_gpu_plan());
        }
        return Ok(Accion {
            titulo,
            efecto: Efecto::Env {
                ruta: ruta.clone(),
                api_key: api_key.map(str::to_string),
                gpu,
            },
            ruta,
            tipo: Tipo::Crear,
            descripcion,
        });
    }
    let actual = leer_texto_laxo(&ruta);
    let gpu = sembrar_gpu(entorno, &claves_presentes(&migrar_env(&actual).texto));
    let a = analizar(&actual, api_key, gpu)?;
    let hay_migracion = a.hay_migracion();
    let partes: Vec<String> = [
        hay_migracion.then(|| {
            let obsoletas = if a.migracion.comentadas.is_empty() {
                String::new()
            } else {
                format!(" + comentar {} obsoleta(s)", a.migracion.comentadas.len())
            };
            format!(
                "migrar {} clave(s) MIURA_→ENGRAM_{obsoletas} (backup .bak)",
                a.migracion.renombradas.len()
            )
        }),
        (!a.faltan.is_empty()).then(|| {
            format!(
                "añadir {}",
                a.faltan
                    .iter()
                    .map(|e| e.clave.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }),
        // La GPU no es una clave más: su frase dice qué activa y cómo apagarlo.
        a.faltan
            .iter()
            .any(|e| e.clave == VAR_GPU)
            .then(frase_gpu_plan),
    ]
    .into_iter()
    .flatten()
    .collect();
    let descripcion = if partes.is_empty() {
        "ya tiene todas las claves; sin cambios".to_string()
    } else {
        partes.join(" · ")
    };
    let cambia = hay_migracion || !a.faltan.is_empty();
    Ok(Accion {
        titulo,
        efecto: Efecto::Env {
            ruta: ruta.clone(),
            api_key: api_key.map(str::to_string),
            gpu,
        },
        ruta,
        tipo: if cambia { Tipo::Fusionar } else { Tipo::Omitir },
        descripcion,
    })
}

/// Genera un `.env` nuevo y comentado. `iso` es la hora de generación.
///
/// # Errors
///
/// [`ErrorRecursos`] si el catálogo incrustado no tiene la forma esperada.
pub fn generar_env(api_key: Option<&str>, gpu: bool, iso: &str) -> Result<String, ErrorRecursos> {
    let cabecera = format!(
        "# SUGO Engram — configuración del servidor (generado por `engram instalar`)\n\
         # Generado: {iso}\n\
         #\n\
         # La mayoría de parámetros tienen defaults sensatos en el código; aquí solo va lo\n\
         # que conviene fijar explícitamente. Descomenta para hacer override.\n\
         #\n\
         # ¿Qué más se puede configurar? La pestaña Config del panel local\n\
         # (http://127.0.0.1:3001 con ENGRAM_HTTP=1) lista TODAS las variables con su estado\n\
         # real, su default y una recomendación, y las escribe aquí por ti.\n\
         #\n\
         # Base de datos: <PROJECT_ROOT>/data/memories.db por defecto.\n\
         #   Para moverla, define MCP_MEMORY_DB=/ruta/absoluta/al.db\n"
    );
    let mut lineas = vec![
        cabecera,
        format!("# ── Configuración activa {}", "─".repeat(37)),
    ];
    for e in entradas_env(api_key, gpu)? {
        if let Some(c) = &e.comentario {
            lineas.push(format!("# {c}"));
        }
        lineas.push(format!("{}={}", e.clave, e.valor));
    }
    lineas.push(format!(
        "\n# ── Overrides opcionales (descomenta si sabes qué haces) {}\n\
         # MCP_MEMORY_DB=/ruta/absoluta/al.db\n\
         # MCP_MEMORY_HOOK_EXPAND_ENTITIES=1   # grafo de entidades (canary, en evaluación)\n\
         # ENGRAM_QWEN_GGUF=/ruta/al/modelo.gguf  # GGUF del embebedor (default: data/models/Qwen3-Embedding-0.6B-Q8_0.gguf, lo descarga `engram preparar`)\n\
         # ENGRAM_HOOK_LOG=off           # canary: default data/hook.log; off=desactivar, o ruta propia\n\
         # ENGRAM_UNLOAD_GRACE_MIN=5     # minutos sin clientes antes de descargar los modelos (ENGRAM_UNLOAD_IDLE)\n\
         # ENGRAM_TELEMETRY_DIR=/otra/ruta      # buzón de telemetría: default data/telemetry-buzon (si está clonado)\n",
        "─".repeat(5)
    ));
    Ok(lineas.join("\n") + "\n")
}

/// Aplica la acción: crea el `.env` o añade lo que falta, con copia previa.
///
/// Se recalcula sobre el contenido ACTUAL del disco (no sobre el del plan): entre el plan y la
/// confirmación el usuario puede haber editado el fichero y lo que se escribe debe partir de lo
/// que hay. Un `.env` que no es UTF-8 no se toca (ver `respaldo::leer_texto`).
///
/// # Errors
///
/// [`ErrorInstalador`] si el `.env` existente no es UTF-8, no se puede leer, o falla la copia
/// previa o la escritura.
pub fn aplicar(
    cx: &mut Contexto,
    ruta: &str,
    api_key: Option<&str>,
    gpu: bool,
) -> Result<(), ErrorInstalador> {
    let ahora = || iso_desde_ms(cx.entorno.reloj.ahora());
    let Some(actual) = leer_texto(ruta)? else {
        return escribir_env(cx, ruta, &generar_env(api_key, gpu, &ahora())?);
    };
    let a = analizar(&actual, api_key, gpu)?;
    if !a.hay_migracion() && a.faltan.is_empty() {
        return Ok(());
    }
    // Copia ANTES de tocar: la migración reescribe líneas existentes, no solo añade.
    if a.hay_migracion() {
        let sello = ahora().replace([':', '.'], "-");
        escribir_env(cx, &format!("{ruta}.bak-{sello}"), &actual)?;
    }
    let mut texto = if a.hay_migracion() {
        a.migracion.texto.clone()
    } else {
        actual.clone()
    };
    if !a.faltan.is_empty() {
        let mut bloque = vec![
            String::new(),
            format!("# ── Añadido por `engram instalar` ({}) ──", ahora()),
        ];
        for e in &a.faltan {
            bloque.push(match &e.comentario {
                Some(c) => format!("# {c}\n{}={}", e.clave, e.valor),
                None => format!("{}={}", e.clave, e.valor),
            });
        }
        texto = format!(
            "{}\n{}\n",
            texto.trim_end_matches(es_espacio_js),
            bloque.join("\n")
        );
    }
    escribir_env(cx, ruta, &texto)
}

/// Escribe el `.env` o una copia suya: SIEMPRE con permisos solo del usuario, porque lleva claves
/// de API (M8-04). Único camino de escritura de este fichero en el instalador.
fn escribir_env(cx: &Contexto, ruta: &str, contenido: &str) -> Result<(), ErrorInstalador> {
    escribir_texto_con(cx.entorno, ruta, contenido, Privacidad::Privada)
}

/// Planifica qué se hace con el `.env` al desinstalar. Por defecto se CONSERVA: lleva las claves de
/// API y los ajustes del usuario y el instalador lo FUSIONA (no se puede separar lo sembrado de lo
/// que el usuario cambió). Con `borrar` (`--borrar-datos`) se borra, con sus copias. Vacío si no
/// hay nada.
pub fn planificar_retirada(entorno: &Entorno, borrar: bool) -> Vec<Accion> {
    let ruta = ruta_env(entorno);
    // DIFERENCIA DELIBERADA CON NODE: las copias `.env.bak-<fecha>` llevan las mismas claves de API
    // que el `.env`, y quien pide borrar sus datos no debe dejarlas atrás.
    let copias: Vec<Accion> = if borrar {
        copias_del_env(entorno)
            .into_iter()
            .map(|ruta| Accion {
                titulo: "BORRAR UNA COPIA DEL .env (claves de API y ajustes tuyos)".to_string(),
                tipo: Tipo::Borrar,
                descripcion: "se borra: lleva claves de API".to_string(),
                efecto: Efecto::Borrar { ruta: ruta.clone() },
                ruta,
            })
            .collect()
    } else {
        Vec::new()
    };
    if !Path::new(&ruta).exists() {
        return copias;
    }
    let propia = if borrar {
        Accion {
            titulo: "BORRAR EL .env (claves de API y ajustes tuyos)".to_string(),
            tipo: Tipo::Borrar,
            descripcion: "se borra sin copia: lleva claves de API".to_string(),
            efecto: Efecto::Borrar { ruta: ruta.clone() },
            ruta,
        }
    } else {
        Accion {
            titulo: ".env del servidor".to_string(),
            tipo: Tipo::Omitir,
            descripcion:
                "se CONSERVA: lleva tus claves de API y ajustes (para borrarlo, --borrar-datos)"
                    .to_string(),
            efecto: Efecto::Ninguno,
            ruta,
        }
    };
    std::iter::once(propia).chain(copias).collect()
}

/// Las copias del `.env` que hay junto a él, ordenadas: las que se hacen antes de cambiarlo
/// (`.env.bak-<fecha>`) y los temporales que dejara una escritura cortada (`..env.<n>.tmp`).
fn copias_del_env(entorno: &Entorno) -> Vec<String> {
    let mut rutas: Vec<String> = std::fs::read_dir(&entorno.raiz)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.starts_with(".env.bak-") || n.starts_with("..env.") && n.ends_with(".tmp"))
        .map(|n| entorno.unir(&[&entorno.raiz, &n]))
        .collect();
    rutas.sort();
    rutas
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn migracion_vector_12_3() {
        let entrada = "MIURA_RECALL_HOOK_LOG=C:\\x\\log\nMIURA_TELEMETRY_AUTOPUSH=1\nMIURA_DEVICE=cpu\nMCP_MEMORY_HOOK_THRESHOLD=0.45\nENGRAM_ORGANIC_THRESHOLDS=1\nGEMINI_API_KEY=secreto-intacto\n# un comentario suelto";
        let m = migrar_env(entrada);
        assert_eq!(
            m.texto,
            "ENGRAM_HOOK_LOG=C:\\x\\log\nENGRAM_TELEMETRY_AUTOPUSH=1\n# MIURA_DEVICE=cpu  # (obsoleta tras V2 qwen — ignorada; migración SLE)\nMCP_MEMORY_HOOK_THRESHOLD=0.45\nENGRAM_ORGANIC_THRESHOLDS=1\nGEMINI_API_KEY=secreto-intacto\n# un comentario suelto"
        );
        assert_eq!((m.renombradas.len(), m.comentadas.len()), (2, 1));
        let otra = migrar_env(&m.texto);
        assert!(otra.renombradas.is_empty() && otra.comentadas.is_empty());
        assert_eq!(otra.texto, m.texto);
    }

    #[test]
    fn casado_de_prefijos_con_retroceso() {
        // `MIURA_RECALL_` sin sufijo cae al prefijo `MIURA_` con sufijo `RECALL_`.
        let m = migrar_env("MIURA_RECALL_=1");
        assert_eq!(m.texto, "ENGRAM_RECALL_=1");
        assert_eq!(
            migrar_env("  MIURA_X = 2\r\nOTRA=3").texto,
            "  ENGRAM_X = 2\nOTRA=3"
        );
        assert!(migrar_env("miura_x=1").renombradas.is_empty());
        assert!(migrar_env("MIURA_X").renombradas.is_empty());
    }

    #[test]
    fn claves_presentes_ignora_comentadas() {
        let k = claves_presentes("A=1\n  b = 2\n# C=3\n=4\n1D=5\n_E=6\r\nF=");
        let mut v: Vec<_> = k.into_iter().collect();
        v.sort();
        assert_eq!(v, ["A", "F", "_E", "b"]);
    }

    #[test]
    fn el_env_generado_lleva_la_siembra_del_catalogo() {
        let t = generar_env(None, false, "2026-11-29T10:00:00.000Z").unwrap();
        assert!(t.starts_with("# SUGO Engram — configuración del servidor (generado por `engram instalar`)\n# Generado: 2026-11-29T10:00:00.000Z\n#\n"));
        assert!(t.contains("\n\n# ── Configuración activa ─────────────────────────────────────\n# Calibra los umbrales"));
        assert!(t.contains("ENGRAM_ORGANIC_THRESHOLDS=1\n"));
        assert!(!t.contains("GEMINI_API_KEY"));
        assert!(t.ends_with("(si está clonado)\n\n"));
        let con = generar_env(Some("K"), false, "x").unwrap();
        assert!(con.contains("\nGEMINI_API_KEY=K\n"));
        // La clave de API abre el bloque, antes de los interruptores.
        assert!(con.find("GEMINI_API_KEY=K") < con.find("ENGRAM_ORGANIC_THRESHOLDS=1"));
    }

    // ── GPU: la costura `sonda_gpu` simula la máquina; ninguna prueba mira la real. ──

    use crate::inferencia::dispositivo::{DispositivoCuda, Sondeo};
    use crate::instalador::consola::Consola;
    use crate::instalador::entorno::Reloj;
    use crate::tuberia::Plataforma as PlataformaInstalador;
    use std::cell::Cell;
    use std::rc::Rc;

    fn nvidia_valida() -> Sondeo {
        Sondeo {
            version_controlador: Some(12080),
            dispositivos: vec![DispositivoCuda {
                indice: 0,
                nombre: "Gráfica de prueba".to_string(),
                capacidad: (8, 9),
                multiprocesadores: 40,
                memoria_total: 8 << 30,
                modo_computo: 0,
                integrada: false,
            }],
            error: None,
        }
    }

    /// Entorno con una raíz temporal y un sondeo dado; cuenta cuántas veces se sondea.
    fn maquina_gpu(
        nombre: &str,
        sondeo: Sondeo,
        variables: &[(&str, &str)],
    ) -> (Entorno, std::path::PathBuf, Rc<Cell<u32>>) {
        let dir =
            std::env::temp_dir().join(format!("engram-envgpu-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let llamadas = Rc::new(Cell::new(0));
        let cuenta = Rc::clone(&llamadas);
        let d = dir.to_string_lossy().into_owned();
        let entorno = Entorno {
            plataforma: PlataformaInstalador::actual(),
            home: d.clone(),
            cwd: d.clone(),
            cwd_origen: d.clone(),
            raiz: d,
            variables: variables
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            reloj: Reloj::escalonado(1_700_000_000_000, 1000),
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(move || {
                cuenta.set(cuenta.get() + 1);
                sondeo.clone()
            }),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        };
        (entorno, dir, llamadas)
    }

    /// Planifica, aplica y devuelve (descripción del plan, `.env` resultante).
    fn instalar_env(entorno: &Entorno, dir: &std::path::Path) -> (String, String) {
        let accion = planificar(entorno, None).unwrap();
        let (mut consola, _) = Consola::en_memoria();
        let mut cx = Contexto {
            entorno,
            consola: &mut consola,
        };
        let Efecto::Env { ruta, api_key, gpu } = &accion.efecto else {
            panic!("la acción del .env lleva su efecto");
        };
        aplicar(&mut cx, ruta, api_key.as_deref(), *gpu).unwrap();
        let texto = std::fs::read_to_string(dir.join(".env")).unwrap();
        (accion.descripcion, texto)
    }

    /// M8-04: el `.env` nuevo, el fusionado y sus copias `.bak-*` quedan solo para el usuario.
    #[cfg(unix)]
    #[test]
    fn el_env_y_sus_copias_se_escriben_con_permisos_solo_del_usuario() {
        use std::os::unix::fs::PermissionsExt;
        let modo = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let (e, dir, _) = maquina_gpu("permisos", Sondeo::default(), &[]);
        instalar_env(&e, &dir);
        assert_eq!(modo(&dir.join(".env")), 0o600, "el .env nuevo");

        // Un `.env` heredado con permisos abiertos y una clave a migrar: la reescritura lo cierra y
        // su copia previa nace cerrada también.
        let previo = dir.join(".env");
        std::fs::write(&previo, "MIURA_RECALL_TOPK=7\n").unwrap();
        std::fs::set_permissions(&previo, std::fs::Permissions::from_mode(0o644)).unwrap();
        instalar_env(&e, &dir);
        assert_eq!(modo(&previo), 0o600, "el .env reescrito");
        let copias: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.to_string_lossy().contains(".env.bak-"))
            .collect();
        assert!(!copias.is_empty(), "la migración deja copia");
        for c in copias {
            assert_eq!(modo(&c), 0o600, "{}", c.display());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Solo donde CUDA es elegible: `sembrar_gpu` decide con `Plataforma::actual()` y en macOS no
    // hay CUDA aunque la sonda finja una NVIDIA (causa raíz del rojo en macOS: la prueba daba por
    // hecha una plataforma). `Entorno` no lleva costura de plataforma y abrirla cambiaría su API
    // pública; en macOS vale la prueba de abajo, que fija lo contrario.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn con_nvidia_valida_el_env_nuevo_enciende_la_gpu_y_el_plan_dice_como_apagarla() {
        let (e, dir, _) = maquina_gpu("nueva", nvidia_valida(), &[]);
        let (plan, env) = instalar_env(&e, &dir);
        assert!(env.contains("\nENGRAM_GPU=cuda\n"), "{env}");
        assert!(env.contains("Para apagarla: ENGRAM_GPU=off."));
        assert!(
            plan.contains("GPU NVIDIA detectada: el reordenador la usará"),
            "{plan}"
        );
        assert!(
            plan.contains("Para apagarlo: ENGRAM_GPU=off en el .env"),
            "{plan}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sin_gpu_o_con_sondeo_fallido_no_se_escribe_nada_y_no_es_un_error() {
        for (nombre, sondeo) in [
            ("vacia", Sondeo::default()),
            (
                "fallo",
                Sondeo {
                    error: Some("la biblioteca no abre".into()),
                    ..Sondeo::default()
                },
            ),
        ] {
            let (e, dir, _) = maquina_gpu(nombre, sondeo, &[]);
            let (plan, env) = instalar_env(&e, &dir);
            assert!(!env.contains("ENGRAM_GPU"), "{env}");
            assert_eq!(plan, "crear .env nuevo y comentado");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn una_gpu_integrada_no_cuenta_como_valida() {
        let mut s = nvidia_valida();
        s.dispositivos[0].integrada = true;
        let (e, dir, _) = maquina_gpu("integrada", s, &[]);
        let (_, env) = instalar_env(&e, &dir);
        assert!(!env.contains("ENGRAM_GPU"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn la_eleccion_del_usuario_se_respeta_sea_cual_sea_y_ni_se_sondea() {
        for previo in [
            "ENGRAM_GPU=off\n",
            "ENGRAM_GPU=cuda\n",
            "ENGRAM_GPU=\n",
            "ENGRAM_DEVICE=cpu\n",
            "  ENGRAM_DEVICE = gpu\n",
        ] {
            let (e, dir, llamadas) = maquina_gpu("previa", nvidia_valida(), &[]);
            std::fs::write(dir.join(".env"), previo).unwrap();
            let (_, env) = instalar_env(&e, &dir);
            let escritas = env.lines().filter(|l| l.contains("ENGRAM_GPU")).count();
            assert_eq!(
                escritas,
                usize::from(previo.contains("ENGRAM_GPU")),
                "{previo:?} -> {env}"
            );
            assert!(!env.contains("ENGRAM_GPU=cuda\n") || previo == "ENGRAM_GPU=cuda\n");
            assert_eq!(llamadas.get(), 0, "con elección previa no se sondea");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn la_eleccion_hecha_en_el_entorno_del_usuario_tambien_se_respeta() {
        let (e, dir, llamadas) = maquina_gpu("entorno", nvidia_valida(), &[("ENGRAM_GPU", "off")]);
        let (_, env) = instalar_env(&e, &dir);
        assert!(!env.contains("ENGRAM_GPU"));
        assert_eq!(llamadas.get(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Solo donde CUDA es elegible (ver la prueba del `.env` nuevo).
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn un_env_existente_sin_eleccion_recibe_la_gpu_una_sola_vez_y_la_reinstalacion_no_cambia() {
        let (e, dir, _) = maquina_gpu("existente", nvidia_valida(), &[]);
        std::fs::write(dir.join(".env"), "MCP_MEMORY_DB=x\n").unwrap();
        let (plan, env) = instalar_env(&e, &dir);
        assert!(env.contains("\nENGRAM_GPU=cuda\n"), "{env}");
        assert!(plan.contains("Para apagarlo: ENGRAM_GPU=off en el .env"));
        // Segunda pasada: ya hay elección (la que se escribió) y no hay nada que añadir.
        let (plan2, env2) = instalar_env(&e, &dir);
        assert_eq!(env2, env);
        assert!(!plan2.contains("GPU NVIDIA"), "{plan2}");
        // Y si el usuario la apaga, sigue apagada.
        std::fs::write(
            dir.join(".env"),
            env.replace("ENGRAM_GPU=cuda", "ENGRAM_GPU=off"),
        )
        .unwrap();
        let (_, env3) = instalar_env(&e, &dir);
        assert!(env3.contains("ENGRAM_GPU=off") && !env3.contains("ENGRAM_GPU=cuda"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// En macOS no se siembra `cuda` por muy válida que parezca la gráfica: el reordenador no la
    /// usaría allí y el `.env` prometería una GPU que no se usa.
    #[cfg(target_os = "macos")]
    #[test]
    fn en_macos_no_se_siembra_cuda_aunque_la_sonda_vea_una_nvidia_valida() {
        let (e, dir, _) = maquina_gpu("macos", nvidia_valida(), &[]);
        let (_, env) = instalar_env(&e, &dir);
        assert!(!env.contains("ENGRAM_GPU"), "{env}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
