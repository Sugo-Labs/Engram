//! Pasada de escena: pinta en el objetivo de alto rango, por este orden,
//!  1. la bruma de entidad (si la leyenda la pinta),
//!  2. las fibras de las clases fuertes que pinta la leyenda,
//!  3. las líneas del punto señalado (todas sus clases, también las quitadas en la leyenda),
//!  4. los cuerpos (tapan en parte las fibras que llegan a ellos),
//!  5. los anillos del punto señalado y sus vecinos.

use crate::ajustes::{FIB_SEGMENTOS_ENTIDAD, FIB_SEGMENTOS_FUERTES};
use crate::escena::{Clase, Mascara};
use crate::sombreadores::{Modulo, CONSTANTE_SEGMENTOS};

use super::disposiciones::Disposiciones;
use super::recursos::{Lote, Recursos};
use super::tuberia::{self, Tuberia, ADITIVA, HDR, PREMULTIPLICADA};

/// Vértices de la cinta de una fibra de `segmentos` tramos (dos por punto de la curva).
fn vertices_fibra(segmentos: u32) -> u32 {
    (segmentos + 1) * 2
}

/// Las cuatro tuberías de la escena.
pub struct PasadaEscena {
    fibra: wgpu::RenderPipeline,
    bruma: wgpu::RenderPipeline,
    cuerpo: wgpu::RenderPipeline,
    anillo: wgpu::RenderPipeline,
}

impl PasadaEscena {
    /// Compila sombreadores y crea las tuberías.
    pub fn crear(dev: &wgpu::Device, disp: &Disposiciones) -> Self {
        let m_fibra = tuberia::modulo(dev, Modulo::Fibra);
        let m_cuerpo = tuberia::modulo(dev, Modulo::Cuerpo);
        let m_anillo = tuberia::modulo(dev, Modulo::Anillo);
        let fibra_de = |etiqueta, segmentos: u32| {
            tuberia::crear(
                dev,
                &Tuberia {
                    etiqueta,
                    disposicion: &disp.con_almacen,
                    modulo: &m_fibra,
                    vs: "vs_fibra",
                    fs: "fs_fibra",
                    topologia: wgpu::PrimitiveTopology::TriangleStrip,
                    mezcla: Some(ADITIVA),
                    formato: HDR,
                    constantes: &[(CONSTANTE_SEGMENTOS, f64::from(segmentos))],
                },
            )
        };
        let fibra = fibra_de("fibra", FIB_SEGMENTOS_FUERTES);
        let bruma = fibra_de("bruma", FIB_SEGMENTOS_ENTIDAD);
        let cuerpo = tuberia::crear(
            dev,
            &Tuberia {
                etiqueta: "cuerpo",
                disposicion: &disp.solo_comun,
                modulo: &m_cuerpo,
                vs: "vs_cuerpo",
                fs: "fs_cuerpo",
                topologia: wgpu::PrimitiveTopology::TriangleList,
                mezcla: Some(PREMULTIPLICADA),
                formato: HDR,
                constantes: &[],
            },
        );
        let anillo = tuberia::crear(
            dev,
            &Tuberia {
                etiqueta: "anillo",
                disposicion: &disp.con_almacen,
                modulo: &m_anillo,
                vs: "vs_anillo",
                fs: "fs_anillo",
                topologia: wgpu::PrimitiveTopology::TriangleList,
                mezcla: Some(ADITIVA),
                formato: HDR,
                constantes: &[],
            },
        );
        Self {
            fibra,
            bruma,
            cuerpo,
            anillo,
        }
    }

    /// Codifica la pasada sobre `destino`. Devuelve las llamadas de dibujo emitidas.
    pub fn codificar(
        &self,
        enc: &mut wgpu::CommandEncoder,
        destino: &wgpu::TextureView,
        r: &Recursos,
        mascara: Mascara,
    ) -> u32 {
        let mut rp = tuberia::pasada(enc, "escena", destino);
        rp.set_bind_group(0, r.grupo0(), &[]);
        let mut llamadas = 0;
        let v_fibra = vertices_fibra(FIB_SEGMENTOS_FUERTES);
        let pintadas = |bruma: bool| {
            Clase::TODAS
                .into_iter()
                .filter(move |c| mascara.contiene(*c) && c.es_bruma() == bruma)
        };
        for l in pintadas(true).filter_map(|c| r.pares(c)) {
            llamadas += dibujar_lote(
                &mut rp,
                &self.bruma,
                l,
                vertices_fibra(FIB_SEGMENTOS_ENTIDAD),
            );
        }
        for l in pintadas(false).filter_map(|c| r.pares(c)) {
            llamadas += dibujar_lote(&mut rp, &self.fibra, l, v_fibra);
        }
        llamadas += dibujar_lote(&mut rp, &self.fibra, r.resaltado(), v_fibra);
        if r.num_nodos() > 0 {
            rp.set_pipeline(&self.cuerpo);
            rp.draw(0..6, 0..r.num_nodos());
            llamadas += 1;
        }
        llamadas += dibujar_lote(&mut rp, &self.anillo, r.anillos(), 6);
        llamadas
    }
}

/// Una instancia por registro del lote, si tiene alguno. Devuelve las llamadas emitidas (0 o 1).
fn dibujar_lote(
    rp: &mut wgpu::RenderPass<'_>,
    tub: &wgpu::RenderPipeline,
    l: &Lote,
    vertices: u32,
) -> u32 {
    if l.cuenta() == 0 {
        return 0;
    }
    rp.set_pipeline(tub);
    rp.set_bind_group(1, l.grupo(), &[]);
    rp.draw(0..vertices, 0..l.cuenta());
    1
}
