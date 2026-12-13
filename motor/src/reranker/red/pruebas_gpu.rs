//! Pruebas de la vía GPU de las capas con el modelo real (prueba 7 de §10.2 de la especificación):
//! la red bit a bit frente a una red de referencia en el procesador con el orden de suma de la
//! GPU (§9.1.3-4: la única diferencia admitida con el procesador es ese orden), la red y cada
//! tramo de capas frente al procesador (diagnóstico §9.2), la independencia del agrupamiento
//! (§9.1.2) y el tiempo por recall.
//!
//! Necesitan `ENGRAM_PRUEBAS_GPU=1` (sin ella se omiten con aviso, como las de núcleos) y, con
//! ella, `ENGRAM_PRUEBAS_GGUF_RERANKER`: sin el modelo FALLAN diciendo qué falta. Los textos son
//! los sintéticos versionados (`tests/datos/reranker_sintetico.json`), sin datos personales.
//! Conviene correrlas en `--release`: el procesador recorre la red entera varias veces.

use super::procesador::{residuo_y_norma, PasadaProcesador};
use super::*;
use crate::inferencia::atencion::{atencion_lote, Mascara};
use crate::inferencia::cuantizacion::{cuantizar_bloque, redondear_f16, VALORES_BLOQUE};
use crate::inferencia::gguf::Gguf;
use crate::inferencia::gpu::pruebas::{gpu, Gpu};
use crate::inferencia::gpu::referencia::Operandos;
use crate::inferencia::gpu::{reempaquetar, PesosQ8};
use crate::inferencia::hilos::{con_cuadrilla, hilos_por_defecto};
use crate::inferencia::nucleos::Tope;
use crate::inferencia::operaciones::gelu;
use crate::json::{leer, Valor};
use crate::reranker::red_gpu::{RedGpu, TopeFilas, FILAS_MAXIMAS};
use crate::reranker::tokenizador::Tokenizador;
use std::path::Path;
use std::time::Instant;

/// Error máximo en logit frente al procesador PROPUESTO en §9.2, a fijar con la primera medida:
/// se informa de si se cumple, no se exige (lo decide el dueño).
const PROPUESTA_LOGIT: f32 = 1e-2;
/// Tolerancia de puntuación del proyecto entre implementaciones que solo cambian el orden de las
/// sumas (Node frente a Rust, escalar frente a vectorial: `TOLERANCIA_RUIDO` de
/// `tests/reranker_modelo.rs`), en probabilidad.
const TOLERANCIA_RUIDO: f32 = 5e-2;
/// Separación en logit (en el procesador) a partir de la cual el orden de dos documentos es
/// exigible: la de hoy frente a Node (`SEPARACION` de `tests/reranker_recall_modelo.rs`).
const SEPARACION: f32 = 2.5e-1;
/// Contexto del reranker: una pareja con estos tokens o más no se puntúa.
const CONTEXTO: usize = 2048;

/// GGUF y tokenizador del modelo real; con la GPU pedida y sin la variable, falla diciendo qué
/// falta.
fn modelo() -> (Gguf, Tokenizador) {
    let ruta = std::env::var("ENGRAM_PRUEBAS_GGUF_RERANKER").unwrap_or_else(|_| {
        panic!("ENGRAM_PRUEBAS_GPU=1 pide también ENGRAM_PRUEBAS_GGUF_RERANKER (ruta de bge-reranker-v2-m3-Q8_0.gguf)")
    });
    let gguf = Gguf::abrir(Path::new(&ruta)).unwrap();
    let tok = Tokenizador::desde_gguf(&gguf).unwrap();
    (gguf, tok)
}

fn bert_procesador(gguf: &Gguf) -> Bert {
    Bert::cargar(gguf, Nucleos::detectar(Tope::Ninguno)).unwrap()
}

/// El mismo modelo con las capas en la GPU de las pruebas y un techo de filas por pasada.
fn bert_gpu(gguf: &Gguf, g: &Gpu, techo: usize) -> Bert {
    let mut bert = bert_procesador(gguf);
    let tope = TopeFilas {
        minimo: CONTEXTO,
        techo,
    };
    let red = RedGpu::subir(&bert, g.indice, g.variante, tope).unwrap();
    bert.usar_gpu(red);
    bert
}

