//! Dueño del dispositivo de GPU y de la superficie del lienzo: creación (con los errores tipados
//! que usa JS para caer al pintor 2D), configuración al redimensionar, textura de cada
//! fotograma, pérdida del dispositivo y errores no capturados.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use wasm_bindgen::JsCast;

use crate::error::{ErrorPintor, Resultado};
use crate::vista::Lienzo;

/// Dispositivo, cola y superficie configurada.
pub struct Dispositivo {
    /// Dispositivo de wgpu.
    pub dev: wgpu::Device,
    /// Cola de envío.
    pub cola: wgpu::Queue,
    superficie: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    adaptador: String,
    /// Errores de validación de la GPU no capturados (nada falla en silencio, regla B.4).
    errores: Arc<AtomicU32>,
    /// Se pone al perderse el dispositivo; desde entonces `pintar` falla con `DispositivoPerdido`.
    perdido: Arc<AtomicBool>,
}

/// Si el navegador expone `navigator.gpu`. Sin él, wgpu no tiene contra qué crear nada.
fn hay_webgpu() -> bool {
    let global = js_sys::global();
    js_sys::Reflect::get(&global, &"navigator".into())
        .and_then(|n| js_sys::Reflect::get(&n, &"gpu".into()))
        .is_ok_and(|g| !g.is_undefined() && !g.is_null())
}

