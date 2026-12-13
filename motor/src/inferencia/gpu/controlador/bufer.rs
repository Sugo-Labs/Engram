//! Memoria de vídeo tipada: [`Bufer`] (reservar a cero, subir, bajar y liberar en el hilo que
//! sea) y los tipos que admite ([`Elemento`]). Parte del envoltorio seguro de `controlador` (ver
//! allí el diseño y la invariante común de los bloques `unsafe`).

#![expect(
    unsafe_code,
    reason = "frontera con la API del controlador NVIDIA: copias entre procesador y memoria de vídeo con punteros crudos y límites comprobados"
)]

use super::super::carga::{Manejador, PunteroVideo};
use super::{salida, Contexto};
use crate::error::ErrorGpu;
use std::marker::PhantomData;
use std::sync::Arc;

mod sellado {
    /// Impide implementar [`super::Elemento`] fuera de este fichero.
    pub trait Sellado {}
}

/// Tipo que puede viajar entre el procesador y la memoria de vídeo: sin relleno y con TODO
/// patrón de bits válido, porque [`Bufer::bajar`] copia sobre `&mut [T]` lo que haya escrito la
/// gráfica, sea lo que sea (un `bool` o un `enum` serían comportamiento indefinido). Sellado: solo
/// los tipos de aquí; se añade uno cuando un núcleo lo necesita y cumple eso.
pub trait Elemento: sellado::Sellado + Copy + Send + Sync + 'static {}

macro_rules! elementos {
    ($($t:ty),*) => { $( impl sellado::Sellado for $t {} impl Elemento for $t {} )* };
}
// u16: q, k y v de la atención como bits de f16; u32: tablas de enteros (parejas, filas).
elementos!(i8, u16, u32, f32, u64);

/// Memoria de vídeo con `longitud` elementos de `T`, puesta a cero al reservarla (las filas de
/// relleno nunca contienen basura). Se libera sola, en el hilo que sea.
///
/// `Send + Sync` sin `unsafe impl`: la dirección de vídeo es un entero y el contexto un
/// `Arc<Contexto>` (que lo es); cada operación fija su contexto en el hilo que llama. Con
/// `&Bufer` solo se lee (`bajar`) o se presta a un lanzamiento; escribir desde el procesador
/// pide `&mut`.
pub struct Bufer<T: Elemento> {
    contexto: Arc<Contexto>,
    puntero: PunteroVideo,
    longitud: usize,
    _tipo: PhantomData<T>,
}

impl<T: Elemento> Bufer<T> {
    /// Reserva `longitud` elementos y los pone a cero.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el tamaño en bytes desborda o el controlador no puede reservar la memoria.
    pub fn reservar(contexto: &Arc<Contexto>, longitud: usize) -> Result<Bufer<T>, ErrorGpu> {
        let bytes = longitud
            .checked_mul(std::mem::size_of::<T>())
            .ok_or_else(|| ErrorGpu::uso(format!("{longitud} elementos desbordan el tamaño")))?;
        // `cuMemAlloc` rechaza 0 bytes: se reserva 1 y la longitud 0 impide cualquier copia.
        let reserva = bytes.max(1);
        contexto.fijar()?;
        let puntero = salida(contexto.api, "cuMemAlloc_v2", |p| {
            // SAFETY: `p` apunta a una dirección local viva; el contexto está fijado.
            unsafe { (contexto.api.cu_mem_alloc)(p, reserva) }
        })?;
        // Desde aquí el búfer es dueño de la reserva: si la puesta a cero falla, su `Drop` la
        // devuelve (nada a medio construir se pierde).
        let bufer = Bufer {
            contexto: Arc::clone(contexto),
            puntero,
            longitud,
            _tipo: PhantomData,
        };
        // SAFETY: `puntero..puntero + reserva` es la reserva recién hecha en este contexto, que
        // sigue fijado. Va en la cola nula, por delante de cualquier copia o lanzamiento.
        let r = unsafe { (contexto.api.cu_memset_d8)(puntero, 0, reserva) };
        contexto.comprobar(r, "cuMemsetD8_v2")?;
        Ok(bufer)
    }

