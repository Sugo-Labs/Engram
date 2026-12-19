//! Puerta de wasm: la API que usa la vista (JS). ESTE COMENTARIO ES EL CONTRATO con la fase de
//! integración (`vista/pintor.js`).
//!
//! # Uso
//! ```js
//! import iniciar, { Pintor } from './pintor/engram_pintor.js';
//! await iniciar({ module_or_path: urlDelWasm });
//! let p;
//! try { p = await Pintor.crear(canvas, anchoPx, altoPx, devicePixelRatio); }
//! catch (e) { /* e.name: SinWebGpu | SinAdaptador | SinDispositivo | Superficie -> pintor 2D, e.message a la vista */ }
//! p.perdida().then((info) => { /* info.reason, info.message -> pasar al 2D sin recargar */ });
//! p.fijarColores(clases12, fondo3, neutro3, coloresDeNodo3k);
//! p.cargarNodos(ids, xs, ys, zs, importancias, luces, indicesDeColor);
//! p.cargarPares(0, a, b, pesos); p.cargarPares(1, ...); p.cargarPares(2, ...);
//! p.fijarClases(0b0111);
//! p.fijarCamara(proy.m, proy.dist, proy.radio);   // la de vista/camara.js, ya calculada
//! p.pintar(segundos);                       // un fotograma; true si se pintó
//! // más tarde: p.cargarPares(3, ...) (entidad), p.actualizarLuces(...), p.fijarSenalado(i), ...
//! p.liberar();
//! ```
//!
//! # Reglas del contrato
//! - **Quién decide qué.** El pintor solo pinta. Posiciones, niveles de luz (`luces.js`), índice
//!   de color de cada nodo y colores (`estilo.js`), la cámara (`camara.js`: matriz vista-proyección,
//!   distancia y radio de la escena), qué hay bajo el cursor (`geometria.js`) y qué clases pinta la
//!   leyenda llegan de JS ya decididos.
//! - **Unidades.** Coordenadas del mapa en 3D tal cual; la matriz lleva un punto del mapa a clip
//!   (columnas, `w` = profundidad de vista) para un lienzo del tamaño CSS vigente; tamaño del lienzo
//!   en px de dispositivo más la densidad. El pintor fija `canvas.width/height` (px de dispositivo);
//!   JS solo pone el tamaño CSS del elemento.
//! - **Colores.** RGB 0..1 sin gamma (componentes CSS / 255), en arreglos planos.
//! - **Clases.** Código 0 parecido, 1 hermanas, 2 juntas, 3 entidad (el orden de
//!   `estilo.CLASES`); la máscara de `fijarClases` lleva el bit `1 << código`.
//! - **Arreglos tipados.** Lo que llega por arreglo se copia al cruzar (wasm-bindgen admite
//!   cualquier arreglo con `length`, se convierte al tipo del argumento).
//! - **Errores.** Toda llamada que falla lanza un `Error` con `name` = código estable (ver
//!   `ErrorPintor::codigo`) y `message` en español. Un dato malo no toca lo ya cargado.
//!   Cualquier otra excepción (trampa del módulo) también es motivo para caer al 2D.
//! - **Determinismo.** Mismo estado y mismo `segundos`, mismo dibujo (criterio 39): comba,
//!   contorno y fase salen de los ids de los Sparks. El reloj lo pone JS.
//! - **Topes.** 20.000 nodos y 400.000 pares sumando las cuatro clases (los del motor).

use wasm_bindgen::prelude::*;

use crate::colores::Paleta;
use crate::error::ErrorPintor;
use crate::escena::{Clase, Escena, LucesJs, Mascara, NodosJs, TOPE_NODOS, TOPE_PARES};
use crate::gpu::Gpu;
use crate::vista::{self, Camara, Lienzo};

impl From<ErrorPintor> for JsValue {
    fn from(e: ErrorPintor) -> Self {
        let error = js_sys::Error::new(&e.to_string());
        error.set_name(e.codigo());
        error.into()
    }
}

