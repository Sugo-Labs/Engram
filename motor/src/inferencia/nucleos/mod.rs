//! Núcleos numéricos con despacho en ejecución.
//!
//! Tres niveles: AVX-VNNI y AVX2 (x86-64, detectados con `is_x86_feature_detected!`
//! una sola vez) y un camino ESCALAR en Rust puro que funciona en cualquier
//! plataforma y es la referencia contra la que se verifican los vectoriales. En ARM
//! (aarch64) hoy solo existe el camino escalar: núcleos NEON no escritos, y no se
//! pueden ejecutar desde un equipo x86 para validarlos.
//!
//! Por qué un valor [`Nucleos`] en vez de funciones libres con detección interna: el
//! nivel se elige UNA vez al cargar el modelo (la detección por llamada costaba en el
//! bucle interno) y, sobre todo, porque así se puede LIMITAR el nivel
//! ([`Tope`]) para probar en la misma máquina el camino de un procesador sin AVX-VNNI
//! o sin AVX2. Además es lo que hace sólido el `unsafe` de `x86`: el campo es
//! privado y solo se construye tras detectar las instrucciones, de modo que ningún
//! código seguro puede pedir un núcleo que el procesador no tenga.

#![cfg_attr(
    all(target_arch = "x86_64", not(engram_sin_simd)),
    expect(
        unsafe_code,
        reason = "frontera de los núcleos vectoriales: llama a las variantes de x86.rs solo tras detectar la CPU"
    )
)]

use crate::inferencia::cuantizacion::{
    cuantizar_escalar, f16_a_f32, redondear_f16, ActQ8, BYTES_BLOQUE, VALORES_BLOQUE,
};

#[cfg(all(target_arch = "x86_64", not(engram_sin_simd)))]
mod x86;

/// Filas de peso que procesa a la vez el micronúcleo vectorial.
///
/// Por qué un bloque de 4 filas × 4 tokens con los acumuladores en registros: con una sola
/// fila de peso por pasada, cada bloque de activaciones se cargaba de nuevo por cada fila
/// y el núcleo rendía ~6 MAC por ciclo; con un bloque 4 × 4 cada carga de peso se reutiliza
/// para 4 tokens y cada carga de activación para 4 filas. Medido en un hilo con pesos
/// 1024 × 4096 y 200 tokens (GMAC/s): 1 fila, 32; 2 filas, 63; 3, 55; 4, 72; 6, 62; 8, 50.
/// Con 4 los acumuladores ocupan todos los registros de 256 bits y el compilador derrama
/// alguno, pero a cambio se amortiza más la preparación de cada fila y bloque. Los llamantes
/// que reparten filas (ver `matriz`) usan múltiplos de este número para no caer en el
/// resto de una sola fila, que rinde la mitad.
pub const FILAS_GRUPO: usize = 4;

/// Techo de instrucciones que se permite usar, para forzar caminos en pruebas y medidas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tope {
    /// Solo el camino escalar.
    Escalar,
    /// Hasta AVX2 (sin AVX-VNNI aunque el procesador lo tenga).
    Avx2,
    /// Lo mejor que ofrezca el procesador.
    Ninguno,
}

/// Nivel realmente disponible. Privado: ver el comentario del módulo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Nivel {
    Escalar,
    Avx2,
    Vnni,
}

/// Mejor nivel del procesador, detectado una sola vez por proceso.
fn nivel_detectado() -> Nivel {
    use std::sync::OnceLock;
    static NIVEL: OnceLock<Nivel> = OnceLock::new();
    *NIVEL.get_or_init(|| {
        #[cfg(all(target_arch = "x86_64", not(engram_sin_simd)))]
        {
            use std::arch::is_x86_feature_detected as hay;
            if hay!("avx2") && hay!("fma") && hay!("f16c") {
                return if hay!("avxvnni") {
                    Nivel::Vnni
                } else {
                    Nivel::Avx2
                };
            }
        }
        Nivel::Escalar
    })
}

/// Juego de núcleos ya resuelto para este procesador y este techo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nucleos {
    nivel: Nivel,
}

