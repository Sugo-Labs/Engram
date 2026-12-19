//! Lo que toca la GPU (solo wasm): reúne dispositivo, recursos, objetivos y las tres pasadas, y
//! pinta un fotograma en un solo codificador y un solo envío.
//!
//! Pasadas por fotograma:
//!  1. ESCENA  fibras, cuerpos y anillos en el objetivo de alto rango (ver [`pasada_escena`]).
//!  2. BLOOM   desenfoque de la escena a resolución reducida.
//!  3. TONOS   escena + resplandor comprimidos, fondo y viñeta, al lienzo.

mod disposiciones;
mod dispositivo;
mod objetivos;
mod pasada_bloom;
mod pasada_escena;
mod pasada_tonos;
mod recursos;
mod tuberia;

use crate::colores::UniformePaleta;
use crate::error::Resultado;
use crate::escena::{Clase, Mascara, NodoGpu, ParGpu, Senalado};
use crate::sombreadores::Modulo;
use crate::vista::{Lienzo, UniformeVista};

use disposiciones::Disposiciones;
use dispositivo::Dispositivo;
use objetivos::Objetivos;
use pasada_bloom::PasadaBloom;
use pasada_escena::PasadaEscena;
use pasada_tonos::PasadaTonos;
use recursos::Recursos;

/// Memoria de GPU que crea el pintor, por su tamaño de creación.
#[derive(Clone, Copy, Debug)]
pub struct Memoria {
    /// Búferes (uniformes, nodos, estado, pares, resaltado, anillos).
    pub bufers: u64,
    /// Objetivos intermedios (escena y resplandor).
    pub texturas: u64,
    /// Lienzo (lo gestiona el navegador; 4 bytes por píxel por cada imagen de la cadena).
    pub lienzo_por_imagen: u64,
}

/// El pintor del lado de la GPU.
pub struct Gpu {
    disp: Dispositivo,
    disposiciones: Disposiciones,
    recursos: Recursos,
    objetivos: Objetivos,
    escena: PasadaEscena,
    bloom: PasadaBloom,
    tonos: PasadaTonos,
    lienzo: Lienzo,
    /// Fotogramas saltados porque el navegador no dio la textura del lienzo (contador visible).
    omitidos: u32,
    /// Llamadas de dibujo del último fotograma.
    llamadas: u32,
}

impl Gpu {
    /// Crea todo lo de GPU para el lienzo.
    ///
    /// # Errors
    /// Los de [`Dispositivo::crear`].
    pub async fn crear(
        canvas: web_sys::HtmlCanvasElement,
        ancho_px: u32,
        alto_px: u32,
        dpr: f32,
    ) -> Resultado<Self> {
        let (disp, lienzo) = Dispositivo::crear(canvas, ancho_px, alto_px, dpr).await?;
        let dev = &disp.dev;
        let disposiciones = Disposiciones::crear(dev);
        let recursos = Recursos::crear(dev, &disposiciones);
        let objetivos = Objetivos::crear(dev, &disposiciones, &lienzo);
        let escena = PasadaEscena::crear(dev, &disposiciones);
        let post = tuberia::modulo(dev, Modulo::Post);
        let bloom = PasadaBloom::crear(dev, &disposiciones, &post);
        let tonos = PasadaTonos::crear(dev, &disposiciones, &post, disp.formato());
        Ok(Self {
            disp,
            disposiciones,
            recursos,
            objetivos,
            escena,
            bloom,
            tonos,
            lienzo,
            omitidos: 0,
            llamadas: 0,
        })
    }

    /// Lado máximo de textura del dispositivo.
    pub fn lado_max(&self) -> u32 {
        self.disp.lado_max()
    }

    /// Lienzo vigente.
    pub fn lienzo(&self) -> &Lienzo {
        &self.lienzo
    }

    /// Ajusta superficie y objetivos a un lienzo nuevo (si cambia algo).
    pub fn redimensionar(&mut self, lienzo: Lienzo) {
        if lienzo == self.lienzo {
            return;
        }
        let px_cambia = lienzo.px() != self.lienzo.px();
        self.lienzo = lienzo;
        if px_cambia {
            self.disp.configurar(&self.lienzo);
        }
        // Con la misma superficie, otra densidad cambia el tamaño CSS y con él el del resplandor.
        let nuevos = Objetivos::crear(&self.disp.dev, &self.disposiciones, &self.lienzo);
        std::mem::replace(&mut self.objetivos, nuevos).destruir();
    }

