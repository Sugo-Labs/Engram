//! Pasada de tonos: escena + resplandor comprimidos, fondo y viñeta, al lienzo (ver `fs_tonos`).

use super::disposiciones::Disposiciones;
use super::objetivos::Objetivos;
use super::recursos::Recursos;
use super::tuberia::{self, Tuberia};

/// Tubería de tonos.
pub struct PasadaTonos {
    tuberia: wgpu::RenderPipeline,
}

impl PasadaTonos {
    /// Crea la tubería para el formato del lienzo.
    pub fn crear(
        dev: &wgpu::Device,
        disp: &Disposiciones,
        post: &wgpu::ShaderModule,
        formato: wgpu::TextureFormat,
    ) -> Self {
        let tuberia = tuberia::crear(
            dev,
            &Tuberia {
                etiqueta: "tonos",
                disposicion: &disp.con_texturas,
                modulo: post,
                vs: "vs_pantalla",
                fs: "fs_tonos",
                topologia: wgpu::PrimitiveTopology::TriangleList,
                mezcla: None,
                formato,
                constantes: &[],
            },
        );
        Self { tuberia }
    }

    /// Codifica la pasada sobre la textura del lienzo.
    pub fn codificar(
        &self,
        enc: &mut wgpu::CommandEncoder,
        lienzo: &wgpu::TextureView,
        o: &Objetivos,
        r: &Recursos,
    ) {
        let mut rp = tuberia::pasada(enc, "tonos", lienzo);
        rp.set_pipeline(&self.tuberia);
        rp.set_bind_group(0, r.grupo0(), &[]);
        rp.set_bind_group(1, o.grupo_tonos(), &[]);
        rp.draw(0..3, 0..1);
    }
}