    /// Reserva un búfer del tamaño de `datos` y los sube: el patrón de todo operando que nace en
    /// el procesador (pesos, sesgos, tablas), escrito una vez.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el controlador no puede reservar la memoria o copiar los datos.
    pub fn desde_datos(contexto: &Arc<Contexto>, datos: &[T]) -> Result<Bufer<T>, ErrorGpu> {
        let mut bufer = Bufer::reservar(contexto, datos.len())?;
        bufer.subir(0, datos)?;
        Ok(bufer)
    }

    /// Número de elementos de `T`: quien lanza valida con él las formas antes de dar al
    /// controlador una dirección que el núcleo recorrería fuera de la reserva.
    pub fn longitud(&self) -> usize {
        self.longitud
    }

    /// Dirección de vídeo, para prestarla a un lanzamiento ([`super::Arg::bufer`]).
    pub(super) fn puntero(&self) -> PunteroVideo {
        self.puntero
    }

    /// Manejador del contexto dueño, para comprobar que el lanzamiento es del mismo contexto.
    pub(super) fn contexto_crudo(&self) -> Manejador {
        self.contexto.manejador
    }

    /// Dirección de vídeo y bytes del tramo `[desde, desde + n)`, o error si se sale.
    fn tramo(&self, desde: usize, n: usize) -> Result<(PunteroVideo, usize), ErrorGpu> {
        let tam = std::mem::size_of::<T>();
        match desde.checked_add(n) {
            // `fin <= longitud` y `longitud * tam` cupo al reservar: los productos no desbordan.
            Some(fin) if fin <= self.longitud => {
                Ok((self.puntero + (desde * tam) as PunteroVideo, n * tam))
            }
            _ => Err(ErrorGpu::uso(format!(
                "copia de {n} elementos desde {desde} en un búfer de {}",
                self.longitud
            ))),
        }
    }

    /// Copia `datos` del procesador al búfer, a partir del elemento `desde`.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el rango `desde..desde + datos.len()` no cabe en el búfer o la copia falla
    /// en el controlador.
    pub fn subir(&mut self, desde: usize, datos: &[T]) -> Result<(), ErrorGpu> {
        let (destino, bytes) = self.tramo(desde, datos.len())?;
        if bytes == 0 {
            return Ok(());
        }
        self.contexto.fijar()?;
        // SAFETY: `datos` es memoria viva de `bytes` bytes y `destino..destino + bytes` cae dentro
        // de esta reserva (`tramo`), del contexto ya fijado. La copia desde memoria paginable
        // vuelve cuando los datos ya no se necesitan en el procesador.
        let r =
            unsafe { (self.contexto.api.cu_memcpy_htod)(destino, datos.as_ptr().cast(), bytes) };
        self.contexto.comprobar(r, "cuMemcpyHtoD_v2")
    }

    /// Copia del búfer al procesador, a partir del elemento `desde`. Espera a todo lo lanzado
    /// antes en la cola nula.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si el rango `desde..desde + destino.len()` no cabe en el búfer o la copia falla
    /// en el controlador (incluido un lanzamiento asíncrono previo que falló).
    pub fn bajar(&self, desde: usize, destino: &mut [T]) -> Result<(), ErrorGpu> {
        let (origen, bytes) = self.tramo(desde, destino.len())?;
        if bytes == 0 {
            return Ok(());
        }
        self.contexto.fijar()?;
        // SAFETY: `destino` es memoria viva y exclusiva de `bytes` bytes; `origen..origen + bytes`
        // cae dentro de esta reserva (`tramo`), del contexto ya fijado. Cualquier patrón de bits
        // es un `T` válido (`Elemento`). La copia a memoria paginable vuelve al terminar.
        let r = unsafe {
            (self.contexto.api.cu_memcpy_dtoh)(destino.as_mut_ptr().cast(), origen, bytes)
        };
        self.contexto.comprobar(r, "cuMemcpyDtoH_v2")
    }
}

impl<T: Elemento> Drop for Bufer<T> {
    fn drop(&mut self) {
        let puntero = self.puntero;
        self.contexto.liberar(|api| {
            // SAFETY: `puntero` es una reserva de este contexto (ya fijado), sin trabajo en vuelo
            // (`liberar` acaba de sincronizar) y se libera una sola vez.
            unsafe { (api.cu_mem_free)(puntero) }
        });
    }
}
