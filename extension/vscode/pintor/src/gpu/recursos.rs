//! Dueño de los búferes de GPU de la escena y de sus grupos de enlace: uniformes, nodos, estado
//! de luz y color, pares por clase, líneas resaltadas e índices de anillo.
//!
//! En WebGPU soltar un búfer no libera su memoria (wgpu no llama a `destroy` en `Drop`): queda a
//! merced del recolector de JS. Por eso todo búfer sustituido se destruye a mano en el acto, y
//! [`Recursos::destruir`] libera todo al cerrar.

use crate::colores::UniformePaleta;
use crate::escena::{Clase, NodoGpu, ParGpu, Senalado};
use crate::vista::UniformeVista;

use super::disposiciones::Disposiciones;

/// Tamaño mínimo de un almacén: WebGPU no admite enlazar un búfer vacío.
const MINIMO: u64 = 16;

/// Capacidad inicial de los almacenes que crecen (resaltado, anillos).
const CAPACIDAD_INICIAL: u64 = 1024;

/// Cómo cambia de tamaño un almacén cuando no cabe lo nuevo.
#[derive(Clone, Copy)]
enum Crecimiento {
    /// Al tamaño justo (pares: se cargan pocas veces y pueden ser grandes).
    Exacto,
    /// Al doble, sin encoger (resaltado: cambia con cada movimiento del cursor).
    Doblando,
}