/// Resultado de la puerta: el error viaja a JS como `Error` con `name` = código.
type R<T> = Result<T, JsValue>;

/// Pintor con GPU de un lienzo. Se crea con [`Pintor::crear`] y se libera con [`Pintor::liberar`].
#[wasm_bindgen]
pub struct Pintor {
    gpu: Gpu,
    escena: Escena,
    paleta: Option<Paleta>,
    camara: Camara,
    mascara: Mascara,
    senalado: Option<u32>,
}

#[wasm_bindgen]
impl Pintor {
    /// Crea el pintor sobre un `<canvas>` (asíncrono). `anchoPx` y `altoPx` en píxeles de
    /// dispositivo; `dpr`, la densidad (`devicePixelRatio`).
    ///
    /// # Errors
    /// `SinWebGpu`, `SinAdaptador`, `SinDispositivo`, `Superficie` (todos: pintar con el 2D),
    /// `TopeSuperado` o `DatoInvalido` (tamaño o densidad imposibles).
    pub async fn crear(
        canvas: web_sys::HtmlCanvasElement,
        ancho_px: u32,
        alto_px: u32,
        dpr: f32,
    ) -> R<Pintor> {
        let gpu = Gpu::crear(canvas, ancho_px, alto_px, dpr).await?;
        Ok(Pintor {
            gpu,
            escena: Escena::default(),
            paleta: None,
            camara: Camara::default(),
            mascara: Mascara::FUERTES,
            senalado: None,
        })
    }

    /// Cambia el tamaño del lienzo (px de dispositivo) y la densidad.
    ///
    /// # Errors
    /// `TopeSuperado` (lado 0 o mayor que el máximo del dispositivo) o `DatoInvalido` (densidad).
    pub fn redimensionar(&mut self, ancho_px: u32, alto_px: u32, dpr: f32) -> R<()> {
        let lienzo = Lienzo::nuevo(ancho_px, alto_px, dpr, self.gpu.lado_max())?;
        self.gpu.redimensionar(lienzo);
        Ok(())
    }

    /// Fija los colores (al crear y cada vez que cambia el tema): `clases` 4 colores (12
    /// números) en orden de código, `fondo` y `neutro` 1 color, `colores` de 1 a 16 colores de
    /// nodo (el índice de color de cada nodo apunta aquí).
    ///
    /// # Errors
    /// `DatoInvalido` si una longitud o un componente no vale, o si hay nodos cargados con un
    /// índice de color que la paleta nueva no cubre.
    #[wasm_bindgen(js_name = fijarColores)]
    pub fn fijar_colores(
        &mut self,
        clases: &[f32],
        fondo: &[f32],
        neutro: &[f32],
        colores: &[f32],
    ) -> R<()> {
        let paleta = Paleta::nueva(clases, fondo, neutro, colores)?;
        self.escena.admite_paleta(paleta.num_colores())?;
        self.gpu.subir_paleta(paleta.uniforme());
        self.paleta = Some(paleta);
        Ok(())
    }

