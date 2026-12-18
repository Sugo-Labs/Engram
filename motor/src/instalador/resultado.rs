//! El resultado de una instalación aplicada, tal como lo deja el `instalar` relanzado para quien lo
//! lanzó (`instalar --en`, y por él el relevo). Dueño único del fichero
//! (`data/instalacion-resultado.json`), de su formato y de su lectura.
//!
//! Por qué hace falta: `instalar --en` relanza `engram instalar` desde la raíz nueva y de ese hijo
//! solo vuelve un código de salida. «Quedan clientes en la 4.x» y «falló un paso» salen los dos con
//! 1 (así lo ve el usuario y así lo documenta el instalador), pero para el relevo son desenlaces
//! distintos: en el primero el corpus está copiado, el motor instalado y casi todo cableado, y el
//! relevo debe cerrarse como hecho; en el segundo, no. Comparar códigos o textos para separarlos
//! sería frágil: el hijo deja aquí su veredicto con un tipo y el padre lo lee.
//!
//! Lo escribe toda instalación aplicada (el hijo no sabe si lo lanzó un padre). El padre lo borra
//! ANTES de lanzar al hijo ([`borrar`]), para que uno de otra pasada no pueda hacerse pasar por el
//! de esta, y otra vez después de leerlo; tras una instalación a mano se queda hasta la siguiente,
//! y nadie lo lee. Si el hijo no llega a escribirlo (canceló, falló antes de verificar), no hay
//! resultado y manda el código de salida.
//!
//! Puerta pública: [`Resultado`], [`Veredicto`], [`escribir`], [`leer`], [`borrar`], [`NOMBRE`].

use super::presentacion::Veredicto as VeredictoVerificacion;
use crate::escritura_atomica;
use crate::json::{self, Valor};
use crate::lectura_acotada::{leer_texto_estricto, TOPE_CONFIGURACION};
use crate::rutas::datos_de;
use std::path::{Path, PathBuf};

/// Nombre del fichero dentro de `data/` de la instalación.
pub const NOMBRE: &str = "instalacion-resultado.json";

/// Versión del formato.
const FORMATO: f64 = 1.0;

/// Cómo terminó la instalación aplicada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Veredicto {
    /// Sin errores y sin sitios que sigan arrancando la 4.x trasladada (verde o en rojo: la
    /// validación en rojo se dice, no cambia el desenlace).
    Hecha,
    /// Sin errores, pero quedan `sitios` que siguen arrancando la 4.x trasladada.
    QuedaNode {
        /// Cuántos.
        sitios: u64,
    },
    /// Alguna acción no se pudo aplicar.
    ConErrores,
}

/// El resultado que deja el hijo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resultado {
    /// Su veredicto.
    pub veredicto: Veredicto,
}

impl Resultado {
    /// El resultado de una instalación con `errores` acciones fallidas, el veredicto de su
    /// verificación y `sitios` que siguen arrancando la 4.x (los que la bloquean).
    pub fn de(errores: u64, verificacion: VeredictoVerificacion, sitios: u64) -> Resultado {
        let veredicto = if errores > 0 {
            Veredicto::ConErrores
        } else if verificacion == VeredictoVerificacion::QuedaNode {
            Veredicto::QuedaNode { sitios }
        } else {
            Veredicto::Hecha
        };
        Resultado { veredicto }
    }
}

fn ruta(raiz: &Path) -> PathBuf {
    datos_de(raiz).join(NOMBRE)
}

/// Escribe el resultado en la instalación `raiz` (atómico).
///
/// # Errors
/// El motivo si no se puede escribir.
pub fn escribir(raiz: &Path, r: &Resultado) -> Result<(), String> {
    let (veredicto, sitios) = match r.veredicto {
        Veredicto::Hecha => ("hecha", 0),
        Veredicto::QuedaNode { sitios } => ("queda_node", sitios),
        Veredicto::ConErrores => ("con_errores", 0),
    };
    let contenido = json::objeto([
        ("formato", Valor::Numero(FORMATO)),
        ("veredicto", Valor::Texto(veredicto.to_string())),
        ("sitios", Valor::Numero(sitios as f64)),
    ]);
    let texto = json::escribir(&contenido).map_err(|e| format!("{e:?}"))?;
    let ruta = ruta(raiz);
    escritura_atomica::escribir(&ruta, texto.as_bytes())
        .map_err(|e| format!("no se pudo escribir {}: {e}", ruta.display()))
}

/// Lee el resultado de la instalación `raiz`. `None` si no hay o no se entiende (manda entonces el
/// código de salida).
pub fn leer(raiz: &Path) -> Option<Resultado> {
    let v = json::leer(&leer_texto_estricto(ruta(raiz), TOPE_CONFIGURACION).ok()?).ok()?;
    if v.campo("formato").and_then(Valor::como_numero) != Some(FORMATO) {
        return None;
    }
    let sitios = v
        .campo("sitios")
        .and_then(Valor::como_numero)
        .filter(|n| n.is_finite() && *n >= 0.0 && n.fract() == 0.0)? as u64;
    let veredicto = match v.campo("veredicto").and_then(Valor::como_texto)? {
        "hecha" => Veredicto::Hecha,
        "queda_node" => Veredicto::QuedaNode { sitios },
        "con_errores" => Veredicto::ConErrores,
        _ => return None,
    };
    Some(Resultado { veredicto })
}

/// Borra el resultado de la instalación `raiz`, si lo hay (antes de lanzar al hijo, y después de
/// leerlo: es un mensaje entre los dos procesos, no un estado que deba quedarse).
pub fn borrar(raiz: &Path) {
    let _ = std::fs::remove_file(ruta(raiz));
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    fn se_escribe_se_lee_y_se_borra() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("raiz");
        std::fs::create_dir_all(datos_de(&raiz)).unwrap();
        assert_eq!(leer(&raiz), None);
        for r in [
            Resultado::de(0, VeredictoVerificacion::Verde, 0),
            Resultado::de(0, VeredictoVerificacion::EnRojo, 0),
            Resultado::de(0, VeredictoVerificacion::QuedaNode, 3),
            Resultado::de(2, VeredictoVerificacion::QuedaNode, 3),
        ] {
            escribir(&raiz, &r).unwrap();
            assert_eq!(leer(&raiz), Some(r));
        }
        assert_eq!(
            Resultado::de(0, VeredictoVerificacion::QuedaNode, 3).veredicto,
            Veredicto::QuedaNode { sitios: 3 }
        );
        assert_eq!(
            Resultado::de(2, VeredictoVerificacion::QuedaNode, 3).veredicto,
            Veredicto::ConErrores,
            "con errores manda el fallo"
        );
        borrar(&raiz);
        assert_eq!(leer(&raiz), None);
        std::fs::write(ruta(&raiz), "no es json").unwrap();
        assert_eq!(leer(&raiz), None);
    }
}