fn almacen(dev: &wgpu::Device, etiqueta: &str, bytes: u64) -> wgpu::Buffer {
    dev.create_buffer(&wgpu::BufferDescriptor {
        label: Some(etiqueta),
        size: bytes.max(MINIMO),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn uniforme(dev: &wgpu::Device, etiqueta: &str, bytes: usize) -> wgpu::Buffer {
    dev.create_buffer(&wgpu::BufferDescriptor {
        label: Some(etiqueta),
        size: bytes as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Un almacén con su grupo de enlace (grupo 1) y cuántos registros válidos lleva.
pub struct Lote {
    etiqueta: &'static str,
    crecimiento: Crecimiento,
    bufer: wgpu::Buffer,
    grupo: wgpu::BindGroup,
    cuenta: u32,
}

impl Lote {
    fn crear(
        dev: &wgpu::Device,
        disp: &Disposiciones,
        etiqueta: &'static str,
        crecimiento: Crecimiento,
    ) -> Self {
        let bufer = almacen(dev, etiqueta, CAPACIDAD_INICIAL);
        let grupo = grupo_almacen(dev, disp, etiqueta, &bufer);
        Self {
            etiqueta,
            crecimiento,
            bufer,
            grupo,
            cuenta: 0,
        }
    }

    /// Sube `datos` (`cuenta` registros), cambiando de búfer si no caben o, en exacto, si sobra.
    fn subir(
        &mut self,
        dev: &wgpu::Device,
        cola: &wgpu::Queue,
        disp: &Disposiciones,
        datos: &[u8],
        cuenta: u32,
    ) {
        let bytes = datos.len() as u64;
        let capacidad = self.bufer.size();
        let nueva = match self.crecimiento {
            Crecimiento::Exacto if bytes.max(MINIMO) != capacidad => Some(bytes),
            Crecimiento::Doblando if bytes > capacidad => Some(bytes.next_power_of_two()),
            _ => None,
        };
        if let Some(tam) = nueva {
            let bufer = almacen(dev, self.etiqueta, tam);
            self.grupo = grupo_almacen(dev, disp, self.etiqueta, &bufer);
            std::mem::replace(&mut self.bufer, bufer).destroy();
        }
        if !datos.is_empty() {
            cola.write_buffer(&self.bufer, 0, datos);
        }
        self.cuenta = cuenta;
    }

    /// Registros válidos.
    pub fn cuenta(&self) -> u32 {
        self.cuenta
    }

    /// Grupo de enlace 1 de este almacén.
    pub fn grupo(&self) -> &wgpu::BindGroup {
        &self.grupo
    }
}

fn grupo_almacen(
    dev: &wgpu::Device,
    disp: &Disposiciones,
    etiqueta: &str,
    bufer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(etiqueta),
        layout: &disp.almacen,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: bufer.as_entire_binding(),
        }],
    })
}

/// Todos los búferes de la escena.
pub struct Recursos {
    vista: wgpu::Buffer,
    paleta: wgpu::Buffer,
    nodos: wgpu::Buffer,
    estado: wgpu::Buffer,
    grupo0: wgpu::BindGroup,
    num_nodos: u32,
    pares: [Lote; 4],
    resaltado: Lote,
    anillos: Lote,
}

impl Recursos {
    /// Crea los uniformes y almacenes vacíos.
    pub fn crear(dev: &wgpu::Device, disp: &Disposiciones) -> Self {
        let vista = uniforme(dev, "vista", size_of::<UniformeVista>());
        let paleta = uniforme(dev, "paleta", size_of::<UniformePaleta>());
        let nodos = almacen(dev, "nodos", MINIMO);
        let estado = almacen(dev, "estado", MINIMO);
        let grupo0 = grupo0(dev, disp, &vista, &paleta, &nodos, &estado);
        let lote = |e| Lote::crear(dev, disp, e, Crecimiento::Exacto);
        Self {
            vista,
            paleta,
            nodos,
            estado,
            grupo0,
            num_nodos: 0,
            pares: [
                lote("parecido"),
                lote("hermanas"),
                lote("juntas"),
                lote("entidad"),
            ],
            resaltado: Lote::crear(dev, disp, "resaltado", Crecimiento::Doblando),
            anillos: Lote::crear(dev, disp, "anillos", Crecimiento::Doblando),
        }
    }

    /// Uniforme de vista del fotograma.
    pub fn subir_vista(&self, cola: &wgpu::Queue, u: &UniformeVista) {
        cola.write_buffer(&self.vista, 0, bytemuck::bytes_of(u));
    }

    /// Colores.
    pub fn subir_paleta(&self, cola: &wgpu::Queue, u: &UniformePaleta) {
        cola.write_buffer(&self.paleta, 0, bytemuck::bytes_of(u));
    }

    /// Nodos y su estado: búferes nuevos a la medida, y grupo 0 nuevo que los enlaza.
    pub fn subir_nodos(
        &mut self,
        dev: &wgpu::Device,
        cola: &wgpu::Queue,
        disp: &Disposiciones,
        nodos: &[NodoGpu],
        estado: &[u32],
    ) {
        let datos_n: &[u8] = bytemuck::cast_slice(nodos);
        let datos_e: &[u8] = bytemuck::cast_slice(estado);
        let n = almacen(dev, "nodos", datos_n.len() as u64);
        let e = almacen(dev, "estado", datos_e.len() as u64);
        if !datos_n.is_empty() {
            cola.write_buffer(&n, 0, datos_n);
            cola.write_buffer(&e, 0, datos_e);
        }
        self.grupo0 = grupo0(dev, disp, &self.vista, &self.paleta, &n, &e);
        std::mem::replace(&mut self.nodos, n).destroy();
        std::mem::replace(&mut self.estado, e).destroy();
        self.num_nodos = nodos.len() as u32;
    }

    /// Solo luces y colores: reescribe el búfer de estado, que ya tiene la medida (la escena
    /// garantiza un estado por nodo).
    pub fn subir_estado(&self, cola: &wgpu::Queue, estado: &[u32]) {
        if !estado.is_empty() {
            cola.write_buffer(&self.estado, 0, bytemuck::cast_slice(estado));
        }
    }

    /// Pares de una clase.
    pub fn subir_pares(
        &mut self,
        dev: &wgpu::Device,
        cola: &wgpu::Queue,
        disp: &Disposiciones,
        clase: Clase,
        pares: &[ParGpu],
    ) {
        if let Some(lote) = self.pares.get_mut(clase.codigo() as usize) {
            lote.subir(
                dev,
                cola,
                disp,
                bytemuck::cast_slice(pares),
                pares.len() as u32,
            );
        }
    }

    /// Líneas y anillos del punto señalado; `None` los vacía.
    pub fn subir_senalado(
        &mut self,
        dev: &wgpu::Device,
        cola: &wgpu::Queue,
        disp: &Disposiciones,
        s: Option<&Senalado>,
    ) {
        let (pares, nodos): (&[ParGpu], &[u32]) = s.map_or((&[], &[]), |s| (&s.pares, &s.nodos));
        self.resaltado.subir(
            dev,
            cola,
            disp,
            bytemuck::cast_slice(pares),
            pares.len() as u32,
        );
        self.anillos.subir(
            dev,
            cola,
            disp,
            bytemuck::cast_slice(nodos),
            nodos.len() as u32,
        );
    }

    /// Grupo 0.
    pub fn grupo0(&self) -> &wgpu::BindGroup {
        &self.grupo0
    }

    /// Nodos subidos.
    pub fn num_nodos(&self) -> u32 {
        self.num_nodos
    }

    /// Lote de pares de una clase.
    pub fn pares(&self, clase: Clase) -> Option<&Lote> {
        self.pares.get(clase.codigo() as usize)
    }

    /// Lote de líneas resaltadas.
    pub fn resaltado(&self) -> &Lote {
        &self.resaltado
    }

    /// Lote de índices de anillo.
    pub fn anillos(&self) -> &Lote {
        &self.anillos
    }

    fn bufers(&self) -> impl Iterator<Item = &wgpu::Buffer> {
        [&self.vista, &self.paleta, &self.nodos, &self.estado]
            .into_iter()
            .chain(
                self.pares
                    .iter()
                    .chain([&self.resaltado, &self.anillos])
                    .map(|l| &l.bufer),
            )
    }

    /// Bytes de GPU de todos los búferes (por su tamaño de creación).
    pub fn bytes(&self) -> u64 {
        self.bufers().map(wgpu::Buffer::size).sum()
    }

    /// Libera todos los búferes.
    pub fn destruir(&self) {
        self.bufers().for_each(wgpu::Buffer::destroy);
    }
}

fn grupo0(
    dev: &wgpu::Device,
    disp: &Disposiciones,
    vista: &wgpu::Buffer,
    paleta: &wgpu::Buffer,
    nodos: &wgpu::Buffer,
    estado: &wgpu::Buffer,
) -> wgpu::BindGroup {
    fn e(binding: u32, b: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
        wgpu::BindGroupEntry {
            binding,
            resource: b.as_entire_binding(),
        }
    }
    dev.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("grupo0"),
        layout: &disp.grupo0,
        entries: &[e(0, vista), e(1, paleta), e(2, nodos), e(3, estado)],
    })
}
