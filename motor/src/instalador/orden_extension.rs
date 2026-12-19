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
use super::editores::EDITORES;
use super::entorno::Entorno;
use super::extension_editor::{aplicar, VsixDada};
use super::version_claude::ejecutor_claude_real;
use crate::argumentos::{Gramatica, Opcion};
use crate::rutas::Rutas;
use std::path::Path;

/// Lo que va antes de la lista de editores en la ayuda.
const DETALLE_ANTES: &str = "Pone la extensión de la versión de este ejecutable en cada editor de la familia VS Code en uso (";
/// Lo que va después de la lista de editores en la ayuda.
const DETALLE_DESPUES: &str = "): sustituye una más antigua y nunca retrocede una más nueva. Descarga la VSIX verificada de la release; con --vsix usa ese fichero y no descarga nada. Una extensión de la 4.x que no se pueda sustituir se desinstala, porque puede volver a arrancar la 4.x. Sale con 0 si todos los editores que tienen orden de consola quedan con la extensión al día (o más nueva); uno sin orden de consola solo da un aviso con el camino manual. Sale con 1 si alguno con orden queda sin ella o si sigue instalada una de la 4.x.";
/// Separador de la lista de editores de la ayuda.
const SEPARADOR: &str = ", ";

/// Copia `origen` en `destino` desde `pos` y devuelve la posición siguiente.
const fn copiar(destino: &mut [u8], mut pos: usize, origen: &str) -> usize {
    let bytes = origen.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        destino[pos] = bytes[i];
        pos += 1;
        i += 1;
    }
    pos
}

/// Recorre los editores con orden de consola (los que de verdad se manejan desde aquí; el
/// servidor remoto no la tiene) y, según `destino`, solo mide el texto o lo escribe.
///
/// Causa raíz del diseño: la ayuda enumeraba los editores a mano y se quedó sin «Antigravity IDE»
/// al añadirse a [`EDITORES`]. La ayuda es un `&'static str` de una gramática estática, así que la
/// lista se compone en tiempo de compilación desde el dueño (sin asignar ni repetir nombres).
const fn componer(destino: Option<&mut [u8]>) -> usize {
    let mut buffer = destino;
    let mut pos = 0;
    let mut primero = true;
    let mut i = 0;
    // Un trozo se escribe solo si hay destino; si no, solo se avanza la posición (la medida).
    macro_rules! poner {
        ($texto:expr) => {
            match buffer.as_mut() {
                Some(d) => pos = copiar(d, pos, $texto),
                None => pos += $texto.len(),
            }
        };
    }
    poner!(DETALLE_ANTES);
    while i < EDITORES.len() {
        if EDITORES[i].orden.is_some() {
            if !primero {
                poner!(SEPARADOR);
            }
            poner!(EDITORES[i].nombre);
            primero = false;
        }
        i += 1;
    }
    poner!(DETALLE_DESPUES);
    pos
}

/// Tamaño en bytes del texto de la ayuda.
const LARGO_DETALLE: usize = componer(None);

/// Bytes del texto de la ayuda, ya compuestos.
const BYTES_DETALLE: [u8; LARGO_DETALLE] = {
    let mut b = [0u8; LARGO_DETALLE];
    componer(Some(&mut b));
    b
};

/// Texto de la ayuda de la orden: la lista de editores sale de [`EDITORES`].
const DETALLE: &str = match std::str::from_utf8(&BYTES_DETALLE) {
    Ok(t) => t,
    // Imposible: solo se copian cadenas que ya son UTF-8 completas. Vacío en vez de pánico.
    Err(_) => "",
};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "instalar-extension",
    "instala la extensión de VS Code de SUGO Engram en tus editores",
)
.con_detalle(DETALLE)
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

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Causa raíz: la ayuda enumeraba los editores a mano y no nombraba «Antigravity IDE». La lista
    /// exacta (mismo orden, todos los editores con orden de consola) debe salir de [`EDITORES`]: si se
    /// añade uno y la ayuda no lo nombra, esta prueba falla.
    #[test]
    fn la_ayuda_nombra_todos_los_editores_con_orden() {
        let nombres: Vec<&str> = EDITORES
            .iter()
            .filter(|e| e.orden.is_some())
            .map(|e| e.nombre)
            .collect();
        assert!(nombres.contains(&"Antigravity IDE"));
        let ayuda = GRAMATICA.ayuda();
        assert!(
            ayuda.contains(&format!("en uso ({})", nombres.join(", "))),
            "{ayuda}"
        );
        // El servidor remoto no tiene orden de consola: no es un editor al que se le instale desde aquí.
        assert!(!ayuda.contains("servidor remoto"), "{ayuda}");
    }
}
