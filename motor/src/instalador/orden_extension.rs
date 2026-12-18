//! `engram instalar-extension [--vsix <fichero>]`: el paso de la extensión de VS Code del
//! instalador, solo, para repetirlo a mano (sin red, tras un fallo o con otra VSIX).
//!
//! Misma regla que dentro de `instalar` ([`super::extension_editor`] es su dueño): no se escribe
//! una segunda. Diferencia deliberada de código de salida: dentro de `instalar` un fallo blando es
//! un aviso, pero esta orden EXISTE para dejar la extensión puesta, así que no conseguirlo es su
//! fallo.
//!
//! Códigos ([`super::extension_editor::Resumen::ha_fallado`] lo decide): 0 todos los editores con
//! orden de consola acaban al día o con una más nueva (también si no hay ninguno en uso, o si los
//! que la necesitan solo carecen de orden: eso es aviso, con el camino manual) · 1 algún editor con
//! orden acaba sin ella o con una más vieja (orden que falla, sin VSIX, VSIX rechazada), o sobrevive
//! una de la 4.x · 2 uso erróneo (lo emite la gramática).
//!
//! Puerta pública: [`GRAMATICA`], [`ejecutar_proceso`].

use super::consola::Consola;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::extension_editor::{aplicar, VsixDada};
use super::version_claude::ejecutor_claude_real;
use crate::argumentos::{Gramatica, Opcion};
use crate::rutas::Rutas;
use std::path::Path;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "instalar-extension",
    "instala la extensión de VS Code de SUGO Engram en tus editores",
)
.con_detalle(
    "Pone la extensión de la versión de este ejecutable en cada editor de la familia VS Code en uso (VS Code, Insiders, VSCodium, Cursor, Windsurf, Antigravity): sustituye una más antigua y nunca retrocede una más nueva. Descarga la VSIX verificada de la release; con --vsix usa ese fichero y no descarga nada. Una extensión de la 4.x que no se pueda sustituir se desinstala, porque puede volver a arrancar la 4.x. Sale con 0 si todos los editores que tienen orden de consola quedan con la extensión al día (o más nueva); uno sin orden de consola solo da un aviso con el camino manual. Sale con 1 si alguno con orden queda sin ella o si sigue instalada una de la 4.x.",
)
.con_opciones(&[
    Opcion::valor(
        "vsix",
        "fichero",
        "Instala esta VSIX en vez de descargarla (para trabajar sin conexión). Antes se lee su versión: no se instala una anterior a la 5.0 ni una más vieja que la que ya tiene un editor.",
    ),
    Opcion::bandera(
        "permitir-retroceso",
        "Con --vsix, instala la VSIX aunque sea más vieja que la que ya tiene un editor (nunca una anterior a la 5.0).",
    ),
])
.con_requiere(&[("permitir-retroceso", &["vsix"])]);

/// Punto de entrada del ejecutable: entorno real y salida estándar. Devuelve el código de salida.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    let leidos = match GRAMATICA.leer_en_proceso(args) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    let entorno = Rutas::detectar().map_err(|e| e.to_string()).and_then(|r| {
        Entorno::del_proceso(
            r.raiz().to_string_lossy().into_owned(),
            ejecutor_claude_real(),
        )
        .map_err(|e| e.to_string())
    });
    let entorno = match entorno {
        Ok(e) => e,
        Err(m) => {
            eprintln!("❌ Error: {m}");
            return 1;
        }
    };
    let mut consola = Consola::estandar();
    let resumen = aplicar(
        &mut Contexto {
            entorno: &entorno,
            consola: &mut consola,
        },
        leidos.valor("vsix").map(|f| VsixDada {
            ruta: Path::new(f),
            permitir_retroceso: leidos.hay("permitir-retroceso"),
        }),
    );
    for m in &resumen.obsoletas_vivas {
        eprintln!("❌ {m}");
    }
    i32::from(resumen.ha_fallado())
}
