//! Dueño de los objetivos intermedios: la escena en alto rango a resolución completa y el
//! resplandor reducido, con sus grupos de enlace para las pasadas de pantalla. Se rehacen al
//! redimensionar (y se destruyen los anteriores en el acto).

use crate::vista::Lienzo;

use super::disposiciones::Disposiciones;
use super::tuberia::{BYTES_HDR, HDR};

/// Objetivos de un tamaño de lienzo.
pub struct Objetivos {
    escena: wgpu::Texture,
    bloom: wgpu::Texture,
    vista_escena: wgpu::TextureView,
    vista_bloom: wgpu::TextureView,
    /// Grupo de la pasada de resplandor: lee la escena.
    grupo_bloom: wgpu::BindGroup,
    /// Grupo de la pasada de tonos: lee escena y resplandor.
    grupo_tonos: wgpu::BindGroup,
}

fn textura(dev: &wgpu::Device, etiqueta: &str, (ancho, alto): (u32, u32)) -> wgpu::Texture {
    dev.create_texture(&wgpu::TextureDescriptor {
        label: Some(etiqueta),
        size: wgpu::Extent3d {
            width: ancho,
            height: alto,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: HDR,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

impl Objetivos {
    /// Crea los objetivos para un lienzo.
    pub fn crear(dev: &wgpu::Device, disp: &Disposiciones, lienzo: &Lienzo) -> Self {
        let escena = textura(dev, "escena", lienzo.px());
        let bloom = textura(dev, "bloom", lienzo.px_bloom());
        let vista_escena = escena.create_view(&Default::default());
        let vista_bloom = bloom.create_view(&Default::default());
        let muestreador = dev.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("lineal"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let grupo = |etiqueta: &str, a: &wgpu::TextureView, b: &wgpu::TextureView| {
            dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(etiqueta),
                layout: &disp.texturas,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(a),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(b),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&muestreador),
                    },
                ],
            })
        };
        // El resplandor solo lee la textura A; la B se enlaza a la misma para cumplir la disposición.
        let grupo_bloom = grupo("bloom", &vista_escena, &vista_escena);
        let grupo_tonos = grupo("tonos", &vista_escena, &vista_bloom);
        Self {
            escena,
            bloom,
            vista_escena,
            vista_bloom,
            grupo_bloom,
            grupo_tonos,
        }
    }

    /// Vista de la escena (objetivo de la pasada de escena).
    pub fn escena(&self) -> &wgpu::TextureView {
        &self.vista_escena
    }

    /// Vista del resplandor (objetivo de la pasada de resplandor).
    pub fn bloom(&self) -> &wgpu::TextureView {
        &self.vista_bloom
    }

    /// Grupo de enlace de la pasada de resplandor.
    pub fn grupo_bloom(&self) -> &wgpu::BindGroup {
        &self.grupo_bloom
    }

    /// Grupo de enlace de la pasada de tonos.
    pub fn grupo_tonos(&self) -> &wgpu::BindGroup {
        &self.grupo_tonos
    }

    /// Bytes de GPU de las dos texturas.
    pub fn bytes(&self) -> u64 {
        [&self.escena, &self.bloom]
            .iter()
            .map(|t| u64::from(t.width()) * u64::from(t.height()) * BYTES_HDR)
            .sum()
    }

    /// Libera las dos texturas.
    pub fn destruir(&self) {
        self.escena.destroy();
        self.bloom.destroy();
    }
}
