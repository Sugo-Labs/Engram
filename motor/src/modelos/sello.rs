//! Sello de «este GGUF ya se comprobó contra la huella oficial»: un fichero lateral
//! `<modelo>.gguf.verificado` con la huella, el tamaño y la fecha de modificación del modelo en el
//! momento de comprobarlo.
//!
//! Por qué existe: un modelo puesto a mano no pasó por la descarga, así que nadie comprobó su
//! huella; pero calcular SHA-256 de ~600 MB en cada `preparar` o cada arranque del demonio sería
//! un coste absurdo. El sello deja pagar la lectura UNA vez: mientras tamaño y fecha coincidan, el
//! fichero es el comprobado. Si cambia cualquiera de los dos (otro fichero, copia nueva, edición),
//! el sello deja de valer y se vuelve a comprobar. No hay un estado por modelo previo en el
//! producto donde apuntarlo; un fichero junto al modelo viaja con él si se mueve la carpeta y se
//! borra con él.
//!
//! El sello es una caché, no una prueba: un sello ilegible, ajeno o corrupto vale como ausente
//! (se recalcula), nunca como error.
//!
//! Puerta pública: [`vigente`], [`grabar`], [`ruta_sello`].

use crate::cifra::Huella;
use crate::escritura_atomica;
use crate::lectura_acotada::leer_texto_laxo;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Tope de lectura del sello: son tres líneas cortas.
const TOPE: u64 = 1024;

/// Fichero lateral del sello de un modelo.
pub fn ruta_sello(modelo: &Path) -> PathBuf {
    let mut nombre = modelo.as_os_str().to_owned();
    nombre.push(".verificado");
    PathBuf::from(nombre)
}

/// Fecha de modificación en nanosegundos desde la época, o `None` si la plataforma no la da (sin
/// ella no hay forma de saber que el fichero no cambió y no se sella).
fn marca(meta: &Metadata) -> Option<u128> {
    meta.modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
}

/// ¿El modelo `meta` es el que el sello dice haber comprobado con la huella `esperada`?
pub fn vigente(modelo: &Path, meta: &Metadata, esperada: &Huella) -> bool {
    let Ok(texto) = leer_texto_laxo(ruta_sello(modelo), TOPE) else {
        return false;
    };
    let Some(actual) = marca(meta) else {
        return false;
    };
    texto == contenido(esperada, meta.len(), actual)
}

/// Sella el modelo `meta` como comprobado con `huella`.
///
/// # Errors
/// El error de E/S al escribir el sello (carpeta de solo lectura): el modelo sigue siendo válido,
/// solo se volverá a comprobar la próxima vez. Sin fecha de modificación no se escribe nada.
pub fn grabar(modelo: &Path, meta: &Metadata, huella: &Huella) -> io::Result<()> {
    let Some(m) = marca(meta) else {
        return Ok(());
    };
    escritura_atomica::escribir(
        &ruta_sello(modelo),
        contenido(huella, meta.len(), m).as_bytes(),
    )
}

/// Texto exacto del sello. Una sola función para escribir y comparar: no pueden divergir.
fn contenido(huella: &Huella, bytes: u64, marca: u128) -> String {
    format!("huella={huella}\nbytes={bytes}\nmodificado_ns={marca}\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    fn un_sello_vale_hasta_que_el_fichero_cambia() {
        let c = Carpeta::nueva();
        let m = c.fichero("m.gguf");
        std::fs::write(&m, b"uno").unwrap();
        let h = Huella::de_contenido(b"uno");
        let meta = std::fs::metadata(&m).unwrap();
        assert!(!vigente(&m, &meta, &h), "sin sello no vale");
        grabar(&m, &meta, &h).unwrap();
        assert!(vigente(&m, &meta, &h));
        // Otra huella esperada: el sello no es de ese contenido.
        assert!(!vigente(&m, &meta, &Huella::de_contenido(b"otro")));
        // Cambia el tamaño: el sello deja de valer.
        std::fs::write(&m, b"dos!").unwrap();
        let nueva = std::fs::metadata(&m).unwrap();
        assert!(!vigente(&m, &nueva, &h));
    }

    #[test]
    fn un_sello_corrupto_vale_como_ausente() {
        let c = Carpeta::nueva();
        let m = c.fichero("m.gguf");
        std::fs::write(&m, b"uno").unwrap();
        std::fs::write(ruta_sello(&m), [0xff, 0xfe, 0x00, 0x41]).unwrap();
        let meta = std::fs::metadata(&m).unwrap();
        assert!(!vigente(&m, &meta, &Huella::de_contenido(b"uno")));
    }
}