/// Los casos de ranking de la referencia sintética: entradas tokenizadas por consulta (las vacías
/// y las que no caben en el contexto se quedan fuera, como en `Reranker::puntuar`).
fn casos(tok: &Tokenizador) -> Vec<Vec<Vec<u32>>> {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/reranker_sintetico.json");
    let texto = std::fs::read_to_string(&ruta).unwrap();
    let r = leer(&texto).unwrap();
    let literal = |v: &Valor| {
        v.campo("t")
            .and_then(Valor::como_texto)
            .unwrap()
            .to_string()
    };
    r.campo("puntuaciones")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|caso| {
            let q = tok
                .tokenizar(&literal(caso.campo("consulta").unwrap()))
                .unwrap();
            caso.campo("docs")
                .and_then(Valor::como_lista)
                .unwrap()
                .iter()
                .map(|d| tok.pareja(&q, &tok.tokenizar(&literal(d)).unwrap()))
                .filter(|e| !e.is_empty() && e.len() < CONTEXTO)
                .collect::<Vec<_>>()
        })
        .filter(|c: &Vec<Vec<u32>>| !c.is_empty())
        .collect()
}

/// La vía de cada modelo de las pruebas: la GPU si tiene las capas en ella.
fn via(bert: &Bert) -> Via {
    if bert.gpu().is_some() {
        Via::Gpu
    } else {
        Via::Procesador
    }
}

fn refs(entradas: &[Vec<u32>]) -> Vec<&[u32]> {
    entradas.iter().map(Vec::as_slice).collect()
}

/// Error absoluto y relativo máximos (relativo al mayor valor absoluto de la fila) y coseno
/// mínimo por fila entre dos bloques de filas de `d` valores.
fn distancia(a: &[f32], b: &[f32], d: usize) -> (f32, f32, f64) {
    let (mut abs, mut rel, mut coseno) = (0f32, 0f32, 1f64);
    for (fa, fb) in a.chunks_exact(d).zip(b.chunks_exact(d)) {
        let escala = fa.iter().fold(0f32, |m, v| m.max(v.abs()));
        let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
        for (&x, &y) in fa.iter().zip(fb) {
            abs = abs.max((x - y).abs());
            rel = rel.max((x - y).abs() / escala.max(f32::MIN_POSITIVE));
            ab += f64::from(x) * f64::from(y);
            aa += f64::from(x) * f64::from(x);
            bb += f64::from(y) * f64::from(y);
        }
        coseno = coseno.min(ab / (aa.sqrt() * bb.sqrt()));
    }
    (abs, rel, coseno)
}

/// Producto Q8_0 en el orden de la GPU con las piezas del procesador: cada bloque de cada fila se
/// cuantiza con `cuantizar_bloque` (el dueño) y la suma es la de la referencia del núcleo
/// (`gpu::referencia`), repartida por filas.
fn producto_orden_gpu(cuad: &Cuadrilla, w: &PesosQ8, x: &[f32]) -> Vec<f32> {
    let (k, n) = (w.cols, w.filas);
    let m = x.len() / k;
    let bloques = k / VALORES_BLOQUE;
    let mut act = vec![0i8; m * k];
    let mut esc = vec![0f32; m * bloques];
    for (f, (xf, af)) in x.chunks_exact(k).zip(act.chunks_exact_mut(k)).enumerate() {
        let pares = xf.as_chunks::<VALORES_BLOQUE>().0.iter();
        for (b, (bx, bq)) in pares
            .zip(af.as_chunks_mut::<VALORES_BLOQUE>().0)
            .enumerate()
        {
            esc[b * m + f] = cuantizar_bloque(bx, bq);
        }
    }
    let ops = Operandos {
        act: &act,
        esc_act: &esc,
        pesos: &w.enteros,
        esc_pesos: &w.escalas,
        sesgo: &w.sesgo,
        m,
        n,
        k,
    };
    let mut y = vec![0f32; m * n];
    cuad.por_filas(&mut y, n, 1, &|f0, trozo| {
        for (i, fila) in trozo.chunks_exact_mut(n).enumerate() {
            for (c, v) in fila.iter_mut().enumerate() {
                *v = ops.elemento(f0 + i, c);
            }
        }
    })
    .unwrap();
    y
}