impl Nucleos {
    /// Elige el mejor nivel disponible sin pasar de `tope`.
    pub fn detectar(tope: Tope) -> Nucleos {
        let techo = match tope {
            Tope::Escalar => Nivel::Escalar,
            Tope::Avx2 => Nivel::Avx2,
            Tope::Ninguno => Nivel::Vnni,
        };
        Nucleos {
            nivel: nivel_detectado().min(techo),
        }
    }

    /// Nombre legible del nivel en uso (`escalar`, `avx2`, `avx-vnni`).
    pub fn nombre(&self) -> &'static str {
        match self.nivel {
            Nivel::Escalar => "escalar",
            Nivel::Avx2 => "avx2",
            Nivel::Vnni => "avx-vnni",
        }
    }

    /// Cuantiza `x` (filas contiguas de `k` valores) a Q8_0 sobre búferes del llamante, con
    /// la disposición de [`ActQ8`]: el mismo resultado, bit a bit, que [`ActQ8::cuantizar`]
    /// (la referencia escalar), pero con instrucciones vectoriales cuando el procesador las
    /// tiene. Las longitudes deben ser las de [`ActQ8`] para esas filas (`qs` como `x`,
    /// `d` con las escalas en grupos de 4 tokens, `corr` ocho enteros por bloque); una forma
    /// incoherente no escribe nada (los llamantes internos ya validaron las formas).
    ///
    /// Trabaja por filas, así que el llamante puede repartir las filas entre hilos y
    /// cuantizar cada trozo por separado siempre que cada trozo empiece en un múltiplo de 4
    /// filas (el grupo de escalas).
    pub fn cuantizar_en(
        &self,
        x: &[f32],
        k: usize,
        qs: &mut [i8],
        d: &mut [f32],
        corr: &mut [i32],
    ) {
        let encaja = k != 0
            && k.is_multiple_of(VALORES_BLOQUE)
            && x.len().is_multiple_of(k)
            && ActQ8::longitudes(x.len() / k, k / VALORES_BLOQUE)
                == (qs.len(), d.len(), corr.len());
        if !encaja {
            debug_assert!(false, "cuantizar_en con formas incoherentes");
            return;
        }
        #[cfg(all(target_arch = "x86_64", not(engram_sin_simd)))]
        if self.nivel >= Nivel::Avx2 {
            // SAFETY: nivel >= Avx2 implica avx2 y f16c detectados; las longitudes encajan
            // (comprobado arriba).
            unsafe { x86::cuantizar_filas(x, k, qs, d, corr) };
            return;
        }
        cuantizar_escalar(x, k, qs, d, corr);
    }

    /// Cuantiza `x` y devuelve las activaciones (ver [`Nucleos::cuantizar_en`]). Una forma
    /// que no encaja cae a la referencia [`ActQ8::cuantizar`].
    pub fn cuantizar(&self, x: &[f32], k: usize) -> ActQ8 {
        if k == 0 || !k.is_multiple_of(VALORES_BLOQUE) || !x.len().is_multiple_of(k) {
            return ActQ8::cuantizar(x, k);
        }
        let mut a = ActQ8::vacia(x.len() / k, k / VALORES_BLOQUE);
        self.cuantizar_en(x, k, &mut a.qs, &mut a.d, &mut a.corr);
        a
    }

    /// `sal[t - t0] = fila_de_peso · activación_t` para los tokens `t0..t1`: el caso de una
    /// sola fila de [`Nucleos::filas_por_act`] (con las escalas leídas del propio bloque).
    pub fn fila_por_act(&self, w: &[u8], a: &ActQ8, t0: usize, t1: usize, sal: &mut [f32]) {
        let escalas: Vec<f32> = w
            .as_chunks::<BYTES_BLOQUE>()
            .0
            .iter()
            .map(|b| f16_a_f32(u16::from_le_bytes([b[0], b[1]])))
            .collect();
        self.filas_por_act(w, &escalas, 1, a, (t0, t1), sal, 1);
    }

    /// `sal[(t - t0) * ld + i] = fila_i · activación_t` para `i` en `0..nfilas` y `t` en
    /// `t0..t1` (salida token-mayor con `ld` valores por token).
    ///
    /// `w` son `nfilas` filas Q8_0 contiguas (`a.nb` bloques de 34 bytes cada una) y
    /// `escalas` la escala f32 de cada uno de sus bloques (`nfilas * a.nb` valores, la
    /// misma que lleva el bloque en f16). Se procesan en bloques de filas × tokens con los
    /// acumuladores en registros: cada carga de peso y de activación se reutiliza para
    /// varias parejas. El resultado de cada pareja es idéntico bit a bit al de calcularla
    /// sola. Las comprobaciones de tamaño van aquí, una vez por llamada, porque los núcleos
    /// vectoriales las dan por hechas.
    #[expect(
        clippy::too_many_arguments,
        reason = "el contexto fijo de la tanda viaja suelto: una estructura solo para esta llamada añadiría una indirección en el camino caliente"
    )]
    pub fn filas_por_act(
        &self,
        w: &[u8],
        escalas: &[f32],
        nfilas: usize,
        a: &ActQ8,
        (t0, t1): (usize, usize),
        sal: &mut [f32],
        ld: usize,
    ) {
        let correcto = t0 <= t1
            && t1 <= a.n
            && nfilas.checked_mul(a.nb).is_some_and(|bloques| {
                w.len() >= bloques * BYTES_BLOQUE && escalas.len() >= bloques
            })
            && ld >= nfilas
            && sal.len() >= (t1 - t0) * ld
            && a.coherente();
        if !correcto || t0 == t1 || nfilas == 0 {
            // Entrada incoherente: no se calcula nada. Los llamadores internos validan
            // formas al cargar el modelo, así que esto solo protege el `unsafe` de un
            // error de programación.
            debug_assert!(
                t0 == t1 || nfilas == 0,
                "tamaños incoherentes en filas_por_act"
            );
            return;
        }
        match self.nivel {
            #[cfg(all(target_arch = "x86_64", not(engram_sin_simd)))]
            // SAFETY: `nivel` solo vale Vnni si `nivel_detectado` confirmó avx2, fma,
            // f16c y avxvnni; y los tamaños se comprobaron arriba.
            Nivel::Vnni => unsafe { x86::filas_vnni(w, escalas, nfilas, a, (t0, t1), sal, ld) },
            #[cfg(all(target_arch = "x86_64", not(engram_sin_simd)))]
            // SAFETY: `nivel` solo vale Avx2 si se confirmó avx2, fma y f16c.
            Nivel::Avx2 => unsafe { x86::filas_avx2(w, escalas, nfilas, a, (t0, t1), sal, ld) },
            _ => filas_escalar(w, nfilas, a, (t0, t1), sal, ld),
        }
    }

    /// Producto escalar f32 (8 sumas parciales, mismo orden de reducción en todos los niveles).
    pub fn punto_f32(&self, a: &[f32], b: &[f32]) -> f32 {
        let n = a.len().min(b.len());
        let (a, b) = (&a[..n], &b[..n]);
        match self.nivel {
            #[cfg(all(target_arch = "x86_64", not(engram_sin_simd)))]
            // SAFETY: nivel >= Avx2 implica avx2 y fma detectados.
            Nivel::Vnni | Nivel::Avx2 => unsafe { x86::punto_f32(a, b) },
            _ => punto_escalar(a, b),
        }
    }

    /// `acc[i] = red(v[i] * s + acc[i])`, con `red` = redondeo a f16 si `emular`.
    pub fn mad(&self, acc: &mut [f32], v: &[f32], s: f32, emular: bool) {
        if acc.len() != v.len() {
            debug_assert!(false, "mad con longitudes distintas");
            return;
        }
        self.mad_o_escala(acc, Some(v), s, emular);
    }

    /// `acc[i] = red(acc[i] * s)`, con `red` = redondeo a f16 si `emular`.
    pub fn escalar(&self, acc: &mut [f32], s: f32, emular: bool) {
        self.mad_o_escala(acc, None, s, emular);
    }

    fn mad_o_escala(&self, acc: &mut [f32], v: Option<&[f32]>, s: f32, emular: bool) {
        match self.nivel {
            #[cfg(all(target_arch = "x86_64", not(engram_sin_simd)))]
            // SAFETY: nivel >= Avx2 implica avx2, fma y f16c detectados.
            Nivel::Vnni | Nivel::Avx2 => unsafe { x86::mad_f16(acc, v, s, emular) },
            _ => mad_escalar(acc, v, s, emular),
        }
    }
}