    /// Carga los nodos (un elemento por nodo en cada arreglo): `ids` (id del Spark, semilla del
    /// aspecto), `xs`, `ys` y `zs` (posición), `importancias` (0..1), `luces` (1, 2 o 3) y
    /// `indicesColor` (posición en los colores de nodo). Vacía los pares y el punto señalado: hay
    /// que volver a cargar los pares de cada clase.
    ///
    /// # Errors
    /// `FaltaDato` sin colores fijados; `TopeSuperado` con más de 20.000 nodos; `DatoInvalido`.
    #[wasm_bindgen(js_name = cargarNodos)]
    #[expect(
        clippy::too_many_arguments,
        reason = "refleja uno a uno los arreglos de la puerta con JS (un arreglo por columna del nodo)"
    )]
    pub fn cargar_nodos(
        &mut self,
        ids: &[u32],
        xs: &[f32],
        ys: &[f32],
        zs: &[f32],
        importancias: &[f32],
        luces: &[u8],
        indices_color: &[u8],
    ) -> R<()> {
        let num_colores = self.num_colores()?;
        self.escena.cargar_nodos(
            NodosJs {
                ids,
                xs,
                ys,
                zs,
                importancias,
            },
            LucesJs {
                niveles: luces,
                colores: indices_color,
            },
            num_colores,
        )?;
        self.senalado = None;
        self.gpu
            .subir_nodos(self.escena.nodos(), self.escena.estado());
        Ok(())
    }

    /// Cambia solo luces e índices de color (encender o apagar un proyecto): no toca la geometría
    /// ni los pares. Mismas longitudes que los nodos cargados.
    ///
    /// # Errors
    /// `FaltaDato` sin colores fijados; `DatoInvalido`.
    #[wasm_bindgen(js_name = actualizarLuces)]
    pub fn actualizar_luces(&mut self, luces: &[u8], indices_color: &[u8]) -> R<()> {
        let num_colores = self.num_colores()?;
        self.escena.actualizar_luces(
            LucesJs {
                niveles: luces,
                colores: indices_color,
            },
            num_colores,
        )?;
        self.gpu.subir_estado(self.escena.estado());
        Ok(())
    }

    /// Carga (o sustituye) los pares de una clase: `a` y `b` índices de nodo, `pesos` el peso de
    /// cada par en su clase (cualquier escala; se normaliza dentro de la clase). La entidad puede
    /// llegar más tarde que las demás sin recargar nada.
    ///
    /// # Errors
    /// `DatoInvalido` (clase, longitudes, índices, par de un nodo consigo mismo, peso no finito);
    /// `TopeSuperado` si la suma de las cuatro clases pasa de 400.000.
    #[wasm_bindgen(js_name = cargarPares)]
    pub fn cargar_pares(&mut self, clase: u32, a: &[u32], b: &[u32], pesos: &[f32]) -> R<()> {
        let clase = Clase::desde_codigo(clase)?;
        self.escena.cargar_pares(clase, a, b, pesos)?;
        self.gpu.subir_pares(clase, self.escena.pares(clase));
        // Las líneas del punto señalado incluyen las de esta clase: se rehacen.
        if let Some(n) = self.senalado {
            self.subir_senalado(n)?;
        }
        Ok(())
    }

    /// Clases que se pintan (máscara de bits `1 << código`). De entrada, las tres fuertes.
    ///
    /// # Errors
    /// `DatoInvalido` con bits fuera de las cuatro clases.
    #[wasm_bindgen(js_name = fijarClases)]
    pub fn fijar_clases(&mut self, mascara: u32) -> R<()> {
        self.mascara = Mascara::desde_bits(mascara)?;
        Ok(())
    }

    /// Punto señalado (índice de nodo), o -1 para ninguno. Se resaltan todas sus líneas, de todas
    /// las clases cargadas aunque la leyenda no las pinte, y se rodean de anillo él y sus vecinos.
    ///
    /// # Errors
    /// `DatoInvalido` si el índice no es de un nodo cargado.
    #[wasm_bindgen(js_name = fijarSenalado)]
    pub fn fijar_senalado(&mut self, nodo: i32) -> R<()> {
        if nodo < 0 {
            self.senalado = None;
            self.gpu.subir_senalado(None);
            return Ok(());
        }
        let n = nodo.unsigned_abs();
        self.subir_senalado(n)?;
        self.senalado = Some(n);
        Ok(())
    }

    /// Cámara de este fotograma: la matriz vista-proyección de `camara.js` (16 números, por
    /// columnas), la distancia de la cámara al centro de la escena y el radio de esta (referencias
    /// del tamaño y la luz por profundidad). Se manda antes de cada `pintar` que cambie la cámara.
    ///
    /// # Errors
    /// `DatoInvalido` si la matriz no son 16 números finitos o si `dist` o `radio` no son positivos.
    #[wasm_bindgen(js_name = fijarCamara)]
    pub fn fijar_camara(&mut self, matriz: &[f32], dist: f32, radio: f32) -> R<()> {
        self.camara = Camara::nueva(matriz, dist, radio)?;
        Ok(())
    }

    /// Pinta un fotograma en el instante `segundos` (reloj de JS). Devuelve `false` si el
    /// navegador no dio la textura del lienzo y el fotograma se saltó (se cuenta en `cifras`).
    ///
    /// # Errors
    /// `FaltaDato` sin colores; `DatoInvalido` con un instante no finito o negativo;
    /// `DispositivoPerdido` o `SuperficiePerdida` (pasar al 2D).
    pub fn pintar(&mut self, segundos: f64) -> R<bool> {
        if self.paleta.is_none() {
            return Err(ErrorPintor::FaltaDato("colores (fijarColores)").into());
        }
        let t = vista::tiempo(segundos)?;
        let u = vista::uniforme(self.gpu.lienzo(), &self.camara, t);
        Ok(self.gpu.pintar(&u, self.mascara)?)
    }

    /// Promesa que se resuelve cuando la GPU termina lo enviado (medir el repintado real, y la
    /// vigilancia de adaptadores lentos de la elección de pintor).
    ///
    /// # Errors
    /// `DispositivoPerdido` si no hay cola de WebGPU.
    #[wasm_bindgen(js_name = esperarGpu)]
    pub fn esperar_gpu(&self) -> R<js_sys::Promise> {
        Ok(self.gpu.esperar()?)
    }

    /// La promesa `GPUDevice.lost`: se resuelve con `{reason, message}` si el dispositivo se pierde
    /// (también con `reason = "destroyed"` tras `liberar`).
    ///
    /// # Errors
    /// `DispositivoPerdido` si no hay dispositivo de WebGPU.
    pub fn perdida(&self) -> R<js_sys::Promise> {
        Ok(self.gpu.perdida()?)
    }

    /// Cifras para diagnóstico y medida: nodos, pares por clase, señalado, llamadas de dibujo,
    /// fotogramas saltados, errores de GPU, memoria de GPU (bytes) y adaptador.
    ///
    /// # Errors
    /// Si no se puede construir el objeto de JS (no ocurre en la práctica).
    pub fn cifras(&self) -> R<js_sys::Object> {
        let o = js_sys::Object::new();
        let poner = |k: &str, v: JsValue| js_sys::Reflect::set(&o, &k.into(), &v).map(|_| ());
        poner("nodos", self.escena.nodos().len().into())?;
        let pares = js_sys::Array::new();
        for c in Clase::TODAS {
            pares.push(&self.escena.pares(c).len().into());
        }
        poner("pares", pares.into())?;
        poner(
            "senalado",
            self.senalado.map_or(JsValue::from(-1), JsValue::from),
        )?;
        poner("llamadasDibujo", self.gpu.llamadas().into())?;
        poner("fotogramasOmitidos", self.gpu.omitidos().into())?;
        poner("erroresGpu", self.gpu.errores().into())?;
        let m = self.gpu.memoria();
        poner("bytesBufers", (m.bufers as f64).into())?;
        poner("bytesTexturas", (m.texturas as f64).into())?;
        poner("bytesLienzoPorImagen", (m.lienzo_por_imagen as f64).into())?;
        poner("adaptador", self.gpu.adaptador().into())?;
        poner("topeNodos", TOPE_NODOS.into())?;
        poner("topePares", TOPE_PARES.into())?;
        Ok(o)
    }

    /// Libera todo lo de GPU (búferes, texturas y dispositivo). El objeto queda inservible.
    pub fn liberar(self) {
        self.gpu.liberar();
    }
}

impl Pintor {
    fn num_colores(&self) -> R<usize> {
        self.paleta
            .as_ref()
            .map(Paleta::num_colores)
            .ok_or_else(|| {
                ErrorPintor::FaltaDato("colores (fijarColores antes de cargar nodos o luces)")
                    .into()
            })
    }

    fn subir_senalado(&mut self, n: u32) -> R<()> {
        let s = self.escena.senalado(n)?;
        self.gpu.subir_senalado(Some(&s));
        Ok(())
    }
}