/// Pesos de una capa en la disposición de la GPU (q, k y v concatenados).
struct PesosCapa {
    qkv: PesosQ8,
    salida: PesosQ8,
    arriba: PesosQ8,
    abajo: PesosQ8,
}

/// Red de referencia: la vía del procesador con el producto en el orden de la GPU. Todo lo demás
/// (entrada, normas, atención, redondeos a f16, GELU, secuencias) es del procesador, así que la
/// GPU debe dar sus mismos bits.
struct CapasOrdenGpu<'a> {
    cpu: CapasProcesador<'a>,
    pesos: Vec<PesosCapa>,
}

impl<'a> CapasOrdenGpu<'a> {
    fn nueva(bert: &'a Bert, cuad: &'a Cuadrilla) -> Self {
        let pesos = bert
            .capas
            .iter()
            .map(|c| PesosCapa {
                qkv: reempaquetar(&[&c.wq, &c.wk, &c.wv], &[&c.bq, &c.bk, &c.bv]).unwrap(),
                salida: reempaquetar(&[&c.wo], &[&c.bo]).unwrap(),
                arriba: reempaquetar(&[&c.arriba], &[&c.b_arriba]).unwrap(),
                abajo: reempaquetar(&[&c.abajo], &[&c.b_abajo]).unwrap(),
            })
            .collect();
        CapasOrdenGpu {
            cpu: CapasProcesador { bert, cuad },
            pesos,
        }
    }
}

impl Capas for CapasOrdenGpu<'_> {
    type Pasada = PasadaProcesador;

    fn empezar(
        &self,
        entrada: Vec<f32>,
        parejas: &[Pareja],
    ) -> Result<PasadaProcesador, ErrorReranker> {
        self.cpu.empezar(entrada, parejas)
    }

    fn norma_entrada(&self, p: &mut PasadaProcesador) -> Result<(), ErrorReranker> {
        self.cpu.norma_entrada(p)
    }

    fn atencion_y_residuo(
        &self,
        p: &mut PasadaProcesador,
        il: usize,
        ultima: bool,
    ) -> Result<(), ErrorReranker> {
        let (b, cuad) = (self.cpu.bert, self.cpu.cuad);
        let (c, capa, w) = (&b.cfg, &b.capas[il], &self.pesos[il]);
        let d = c.n_embd;
        let qkv: Vec<f32> = producto_orden_gpu(cuad, &w.qkv, &p.x)
            .into_iter()
            .map(redondear_f16)
            .collect();
        let parte = |i: usize| -> Vec<f32> {
            qkv.chunks_exact(3 * d)
                .flat_map(|f| f[i * d..(i + 1) * d].iter().copied())
                .collect()
        };
        let (q, k, v) = (parte(0), parte(1), parte(2));
        let secuencias = secuencias_atencion(&p.parejas, ultima);
        let att = atencion_lote(
            cuad,
            b.nucleos,
            c.geometria(),
            Mascara::Ninguna,
            (&q, &k, &v),
            &secuencias,
        )?;
        let o = producto_orden_gpu(cuad, &w.salida, &att);
        if ultima {
            p.x = p
                .parejas
                .iter()
                .flat_map(|&(fila, _)| p.x[fila * d..(fila + 1) * d].iter().copied())
                .collect();
        }
        cuad.por_filas(
            &mut p.x,
            d,
            FILAS_POR_UNIDAD,
            &residuo_y_norma(&capa.norma_atencion, Some(&o), c.eps),
        )?;
        Ok(())
    }

    fn avance_y_residuo(&self, p: &mut PasadaProcesador, il: usize) -> Result<(), ErrorReranker> {
        let (b, cuad) = (self.cpu.bert, self.cpu.cuad);
        let (capa, w) = (&b.capas[il], &self.pesos[il]);
        let g: Vec<f32> = producto_orden_gpu(cuad, &w.arriba, &p.x)
            .into_iter()
            .map(gelu)
            .collect();
        let dn = producto_orden_gpu(cuad, &w.abajo, &g);
        cuad.por_filas(
            &mut p.x,
            b.cfg.n_embd,
            FILAS_POR_UNIDAD,
            &residuo_y_norma(&capa.norma_salida, Some(&dn), b.cfg.eps),
        )?;
        Ok(())
    }

    fn filas_cls(&self, p: PasadaProcesador) -> Result<Vec<f32>, ErrorReranker> {
        self.cpu.filas_cls(p)
    }
}

