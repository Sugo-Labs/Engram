//! `engram adn [--json|--markdown] [--preferencias]`: imprime el genoma y, con `--preferencias`,
//! el contexto de arranque de sesión (genoma + preferencias del usuario). Funde `bin/get-adn.js`
//! (sin `--preferencias`) y `bin/init.js` (con ella): eran el mismo volcado con y sin base.
//!
//! Cáscara fina: el genoma lo lee [`Adn`], las preferencias las lee la puerta del almacén y aquí
//! solo se analizan argumentos y se presenta. Salida de texto y JSON idénticas a las de Node (ver
//! `motor/tests/datos/casos_consola.mjs`), con una excepción heredada A PROPÓSITO: la cabecera del
//! modo `--preferencias` dice «v1.0» fija, como `init.js`, y no la versión viva del genoma.
//!
//! Códigos de salida: 0 hecho, 1 falló (genoma o base ilegibles), 2 error de uso.
//!
//! Puerta pública: [`ejecutar_con`], [`ejecutar_proceso`], [`Entorno`].

use std::io::Write;
use std::path::PathBuf;

use super::{ruta_adn, Adn};
use crate::almacen::consola::abrir;
use crate::almacen::memorias::listar_por_tipo_todas;
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::fecha::{ahora_ms, iso_desde_ms};
use crate::config::Config;
use crate::consola::instalacion::{config_de_consola, Instalacion};
use crate::json::{escribir_sangrado, objeto, Valor};
use crate::rutas::Rutas;

/// Lo que la orden toma del mundo exterior; las pruebas lo sustituyen por dobles.
pub struct Entorno<'a> {
    /// Raíz de instalación (donde vive `recursos/adn.json`).
    pub raiz: &'a dyn Fn() -> Result<PathBuf, String>,
    /// Base por defecto (solo se llama con `--preferencias` y sin `--db`).
    pub ruta_bd: &'a dyn Fn() -> Result<PathBuf, String>,
    /// `Date.now()`.
    pub reloj: &'a dyn Fn() -> i64,
    /// Configuración ya resuelta del proceso: con ella se abre la base, en vez de que la apertura
    /// relea el entorno por su cuenta.
    pub config: &'a Config,
}

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica =
    Gramatica::nueva("adn", "imprime el ADN de Engram").con_opciones(&[
        Opcion::bandera("json", "Salida JSON pura (por defecto markdown)."),
        // Node lo acepta y es el valor por defecto; si va junto a `--json`, gana `--json`.
        Opcion::bandera("markdown", "Salida markdown (la de por defecto)."),
        Opcion::bandera(
            "preferencias",
            "Añade las preferencias del usuario (contexto de arranque de sesión).",
        ),
        Opcion::valor(
            "db",
            "ruta",
            "Base de datos para --preferencias (por defecto MCP_MEMORY_DB o la de la instalación).",
        ),
    ]);

/// Argumentos ya analizados.
struct Argumentos {
    json: bool,
    preferencias: bool,
    db: Option<PathBuf>,
}

fn argumentos(l: &Leidos) -> Argumentos {
    Argumentos {
        json: l.hay("json"),
        preferencias: l.hay("preferencias"),
        db: l.valor("db").map(PathBuf::from),
    }
}

/// Bloque de un Spark en markdown: `<nivel> id · trigger`, línea en blanco, lección, línea en blanco.
fn bloque_spark(lineas: &mut Vec<String>, nivel: &str, titulo: String, leccion: &str) {
    lineas.push(format!("{nivel} {titulo}"));
    lineas.push(String::new());
    lineas.push(leccion.to_owned());
    lineas.push(String::new());
}

/// Líneas del genoma. `nivel` es el encabezado de cada Spark (`##` suelto, `###` dentro del arranque).
fn lineas_adn(adn: &Adn, nivel: &str) -> Vec<String> {
    let n = adn.referencia.len() + adn.reflejos.len();
    let mut l = Vec::new();
    l.push(String::new());
    l.push(format!(
        "Genoma inmutable del motor de memoria asociativa. Estos {n} Sparks definen invariantes, garantías y arquitectura."
    ));
    l.push(String::new());
    for s in adn.conjunto() {
        bloque_spark(
            &mut l,
            nivel,
            format!("{} · {}", s.id, s.trigger),
            &s.lesson,
        );
    }
    l
}

/// `console.log(lineas.join('\n'))`.
fn imprimir(out: &mut dyn Write, lineas: &[String]) {
    let _ = writeln!(out, "{}", lineas.join("\n"));
}