/// Referencia escalar (y camino de cualquier procesador sin AVX2 o de otra arquitectura):
/// suma entera por bloque y escala en f32, pareja a pareja. Lee la escala del peso del
/// propio bloque f16, sin depender de las escalas precalculadas del camino vectorial.
fn filas_escalar(
    w: &[u8],
    nfilas: usize,
    a: &ActQ8,
    (t0, t1): (usize, usize),
    sal: &mut [f32],
    ld: usize,
) {
    let ancho = a.nb * VALORES_BLOQUE;
    let por_fila = a.nb * BYTES_BLOQUE;
    for (i, fila) in w.chunks_exact(por_fila).take(nfilas).enumerate() {
        for t in t0..t1 {
            let xs = &a.qs[t * ancho..(t + 1) * ancho];
            let mut acc = 0f32;
            for (b, (bw, qx)) in fila
                .as_chunks::<BYTES_BLOQUE>()
                .0
                .iter()
                .zip(xs.as_chunks::<VALORES_BLOQUE>().0.iter())
                .enumerate()
            {
                let suma: i32 = bw[2..]
                    .iter()
                    .zip(qx)
                    .map(|(p, q)| (*p as i8 as i32) * (*q as i32))
                    .sum();
                let dw = f16_a_f32(u16::from_le_bytes([bw[0], bw[1]]));
                acc += dw * a.escala(t, b) * suma as f32;
            }
            sal[(t - t0) * ld + i] = acc;
        }
    }
}