/// Diferencias de logit entre dos vías caso a caso: máximo, medio, máximo en probabilidad, casos
/// con otro orden y cruces de pares separados más de [`SEPARACION`] en la primera.
struct Divergencia {
    maximo: f32,
    medio: f64,
    probabilidad: f32,
    ordenes_distintos: usize,
    cruces: usize,
    casos: usize,
    documentos: usize,
}

fn divergencia(cuad: &Cuadrilla, (a, b): (&Bert, &Bert), casos: &[Vec<Vec<u32>>]) -> Divergencia {
    let mut r = Divergencia {
        maximo: 0.0,
        medio: 0.0,
        probabilidad: 0.0,
        ordenes_distintos: 0,
        cruces: 0,
        casos: casos.len(),
        documentos: 0,
    };
    let orden = |v: &[f32]| {
        let mut i: Vec<usize> = (0..v.len()).collect();
        i.sort_by(|&p, &q| v[q].total_cmp(&v[p]));
        i
    };
    for caso in casos {
        let e = refs(caso);
        let la = a.logits_pasada(cuad, &e, 0, via(a)).unwrap();
        let lb = b.logits_pasada(cuad, &e, 0, via(b)).unwrap();
        for (x, y) in la.iter().zip(&lb) {
            r.maximo = r.maximo.max((x - y).abs());
            r.probabilidad = r.probabilidad.max((sigmoide(*x) - sigmoide(*y)).abs());
            r.medio += f64::from((x - y).abs());
            r.documentos += 1;
        }
        r.ordenes_distintos += usize::from(orden(&la) != orden(&lb));
        for i in 0..la.len() {
            for j in 0..la.len() {
                r.cruces += usize::from(la[i] - la[j] > SEPARACION && lb[i] <= lb[j]);
            }
        }
    }
    r.medio /= r.documentos.max(1) as f64;
    r
}

impl std::fmt::Display for Divergencia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "logit máximo {:.3e}, medio {:.3e}; probabilidad máxima {:.3e}; {} de {} casos con otro orden ({} documentos); {} cruces de pares separados más de {SEPARACION}",
            self.maximo,
            self.medio,
            self.probabilidad,
            self.ordenes_distintos,
            self.casos,
            self.documentos,
            self.cruces
        )
    }
}

