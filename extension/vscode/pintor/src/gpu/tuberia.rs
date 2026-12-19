//! Piezas comunes a todas las pasadas: compilar un módulo de sombreado, crear una tubería de
//! dibujo, los modos de mezcla y abrir una pasada que limpia su objetivo. Un solo dueño para que
//! las pasadas no repitan los descriptores de wgpu.

use crate::sombreadores::Modulo;

/// Formato de la escena y del resplandor: flotante, para acumular luz que se suma sin saturar.
pub const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Bytes por píxel de [`HDR`] (cuenta de memoria).
pub const BYTES_HDR: u64 = 8;

/// Mezcla aditiva: la luz de las fibras y los anillos se suma.
pub const ADITIVA: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Premultiplicada: destino = rgb + destino * (1 - alfa). Con alfa 0 equivale a sumar (halos);
/// con alfa > 0 el cuerpo tapa en parte lo de debajo.
pub const PREMULTIPLICADA: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Compila un módulo de sombreado con su fuente completa (prólogo de ajustes incluido).
pub fn modulo(dev: &wgpu::Device, m: Modulo) -> wgpu::ShaderModule {
    dev.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(m.nombre()),
        source: wgpu::ShaderSource::Wgsl(m.fuente().into()),
    })
}

/// Lo que distingue una tubería de otra.
pub struct Tuberia<'a> {
    /// Etiqueta para depurar.
    pub etiqueta: &'a str,
    /// Disposición de grupos de enlace.
    pub disposicion: &'a wgpu::PipelineLayout,
    /// Módulo de sombreado.
    pub modulo: &'a wgpu::ShaderModule,
    /// Punto de entrada del vértice.
    pub vs: &'a str,
    /// Punto de entrada del fragmento.
    pub fs: &'a str,
    /// Lista o cinta de triángulos.
    pub topologia: wgpu::PrimitiveTopology,
    /// Mezcla, o ninguna (sustituye).
    pub mezcla: Option<wgpu::BlendState>,
    /// Formato del objetivo.
    pub formato: wgpu::TextureFormat,
    /// Constantes sobrescribibles del vértice (p. ej. los segmentos de la fibra).
    pub constantes: &'a [(&'a str, f64)],
}

/// Crea la tubería. Sin búferes de vértices: todo se lee de búferes de almacenamiento por índice.
pub fn crear(dev: &wgpu::Device, t: &Tuberia<'_>) -> wgpu::RenderPipeline {
    dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(t.etiqueta),
        layout: Some(t.disposicion),
        vertex: wgpu::VertexState {
            module: t.modulo,
            entry_point: Some(t.vs),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: t.constantes,
                ..Default::default()
            },
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: t.modulo,
            entry_point: Some(t.fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: t.formato,
                blend: t.mezcla,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology: t.topologia,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Abre una pasada que limpia `vista` a negro (la luz parte de cero; el fondo lo pone la pasada
/// de tonos).
pub fn pasada<'e>(
    enc: &'e mut wgpu::CommandEncoder,
    etiqueta: &str,
    vista: &wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    enc.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(etiqueta),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: vista,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}