/// Producto escalar con 8 sumas parciales y la MISMA reducción final que el núcleo AVX2
/// (`((p0+p4)+(p1+p5)) + ((p2+p6)+(p3+p7))`), para que el camino escalar y el vectorial
/// solo difieran en el redondeo único del FMA. Se usa `x * y + p` y no `mul_add`: sin
/// FMA por hardware `mul_add` cae a una rutina de software muy lenta, y este camino
/// existe precisamente para procesadores sin esas instrucciones.
fn punto_escalar(a: &[f32], b: &[f32]) -> f32 {
    let mut p = [0f32; 8];
    let (ca, ra) = a.as_chunks::<8>();
    let (cb, rb) = b.as_chunks::<8>();
    for (x, y) in ca.iter().zip(cb) {
        for i in 0..8 {
            p[i] += x[i] * y[i];
        }
    }
    let resto: f32 = ra.iter().zip(rb).map(|(x, y)| x * y).sum();
    (((p[0] + p[4]) + (p[1] + p[5])) + ((p[2] + p[6]) + (p[3] + p[7]))) + resto
}

/// Versión escalar de `mad`/`escalar`.
fn mad_escalar(acc: &mut [f32], v: Option<&[f32]>, s: f32, emular: bool) {
    for (i, a) in acc.iter_mut().enumerate() {
        let r = match v.and_then(|v| v.get(i)) {
            Some(x) => x * s + *a,
            None => *a * s,
        };
        *a = if emular { redondear_f16(r) } else { r };
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::cuantizacion::f32_a_f16;

    fn pesos_q8(filas: usize, k: usize) -> Vec<u8> {
        let mut w = vec![0u8; filas * k / VALORES_BLOQUE * BYTES_BLOQUE];
        for (i, b) in w.as_chunks_mut::<BYTES_BLOQUE>().0.iter_mut().enumerate() {
            b[..2].copy_from_slice(&f32_a_f16(0.01 + (i % 7) as f32 * 0.003).to_le_bytes());
            for (j, q) in b[2..].iter_mut().enumerate() {
                *q = (((i * 31 + j * 17) % 255) as i32 - 127) as i8 as u8;
            }
        }
        w
    }

    fn niveles() -> [Nucleos; 3] {
        [
            Nucleos::detectar(Tope::Escalar),
            Nucleos::detectar(Tope::Avx2),
            Nucleos::detectar(Tope::Ninguno),
        ]
    }

    #[test]
    fn el_tope_limita_el_nivel() {
        assert_eq!(Nucleos::detectar(Tope::Escalar).nombre(), "escalar");
        assert_ne!(Nucleos::detectar(Tope::Avx2).nombre(), "avx-vnni");
    }

    #[test]
    fn fila_por_act_vectorial_igual_que_escalar() {
        // 7 tokens ejercita el grupo de 4 y el resto; el rango 2..7 ejercita `t0 != 0`.
        let (k, n) = (1024, 7);
        let x: Vec<f32> = (0..n * k)
            .map(|i| ((i * 37 % 101) as f32 - 50.0) * 0.013)
            .collect();
        let a = ActQ8::cuantizar(&x, k);
        let w = pesos_q8(1, k);
        let [esc, avx2, mejor] = niveles();
        let (mut s0, mut s1, mut s2) = (vec![0f32; n - 2], vec![0f32; n - 2], vec![0f32; n - 2]);
        esc.fila_por_act(&w, &a, 2, n, &mut s0);
        avx2.fila_por_act(&w, &a, 2, n, &mut s1);
        mejor.fila_por_act(&w, &a, 2, n, &mut s2);
        for (p, q) in s1.iter().zip(&s0) {
            assert!((p - q).abs() <= 1e-4 * q.abs().max(1.0), "{p} vs {q}");
        }
        // Misma suma entera y mismo orden de acumulación: AVX2 y VNNI coinciden al bit.
        assert_eq!(s1, s2);
    }

    #[test]
    fn filas_por_act_agrupadas_igual_que_una_a_una() {
        // Formas que ejercitan los restos del bloque de filas y del grupo de tokens, un
        // rango que no empieza en 0 y un `ld` mayor que el número de filas (el hueco no se
        // toca). Agrupar no debe cambiar ni un bit respecto a calcular cada pareja sola.
        let k = 224;
        let x: Vec<f32> = (0..13 * k)
            .map(|i| ((i * 53 % 211) as f32 - 100.0) * 0.011)
            .collect();
        for nivel in niveles() {
            let a = nivel.cuantizar(&x, k);
            for (nfilas, t0, t1, ld) in [(1, 0, 13, 1), (2, 0, 4, 2), (5, 3, 12, 7), (9, 1, 2, 9)] {
                let w = pesos_q8(nfilas, k);
                let mut grupo = vec![-1f32; (t1 - t0) * ld];
                let escalas: Vec<f32> = w
                    .as_chunks::<BYTES_BLOQUE>()
                    .0
                    .iter()
                    .map(|b| f16_a_f32(u16::from_le_bytes([b[0], b[1]])))
                    .collect();
                nivel.filas_por_act(&w, &escalas, nfilas, &a, (t0, t1), &mut grupo, ld);
                let por_fila = k / VALORES_BLOQUE * BYTES_BLOQUE;
                for i in 0..nfilas {
                    let mut sola = vec![0f32; t1 - t0];
                    nivel.fila_por_act(&w[i * por_fila..(i + 1) * por_fila], &a, t0, t1, &mut sola);
                    for (t, v) in sola.iter().enumerate() {
                        assert_eq!(
                            grupo[t * ld + i].to_bits(),
                            v.to_bits(),
                            "fila {i} token {t}"
                        );
                    }
                }
                for t in 0..t1 - t0 {
                    assert!(grupo[t * ld + nfilas..(t + 1) * ld]
                        .iter()
                        .all(|v| *v == -1.0));
                }
            }
        }
    }

    #[test]
    fn punto_y_mad_vectoriales_igual_que_escalares() {
        let a: Vec<f32> = (0..133).map(|i| (i as f32 - 60.0) * 0.37).collect();
        let b: Vec<f32> = (0..133)
            .map(|i| ((i * 7 % 19) as f32 - 9.0) * 0.11)
            .collect();
        let [esc, _, mejor] = niveles();
        let (p0, p1) = (esc.punto_f32(&a, &b), mejor.punto_f32(&a, &b));
        assert!((p0 - p1).abs() <= 1e-4 * p0.abs().max(1.0), "{p0} vs {p1}");
        for emular in [false, true] {
            let (mut a0, mut a1) = (b.clone(), b.clone());
            esc.mad(&mut a0, &a, 0.731, emular);
            mejor.mad(&mut a1, &a, 0.731, emular);
            for (x, y) in a0.iter().zip(&a1) {
                assert!((x - y).abs() <= 2e-3 * x.abs().max(1.0), "{x} vs {y}");
            }
            esc.escalar(&mut a0, 0.5, emular);
            mejor.escalar(&mut a1, 0.5, emular);
            for (x, y) in a0.iter().zip(&a1) {
                assert!((x - y).abs() <= 2e-3 * x.abs().max(1.0), "{x} vs {y}");
            }
        }
    }

    #[test]
    fn mad_f16_redondea_a_la_rejilla() {
        let mejor = Nucleos::detectar(Tope::Ninguno);
        let v: Vec<f32> = (0..133).map(|i| (i as f32 - 60.0) * 0.37).collect();
        let mut a1: Vec<f32> = (0..133).map(|i| i as f32 * 0.011).collect();
        let mut a2 = a1.clone();
        mejor.mad(&mut a1, &v, 0.731, true);
        for (a, b) in a2.iter_mut().zip(&v) {
            *a = redondear_f16(b.mul_add(0.731, *a));
        }
        assert_eq!(a1, a2);
    }

    /// Igualdad bit a bit de dos cuantizaciones (escalas incluidas: `f32` por bits para que
    /// un NaN distinto o un cero con otro signo no pase desapercibido).
    fn iguales(a: &ActQ8, b: &ActQ8) -> bool {
        a.n == b.n
            && a.nb == b.nb
            && a.qs == b.qs
            && a.corr == b.corr
            && a.d
                .iter()
                .map(|v| v.to_bits())
                .eq(b.d.iter().map(|v| v.to_bits()))
    }

    #[test]
    fn cuantizar_vectorial_identico_a_la_referencia() {
        let mejor = Nucleos::detectar(Tope::Ninguno);
        // Barrido de magnitudes: el máximo de cada bloque recorre patrones de bits de todo
        // el rango positivo de f32 (normales, subnormales de f32 y de f16, desbordes de
        // f16) para que la conversión por hardware y la de software se comparen en las
        // fronteras de redondeo.
        let mut x = Vec::new();
        let mut bits = 1u32;
        while bits < 0x7f80_0000 {
            let max = f32::from_bits(bits);
            for i in 0..32 {
                // Mezcla de signos y de fracciones del máximo, con empates exactos (0,5).
                let f = ((i * 7 % 13) as f32 - 6.0) / 6.0 + if i % 5 == 0 { 0.5 } else { 0.0 };
                x.push(max * f.clamp(-1.0, 1.0));
            }
            let ultimo = x.len() - 1;
            x[ultimo] = max;
            bits += 40_009;
        }
        for k in [32usize, 64, 1024] {
            let largo = x.len() / k * k;
            assert!(
                iguales(
                    &mejor.cuantizar(&x[..largo], k),
                    &ActQ8::cuantizar(&x[..largo], k)
                ),
                "barrido de magnitudes, k={k}"
            );
        }
        // Aleatorio con bloques degenerados: ceros, un solo valor, NaN e infinitos.
        let mut estado = 0x9e37_79b9u32;
        let mut azar = || {
            estado = estado.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (estado >> 8) as f32 / (1 << 24) as f32
        };
        let mut y: Vec<f32> = (0..96 * 32 * 5).map(|_| (azar() - 0.5) * 8.0).collect();
        y[..32].fill(0.0);
        y[32..64].fill(-0.0);
        y[64] = f32::NAN;
        y[96 + 3] = f32::INFINITY;
        y[128 + 9] = f32::NEG_INFINITY;
        y[160..192].fill(f32::NAN);
        y[192 + 31] = f32::MAX;
        y[224..256].fill(1e-40);
        assert!(iguales(&mejor.cuantizar(&y, 96), &ActQ8::cuantizar(&y, 96)));
        assert!(iguales(&mejor.cuantizar(&y, 32), &ActQ8::cuantizar(&y, 32)));
        // Formas que el núcleo vectorial no admite caen a la referencia sin romperse.
        assert!(iguales(
            &mejor.cuantizar(&y[..70], 35),
            &ActQ8::cuantizar(&y[..70], 35)
        ));
        assert!(iguales(
            &mejor.cuantizar(&[], 32),
            &ActQ8::cuantizar(&[], 32)
        ));
    }

    #[test]
    fn entrada_vacia_no_calcula_nada() {
        let [_, _, mejor] = niveles();
        let a = ActQ8::cuantizar(&[0.0; 64], 32);
        let mut sal = [0f32; 0];
        mejor.fila_por_act(&[0u8; 34], &a, 1, 1, &mut sal);
    }
}
