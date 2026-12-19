//! Pasada de resplandor: desenfoque de la escena en el objetivo reducido (ver `fs_bloom`).

use super::disposiciones::Disposiciones;
use super::objetivos::Objetivos;
use super::recursos::Recursos;
use super::tuberia::{self, Tuberia, HDR};

/// Tubería del resplandor.
pub struct PasadaBloom {
    tuberia: wgpu::RenderPipeline,
}

impl PasadaBloom {
    /// Crea la tubería sobre un módulo de pantalla ya compilado (lo comparte con la de tonos).
    pub fn crear(dev: &wgpu::Device, disp: &Disposiciones, post: &wgpu::ShaderModule) -> Self {
        let tuberia = tuberia::crear(
            dev,
            &Tuberia {
                etiqueta: "bloom",
                disposicion: &disp.con_texturas,
                modulo: post,
                vs: "vs_pantalla",
                fs: "fs_bloom",
                topologia: wgpu::PrimitiveTopology::TriangleList,
                mezcla: None,
                formato: HDR,
                constantes: &[],
            },
        );
        Self { tuberia }
    }

    /// Codifica la pasada.
    pub fn codificar(&self, enc: &mut wgpu::CommandEncoder, o: &Objetivos, r: &Recursos) {
        let mut rp = tuberia::pasada(enc, "bloom", o.bloom());
        rp.set_pipeline(&self.tuberia);
        rp.set_bind_group(0, r.grupo0(), &[]);
        rp.set_bind_group(1, o.grupo_bloom(), &[]);
        rp.draw(0..3, 0..1);
    }
}