impl Dispositivo {
    /// Crea instancia (solo WebGPU), superficie sobre el lienzo, adaptador y dispositivo, y
    /// configura la superficie para `lienzo`. El tamaño se valida contra el límite real del
    /// dispositivo: por eso llega en bruto.
    ///
    /// # Errors
    /// [`ErrorPintor::SinWebGpu`], [`ErrorPintor::SinAdaptador`], [`ErrorPintor::SinDispositivo`]
    /// o [`ErrorPintor::Superficie`] según el paso que falle; los errores de [`Lienzo::nuevo`].
    pub async fn crear(
        canvas: web_sys::HtmlCanvasElement,
        ancho_px: u32,
        alto_px: u32,
        dpr: f32,
    ) -> Resultado<(Self, Lienzo)> {
        if !hay_webgpu() {
            return Err(ErrorPintor::SinWebGpu);
        }
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::BROWSER_WEBGPU;
        let instancia = wgpu::Instance::new(desc);
        let superficie = instancia
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas))
            .map_err(|e| ErrorPintor::Superficie(e.to_string()))?;
        let adaptador = instancia
            .request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&superficie),
                ..Default::default()
            })
            .await
            .map_err(|e| ErrorPintor::SinAdaptador(e.to_string()))?;
        let (dev, cola) = adaptador
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("engram-pintor"),
                required_limits: wgpu::Limits::default().using_resolution(adaptador.limits()),
                ..Default::default()
            })
            .await
            .map_err(|e| ErrorPintor::SinDispositivo(e.to_string()))?;

        let errores = Arc::new(AtomicU32::new(0));
        let contador = Arc::clone(&errores);
        dev.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            contador.fetch_add(1, Ordering::Relaxed);
            web_sys::console::warn_1(
                &format!("engram-pintor: error de GPU no capturado: {e}").into(),
            );
        }));
        let perdido = Arc::new(AtomicBool::new(false));
        let marca = Arc::clone(&perdido);
        dev.set_device_lost_callback(move |razon, mensaje| {
            marca.store(true, Ordering::Relaxed);
            web_sys::console::warn_1(
                &format!("engram-pintor: dispositivo perdido ({razon:?}): {mensaje}").into(),
            );
        });

        let lienzo = Lienzo::nuevo(
            ancho_px,
            alto_px,
            dpr,
            dev.limits().max_texture_dimension_2d,
        )?;
        let (w, h) = lienzo.px();
        // Formato sin sRGB: el color del aspecto es «visual» (sin gamma); una conversión a sRGB al
        // escribir aclararía los oscuros y el fondo dejaría de ser el que manda JS.
        let capacidades = superficie.get_capabilities(&adaptador);
        let formato = capacidades
            .formats
            .iter()
            .copied()
            .find(|f| {
                matches!(
                    f,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
                )
            })
            .ok_or_else(|| {
                ErrorPintor::Superficie(format!(
                    "sin formato de 8 bits sin sRGB entre {:?}",
                    capacidades.formats
                ))
            })?;
        let mut config = superficie
            .get_default_config(&adaptador, w, h)
            .ok_or_else(|| {
                ErrorPintor::Superficie("el adaptador no admite esta superficie".into())
            })?;
        config.format = formato;
        config.present_mode = wgpu::PresentMode::Fifo;
        superficie.configure(&dev, &config);
        // En el navegador el nombre suele llegar vacío (privacidad); entonces queda solo el backend.
        let info = adaptador.get_info();
        let nombre = if info.name.is_empty() {
            format!("{:?}", info.backend)
        } else {
            format!("{} ({:?})", info.name, info.backend)
        };
        Ok((
            Self {
                dev,
                cola,
                superficie,
                config,
                adaptador: nombre,
                errores,
                perdido,
            },
            lienzo,
        ))
    }

    /// Lado máximo de textura 2D del dispositivo (tope del lienzo).
    pub fn lado_max(&self) -> u32 {
        self.dev.limits().max_texture_dimension_2d
    }

    /// Formato del lienzo.
    pub fn formato(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Reconfigura la superficie al tamaño del lienzo. wgpu fija además `canvas.width/height`.
    pub fn configurar(&mut self, lienzo: &Lienzo) {
        (self.config.width, self.config.height) = lienzo.px();
        self.superficie.configure(&self.dev, &self.config);
    }

    /// Textura del lienzo para este fotograma, o `None` si hay que saltarlo (el navegador no la
    /// da ahora; el siguiente fotograma vuelve a intentarlo).
    ///
    /// # Errors
    /// [`ErrorPintor::DispositivoPerdido`] o [`ErrorPintor::SuperficiePerdida`].
    pub fn textura_actual(&mut self) -> Resultado<Option<wgpu::SurfaceTexture>> {
        if self.perdido() {
            return Err(ErrorPintor::DispositivoPerdido);
        }
        match self.superficie.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => Ok(Some(t)),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                // Cambió algo de la superficie por debajo: se reconfigura y se pinta en el siguiente.
                self.superficie.configure(&self.dev, &self.config);
                Ok(None)
            }
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Validation => {
                Err(ErrorPintor::SuperficiePerdida)
            }
        }
    }

    /// Si el dispositivo se ha perdido.
    pub fn perdido(&self) -> bool {
        self.perdido.load(Ordering::Relaxed)
    }

    /// Errores de GPU no capturados desde la creación.
    pub fn errores(&self) -> u32 {
        self.errores.load(Ordering::Relaxed)
    }

    /// Descripción del adaptador (fabricante, nombre, backend).
    pub fn adaptador(&self) -> &str {
        &self.adaptador
    }

    /// Promesa que se resuelve cuando la GPU termina todo lo enviado hasta ahora.
    ///
    /// # Errors
    /// [`ErrorPintor::DispositivoPerdido`] si la cola no es de WebGPU (no ocurre en esta compilación).
    pub fn esperar(&self) -> Resultado<js_sys::Promise> {
        let cola = self
            .cola
            .as_webgpu()
            .ok_or(ErrorPintor::DispositivoPerdido)?;
        Ok(cola.on_submitted_work_done().unchecked_into())
    }

    /// La promesa `GPUDevice.lost`: se resuelve (con `reason` y `message`) si se pierde el dispositivo.
    ///
    /// # Errors
    /// [`ErrorPintor::DispositivoPerdido`] si el dispositivo no es de WebGPU (no ocurre en esta compilación).
    pub fn perdida(&self) -> Resultado<js_sys::Promise> {
        let dev = self
            .dev
            .as_webgpu()
            .ok_or(ErrorPintor::DispositivoPerdido)?;
        Ok(dev.lost().unchecked_into())
    }

    /// Destruye el dispositivo: libera todo lo que quede en la GPU. La promesa de pérdida se
    /// resuelve con `reason = "destroyed"`.
    pub fn destruir(&self) {
        self.dev.destroy();
    }
}
