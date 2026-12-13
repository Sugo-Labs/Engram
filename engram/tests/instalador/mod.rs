//! Arnés de pruebas del instalador de Rust frente a vectores guardados.
//!
//! Oráculo único (D-369, `MIGRACION.md`): los vectores guardados (`engram/tests/vectores-instalador/`:
//! estado inicial, plan impreso y árbol final), cuyo dueño es `vectores.rs`. La parte diferencial
//! (`node bin/init-engram.js` en vivo) se retiró al sacar Node del repositorio.
// Cada binario de pruebas usa un subconjunto del arnés compartido.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
// Se mantiene a nivel de módulo (comprobado 09/12/2026): tres binarios montan el arnés y cada
// uno deja sin usar un subconjunto distinto (decenas de casos, la desinstalación...);
// una excepción por elemento tendría que acertar cuál queda muerto en CADA binario. Los dos
// ayudantes que no usaba ninguno (`Estado::texto`, `Estado::de_texto`) se han borrado.
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada binario usa solo parte de sus ayudantes"
)]

pub mod banco;
pub mod casos;
pub mod estado;
pub mod ilegibles;
pub mod normalizar;
pub mod vectores;

use banco::{Arbol, Banco, Quien};
use estado::Estado;

/// Lo observado tras ejecutar un instalador sobre un estado, ya en forma comparable.
#[derive(Clone, Debug)]
pub struct Observado {
    /// Salida estándar normalizada.
    pub stdout: String,
    /// Salida de error (solo informativa: los textos de error no se comparan).
    pub stderr: String,
    /// Código de salida.
    pub codigo: i32,
    /// Árbol de ficheros normalizado.
    pub arbol: Arbol,
}

/// Ejecuta `quien` sobre el estado y lo fotografía.
pub fn observar(banco: &Banco, quien: Quien, e: &Estado) -> Observado {
    banco.preparar(e);
    let inicial = banco.arbol();
    let r = banco.ejecutar(quien, e);
    let mut arbol = banco.arbol();
    // Un ejecutable apartado durante LA EJECUCIÓN depende de si el sistema (el antivirus que
    // escanea el binario recién copiado) tenía el destino bloqueado en ese instante: ni Node ni
    // Rust lo deciden, así que no se compara. Los apartados que ya estaban en el estado inicial sí
    // (los dos deben limpiarlos); el apartado por destino en uso lo prueba aparte, con un proceso
    // vivo de verdad.
    arbol.retain(|k, _| inicial.contains_key(k) || !k.starts_with("raiz/bin/engram-viejo-"));
    Observado {
        stdout: normalizar::comparable(&r.stdout, banco),
        stderr: r.stderr,
        codigo: r.codigo,
        arbol: normalizar::arbol_comparable(&arbol, banco),
    }
}
