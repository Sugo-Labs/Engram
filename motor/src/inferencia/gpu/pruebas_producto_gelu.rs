//! Pruebas con GPU del epílogo E1 del producto (GELU cuantizada a Q8_0 en el propio epílogo, paso
//! 18): con los casos y las formas de `pruebas_producto.rs`, por BLOQUES Q8_0, porque la escala y
//! los enteros de un valor dependen de los otros 31 de su bloque.
//!
//! - Bit a bit con la referencia del orden de la GPU (`referencia::Operandos`) seguida de sus
//!   dueños del procesador (`operaciones::gelu` y `cuantizacion::cuantizar_bloque`): todos los
//!   bloques de las filas de muestra y, en todas las filas, los bloques de unas columnas.
//! - Con tolerancia frente al producto del procesador, ya descuantizado: la misma cuantización de
//!   la entrada y los mismos enteros, solo cambia el orden de suma en f32, y una diferencia mínima
//!   puede cruzar una casilla de la tabla de la GELU (un paso de f16) o un entero (una escala).
//!
//! Se activa con `ENGRAM_PRUEBAS_GPU=1` (ver `pruebas.rs`).

use super::operaciones::ProductoQ8;
use super::pesos::PesosGpu;
use super::pruebas::{gpu, modulo_ptx};
use super::pruebas_producto::{caso, lanzar_y_bajar, FILAS_MUESTRA, FORMAS, M};
use super::ptx::Epilogo;
use super::{Contexto, Modulo, TablasGpu};
use crate::inferencia::cuantizacion::{cuantizar_bloque, VALORES_BLOQUE};
use crate::inferencia::operaciones::gelu;

/// Un bloque Q8_0 de 32 valores ya con la GELU: sus enteros y su escala (el dueño del
/// procesador).
fn cuantizado(valores: impl Iterator<Item = f32>) -> ([i8; VALORES_BLOQUE], f32) {
    let mut bx = [0f32; VALORES_BLOQUE];
    for (b, v) in bx.iter_mut().zip(valores) {
        *b = gelu(v);
    }
    let mut bq = [0i8; VALORES_BLOQUE];
    let escala = cuantizar_bloque(&bx, &mut bq);
    (bq, escala)
}

#[test]
fn gpu_producto_e1_gelu_q8_por_bloques_bit_a_bit_con_la_referencia_y_con_tolerancia_frente_al_procesador(
) {
    let Some(g) = gpu("producto, epílogo E1 (GELU a Q8_0)") else {
        return;
    };
    let ctx = Contexto::abrir(g.indice).unwrap();
    let modulo = Modulo::cargar(&ctx, &modulo_ptx(&g)).unwrap();
    let producto = ProductoQ8::nuevo(&modulo).unwrap();
    let tablas = TablasGpu::subir(&ctx).unwrap();
    let mut error_maximo = 0f32;
    for (i, &(nombre, n, k, apiladas)) in FORMAS.iter().enumerate() {
        let c = caso(n, k, apiladas, M, 0x7f4a_7c15 + i as u32);
        let w = PesosGpu::subir(&ctx, &c.pesos).unwrap();
        let x = c.subir_activaciones(&ctx, M);
        let salida = lanzar_y_bajar(&producto, Epilogo::Gelu, (&ctx, &tablas), (&w, &x), M * n);
        let (enteros, escalas) = salida.split_at(M * n);
        let bloques = n / VALORES_BLOQUE;
        // Lo que dio la gráfica en el bloque `b` de la fila `f`: enteros y escala.
        let de_la_gpu = |f: usize, b: usize| {
            let q: Vec<i8> = enteros[f * n + b * VALORES_BLOQUE..][..VALORES_BLOQUE]
                .iter()
                .map(|&v| v as u8 as i8)
                .collect();
            (q, f32::from_bits(escalas[b * M + f]))
        };

        // Bit a bit con la referencia y sus dueños.
        let o = c.operandos(M);
        let comparar = |f: usize, b: usize| {
            let (q, escala) = de_la_gpu(f, b);
            let (bq, esperada) =
                cuantizado((0..VALORES_BLOQUE).map(|j| o.elemento(f, b * VALORES_BLOQUE + j)));
            assert_eq!(
                escala.to_bits(),
                esperada.to_bits(),
                "E1 {nombre} fila {f}, bloque {b}: escala GPU {escala:e}, referencia {esperada:e}"
            );
            assert_eq!(q, bq, "E1 {nombre} fila {f}, bloque {b}: enteros");
        };
        for &f in &FILAS_MUESTRA {
            (0..bloques).for_each(|b| comparar(f, b));
        }
        let muestra = [0, 3, 4, bloques / 2, bloques - 1];
        for f in 0..M {
            muestra.iter().for_each(|&b| comparar(f, b));
        }

        // Frente al procesador, descuantizado: un paso de f16 relativo más el margen de E0, y un
        // entero (una escala) por si el redondeo del bloque cae al otro lado.
        let cpu = c.procesador(&FILAS_MUESTRA);
        let mut error_forma = 0f32;
        for (t, &f) in FILAS_MUESTRA.iter().enumerate() {
            for b in 0..bloques {
                let (q, escala) = de_la_gpu(f, b);
                let (bq, esperada) = cuantizado(
                    cpu[t * n + b * VALORES_BLOQUE..][..VALORES_BLOQUE]
                        .iter()
                        .copied(),
                );
                for (a, e) in q.iter().zip(bq) {
                    let (a, e) = (f32::from(*a) * escala, f32::from(e) * esperada);
                    let relativo = (a - e).abs() / e.abs().max(1.0);
                    let tolerancia = 2e-3 + 1.01 * esperada / e.abs().max(1.0);
                    assert!(
                        relativo <= tolerancia,
                        "E1 {nombre} fila {f}, bloque {b}: GPU {a} CPU {e}"
                    );
                    error_forma = error_forma.max(relativo);
                }
            }
        }
        println!(
            "E1 {nombre}: bit a bit con la referencia por bloques; error relativo máximo frente al procesador {error_forma:e}"
        );
        error_maximo = error_maximo.max(error_forma);
    }
    println!(
        "E1: error relativo máximo frente al procesador en las cuatro formas: {error_maximo:e}"
    );
}
