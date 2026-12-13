//! La vía GPU de las capas del reranker (§1, §6 y §7 de la especificación de la GPU): pesos en
//! vídeo, búferes reservados UNA vez con el tope de filas, y la implementación del rasgo
//! `Capas` de `red`. La secuencia de la red (qué se suma a qué y en qué orden), la entrada
//! (embeddings) y la cabeza (`tanh`, producto escalar y sigmoide) NO están aquí: son de `red`,
//! el mismo código para las dos vías (G-6).
//!
//! Cada paso replica bit a bit a su dueño del procesador: la cuantización de activaciones
//! (`cuantizar_bloque`), las normas (`residuo_y_layer_norm`), la atención (`atencion::cabeza`,
//! camino vectorial), la GELU por tabla y el redondeo a f16 de q, k y v. La única diferencia de
//! la red es el orden de las sumas en coma flotante dentro del producto Q8_0 (§2 N1, §9).
//!
//! Por qué una forma activa en las activaciones cuantizadas y no un parámetro de zancada en el
//! núcleo: ver [`ActQ8Gpu`]. Cada pasada usa los mismos búferes con sus filas; las de relleno no
//! las lee nadie y cada fila se calcula igual esté sola o acompañada, así que el resultado no
//! depende del agrupamiento (§9.1).
//!
//! Cada lanzamiento pasa por el `Reloj` de la red, apagado salvo en el banco de medidas: es el
//! único sitio que conoce los tramos de la pasada y su reparto del tiempo
//! ([`RedGpu::medir_reparto`]).
//!
//! Puerta pública: [`RedGpu`], [`TopeFilas`] y [`FILAS_MAXIMAS`].

use super::red::{secuencias_atencion, Bert, Capas, Pareja};
use super::reparto_gpu::{Reloj, Reparto, Tramo};
use crate::error::{ErrorGpu, ErrorReranker};
use crate::inferencia::atencion::Geometria;
use crate::inferencia::cuantizacion::VALORES_BLOQUE;
use crate::inferencia::dispositivo::Variante;
use crate::inferencia::gpu::ptx::{self, ModuloPtx, PALABRAS_PAREJA, TESELA};
use crate::inferencia::gpu::{
    reempaquetar, ActQ8Gpu, AtencionGpu, Bufer, Contexto, CuantizarQ8, IndicesFilas, Modulo,
    NormaGpu, PesosGpu, ProductoQ8, ResiduoNorma, ReunirFilas, TablaParejas, TablasGpu,
};
use crate::inferencia::matriz::MatQ8;
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Techo de filas por pasada (§6.4): más filas apenas ahorran lecturas de pesos y agrandan la
/// reserva (165 MB de activaciones con 8192).
pub const FILAS_MAXIMAS: usize = 8192;

/// Memoria de vídeo que se deja libre para los demás programas al calcular el tope (§6.4).
const MARGEN_VIDEO: usize = 256 << 20;

const MB: usize = 1 << 20;

/// Límites del tope de filas por pasada: `minimo` es la pareja más larga que debe caber (si no
/// cabe, la GPU no se usa) y `techo` lo más que se reserva.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TopeFilas {
    /// Filas de la pareja más larga.
    pub minimo: usize,
    /// Máximo de filas que se reserva.
    pub techo: usize,
}

/// Tope de filas por pasada con `libre` bytes de vídeo libres tras subir los pesos:
/// `min(techo, (libre - margen) / bytes_fila)`, redondeado hacia abajo a la tesela del producto.
///
/// # Errors
///
/// [`ErrorGpu::SinMemoriaDeVideo`] si no llega al mínimo.
fn tope_filas(libre: usize, bytes_fila: usize, tope: TopeFilas) -> Result<usize, ErrorGpu> {
    let caben = libre.saturating_sub(MARGEN_VIDEO) / bytes_fila.max(1);
    let filas = caben.min(tope.techo) / TESELA * TESELA;
    if filas < tope.minimo || filas == 0 {
        return Err(ErrorGpu::SinMemoriaDeVideo {
            libre_mb: libre / MB,
            filas,
            minimo: tope.minimo,
        });
    }
    Ok(filas)
}

