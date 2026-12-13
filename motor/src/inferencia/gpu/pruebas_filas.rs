//! Pruebas con GPU de la reunión de filas (paso 11, N5): la copia es de bits, así que se exige
//! igualdad de bits con la copia hecha en el procesador, NaN con su forma incluidos. Anchos que no
//! son múltiplo del bloque, índices repetidos y desordenados, y el destino de más intacto.
//! Se activa con `ENGRAM_PRUEBAS_GPU=1`.

use super::filas::{IndicesFilas, ReunirFilas};
use super::pruebas::{gpu, modulo_ptx, siguiente};
use super::{Bufer, Contexto, Modulo};
use crate::error::ErrorGpu;
use std::time::Instant;

#[test]
fn gpu_reunir_filas_copia_exacta() {
    let Some(g) = gpu("reunir filas") else {
        return;
    };
    let ctx = Contexto::abrir(g.indice).unwrap();
    let modulo = Modulo::cargar(&ctx, &modulo_ptx(&g)).unwrap();
    let reunir = ReunirFilas::nuevo(&modulo).unwrap();
    let mut s = 0x510e_527fu32;
    for (ancho, filas_origen, cuantas) in [(1024, 6016, 30), (1, 7, 7), (300, 50, 80), (4096, 9, 3)]
    {
        // Patrones de bits al azar: NaN de toda forma, infinitos, subnormales.
        let origen: Vec<f32> = (0..filas_origen * ancho)
            .map(|_| f32::from_bits(siguiente(&mut s)))
            .collect();
        let indices: Vec<u32> = (0..cuantas)
            .map(|i| match i % 4 {
                0 => 0,
                1 => (filas_origen - 1) as u32,
                _ => siguiente(&mut s) % filas_origen as u32,
            })
            .collect();
        let de = Bufer::desde_datos(&ctx, &origen).unwrap();
        let lista = IndicesFilas::subir(&ctx, &indices).unwrap();
        // Una fila de más en el destino, con un valor conocido, que no debe tocarse.
        let centinela = vec![f32::from_bits(0x7fc0_dead); (cuantas + 1) * ancho];
        let mut a = Bufer::desde_datos(&ctx, &centinela).unwrap();
        reunir.lanzar(&de, ancho, &lista, &mut a).unwrap();
        ctx.sincronizar().unwrap();
        let mut salida = vec![0f32; (cuantas + 1) * ancho];
        a.bajar(0, &mut salida).unwrap();
        for (i, &f) in indices.iter().enumerate() {
            let f = f as usize;
            let (gpu, cpu) = (
                &salida[i * ancho..(i + 1) * ancho],
                &origen[f * ancho..(f + 1) * ancho],
            );
            assert!(
                gpu.iter().zip(cpu).all(|(x, y)| x.to_bits() == y.to_bits()),
                "ancho {ancho}: la fila {i} (origen {f}) no es copia exacta"
            );
        }
        assert!(
            salida[cuantas * ancho..]
                .iter()
                .all(|x| x.to_bits() == 0x7fc0_dead),
            "ancho {ancho}: se escribió fuera de las filas pedidas"
        );
        println!("reunir {cuantas} filas de {ancho}: copia exacta bit a bit");
    }

    // Formas malas: rechazadas antes de lanzar, con búferes reales.
    let de = Bufer::desde_datos(&ctx, &[1.0f32; 64]).unwrap();
    let mut a = Bufer::desde_datos(&ctx, &[0.0f32; 64]).unwrap();
    let fuera = IndicesFilas::subir(&ctx, &[0, 2]).unwrap();
    let dentro = IndicesFilas::subir(&ctx, &[0, 1, 1]).unwrap();
    for r in [
        reunir.lanzar(&de, 32, &fuera, &mut a),
        reunir.lanzar(&de, 0, &dentro, &mut a),
        reunir.lanzar(&de, 32, &dentro, &mut a),
    ] {
        assert!(matches!(r, Err(ErrorGpu::Uso { .. })), "{:?}", r.err());
    }
    assert!(matches!(
        IndicesFilas::subir(&ctx, &[]),
        Err(ErrorGpu::Uso { .. })
    ));

    // Medida ORIENTATIVA: las 30 CLS de un lote de 6016 filas de 1024.
    let origen = vec![0.5f32; 6016 * 1024];
    let de = Bufer::desde_datos(&ctx, &origen).unwrap();
    let indices: Vec<u32> = (0..30).map(|i| i * 200).collect();
    let lista = IndicesFilas::subir(&ctx, &indices).unwrap();
    let mut a = Bufer::<f32>::reservar(&ctx, 30 * 1024).unwrap();
    reunir.lanzar(&de, 1024, &lista, &mut a).unwrap();
    ctx.sincronizar().unwrap();
    let inicio = Instant::now();
    for _ in 0..20 {
        reunir.lanzar(&de, 1024, &lista, &mut a).unwrap();
    }
    ctx.sincronizar().unwrap();
    let ms = inicio.elapsed().as_secs_f64() * 1e3 / 20.0;
    println!("reunir 30 filas de 1024: {ms:.4} ms (orientativo)");
}