/// Prueba 7: la red bit a bit frente a la red de referencia con el orden de la GPU; cada tramo de
/// capas y la puntuación final frente al procesador (diagnóstico §9.2), con el ruido escalar
/// frente a vectorial del procesador como vara de medir.
#[test]
fn gpu_la_red_y_cada_tramo_de_capas_frente_al_procesador_con_el_modelo_real() {
    let Some(g) = gpu("red frente al procesador") else {
        return;
    };
    let (gguf, tok) = modelo();
    let cpu = bert_procesador(&gguf);
    let gpu_red = bert_gpu(&gguf, &g, FILAS_MAXIMAS);
    let red = gpu_red.gpu().unwrap();
    let casos = casos(&tok);
    println!(
        "variante {}, tope {} filas, {} casos",
        g.variante.nombre(),
        red.filas_por_pasada(),
        casos.len()
    );
    con_cuadrilla(hilos_por_defecto(), |cuad| {
        let d = cpu.cfg.n_embd;
        // 1. Bit a bit con la referencia en el orden de la GPU: un lote pequeño (el producto de
        //    referencia es escalar) con parejas cortas (emulan el acumulador f16) y largas.
        let mut lote: Vec<&[u32]> = casos.iter().flatten().map(Vec::as_slice).collect();
        lote.sort_by_key(|e| e.len());
        let lote: Vec<&[u32]> = [0, lote.len() / 2, lote.len() - 1]
            .iter()
            .map(|&i| lote[i])
            .collect();
        assert!(lote[0].len() < 64 && lote[2].len() >= 64);
        let (parejas, filas) = cpu.parejas(&lote, 0).unwrap();
        let x = cpu.entrada(cuad, &parejas, filas).unwrap();
        let referencia = CapasOrdenGpu::nueva(&cpu, cuad);
        let n_capas = cpu.cfg.n_capas;
        let a = capas(&referencia, x.clone(), &parejas, n_capas).unwrap();
        let b = capas(&red.capas(), x, &parejas, n_capas).unwrap();
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&a), bits(&b), "CLS de la GPU frente a la referencia");
        println!(
            "red entera bit a bit con la referencia en el orden de la GPU: {} parejas de {:?} tokens",
            lote.len(),
            lote.iter().map(|e| e.len()).collect::<Vec<_>>()
        );

        // 2. Diagnóstico por tramo de capas frente al procesador: la entrada común de un caso de
        //    30 documentos, `n` capas en las dos vías (la última de cada tramo deja solo las CLS).
        let grande = casos.iter().max_by_key(|c| c.len()).unwrap();
        let entradas = refs(grande);
        let (parejas, filas) = cpu.parejas(&entradas, 0).unwrap();
        let x = cpu.entrada(cuad, &parejas, filas).unwrap();
        println!(
            "tramo de capas sobre {} parejas y {filas} filas:",
            parejas.len()
        );
        for n in [1, 2, 4, 8, 12, 16, 20, 24] {
            let via = CapasProcesador { bert: &cpu, cuad };
            let a = capas(&via, x.clone(), &parejas, n).unwrap();
            let b = capas(&red.capas(), x.clone(), &parejas, n).unwrap();
            let (abs, rel, cos) = distancia(&a, &b, d);
            println!("  {n:2} capas: error abs {abs:.3e}, rel {rel:.3e}, coseno mínimo {cos:.9}");
        }

        // 3. Puntuación final frente al procesador, y la vara de medir: el escalar frente al
        //    vectorial del procesador (solo cambia el orden de las sumas) en los 8 primeros casos.
        let frente = divergencia(cuad, (&cpu, &gpu_red), &casos);
        println!("GPU frente al procesador: {frente}");
        println!(
            "propuesta de §9.2 ({PROPUESTA_LOGIT:.0e} en logit): {}",
            if frente.maximo <= PROPUESTA_LOGIT {
                "se cumple"
            } else {
                "NO se cumple (a decidir por el dueño)"
            }
        );
        let escalar = Bert::cargar(&gguf, Nucleos::detectar(Tope::Escalar)).unwrap();
        let ocho = &casos[..8.min(casos.len())];
        println!(
            "vara, escalar frente a vectorial: {}",
            divergencia(cuad, (&cpu, &escalar), ocho)
        );
        println!(
            "GPU frente al procesador en esos 8: {}",
            divergencia(cuad, (&cpu, &gpu_red), ocho)
        );
        assert_eq!(frente.cruces, 0);
        assert!(
            frente.probabilidad < TOLERANCIA_RUIDO,
            "diferencia en probabilidad {} por encima de {TOLERANCIA_RUIDO}",
            frente.probabilidad
        );
    });
}

/// 30 documentos de exactamente `tokens` tokens (ids del banco sintético encadenados) frente a
/// una consulta fija.
fn documentos_de(tok: &Tokenizador, casos: &[Vec<Vec<u32>>], tokens: usize) -> Vec<Vec<u32>> {
    let ids: Vec<u32> = casos.iter().flatten().flatten().copied().collect();
    let consulta = tok
        .tokenizar("¿Cómo libera el demonio la memoria de los modelos?")
        .unwrap();
    let consulta = consulta.as_slice();
    (0..30)
        .map(|i| {
            let doc: Vec<u32> = ids
                .iter()
                .copied()
                .skip(i * 97)
                .cycle()
                .take(tokens)
                .collect();
            tok.pareja(consulta, &doc)
        })
        .collect()
}