/// Ejecuta `engram adn` con `args` (lo que sigue a `adn`) y devuelve el código de salida.
pub fn ejecutar_con(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => argumentos(&l),
        Err(codigo) => return codigo,
    };
    let ruta = match (entorno.raiz)() {
        Ok(r) => ruta_adn(&r),
        Err(m) => {
            let _ = writeln!(err, "✗ no se pudo localizar la instalación: {m}");
            return 1;
        }
    };
    let adn = match Adn::cargar(&ruta) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(err, "✗ {e}");
            return 1;
        }
    };
    if !a.preferencias {
        return solo_adn(&a, &adn, &ruta, out, err);
    }
    con_preferencias(&a, &adn, &ruta, entorno, out, err)
}

/// `get-adn`: el genoma solo.
fn solo_adn(
    a: &Argumentos,
    adn: &Adn,
    ruta: &std::path::Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if a.json {
        return match Adn::conjunto_json(ruta).and_then(|v| {
            escribir_sangrado(&v).map_err(|e| super::ErrorAdn {
                ruta: ruta.to_path_buf(),
                detalle: e.to_string(),
            })
        }) {
            Ok(t) => {
                let _ = writeln!(out, "{t}");
                0
            }
            Err(e) => {
                let _ = writeln!(err, "✗ {e}");
                1
            }
        };
    }
    let mut l = vec![format!("# 🧬 ADN DE SUGO ENGRAM v{}", adn.version)];
    l.extend(lineas_adn(adn, "##"));
    imprimir(out, &l);
    0
}

/// `init`: genoma y preferencias de la base.
fn con_preferencias(
    a: &Argumentos,
    adn: &Adn,
    ruta_genoma: &std::path::Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    // Mismo mensaje y código que `init.js` ante cualquier fallo.
    let fallo = |err: &mut dyn Write, m: String| {
        let _ = writeln!(err, "Error al inicializar: {m}");
        1
    };
    let ruta = match a.db.clone().map_or_else(|| (entorno.ruta_bd)(), Ok) {
        Ok(r) => r,
        Err(m) => return fallo(err, m),
    };
    // Divergencia: `openDatabase` de Node CREABA una base vacía si faltaba; aquí una orden de
    // lectura no crea ficheros (un `--db` mal escrito no debe dar por buena una base nueva).
    if !ruta.is_file() {
        return fallo(err, format!("no existe la base {}", ruta.display()));
    }
    let filas = abrir(&ruta, ModoAlmacen::SoloLectura, entorno.config)
        .and_then(|(mut almacen, _)| almacen.leer(|l| listar_por_tipo_todas(l, "preference")));
    let preferencias = match filas {
        Ok(f) => f,
        Err(e) => return fallo(err, e.to_string()),
    };
    let ahora = iso_desde_ms((entorno.reloj)());
    if a.json {
        let v = objeto([
            (
                "adn",
                match Adn::conjunto_json(ruta_genoma) {
                    Ok(v) => v,
                    Err(e) => return fallo(err, e.to_string()),
                },
            ),
            (
                "preferences",
                Valor::Lista(preferencias.iter().map(|m| m.a_json()).collect()),
            ),
            ("initialized_at", Valor::Texto(ahora)),
        ]);
        return match escribir_sangrado(&v) {
            Ok(t) => {
                let _ = writeln!(out, "{t}");
                0
            }
            Err(e) => fallo(err, e.to_string()),
        };
    }
    let mut l: Vec<String> = [
        "# 🚀 INICIALIZACIÓN DE SESIÓN",
        "",
        &format!("Fecha: {ahora}"),
        "",
        "---",
        "",
        "## 🧬 ADN DE SUGO ENGRAM v1.0",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    l.extend(lineas_adn(adn, "###"));
    l.extend(["---", "", "## 🎯 PREFERENCIAS DEL USUARIO", ""].map(str::to_owned));
    if preferencias.is_empty() {
        l.extend(["(Sin preferencias configuradas aún)", ""].map(str::to_owned));
    } else {
        l.push(format!(
            "Personalizaciones activas ({} preferencias):",
            preferencias.len()
        ));
        l.push(String::new());
        for (i, p) in preferencias.iter().enumerate() {
            bloque_spark(
                &mut l,
                "###",
                format!("Preferencia {}: {}", i + 1, p.trigger),
                &p.lesson,
            );
        }
    }
    imprimir(out, &l);
    0
}

/// Punto de entrada del ejecutable: cablea el entorno real y devuelve el código de salida.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    // Causa raíz: sin el `.env` de la instalación, una base fijada solo ahí no se veía (ver
    // `config_de_consola`).
    let config = config_de_consola(
        Config::desde_proceso(),
        Instalacion::detectar().as_ref(),
        &mut std::io::stderr(),
    );
    let raiz = || {
        Rutas::detectar()
            .map(|r| r.raiz().to_path_buf())
            .map_err(|e| e.to_string())
    };
    let ruta_bd = || Rutas::base_de_la_instalacion(&config).map_err(|e| e.to_string());
    let entorno = Entorno {
        raiz: &raiz,
        ruta_bd: &ruta_bd,
        reloj: &ahora_ms,
        config: &config,
    };
    ejecutar_con(
        args,
        &entorno,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
}
