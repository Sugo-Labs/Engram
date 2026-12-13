//! Sondas de prueba de las piezas numéricas de `comun.rs`: un núcleo por pieza que la aplica a un
//! vector (`salida[i] = pieza(entrada[i])`), para compararla bit a bit con su dueño del
//! procesador en la gráfica real (`gpu/pruebas_piezas.rs`). Solo existen en pruebas: el módulo de
//! producción no las lleva. Salen del mismo emisor y pasan el mismo contrato que los núcleos de
//! producción, así que lo que se prueba es exactamente el texto que esos núcleos incrustarán.
//!
//! Firma de cada sonda: `entrada` (f32 `[n]`), `salida` (f32 `[n]`), `n` y, en GELU y
//! exponencial, `tabla` (la de `TablasGpu`). Un hilo por elemento, bloques de [`HILOS`].
//!
//! `sonda_exp_lenta` no replica a nadie: escribe 1 donde la vía rápida de la exponencial no
//! decide (y la réplica en f64 hace el trabajo) y 0 donde sí, para medir esa fracción.

use super::comun;
use super::emisor::{d, e, p, r, Clase, Limites, Nucleo};
use super::exp_rapida;
use super::{ensamblar, ModuloPtx};
use crate::error::ErrorPtx;
use crate::inferencia::dispositivo::Variante;

/// Hilos por bloque de las sondas.
pub(in crate::inferencia::gpu) const HILOS: u32 = 256;

/// Pieza numérica que prueba cada sonda.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::inferencia::gpu) enum Pieza {
    RedondeoF16,
    Gelu,
    Exp,
    /// Fracción de la vía lenta de la exponencial (sin dueño con el que comparar).
    ExpLenta,
}

impl Pieza {
    /// Las piezas que se comparan bit a bit con su dueño.
    pub(in crate::inferencia::gpu) const TODAS: [Pieza; 3] =
        [Pieza::RedondeoF16, Pieza::Gelu, Pieza::Exp];

    /// Todas las sondas del módulo, en su orden.
    pub(in crate::inferencia::gpu) const SONDAS: [Pieza; 4] =
        [Pieza::RedondeoF16, Pieza::Gelu, Pieza::Exp, Pieza::ExpLenta];

    /// Nombre del punto de entrada.
    pub(in crate::inferencia::gpu) fn nombre(self) -> &'static str {
        match self {
            Pieza::RedondeoF16 => "sonda_redondear_f16",
            Pieza::Gelu => "sonda_gelu",
            Pieza::Exp => "sonda_exp_f32",
            Pieza::ExpLenta => "sonda_exp_lenta",
        }
    }
}

fn nucleo(pieza: Pieza) -> Nucleo {
    let mut k = Nucleo::nuevo(
        pieza.nombre(),
        Limites {
            max_hilos: HILOS,
            min_bloques_por_sm: None,
        },
    );
    let entrada = k.param_puntero("entrada");
    let salida = k.param_puntero("salida");
    let n = k.param_u32("n");
    let tabla = match pieza {
        Pieza::RedondeoF16 => None,
        Pieza::Gelu | Pieza::Exp | Pieza::ExpLenta => Some(k.param_puntero("tabla")),
    };

    let tid = r!(k, "mov.u32 {}, %tid.x");
    let bloque = r!(k, "mov.u32 {}, %ctaid.x");
    let i = r!(k, "mad.lo.u32 {}, {bloque}, {HILOS}, {tid}");
    let fin = k.etiqueta_nueva("fin");
    let fuera = p!(k, "setp.ge.u32 {}, {i}, {n}");
    e!(k, "@{fuera} bra {fin}");
    let desplazamiento = d!(k, "mul.wide.u32 {}, {i}, 4");
    let de = d!(k, "add.s64 {}, {entrada}, {desplazamiento}");
    let a = d!(k, "add.s64 {}, {salida}, {desplazamiento}");
    let x = k.reg(Clase::F32);
    e!(k, "ld.global.nc.f32 {x}, [{de}]");
    let y = match (pieza, tabla) {
        (Pieza::Gelu, Some(t)) => comun::gelu(&mut k, x, t),
        (Pieza::Exp, Some(t)) => comun::exp_f32(&mut k, x, t),
        (Pieza::ExpLenta, Some(t)) => {
            let rapida = exp_rapida::decidir(&mut k, x, t);
            let uno = k.const_f32(1.0);
            let cero = k.const_f32(0.0);
            k.elegir_f32(rapida.lenta, uno, cero)
        }
        _ => comun::redondear_f16(&mut k, x),
    };
    e!(k, "st.global.f32 [{a}], {y}");
    k.poner(&fin);
    e!(k, "ret");
    k
}

/// Módulo con las cuatro sondas, con la cabecera de la variante dada (así se prueba también que
/// las piezas valen para el destino `sm_61` de la variante sin tensores).
pub(in crate::inferencia::gpu) fn modulo(variante: Variante) -> Result<ModuloPtx, ErrorPtx> {
    ensamblar(variante, Pieza::SONDAS.map(nucleo).into())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::matematicas::exponencial::{
        C2, C3, C4, PASO, PASO_ALTO, PASO_BAJO, PUNTOS_POR_UNIDAD, REDONDEO_MAGICO,
    };
    use crate::inferencia::operaciones::{GELU_CERO_HASTA, GELU_IDENTIDAD_DESDE};

    fn texto(v: Variante) -> String {
        modulo(v).expect("las sondas cumplen el contrato").texto
    }

    #[test]
    fn las_sondas_se_emiten_para_las_dos_variantes_y_cumplen_el_contrato() {
        for v in [Variante::Tensores, Variante::Dp4a] {
            let m = modulo(v).unwrap();
            let nombres: Vec<&str> = m.firmas.iter().map(|f| f.nombre.as_str()).collect();
            assert_eq!(nombres, Pieza::SONDAS.map(Pieza::nombre));
            assert_eq!(m.firmas[0].parametros.len(), 3);
            assert_eq!(m.firmas[1].parametros.len(), 4);
            assert_eq!(m.firmas[2].parametros.len(), 4);
            assert_eq!(m.firmas[3].parametros.len(), 4);
        }
        assert!(texto(Variante::Dp4a).contains(".target sm_61\n"));
    }

    /// Las constantes llegan al texto por sus bits y desde su dueño: si alguien cambia una en
    /// el procesador, el PTX cambia con ella (no hay copia que olvidar).
    #[test]
    fn las_constantes_salen_del_dueno_por_sus_bits() {
        let t = texto(Variante::Tensores);
        for c in [
            PUNTOS_POR_UNIDAD,
            REDONDEO_MAGICO,
            PASO,
            PASO_ALTO,
            PASO_BAJO,
            C2,
            C3,
            C4,
        ] {
            let h = format!("0d{:016X}", c.to_bits());
            assert!(t.contains(&format!(", {h};")), "falta {c:e} ({h})");
        }
        for c in [GELU_CERO_HASTA, GELU_IDENTIDAD_DESDE] {
            assert!(t.contains(&format!("0f{:08X}", c.to_bits())), "falta {c}");
        }
        // Las conversiones que deciden los bits, con su modo explícito.
        for i in [
            "cvt.rn.f16.f32",
            "cvt.f32.f16",
            "cvt.f64.f32",
            "cvt.rn.f32.f64",
            "cvt.rni.s64.f64",
        ] {
            assert!(t.contains(i), "{i}");
        }
        // Toda la cuenta de la exponencial va en doble precisión con `.rn`.
        assert!(!t.contains("add.f64") && !t.contains("mul.f64") && !t.contains("sub.f64"));
    }
}
