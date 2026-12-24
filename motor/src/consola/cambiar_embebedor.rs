//! `engram cambiar-embebedor [qwen-gguf] [--db ruta]`: deja el embebedor de producción asegurado y
//! el corpus en su espacio (porte de `bin/use-embedder.js`). Es el cutover y la reparación en una
//! pieza: tras él, los vectores guardados, el perfil sellado, el `.env` y los anclajes cuentan lo
//! mismo.
//!
//! Orquesta a los dueños que ya existen, sin reimplementar nada: el GGUF lo deja en su sitio
//! [`crate::modelos::descarga::asegurar`]; la copia previa es
//! [`crate::almacen::Almacen::copia`]; las variables del `.env` las escribe el servicio del
//! catálogo ([`crate::catalogo::servicio::fijar_env_del_motor`], el mismo que `admin.envSet`); el
//! reindexado y el re-sellado del perfil son los de `engram almacen reindexar`
//! (`crate::almacen::consola::reindexar::reindexar_corpus`); y los anclajes, los de
//! `engram medir-anclajes` (`super::medir_anclajes::medir_y_escribir`).
//!
//! Orden de los pasos (el de Node: el `.env` cambia ANTES de reindexar): 1 asegurar el modelo,
//! 2 copia `.bak-<fecha>` del corpus, 3 backend y ruta del modelo en el `.env`, 4 reindexar y
//! re-sellar, 5 anclajes. Por eso un fallo a mitad deja cosas hechas: la orden dice cuáles, y cómo
//! volver (restaurar la copia y los valores previos del `.env`) o cómo terminar.
//!
//! Los embebedores soportados son uno solo (`qwen-gguf`, el flip de 2026-06-16 amputó el otro).
//!
//! Códigos de salida: 0 hecho, 1 backend no soportado o falló un paso, 2 error de uso, 3 la base
//! no existe (se comprueba ANTES de bajar el modelo: no se descargan 610 MB para nada).
//!
//! Puerta pública: [`ejecutar`] y [`ejecutar_proceso`].

use std::io::Write;
use std::path::{Path, PathBuf};

use super::instalacion::Instalacion;
use super::medir_anclajes::medir_y_escribir;
use crate::almacen::consola::reindexar::reindexar_corpus;
use crate::almacen::consola::{abrir_en, con_entorno_de_proceso, resolver_ruta, Entorno};
use crate::almacen::estadisticas::estadisticas;
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::catalogo::servicio::fijar_env_del_motor;
use crate::compat_js::{a_cadena_js, iso_desde_ms};
use crate::escritor_env::valor_de_clave;
use crate::json::Valor;
use crate::modelos::descarga::{asegurar, Modelo};
use crate::recall::medir_anclajes::MUESTRA_POR_DEFECTO;
use crate::red::http::Opciones as OpcionesRed;

/// El único embebedor vivo.
const BACKEND: &str = crate::recall::anclajes::BACKEND_POR_DEFECTO;
/// Variable del `.env` con el backend.
const VAR_BACKEND: &str = "ENGRAM_EMBEDDING_BACKEND";
/// Variable del `.env` con la ruta del GGUF.
const VAR_MODELO: &str = "ENGRAM_QWEN_GGUF";

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "cambiar-embebedor",
    "asegura el embebedor de producción y reindexa el corpus",
)
.con_detalle(
    "Pasos: 1 asegura el GGUF (descarga si falta) · 2 copia <base>.bak-<fecha> · 3 fija el backend y\nla ruta del modelo en el .env · 4 reindexa y re-sella el perfil · 5 mide los anclajes.",
)
.con_opciones(&[Opcion::DB])
.con_posicionales("backend", 0, Some(1), "Embebedor pedido (solo `qwen-gguf`).")
.con_pie(
    "Códigos de salida:\n  0  OK\n  1  Backend no soportado o falló un paso (la salida dice qué quedó hecho y cómo volver atrás)\n  2  Error de argumentos\n  3  La base no existe",
);

/// Argumentos ya analizados.
struct Argumentos {
    db: Option<PathBuf>,
    /// Backend pedido, en minúsculas (`qwen-gguf` si no se dice).
    backend: String,
}