/// Bytes de vídeo por fila de la pasada (§6.2): `x` y el temporal f32, `qkv` en f16, las dos
/// activaciones cuantizadas con sus escalas (la de ancho `d` y la salida de «arriba», que el
/// producto ya escribe en Q8_0: paso 18), las dos tablas de parejas (una pareja puede tener una
/// sola fila) y la lista de filas CLS.
fn bytes_por_fila(d: usize, d_ff: usize) -> usize {
    let palabra = size_of::<u32>();
    let q8 = |k: usize| k * size_of::<i8>() + k / VALORES_BLOQUE * size_of::<f32>();
    2 * d * size_of::<f32>()
        + 3 * d * size_of::<u16>()
        + q8(d)
        + q8(d_ff)
        + 2 * PALABRAS_PAREJA * palabra
        + palabra
}

/// Los núcleos del módulo, resueltos una vez.
struct Nucleos {
    producto: ProductoQ8,
    cuantizar: CuantizarQ8,
    norma: ResiduoNorma,
    atencion: AtencionGpu,
    reunir: ReunirFilas,
}

/// Pesos de una capa en vídeo; q, k y v concatenados en una matriz (§2 N1).
struct CapaGpu {
    qkv: PesosGpu,
    salida: PesosGpu,
    norma_atencion: NormaGpu,
    arriba: PesosGpu,
    abajo: PesosGpu,
    norma_salida: NormaGpu,
}

/// Búferes de trabajo, reservados una vez con el tope de filas. `x` son las activaciones de la
/// pasada y `tmp` el temporal de la atención, su salida y «abajo» (§6.2); en la última capa
/// intercambian el papel. `act` es la entrada cuantizada de los productos de ancho `d` y `act_ff`
/// la salida de «arriba», ya cuantizada, que es la entrada de «abajo».
struct Buferes {
    x: Bufer<f32>,
    tmp: Bufer<f32>,
    qkv: Bufer<u16>,
    act: ActQ8Gpu,
    act_ff: ActQ8Gpu,
    tabla: TablaParejas,
    tabla_ultima: TablaParejas,
    cls: IndicesFilas,
}

/// Las capas del reranker en una GPU NVIDIA: módulo, pesos y búferes en vídeo. Se crea con
/// [`RedGpu::subir`] y se entrega al modelo con `Bert::usar_gpu`; al soltarla se libera todo
/// (cada recurso guarda su referencia al contexto, §5.4).
pub struct RedGpu {
    variante: Variante,
    nucleos: Nucleos,
    tablas: TablasGpu,
    norma_embd: NormaGpu,
    capas: Vec<CapaGpu>,
    geo: Geometria,
    d: usize,
    d_ff: usize,
    filas: usize,
    /// Las pasadas ya van en serie por el turno del reranker; el candado hace que el préstamo
    /// mutable de los búferes sea seguro sin depender de ello.
    buferes: Mutex<Buferes>,
    reloj: Reloj,
}

impl RedGpu {
    /// Abre la gráfica `indice`, carga el módulo de `variante`, sube los pesos de `bert` y
    /// reserva los búferes con el tope de filas que quepa en la memoria libre (§6.4).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`]: del emisor, del controlador (abrir, cargar, reservar, subir), de forma si el
    /// modelo no encaja en los núcleos, y [`ErrorGpu::SinMemoriaDeVideo`] si no cabe la pasada
    /// mínima.
    pub fn subir(
        bert: &Bert,
        indice: i32,
        variante: Variante,
        tope: TopeFilas,
    ) -> Result<RedGpu, ErrorGpu> {
        RedGpu::subir_modulo(bert, indice, (variante, &ptx::modulo(variante)?), tope)
    }

