//! Instrucciones de reales del emisor: el ÚNICO sitio por donde un núcleo escribe una cuenta en
//! coma flotante. Cada método pone el modo de redondeo explícito que exige el contrato
//! (`contrato.rs`): `.rn` en toda suma, resta, producto, `fma`, división y raíz, y modo explícito
//! en toda conversión que no sea ensanchar un real; ninguno emite `.ftz` ni instrucciones
//! aproximadas. Separado de `emisor.rs` para que aquel sea solo el constructor (registros,
//! parámetros, etiquetas, memoria compartida y texto del módulo).
//!
//! Cada método se corresponde con UNA operación de Rust del procesador (`a + b`, `a.max(b)`,
//! `x as f32`...), de modo que una réplica se lee paso a paso contra su dueño.
//!
//! Constantes: siempre por sus bits ([`hex_f32`], [`hex_f64`]); un decimal en el texto podría no
//! ser la constante exacta del procesador.

use super::emisor::{Clase, Nucleo, Reg};

impl Nucleo {
    /// Constante real en hexadecimal exacto.
    pub(super) fn const_f32(&mut self, v: f32) -> Reg {
        let d = self.reg(Clase::F32);
        let h = hex_f32(v);
        self.ins(format_args!("mov.f32 {d}, {h}"));
        d
    }

