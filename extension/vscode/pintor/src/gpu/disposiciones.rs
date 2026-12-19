//! Dueño de las disposiciones de grupos de enlace y de tubería: el contrato entre los búferes y
//! texturas (recursos, objetivos) y los sombreadores (`@group`/`@binding` de los `.wgsl`).
//!
//! - Grupo 0, común a todo: uniformes `Vista` y `Paleta`; almacenes `nodos` y `estado`.
//! - Grupo 1 de las fibras y los anillos: un almacén (pares de una clase, líneas resaltadas o
//!   índices de anillo).
//! - Grupo 1 de las pasadas de pantalla: dos texturas y un muestreador.
//!
//! WebGPU exige tener puesto CADA grupo de la disposición de una tubería al dibujar; por eso los
//! cuerpos, que no usan grupo 1, tienen su propia disposición con solo el grupo 0.

/// Disposiciones creadas una vez por dispositivo.
pub struct Disposiciones {
    /// Grupo 0.
    pub grupo0: wgpu::BindGroupLayout,
    /// Grupo 1 de fibras y anillos: un almacén de solo lectura.
    pub almacen: wgpu::BindGroupLayout,
    /// Grupo 1 de las pasadas de pantalla: textura A, textura B, muestreador.
    pub texturas: wgpu::BindGroupLayout,
    /// Tubería con solo el grupo 0 (cuerpos).
    pub solo_comun: wgpu::PipelineLayout,
    /// Tubería con grupo 0 y un almacén (fibras, anillos).
    pub con_almacen: wgpu::PipelineLayout,
    /// Tubería con grupo 0 y texturas (resplandor, tonos).
    pub con_texturas: wgpu::PipelineLayout,
}

fn entrada(
    binding: u32,
    visibility: wgpu::ShaderStages,
    ty: wgpu::BindingType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty,
        count: None,
    }
}

fn uniforme() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn almacen() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only: true },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn textura() -> wgpu::BindingType {
    wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    }
}

impl Disposiciones {
    /// Crea todas.
    pub fn crear(dev: &wgpu::Device) -> Self {
        use wgpu::ShaderStages as S;
        let grupo0 = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grupo0"),
            entries: &[
                entrada(0, S::VERTEX_FRAGMENT, uniforme()),
                entrada(1, S::VERTEX_FRAGMENT, uniforme()),
                entrada(2, S::VERTEX, almacen()),
                entrada(3, S::VERTEX, almacen()),
            ],
        });
        let almacen_g = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("almacen"),
            entries: &[entrada(0, S::VERTEX, almacen())],
        });
        let texturas = dev.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("texturas"),
            entries: &[
                entrada(0, S::FRAGMENT, textura()),
                entrada(1, S::FRAGMENT, textura()),
                entrada(
                    2,
                    S::FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let tuberia = |etiqueta: &str, grupos: &[Option<&wgpu::BindGroupLayout>]| {
            dev.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(etiqueta),
                bind_group_layouts: grupos,
                immediate_size: 0,
            })
        };
        let solo_comun = tuberia("solo_comun", &[Some(&grupo0)]);
        let con_almacen = tuberia("con_almacen", &[Some(&grupo0), Some(&almacen_g)]);
        let con_texturas = tuberia("con_texturas", &[Some(&grupo0), Some(&texturas)]);
        Self {
            grupo0,
            almacen: almacen_g,
            texturas,
            solo_comun,
            con_almacen,
            con_texturas,
        }
    }
}