/// §9.1.2: una pareja da los mismos bits sola, en un lote de 30, en una pasada o en varias y en
/// cualquier orden del lote.
#[test]
fn gpu_el_resultado_no_depende_del_agrupamiento() {
    let Some(g) = gpu("independencia del agrupamiento") else {
        return;
    };
    let (gguf, tok) = modelo();
    let casos = casos(&tok);
    // 30 de 200 tokens, una corta (emula el acumulador f16, menos de 64) y una larga.
    let mut entradas = documentos_de(&tok, &casos, 200);
    entradas.push(casos[0][0].clone());
    entradas.extend(documentos_de(&tok, &casos, 1500).into_iter().take(1));
    let filas: usize = entradas.iter().map(Vec::len).sum();
    assert!(entradas[30].len() < 64 && filas > 3 * CONTEXTO && filas <= FILAS_MAXIMAS);
    let una = bert_gpu(&gguf, &g, FILAS_MAXIMAS);
    let varias = bert_gpu(&gguf, &g, CONTEXTO);
    con_cuadrilla(hilos_por_defecto(), |cuad| {
        let e = refs(&entradas);
        let bits = |v: Vec<f32>| v.into_iter().map(f32::to_bits).collect::<Vec<_>>();
        // Logits: el lote en una pasada frente a cada pareja sola.
        let juntas = bits(una.logits_pasada(cuad, &e, 0, via(&una)).unwrap());
        let solas: Vec<u32> = e
            .iter()
            .map(|p| una.logits_pasada(cuad, &[p], 0, via(&una)).unwrap()[0].to_bits())
            .collect();
        assert_eq!(juntas, solas, "logits: lote frente a parejas solas");
        // Puntuaciones: una pasada, varias pasadas (tope de 2048 filas) y el lote al revés.
        let p1 = bits(una.puntuar_lote(cuad, &e, 0, via(&una)).unwrap());
        let pn = bits(varias.puntuar_lote(cuad, &e, 0, via(&varias)).unwrap());
        let mut al_reves = e.clone();
        al_reves.reverse();
        let mut pr = bits(una.puntuar_lote(cuad, &al_reves, 0, via(&una)).unwrap());
        pr.reverse();
        assert_eq!(p1, pn, "una pasada frente a varias");
        assert_eq!(p1, pr, "el lote en otro orden");
        println!(
            "{} parejas, {filas} filas: mismos bits solas, en 1 pasada, en varias de {CONTEXTO} filas y al revés",
            e.len()
        );
    });
}

/// Tiempo por recall con 30 documentos de 200 tokens (la referencia de la especificación), en la
/// GPU y en el procesador.
#[test]
fn gpu_tiempo_por_recall_de_30_documentos_de_200_tokens() {
    let Some(g) = gpu("tiempo por recall") else {
        return;
    };
    let (gguf, tok) = modelo();
    let casos = casos(&tok);
    let entradas = documentos_de(&tok, &casos, 200);
    let cpu = bert_procesador(&gguf);
    let inicio = Instant::now();
    let gpu_red = bert_gpu(&gguf, &g, FILAS_MAXIMAS);
    let carga = inicio.elapsed();
    con_cuadrilla(hilos_por_defecto(), |cuad| {
        let e = refs(&entradas);
        gpu_red.puntuar_lote(cuad, &e, 0, via(&gpu_red)).unwrap();
        let mut tiempos: Vec<f64> = (0..7)
            .map(|_| {
                let t = Instant::now();
                gpu_red.puntuar_lote(cuad, &e, 0, via(&gpu_red)).unwrap();
                t.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        tiempos.sort_by(f64::total_cmp);
        let t = Instant::now();
        cpu.puntuar_lote(cuad, &e, 0, via(&cpu)).unwrap();
        let procesador = t.elapsed().as_secs_f64() * 1e3;
        println!(
            "30 x {} tokens, variante {}: GPU {:.1} ms (mediana de 7; {:.1}-{:.1}), procesador {procesador:.0} ms; subida a la GPU {:.0} ms",
            entradas[0].len(),
            g.variante.nombre(),
            tiempos[3],
            tiempos[0],
            tiempos[6],
            carga.as_secs_f64() * 1e3
        );
    });
}