    /// [`RedGpu::subir`] con un módulo ya emitido: la puerta por la que las pruebas de caídas
    /// cargan uno inválido y recorren el camino real del fallo.
    ///
    /// # Errors
    ///
    /// Los de [`RedGpu::subir`] salvo los del emisor.
    pub(crate) fn subir_modulo(
        bert: &Bert,
        indice: i32,
        (variante, ptx): (Variante, &ModuloPtx),
        tope: TopeFilas,
    ) -> Result<RedGpu, ErrorGpu> {
        let cfg = bert.config();
        let (d, d_ff) = (cfg.n_embd, cfg.n_ff);
        let contexto = Contexto::abrir(indice)?;
        let modulo = Modulo::cargar(&contexto, ptx)?;
        let nucleos = Nucleos {
            producto: ProductoQ8::nuevo(&modulo)?,
            cuantizar: CuantizarQ8::nuevo(&modulo)?,
            norma: ResiduoNorma::nuevo(&modulo)?,
            atencion: AtencionGpu::nuevo(&modulo)?,
            reunir: ReunirFilas::nuevo(&modulo)?,
        };
        let norma = |n: &super::red::Norma| NormaGpu::subir(&contexto, &n.peso, &n.sesgo, cfg.eps);
        let mut capas = Vec::with_capacity(bert.capas.len());
        // Capa a capa: el reempaquetado de una capa (unos 15 MB) se suelta antes de la siguiente.
        for c in &bert.capas {
            let pesos =
                |m: &[&MatQ8], s: &[&[f32]]| PesosGpu::subir(&contexto, &reempaquetar(m, s)?);
            capas.push(CapaGpu {
                qkv: pesos(&[&c.wq, &c.wk, &c.wv], &[&c.bq, &c.bk, &c.bv])?,
                salida: pesos(&[&c.wo], &[&c.bo])?,
                norma_atencion: norma(&c.norma_atencion)?,
                arriba: pesos(&[&c.arriba], &[&c.b_arriba])?,
                abajo: pesos(&[&c.abajo], &[&c.b_abajo])?,
                norma_salida: norma(&c.norma_salida)?,
            });
        }
        let tablas = TablasGpu::subir(&contexto)?;
        let norma_embd = norma(&bert.norma_embd)?;
        let (libre, _) = contexto.memoria()?;
        let filas = tope_filas(libre, bytes_por_fila(d, d_ff), tope)?;
        let buferes = Buferes {
            x: Bufer::reservar(&contexto, filas * d)?,
            tmp: Bufer::reservar(&contexto, filas * d)?,
            qkv: Bufer::reservar(&contexto, filas * 3 * d)?,
            act: ActQ8Gpu::reservar(&contexto, filas, d)?,
            act_ff: ActQ8Gpu::reservar(&contexto, filas, d_ff)?,
            tabla: TablaParejas::reservar(&contexto, filas)?,
            tabla_ultima: TablaParejas::reservar(&contexto, filas)?,
            cls: IndicesFilas::reservar(&contexto, filas)?,
        };
        Ok(RedGpu {
            variante,
            nucleos,
            tablas,
            norma_embd,
            capas,
            geo: cfg.geometria(),
            d,
            d_ff,
            filas,
            buferes: Mutex::new(buferes),
            reloj: Reloj::nuevo(contexto),
        })
    }

    /// Variante de los núcleos de producto en uso.
    pub fn variante(&self) -> Variante {
        self.variante
    }

    /// Tope de filas (tokens) por pasada que se reservó.
    pub fn filas_por_pasada(&self) -> usize {
        self.filas
    }

    /// Activa la medida del reparto del tiempo por tramo, con el reparto a cero, o la apaga.
    /// Activa, cada lanzamiento espera a la gráfica: la pasada pierde el solape entre el anfitrión
    /// y la gráfica y tarda algo más, pero no cambia ningún bit. Solo para bancos de medida.
    pub fn medir_reparto(&self, activo: bool) {
        self.reloj.activar(activo);
    }

    /// El reparto acumulado desde que se activó la medida (`None` si está apagada).
    pub fn reparto(&self) -> Option<Reparto> {
        self.reloj.reparto()
    }

    /// La vía para la secuencia de `red`.
    pub(super) fn capas(&self) -> CapasGpu<'_> {
        CapasGpu { red: self }
    }
}

/// La vía GPU para `Capas`: presta la red durante una pasada.
pub(super) struct CapasGpu<'a> {
    red: &'a RedGpu,
}

/// Una pasada en curso: los búferes tomados, las filas vivas (tras la última capa, una por
/// pareja) y cuántas parejas hay.
pub(super) struct PasadaGpu<'a> {
    b: MutexGuard<'a, Buferes>,
    filas: usize,
    parejas: usize,
}