fn argumentos(l: &Leidos) -> Argumentos {
    Argumentos {
        db: l.valor("db").map(PathBuf::from),
        backend: l
            .posicionales()
            .first()
            .map_or_else(|| BACKEND.to_owned(), |b| b.to_lowercase()),
    }
}

/// Lo que ya está hecho cuando un paso falla: alimenta el aviso de qué quedó y cómo volver.
struct Avance {
    base: PathBuf,
    copia: Option<PathBuf>,
    /// Valores que tenían las dos variables del `.env` antes de cambiarlas, si ya se cambiaron.
    env_previo: Option<(Option<String>, Option<String>)>,
    reindexadas: Option<usize>,
}

impl Avance {
    /// Cuenta, paso a paso y en llano, el estado en que queda la instalación y qué hacer.
    fn informar(&self, paso: &str, causa: &str, entorno: &Entorno<'_>, err: &mut dyn Write) {
        let mut t = format!("\nERROR en {paso}: {causa}\n\nLo que ya está hecho:\n");
        match (&self.copia, &self.env_previo, self.reindexadas) {
            (None, ..) => t.push_str("  - nada: el corpus y el .env siguen como estaban.\n"),
            (Some(copia), env, reindexadas) => {
                t.push_str(&format!("  - copia del corpus: {}\n", copia.display()));
                if env.is_some() {
                    t.push_str(&format!(
                        "  - .env con {VAR_BACKEND} y {VAR_MODELO} ya cambiados\n"
                    ));
                }
                if let Some(n) = reindexadas {
                    t.push_str(&format!("  - {n} memorias reindexadas\n"));
                }
            }
        }
        if let Some(copia) = &self.copia {
            t.push_str(&format!(
                "\nPara terminar: vuelve a ejecutar `{}` (es idempotente, pero conserva la copia de arriba: las nuevas serán del estado a medias).\n",
                entorno.orden("cambiar-embebedor")
            ));
            t.push_str(&format!(
                "Para volver atrás: con el demonio parado, restaura la copia sobre la base\n  copia {} → {}\n",
                copia.display(),
                self.base.display()
            ));
            if let Some((backend, modelo)) = &self.env_previo {
                let antes =
                    |v: &Option<String>| v.clone().unwrap_or_else(|| "(sin definir)".to_owned());
                t.push_str(&format!(
                    "y deja en el .env {VAR_BACKEND}={} y {VAR_MODELO}={}.\n",
                    antes(backend),
                    antes(modelo)
                ));
            }
        }
        t.push('\n');
        let _ = err.write_all(t.as_bytes());
    }
}

/// Copia coherente del corpus junto a la base (`<base>.bak-<fecha>`, la fecha con `:` y `.` como
/// `-` para que valga de nombre de fichero). Se hace con el almacén ABIERTO EN SOLO LECTURA y ANTES
/// de abrirlo para escribir: abrir en mantenimiento migra y sella, y la copia debe ser el estado
/// previo exacto. La copia en caliente incluye lo que esté en el WAL (Node copiaba solo el fichero).
fn copiar_corpus(ruta: &Path, entorno: &Entorno<'_>) -> Result<PathBuf, String> {
    let fecha = iso_desde_ms((entorno.reloj)()).replace([':', '.'], "-");
    let mut nombre = ruta.as_os_str().to_owned();
    nombre.push(format!(".bak-{fecha}"));
    let destino = PathBuf::from(nombre);
    let (mut almacen, _) =
        abrir_en(ruta, ModoAlmacen::SoloLectura, entorno).map_err(|e| e.to_string())?;
    almacen.copia(&destino).map_err(|e| e.to_string())?;
    Ok(destino)
}