    /// Sube los colores.
    pub fn subir_paleta(&self, u: &UniformePaleta) {
        self.recursos.subir_paleta(&self.disp.cola, u);
    }

    /// Sube nodos y estado (y vacía lo que dependía de los índices anteriores: pares y señalado).
    pub fn subir_nodos(&mut self, nodos: &[NodoGpu], estado: &[u32]) {
        let (dev, cola) = (&self.disp.dev, &self.disp.cola);
        self.recursos
            .subir_nodos(dev, cola, &self.disposiciones, nodos, estado);
        for c in Clase::TODAS {
            self.recursos
                .subir_pares(dev, cola, &self.disposiciones, c, &[]);
        }
        self.recursos
            .subir_senalado(dev, cola, &self.disposiciones, None);
    }

    /// Sube solo el estado de luz y color.
    pub fn subir_estado(&self, estado: &[u32]) {
        self.recursos.subir_estado(&self.disp.cola, estado);
    }

    /// Sube los pares de una clase.
    pub fn subir_pares(&mut self, clase: Clase, pares: &[ParGpu]) {
        self.recursos.subir_pares(
            &self.disp.dev,
            &self.disp.cola,
            &self.disposiciones,
            clase,
            pares,
        );
    }

    /// Sube las líneas y anillos del punto señalado (`None`: ninguno).
    pub fn subir_senalado(&mut self, s: Option<&Senalado>) {
        self.recursos
            .subir_senalado(&self.disp.dev, &self.disp.cola, &self.disposiciones, s);
    }

    /// Pinta un fotograma. `Ok(false)` si el navegador no dio la textura del lienzo y se saltó
    /// (queda contado en [`Gpu::omitidos`]).
    ///
    /// # Errors
    /// [`crate::error::ErrorPintor::DispositivoPerdido`] o
    /// [`crate::error::ErrorPintor::SuperficiePerdida`].
    pub fn pintar(&mut self, vista: &UniformeVista, mascara: Mascara) -> Resultado<bool> {
        let Some(textura) = self.disp.textura_actual()? else {
            self.omitidos = self.omitidos.saturating_add(1);
            return Ok(false);
        };
        self.recursos.subir_vista(&self.disp.cola, vista);
        let destino = textura.texture.create_view(&Default::default());
        let mut enc = self
            .disp
            .dev
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("fotograma"),
            });
        self.llamadas =
            self.escena
                .codificar(&mut enc, self.objetivos.escena(), &self.recursos, mascara)
                + 2;
        self.bloom
            .codificar(&mut enc, &self.objetivos, &self.recursos);
        self.tonos
            .codificar(&mut enc, &destino, &self.objetivos, &self.recursos);
        self.disp.cola.submit([enc.finish()]);
        self.disp.cola.present(textura);
        Ok(true)
    }

    /// Promesa que se resuelve cuando la GPU acaba lo enviado (para medir y para la vigilancia
    /// de adaptadores lentos de JS).
    ///
    /// # Errors
    /// Ver [`Dispositivo::esperar`].
    pub fn esperar(&self) -> Resultado<js_sys::Promise> {
        self.disp.esperar()
    }

    /// Promesa de pérdida del dispositivo (`GPUDevice.lost`).
    ///
    /// # Errors
    /// Ver [`Dispositivo::perdida`].
    pub fn perdida(&self) -> Resultado<js_sys::Promise> {
        self.disp.perdida()
    }

    /// Fotogramas saltados.
    pub fn omitidos(&self) -> u32 {
        self.omitidos
    }

    /// Llamadas de dibujo del último fotograma.
    pub fn llamadas(&self) -> u32 {
        self.llamadas
    }

    /// Errores de GPU no capturados.
    pub fn errores(&self) -> u32 {
        self.disp.errores()
    }

    /// Descripción del adaptador.
    pub fn adaptador(&self) -> &str {
        self.disp.adaptador()
    }

    /// Memoria de GPU creada por el pintor.
    pub fn memoria(&self) -> Memoria {
        let (w, h) = self.lienzo.px();
        Memoria {
            bufers: self.recursos.bytes(),
            texturas: self.objetivos.bytes(),
            lienzo_por_imagen: u64::from(w) * u64::from(h) * 4,
        }
    }

    /// Libera búferes, texturas y dispositivo.
    pub fn liberar(self) {
        self.recursos.destruir();
        self.objetivos.destruir();
        self.disp.destruir();
    }
}