/// Cuantiza las `filas` primeras filas de `x` (de `k` valores) en `act`, fijando antes su forma
/// activa: el único sitio que pone la zancada de las escalas que luego lee el producto, salvo la
/// salida de «arriba», que la cuantiza el propio producto (`avance_y_residuo`).
fn cuantizar(
    r: &RedGpu,
    x: &Bufer<f32>,
    filas: usize,
    k: usize,
    act: &mut ActQ8Gpu,
) -> Result<(), ErrorGpu> {
    act.formar(filas, k)?;
    r.reloj.medir(Tramo::Cuantizar, || {
        r.nucleos.cuantizar.lanzar(x, filas, act)
    })
}

impl<'a> Capas for CapasGpu<'a> {
    type Pasada = PasadaGpu<'a>;

    fn empezar(
        &self,
        entrada: Vec<f32>,
        parejas: &[Pareja],
    ) -> Result<PasadaGpu<'a>, ErrorReranker> {
        let r = self.red;
        let filas = entrada.len() / r.d;
        if filas > r.filas || filas == 0 || parejas.is_empty() {
            return Err(ErrorGpu::uso(format!(
                "pasada de {filas} filas y {} parejas con un tope de {} filas",
                parejas.len(),
                r.filas
            ))
            .into());
        }
        // Un candado envenenado (pánico a mitad de otra pasada) no deja nada que esta lea sin
        // escribirlo antes: la entrada, las tablas, la lista y cada forma activa se escriben aquí
        // o en el paso que las usa.
        let mut b = r.buferes.lock().unwrap_or_else(PoisonError::into_inner);
        let tokens: Vec<(usize, usize)> = parejas.iter().map(|p| (p.fila, p.toks.len())).collect();
        // Las filas caben en el tope, que es de `usize` reservables: caben en u32 si el búfer de
        // la lista se pudo reservar; si no, error y no un índice truncado.
        let cls: Result<Vec<u32>, _> = tokens.iter().map(|&(f, _)| u32::try_from(f)).collect();
        let cls = cls.map_err(|_| {
            ErrorGpu::uso("una fila CLS de la pasada no cabe en 32 bits".to_string())
        })?;
        let b_sub: &mut Buferes = &mut b;
        r.reloj.medir(Tramo::Subida, || {
            b_sub.x.subir(0, &entrada)?;
            b_sub.tabla.escribir(&secuencias_atencion(&tokens, false))?;
            b_sub
                .tabla_ultima
                .escribir(&secuencias_atencion(&tokens, true))?;
            b_sub.cls.escribir(&cls)
        })?;
        Ok(PasadaGpu {
            b,
            filas,
            parejas: parejas.len(),
        })
    }

    fn norma_entrada(&self, p: &mut PasadaGpu<'a>) -> Result<(), ErrorReranker> {
        let r = self.red;
        let b: &mut Buferes = &mut p.b;
        r.reloj.medir(Tramo::Norma, || {
            r.nucleos
                .norma
                .lanzar(&mut b.x, None, &r.norma_embd, p.filas)
        })?;
        Ok(())
    }

    fn atencion_y_residuo(
        &self,
        p: &mut PasadaGpu<'a>,
        il: usize,
        ultima: bool,
    ) -> Result<(), ErrorReranker> {
        let r = self.red;
        let (n, d) = (&r.nucleos, r.d);
        let capa = r
            .capas
            .get(il)
            .ok_or_else(|| ErrorGpu::uso(format!("capa {il} de {}", r.capas.len())))?;
        let (reloj, filas, parejas) = (&r.reloj, p.filas, p.parejas);
        let b: &mut Buferes = &mut p.b;
        cuantizar(r, &b.x, filas, d, &mut b.act)?;
        reloj.medir(Tramo::Producto, || {
            n.producto.lanzar_f16(&capa.qkv, &b.act, &mut b.qkv)
        })?;
        let tabla = if ultima { &b.tabla_ultima } else { &b.tabla };
        reloj.medir(Tramo::Atencion, || {
            n.atencion
                .lanzar(&b.qkv, r.geo, tabla, &r.tablas, &mut b.tmp)
        })?;
        cuantizar(r, &b.tmp, tabla.filas_salida(), d, &mut b.act)?;
        if ultima {
            // Solo siguen las filas CLS. `tmp` ya está cuantizado: recibe las CLS de `x`, `x`
            // queda libre para la salida de la atención y, tras la norma en `tmp`, se
            // intercambian. Mismas cuentas que el procesador (compacta y suma después).
            reloj.medir(Tramo::Reunir, || {
                n.reunir.lanzar(&b.x, d, &b.cls, &mut b.tmp)
            })?;
            reloj.medir(Tramo::Producto, || {
                n.producto.lanzar(&capa.salida, &b.act, &mut b.x)
            })?;
            reloj.medir(Tramo::Norma, || {
                n.norma
                    .lanzar(&mut b.tmp, Some(&b.x), &capa.norma_atencion, parejas)
            })?;
            std::mem::swap(&mut b.x, &mut b.tmp);
            p.filas = parejas;
        } else {
            reloj.medir(Tramo::Producto, || {
                n.producto.lanzar(&capa.salida, &b.act, &mut b.tmp)
            })?;
            reloj.medir(Tramo::Norma, || {
                n.norma
                    .lanzar(&mut b.x, Some(&b.tmp), &capa.norma_atencion, filas)
            })?;
        }
        Ok(())
    }

    fn avance_y_residuo(&self, p: &mut PasadaGpu<'a>, il: usize) -> Result<(), ErrorReranker> {
        let r = self.red;
        let n = &r.nucleos;
        let capa = r
            .capas
            .get(il)
            .ok_or_else(|| ErrorGpu::uso(format!("capa {il} de {}", r.capas.len())))?;
        let (reloj, filas) = (&r.reloj, p.filas);
        let b: &mut Buferes = &mut p.b;
        cuantizar(r, &b.x, filas, r.d, &mut b.act)?;
        // «Arriba» con GELU escribe ya en Q8_0 (E1): fija aquí su forma, con las mismas filas, y
        // es la entrada de «abajo».
        b.act_ff.formar(filas, r.d_ff)?;
        reloj.medir(Tramo::Producto, || {
            n.producto
                .lanzar_gelu(&capa.arriba, &b.act, &r.tablas, &mut b.act_ff)
        })?;
        reloj.medir(Tramo::Producto, || {
            n.producto.lanzar(&capa.abajo, &b.act_ff, &mut b.tmp)
        })?;
        reloj.medir(Tramo::Norma, || {
            n.norma
                .lanzar(&mut b.x, Some(&b.tmp), &capa.norma_salida, filas)
        })?;
        Ok(())
    }

    fn filas_cls(&self, p: PasadaGpu<'a>) -> Result<Vec<f32>, ErrorReranker> {
        // La bajada espera a todo lo lanzado: un fallo de cualquier núcleo de la pasada sale aquí.
        let mut cls = vec![0f32; p.filas * self.red.d];
        self.red
            .reloj
            .medir(Tramo::Bajada, || p.b.x.bajar(0, &mut cls))?;
        Ok(cls)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const TOPE: TopeFilas = TopeFilas {
        minimo: 2048,
        techo: FILAS_MAXIMAS,
    };

    #[test]
    fn la_fila_del_reranker_ocupa_lo_que_cuenta_la_especificacion() {
        // 19,6 KB de activaciones (§6.2, con «arriba» ya en Q8_0) más 52 B de tablas y lista.
        assert_eq!(bytes_por_fila(1024, 4096), 20_096 + 52);
    }

    #[test]
    fn el_tope_sale_de_la_memoria_libre_con_margen_y_tesela() {
        let fila = bytes_por_fila(1024, 4096);
        // Memoria de sobra: el techo.
        assert_eq!(tope_filas(16 << 30, fila, TOPE).unwrap(), FILAS_MAXIMAS);
        // 256 MB de margen más 3000 filas exactas: se redondea hacia abajo a 2944.
        assert_eq!(
            tope_filas(MARGEN_VIDEO + 3000 * fila, fila, TOPE).unwrap(),
            2944
        );
        // Sin sitio para la pasada mínima: error con el motivo.
        for libre in [0, MARGEN_VIDEO, MARGEN_VIDEO + 2047 * fila] {
            assert!(matches!(
                tope_filas(libre, fila, TOPE),
                Err(ErrorGpu::SinMemoriaDeVideo { minimo: 2048, .. })
            ));
        }
        // Un techo menor manda (las pruebas de agrupamiento lo usan para forzar varias pasadas).
        let corto = TopeFilas {
            minimo: 2048,
            techo: 2048,
        };
        assert_eq!(tope_filas(16 << 30, fila, corto).unwrap(), 2048);
    }
}
