//! Paleta ANSI de las órdenes de consola (porte de `src/cli/colors.js`).
//!
//! Colorea solo si la salida estándar es un terminal y no hay `NO_COLOR` (convención
//! no-color.org; como en Node, un `NO_COLOR` vacío cuenta como ausente). Con una tubería o un
//! fichero las claves son cadenas vacías: quien capture la salida no ve secuencias de escape.
//!
//! Una sola decisión por proceso, tomada sobre la salida estándar y aplicada también al error
//! estándar: es lo que hacía Node (una constante `C` que ambos flujos compartían).
//!
//! Puerta pública: [`Paleta`].

#![cfg_attr(
    windows,
    expect(
        unsafe_code,
        reason = "frontera con el sistema operativo: activa el modo ANSI de la consola de Windows"
    )
)]

use crate::config::Config;
use std::io::IsTerminal;

/// Secuencias de escape de cada estilo; vacías si no se colorea.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paleta {
    /// Restablece el estilo.
    pub reset: &'static str,
    /// Atenuado.
    pub dim: &'static str,
    /// Negrita.
    pub bold: &'static str,
    /// Verde.
    pub green: &'static str,
    /// Amarillo.
    pub yellow: &'static str,
    /// Rojo.
    pub red: &'static str,
    /// Cian.
    pub cyan: &'static str,
    /// Gris.
    pub gray: &'static str,
    /// Magenta.
    pub magenta: &'static str,
}

impl Paleta {
    /// Sin color: todas las claves vacías.
    pub const SIN_COLOR: Paleta = Paleta {
        reset: "",
        dim: "",
        bold: "",
        green: "",
        yellow: "",
        red: "",
        cyan: "",
        gray: "",
        magenta: "",
    };

    /// Con las secuencias ANSI de `colors.js`.
    pub const CON_COLOR: Paleta = Paleta {
        reset: "\x1b[0m",
        dim: "\x1b[2m",
        bold: "\x1b[1m",
        green: "\x1b[32m",
        yellow: "\x1b[33m",
        red: "\x1b[31m",
        cyan: "\x1b[36m",
        gray: "\x1b[90m",
        magenta: "\x1b[35m",
    };

    /// Paleta del proceso: color si stdout es un terminal y `NO_COLOR` (de `config`) no dice
    /// lo contrario. En Windows, al elegir color se activa el procesamiento de secuencias
    /// ANSI de la consola (Node lo hace por debajo; sin eso la consola clásica pintaría los
    /// escapes como texto).
    pub fn del_proceso(config: &Config) -> Paleta {
        let desactivada = config.texto("NO_COLOR").is_some_and(|v| !v.is_empty());
        if desactivada || !std::io::stdout().is_terminal() {
            return Paleta::SIN_COLOR;
        }
        activar_ansi_en_consola();
        Paleta::CON_COLOR
    }
}

/// Activa `ENABLE_VIRTUAL_TERMINAL_PROCESSING` en la salida y el error estándar (Windows).
///
/// Es best-effort: si una consola no lo admite se queda como estaba, y el peor caso es el que
/// ya había (escapes visibles), no un fallo de la orden.
#[cfg(windows)]
fn activar_ansi_en_consola() {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetStdHandle(id: u32) -> *mut c_void;
        fn GetConsoleMode(manejador: *mut c_void, modo: *mut u32) -> i32;
        fn SetConsoleMode(manejador: *mut c_void, modo: u32) -> i32;
    }
    const ENABLE_VIRTUAL_TERMINAL_PROCESSING: u32 = 0x0004;
    // STD_OUTPUT_HANDLE y STD_ERROR_HANDLE: -11 y -12 como u32.
    for id in [0xFFFF_FFF5_u32, 0xFFFF_FFF4] {
        // SAFETY: `GetStdHandle` solo lee el estado del proceso; `GetConsoleMode` escribe en un
        // `u32` vivo y falla sin efectos si el manejador no es una consola (redirigido, nulo o
        // INVALID_HANDLE_VALUE); `SetConsoleMode` solo se llama con el modo que ya devolvió
        // `GetConsoleMode` más una bandera. Ningún puntero se retiene.
        unsafe {
            let h = GetStdHandle(id);
            let mut modo = 0u32;
            if !h.is_null() && h as isize != -1 && GetConsoleMode(h, &mut modo) != 0 {
                SetConsoleMode(h, modo | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
    }
}

#[cfg(not(windows))]
fn activar_ansi_en_consola() {}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn sin_color_no_deja_ninguna_secuencia() {
        let p = Paleta::SIN_COLOR;
        assert!(
            [p.reset, p.dim, p.bold, p.green, p.yellow, p.red, p.cyan, p.gray, p.magenta]
                .iter()
                .all(|s| s.is_empty())
        );
    }

    #[test]
    fn no_color_apaga_la_paleta_y_vacio_cuenta_como_ausente() {
        // Con NO_COLOR no vacío nunca hay color, sea o no un terminal.
        let c = Config::desde_pares([("NO_COLOR", "1")]);
        assert_eq!(Paleta::del_proceso(&c), Paleta::SIN_COLOR);
        // Vacío = ausente: la decisión pasa a depender solo de si stdout es un terminal, que
        // en las pruebas (salida capturada) no lo es.
        let vacio = Config::desde_pares([("NO_COLOR", "")]);
        assert_eq!(
            Paleta::del_proceso(&vacio) == Paleta::CON_COLOR,
            std::io::stdout().is_terminal()
        );
    }
}