    /// `a + b` redondeado al más cercano.
    pub(super) fn suma_f32(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("add.rn.f32 {d}, {a}, {b}"));
        d
    }

    /// `a * b` redondeado al más cercano (un único redondeo, sin fundirse con ninguna suma).
    pub(super) fn mul_f32(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("mul.rn.f32 {d}, {a}, {b}"));
        d
    }

    /// `a / b` correctamente redondeado (el `/` de Rust; sin `.rn` la división de PTX es
    /// aproximada).
    pub(super) fn div_f32(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("div.rn.f32 {d}, {a}, {b}"));
        d
    }

    /// `acc = fma(a, b, acc)`: la acumulación del producto (un redondeo por bloque).
    pub(super) fn fma_acumular_f32(&mut self, acc: Reg, a: Reg, b: Reg) {
        self.ins(format_args!("fma.rn.f32 {acc}, {a}, {b}, {acc}"));
    }

    /// `a.mul_add(b, c)`: `a·b + c` con UN solo redondeo (IEEE, igual en toda gráfica). Es lo que
    /// hace exacta la parte de error de un producto (`fma(a, b, -fl(a·b))`).
    pub(super) fn fma_f32(&mut self, a: Reg, b: Reg, c: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("fma.rn.f32 {d}, {a}, {b}, {c}"));
        d
    }

    /// `-a`: solo cambia el bit de signo (exacto, sin redondeo).
    pub(super) fn neg_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("neg.f32 {d}, {a}"));
        d
    }

    /// `|a|` (`f32::abs`): solo borra el bit de signo, también en NaN.
    pub(super) fn abs_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("abs.f32 {d}, {a}"));
        d
    }

    /// `a.max(b)` (`f32::max`): si uno es NaN devuelve el otro. Con un `+0` y un `-0` el
    /// resultado no está fijado ni aquí ni en Rust: quien llama no debe depender de él.
    pub(super) fn max_f32(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("max.f32 {d}, {a}, {b}"));
        d
    }

    /// `si ? a : b`, sin rama ni cuenta (selecciona bits).
    pub(super) fn elegir_f32(&mut self, si: Reg, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("selp.f32 {d}, {a}, {b}, {si}"));
        d
    }

    /// Entero con signo de 32 bits a real. Exacto mientras |valor| < 2^24, pero lleva `.rn` igual:
    /// el contrato no admite conversiones sin modo.
    pub(super) fn s32_a_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("cvt.rn.f32.s32 {d}, {a}"));
        d
    }

    /// `a.round_ties_even() as i32`: al entero más cercano con empates al par (`.rni`), saturando
    /// a `i32::MIN`/`i32::MAX` fuera de rango y con NaN a 0, que es lo que hace el `as i32` de
    /// Rust (PTX satura siempre en las conversiones de real a entero).
    pub(super) fn f32_a_s32_par(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::B32);
        self.ins(format_args!("cvt.rni.s32.f32 {d}, {a}"));
        d
    }

    /// f32 a f16 al más cercano, con empates al par, saturando a infinito (lo que hace la
    /// instrucción F16C del procesador); el f16 queda en un registro `.b16`.
    pub(super) fn f32_a_f16(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::B16);
        self.ins(format_args!("cvt.rn.f16.f32 {d}, {a}"));
        d
    }

    /// f16 a f32: exacto (subnormales de f16 incluidos).
    pub(super) fn f16_a_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("cvt.f32.f16 {d}, {a}"));
        d
    }

    /// `a - b` redondeado al más cercano.
    pub(super) fn resta_f32(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("sub.rn.f32 {d}, {a}, {b}"));
        d
    }

    /// `a.sqrt()` correctamente redondeada (sin `.rn` la raíz de PTX es aproximada).
    pub(super) fn raiz_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("sqrt.rn.f32 {d}, {a}"));
        d
    }

    /// Reinterpreta 32 bits como f32, sin conversión (el `f32::from_bits` del procesador): así
    /// llega un real como parámetro `u32` sin que pase por ningún redondeo.
    pub(super) fn bits_a_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("mov.b32 {d}, {a}"));
        d
    }

    /// Entero sin signo de 32 bits a f32 al más cercano (el `n as f32` de Rust).
    pub(super) fn u32_a_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("cvt.rn.f32.u32 {d}, {a}"));
        d
    }

    /// Constante `f64` en hexadecimal exacto.
    pub(super) fn const_f64(&mut self, v: f64) -> Reg {
        let d = self.reg(Clase::F64);
        let h = hex_f64(v);
        self.ins(format_args!("mov.f64 {d}, {h}"));
        d
    }

    /// `acc = acc + b` en f64, redondeado al más cercano: un paso de una suma secuencial.
    pub(super) fn acumular_f64(&mut self, acc: Reg, b: Reg) {
        self.ins(format_args!("add.rn.f64 {acc}, {acc}, {b}"));
    }

    /// `a / b` en f64, correctamente redondeado.
    pub(super) fn div_f64(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F64);
        self.ins(format_args!("div.rn.f64 {d}, {a}, {b}"));
        d
    }

    /// f32 a f64: exacto, y PTX no admite modo de redondeo al ensanchar.
    pub(super) fn f32_a_f64(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F64);
        self.ins(format_args!("cvt.f64.f32 {d}, {a}"));
        d
    }

    /// f64 a f32 al más cercano (subnormales de f32 incluidos: sin `.ftz`).
    pub(super) fn f64_a_f32(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F32);
        self.ins(format_args!("cvt.rn.f32.f64 {d}, {a}"));
        d
    }

    /// Entero sin signo de 32 bits a f64: exacto, pero con `.rn` porque el contrato no admite
    /// conversiones de entero a real sin modo (el `n as f64` de Rust).
    pub(super) fn u32_a_f64(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F64);
        self.ins(format_args!("cvt.rn.f64.u32 {d}, {a}"));
        d
    }

    /// `a + b` en f64, redondeado al más cercano.
    pub(super) fn suma_f64(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F64);
        self.ins(format_args!("add.rn.f64 {d}, {a}, {b}"));
        d
    }

    /// `a - b` en f64, redondeado al más cercano.
    pub(super) fn resta_f64(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F64);
        self.ins(format_args!("sub.rn.f64 {d}, {a}, {b}"));
        d
    }

    /// `a * b` en f64, con un único redondeo (sin fundirse con ninguna suma).
    pub(super) fn mul_f64(&mut self, a: Reg, b: Reg) -> Reg {
        let d = self.reg(Clase::F64);
        self.ins(format_args!("mul.rn.f64 {d}, {a}, {b}"));
        d
    }

    /// f64 con valor entero a entero de 64 bits. `.rni` redondea al par, pero quien llama solo lo
    /// usa con valores ya enteros, donde todo modo da lo mismo que el `as i64` del procesador.
    pub(super) fn f64_entero_a_s64(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::B64);
        self.ins(format_args!("cvt.rni.s64.f64 {d}, {a}"));
        d
    }

    /// Reinterpreta 64 bits como f64, sin conversión (el `f64::from_bits` del procesador).
    pub(super) fn bits_a_f64(&mut self, a: Reg) -> Reg {
        let d = self.reg(Clase::F64);
        self.ins(format_args!("mov.b64 {d}, {a}"));
        d
    }
}

/// Constante `f32` en la sintaxis hexadecimal de PTX (`0fXXXXXXXX`), exacta por construcción.
pub(super) fn hex_f32(v: f32) -> String {
    format!("0f{:08X}", v.to_bits())
}

/// Constante `f64` en la sintaxis hexadecimal de PTX (`0dXXXXXXXXXXXXXXXX`), exacta por
/// construcción.
pub(super) fn hex_f64(v: f64) -> String {
    format!("0d{:016X}", v.to_bits())
}
