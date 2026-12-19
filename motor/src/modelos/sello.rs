//! Sello de «este GGUF ya se comprobó contra la huella oficial»: un fichero lateral
//! `<modelo>.gguf.verificado` con el resultado de la comprobación, la huella oficial contra la que
//! se hizo, el tamaño y la fecha de modificación del modelo en ese momento.
//!
//! Por qué existe: un modelo puesto a mano no pasó por la descarga, así que nadie comprobó su
//! huella; pero calcular SHA-256 de ~600 MB en cada `preparar` o cada arranque del demonio sería
//! un coste absurdo. El sello deja pagar la lectura UNA vez: mientras tamaño y fecha coincidan, el
//! fichero es el comprobado. Si cambia cualquiera de los dos (otro fichero, copia nueva, edición)
//! o cambia la huella oficial, el sello deja de valer y se vuelve a comprobar. No hay un estado por
//! modelo previo en el producto donde apuntarlo; un fichero junto al modelo viaja con él si se
//! mueve la carpeta y se borra con él.
//!
//! Recuerda los DOS resultados: «verificado» y «no coincide» (con lo hallado, para repetir el aviso
//! sin releer). Sin el segundo, un modelo ajeno que Engram sigue usando se releería entero en cada
//! `preparar` solo para repetir el mismo aviso.
//!
//! El sello es una caché, no una prueba: un sello ilegible, ajeno o corrupto vale como ausente
//! (se recalcula), nunca como error.
//!
//! Puerta pública: [`vigente`], [`grabar`], [`ruta_sello`], [`Resultado`].

use crate::cifra::Huella;
use crate::escritura_atomica;
use crate::lectura_acotada::leer_texto_laxo;
use std::fs::Metadata;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Tope de lectura del sello: son cuatro líneas cortas.
const TOPE: u64 = 1024;

/// Qué resultó de comprobar el modelo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    /// Es el oficial.
    Verificado,
    /// No es el oficial; `hallado` dice qué se encontró (tamaño o huella), en texto de aviso.
    Distinto {
        /// Lo encontrado, listo para el mensaje.
        hallado: String,
    },
}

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

/// Texto exacto del sello. Una sola función para escribir y comparar: no pueden divergir. El
/// `hallado` va en la última línea para que un valor con `=` o espacios no confunda a las demás.
fn contenido(esperada: &Huella, resultado: &Resultado, bytes: u64, marca: u128) -> String {
    let (estado, hallado) = match resultado {
        Resultado::Verificado => ("verificado", ""),
        Resultado::Distinto { hallado } => ("distinto", hallado.as_str()),
    };
    format!(
        "huella={esperada}\nestado={estado}\nbytes={bytes}\nmodificado_ns={marca}\nhallado={hallado}\n"
    )
}

/// El resultado sellado para el modelo `meta`, si el sello es de ESTE fichero y de esta huella
/// oficial; `None` si no hay sello, está corrupto o el fichero (o la huella oficial) cambió.
pub fn vigente(modelo: &Path, meta: &Metadata, esperada: &Huella) -> Option<Resultado> {
    let texto = leer_texto_laxo(ruta_sello(modelo), TOPE).ok()?;
    let actual = marca(meta)?;
    // El sello vale si es exactamente lo que se escribiría para uno de los dos resultados: así la
    // comparación es la misma regla que la escritura y un sello a medias nunca vale.
    if texto == contenido(esperada, &Resultado::Verificado, meta.len(), actual) {
        return Some(Resultado::Verificado);
    }
    let hallado = texto.lines().last()?.strip_prefix("hallado=")?.to_string();
    let candidato = Resultado::Distinto { hallado };
    (texto == contenido(esperada, &candidato, meta.len(), actual)).then_some(candidato)
}

/// Sella el modelo `meta` con el `resultado` de compararlo con `esperada`.
///
/// # Errors
/// El error de E/S al escribir el sello (carpeta de solo lectura): el modelo sigue siendo válido,
/// solo se volverá a comprobar la próxima vez. Sin fecha de modificación no se escribe nada.
pub fn grabar(
    modelo: &Path,
    meta: &Metadata,
    esperada: &Huella,
    resultado: &Resultado,
) -> io::Result<()> {
    let Some(m) = marca(meta) else {
        return Ok(());
    };
    escritura_atomica::escribir(
        &ruta_sello(modelo),
        contenido(esperada, resultado, meta.len(), m).as_bytes(),
    )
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
        assert_eq!(vigente(&m, &meta, &h), None, "sin sello no vale");
        grabar(&m, &meta, &h, &Resultado::Verificado).unwrap();
        assert_eq!(vigente(&m, &meta, &h), Some(Resultado::Verificado));
        // Otra huella oficial: el sello no es de ese contenido.
        assert_eq!(vigente(&m, &meta, &Huella::de_contenido(b"otro")), None);
        // Cambia el tamaño: el sello deja de valer.
        std::fs::write(&m, b"dos!").unwrap();
        let nueva = std::fs::metadata(&m).unwrap();
        assert_eq!(vigente(&m, &nueva, &h), None);
    }

    #[test]
    fn el_resultado_distinto_se_recuerda_con_lo_hallado() {
        let c = Carpeta::nueva();
        let m = c.fichero("m.gguf");
        std::fs::write(&m, b"ajeno").unwrap();
        let h = Huella::de_contenido(b"oficial");
        let meta = std::fs::metadata(&m).unwrap();
        let r = Resultado::Distinto {
            hallado: "huella abc=def con = y espacios".to_string(),
        };
        grabar(&m, &meta, &h, &r).unwrap();
        assert_eq!(vigente(&m, &meta, &h), Some(r));
    }

    #[test]
    fn un_sello_corrupto_vale_como_ausente() {
        let c = Carpeta::nueva();
        let m = c.fichero("m.gguf");
        std::fs::write(&m, b"uno").unwrap();
        let meta = std::fs::metadata(&m).unwrap();
        let h = Huella::de_contenido(b"uno");
        std::fs::write(ruta_sello(&m), [0xff, 0xfe, 0x00, 0x41]).unwrap();
        assert_eq!(vigente(&m, &meta, &h), None);
        std::fs::write(ruta_sello(&m), "estado=distinto\n").unwrap();
        assert_eq!(vigente(&m, &meta, &h), None);
    }
}