/// Texto del `.env`: vacío si el fichero no existe (instalación sin overrides), error en
/// cualquier otro fallo de lectura. Causa raíz: tragar un `.env` ilegible (permisos, disco) daba
/// «sin valores previos» y la orden sobrescribía el fichero sin poder decir al usuario a qué
/// valores volver.
fn leer_env(ruta: &Path) -> Result<String, String> {
    // Con tope (`TOPE_ENV`): entrada no fiable, no se carga entera si es patológica.
    match crate::lectura_acotada::leer_texto_laxo(ruta, crate::config::TOPE_ENV) {
        Ok(texto) => Ok(texto),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("no se pudo leer {}: {e}", ruta.display())),
    }
}

/// Fija las dos variables del `.env` con el dueño del catálogo y devuelve sus valores previos.
fn fijar_env(
    instalacion: &Instalacion,
    modelo: &Path,
    ahora_ms: i64,
) -> Result<(Option<String>, Option<String>), String> {
    let ruta = instalacion.archivo_env();
    let texto = leer_env(&ruta)?;
    let previos = (
        valor_de_clave(&texto, VAR_BACKEND),
        valor_de_clave(&texto, VAR_MODELO),
    );
    fijar_env_del_motor(&ruta, VAR_BACKEND, BACKEND, ahora_ms).map_err(|e| e.to_string())?;
    fijar_env_del_motor(&ruta, VAR_MODELO, &modelo.to_string_lossy(), ahora_ms)
        .map_err(|e| e.to_string())?;
    Ok(previos)
}

/// Ejecuta la orden.
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => argumentos(&l),
        Err(codigo) => return codigo,
    };
    if a.backend != BACKEND {
        let _ = write!(
            err,
            "SLE es qwen-GGUF-only desde el flip 2026-06-16 (e5 amputado).\nUso: engram cambiar-embebedor [qwen-gguf]  (asegura el GGUF + reindexa el corpus).\n"
        );
        return 1;
    }
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        Err(_) => return 3,
    };
    let Some(instalacion) = Instalacion::del_entorno(entorno) else {
        let _ = writeln!(
            err,
            "no se localiza la carpeta de la instalación: sin ella no hay dónde fijar el .env ni los anclajes"
        );
        return 1;
    };
    let mut avance = Avance {
        base: ruta.clone(),
        copia: None,
        env_previo: None,
        reindexadas: None,
    };
    let _ = write!(out, "\n  SUGO Engram — flip de embebedor → {BACKEND}\n\n");

    // 1) El GGUF en su sitio (descarga si falta, idempotente).
    let _ = writeln!(out, "1/4  Resolviendo el GGUF Q8_0 (descarga si falta)…");
    let modelo = match asegurar(
        Modelo::Embebedor,
        entorno.config,
        instalacion.raiz(),
        &OpcionesRed::default(),
        &mut |t| {
            let _ = writeln!(out, "{t}");
        },
    ) {
        Ok((modelo, _)) => modelo,
        Err(e) => {
            avance.informar("el paso 1 (modelo)", &e.to_string(), entorno, err);
            return 1;
        }
    };
    let _ = writeln!(out, "     modelo: {}", modelo.display());

    // 2) Copia previa del corpus: es el camino de vuelta de todo lo que sigue.
    match copiar_corpus(&ruta, entorno) {
        Ok(copia) => {
            let _ = writeln!(out, "2/4  Backup del corpus → {}", copia.display());
            avance.copia = Some(copia);
        }
        Err(e) => {
            avance.informar("el paso 2 (copia del corpus)", &e, entorno, err);
            return 1;
        }
    }

    // 3) Backend y ruta del modelo en el `.env` (lo lee el servidor al arrancar).
    match fijar_env(&instalacion, &modelo, (entorno.reloj)()) {
        Ok(previos) => avance.env_previo = Some(previos),
        Err(e) => {
            avance.informar("el paso 3 (.env)", &e, entorno, err);
            return 1;
        }
    }
    let _ = writeln!(out, "3/4  .env actualizado ({VAR_BACKEND}={BACKEND}).");

    // 4) Reindexado con el nuevo backend y re-sellado del perfil.
    let (mut almacen, _) = match abrir_en(&ruta, ModoAlmacen::Mantenimiento, entorno) {
        Ok(x) => x,
        Err(e) => {
            avance.informar("el paso 4 (abrir el corpus)", &e.to_string(), entorno, err);
            return 1;
        }
    };
    let total = match almacen.leer(|l| estadisticas(l, false)) {
        Ok(s) => s.total,
        Err(e) => {
            avance.informar("el paso 4 (leer el corpus)", &e.to_string(), entorno, err);
            return 1;
        }
    };
    if total == 0 {
        let _ = writeln!(out, "4/5  Corpus vacío: nada que reindexar.");
    } else {
        let _ = writeln!(
            out,
            "4/5  Reindexando {total} memorias con {BACKEND} (re-embebe el corpus)…"
        );
    }
    // Con el corpus vacío el núcleo no embebe nada y solo re-sella; si `total` no cuenta las
    // pendientes (que sí tienen vector propio), las reindexa igualmente en vez de dejarlas en el
    // espacio del modelo anterior.
    match reindexar_corpus(&mut almacen, entorno.documentos, &mut |hechas, de| {
        let _ = write!(out, "\r     {hechas}/{de}");
        let _ = out.flush();
    }) {
        Ok(n) => {
            avance.reindexadas = Some(n);
            if total > 0 {
                let _ = writeln!(out);
            }
        }
        Err(e) => {
            avance.informar("el paso 4 (reindexado)", &e, entorno, err);
            return 1;
        }
    }

    // 5) Anclajes: dejar el corpus ORGANIC-READY desde el propio flip. Los umbrales del recall se
    //    derivan de ellos; medirlos aquí evita un paso manual aparte. NO activa el modo orgánico
    //    (sigue opt-in con ENGRAM_ORGANIC_THRESHOLDS=1): solo deja el dato medido.
    if total > 0 {
        let _ = writeln!(
            out,
            "5/5  Midiendo anclajes orgánicos (suelo de ruido + banda relevante)…"
        );
        match medir_y_escribir(
            &mut almacen,
            entorno,
            BACKEND,
            MUESTRA_POR_DEFECTO,
            // Sin mínimo: el fichero es de un backend recién estrenado, no hay calibrado que pisar.
            0,
            &instalacion.datos(),
        ) {
            Ok(Some((destino, anclajes))) => {
                let sep = &anclajes.separabilidad;
                let separable = if sep.separable {
                    "sí ✓"
                } else {
                    "⚠️ no fiable"
                };
                let _ = writeln!(
                    out,
                    "     → {}  (separable: {separable}, margen {})",
                    destino.display(),
                    a_cadena_js(&Valor::Numero(sep.margen))
                );
                let _ = writeln!(
                    out,
                    "     Para activar los umbrales orgánicos: ENGRAM_ORGANIC_THRESHOLDS=1 en .env (opt-in)."
                );
            }
            // Un corpus de solo pendientes pasa el filtro de `total` pero no tiene muestra.
            Ok(None) => {}
            Err(e) => {
                let paso = format!(
                    "el paso 5 (anclajes; el corpus YA está reindexado, mídelos con `{}`)",
                    entorno.orden("medir-anclajes")
                );
                avance.informar(&paso, &e, entorno, err);
                return 1;
            }
        }
    } else {
        let _ = writeln!(
            out,
            "5/5  (sin corpus → sin anclajes; se medirán con `{}` al haber memorias).",
            entorno.orden("medir-anclajes")
        );
    }
    let _ = write!(
        out,
        "\n  ✅ Backend activo: {BACKEND}. REINICIA el cliente MCP para que tome el .env.\n\n"
    );
    0
}

/// Punto de entrada del ejecutable: el entorno real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| ejecutar(args, entorno, out, err))
}

#[cfg(test)]
mod pruebas_leer_env {
    use super::leer_env;

    /// Ausente es «sin overrides»; ilegible (aquí, un directorio) es un error con la ruta, no un
    /// `.env` vacío que la orden sobrescribiría a ciegas.
    #[test]
    fn solo_la_ausencia_es_un_env_vacio() {
        let d = std::env::temp_dir().join(format!("engram-leer-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(leer_env(&d.join("no-existe")), Ok(String::new()));
        assert!(leer_env(&d).unwrap_err().contains("no se pudo leer"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
