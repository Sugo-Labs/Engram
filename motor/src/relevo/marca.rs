//! La marca «traslado en curso» (`data/relevo-en-curso.json`) de la instalación de Node.
//!
//! Contrato de una Node que lo conozca (D-739): cuenta su PRESENCIA (el contenido es solo
//! diagnóstico) y, mientras exista, el arranque automático del demonio de Node no lanza nada y su
//! hook contesta en silencio, de modo que nada escribe en la base vieja después de la instantánea.
//! Ninguna 4.x publicada lee la marca (la 4.23, que iba a leerla, no se publica: D-739): hoy no
//! tiene lector y se conserva solo por si una Node futura la adopta. Con las publicadas la protección
//! real es que el relevo detecta que Node vuelve a responder, descarta la copia y pide repetir
//! ([`super::flujo`]).
//!
//! Dueño Rust del fichero: este módulo conoce su nombre, su formato y su sitio, y es el único que
//! lo escribe y lo borra. El relevo la PONE al empezar con `--apply`, respetando una válida que
//! ya hubiera, y la retira al CONFIRMAR (todo hecho y verificado). Si sale sin confirmar (fallo en
//! cualquier punto, también tras copiar) y la puso él, la retira igualmente: Node sigue siendo la
//! instalación viva y la marca la bloquearía sin motivo; una marca ya presente no es suya y no la
//! toca. Si no se puede retirar, avisa con la ruta. Es la única excepción a «el
//! relevo no escribe dentro de la carpeta de Node»: el fichero es de esa carpeta pero su ciclo de
//! vida es del relevo.
//!
//! Puerta pública: [`NOMBRE`], [`ruta`], [`ruta_en`], [`poner`], [`Puesta`], [`retirar`].

use super::error::ErrorRelevo;
use super::hallazgo::InstalacionNode;
use crate::escritura_atomica;
use crate::json::{self, Valor};
use crate::lectura_acotada::{leer_texto_estricto, TOPE_CONFIGURACION};
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

/// Versión del formato del contenido (campo `formato`) del contrato de la marca.
const FORMATO: f64 = 1.0;

/// Qué ocurrió al pedir la marca.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Puesta {
    /// La escribió esta llamada: quien la pidió es su dueño y debe quitarla si sale sin empezar.
    Nueva,
    /// Ya había una válida (de un relevo anterior): se respeta tal cual, `creada` incluido, y quien la
    /// puso es quien la retira si el relevo no llega a empezar.
    Respetada,
}

/// Nombre del fichero, fijado por el contrato de la marca.
pub const NOMBRE: &str = "relevo-en-curso.json";

/// Dónde está la marca de `nodo`: la carpeta `data/` de su raíz, la misma que
/// [`crate::rutas::Rutas::datos`] da a todas las instalaciones (un solo dueño de ese nombre).
pub fn ruta(nodo: &InstalacionNode) -> PathBuf {
    ruta_en(nodo.raiz())
}

/// Como [`ruta`], a partir de la raíz de la instalación (quien solo tiene la raíz, como el demonio
/// visto desde el relevo, no recalcula el sitio).
pub fn ruta_en(raiz: &Path) -> PathBuf {
    Rutas::desde_raiz(raiz).datos().join(NOMBRE)
}

/// ¿Es el contenido de una marca válida del contrato? Se exige el objeto completo (formato, origen
/// y fecha): una marca truncada o ajena se reescribe en vez de respetarla.
fn es_valida(texto: &str) -> bool {
    let Ok(v) = json::leer(texto) else {
        return false;
    };
    v.campo("formato").and_then(Valor::como_numero) == Some(FORMATO)
        && v.campo("desde").and_then(Valor::como_texto).is_some()
        && v.campo("creada").and_then(Valor::como_numero).is_some()
}

/// Pone la marca de `nodo` con la hora `ahora_ms`, de forma atómica e idempotente: si ya hay una
/// válida no se toca (no se pisa su `creada`).
///
/// # Errors
/// [`ErrorRelevo::Io`] si no se puede escribir: sin marca el relevo no empezaría, porque Node
/// podría reabrir la base vieja durante la copia.
pub fn poner(nodo: &InstalacionNode, ahora_ms: i64) -> Result<Puesta, ErrorRelevo> {
    let ruta = ruta(nodo);
    if leer_texto_estricto(&ruta, TOPE_CONFIGURACION).is_ok_and(|t| es_valida(&t)) {
        return Ok(Puesta::Respetada);
    }
    let contenido = json::objeto([
        ("formato", Valor::Numero(FORMATO)),
        (
            "desde",
            Valor::Texto(nodo.raiz().to_string_lossy().into_owned()),
        ),
        // Los ms de una fecha caben exactos en el doble de JSON (< 2^53).
        ("creada", Valor::Numero(ahora_ms as f64)),
    ]);
    let texto = json::escribir(&contenido).map_err(|e| ErrorRelevo::Io {
        operacion: "no se pudo componer".to_string(),
        ruta: ruta.display().to_string(),
        detalle: format!("{e:?}"),
    })?;
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta)
            .map_err(|e| ErrorRelevo::io("no se pudo crear la carpeta de la marca", carpeta, &e))?;
    }
    escritura_atomica::escribir(&ruta, texto.as_bytes())
        .map_err(|e| ErrorRelevo::io("no se pudo poner la marca", &ruta, &e))?;
    Ok(Puesta::Nueva)
}

/// Retira la marca de `nodo`. `Ok(true)` si existía y se borró; `Ok(false)` si no estaba (ya
/// se retiró: repetir el relevo no debe fallar por eso).
///
/// # Errors
/// [`ErrorRelevo::Io`] si existe y no se puede borrar: dejarla puesta bloquearía el demonio de
/// Node para siempre, así que el relevo no se da por confirmado.
pub fn retirar(nodo: &InstalacionNode) -> Result<bool, ErrorRelevo> {
    let ruta = ruta(nodo);
    match std::fs::remove_file(&ruta) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(ErrorRelevo::io("no se pudo retirar la marca", &ruta, &e)),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::relevo::hallazgo::{buscar, Pistas};

    fn nodo(c: &Carpeta) -> InstalacionNode {
        let dir = c.fichero("nodo");
        crate::relevo::hallazgo::pruebas::fabricar(&dir, "4.23.0");
        let mut h = buscar(&Pistas {
            indicada: Some(dir),
            ..Pistas::default()
        });
        h.encontradas.remove(0)
    }

    #[test]
    fn se_retira_si_esta_y_su_ausencia_no_es_un_error() {
        let c = Carpeta::nueva();
        let n = nodo(&c);
        std::fs::create_dir_all(n.rutas().datos()).unwrap();
        std::fs::write(ruta(&n), r#"{"formato":1}"#).unwrap();
        assert_eq!(retirar(&n), Ok(true));
        assert!(!ruta(&n).exists());
        // Segunda vez, y también sin carpeta `data`: nada que retirar, sin error.
        assert_eq!(retirar(&n), Ok(false));
    }

    #[test]
    fn se_pone_con_el_formato_del_contrato_y_es_idempotente() {
        let c = Carpeta::nueva();
        let n = nodo(&c);
        assert_eq!(poner(&n, 1234), Ok(Puesta::Nueva));
        let texto = std::fs::read_to_string(ruta(&n)).unwrap();
        let v = json::leer(&texto).unwrap();
        assert_eq!(v.campo("formato").and_then(Valor::como_numero), Some(1.0));
        assert_eq!(
            v.campo("desde").and_then(Valor::como_texto),
            Some(n.raiz().to_string_lossy().as_ref())
        );
        assert_eq!(v.campo("creada").and_then(Valor::como_numero), Some(1234.0));
        // Segunda vez, con otra hora: se respeta la existente, `creada` incluido.
        assert_eq!(poner(&n, 9999), Ok(Puesta::Respetada));
        assert_eq!(std::fs::read_to_string(ruta(&n)).unwrap(), texto);
    }

    #[test]
    fn una_marca_valida_se_respeta_y_una_invalida_se_reescribe() {
        let c = Carpeta::nueva();
        let n = nodo(&c);
        std::fs::create_dir_all(n.rutas().datos()).unwrap();
        let previa = r#"{"formato":1,"desde":"x","creada":5}"#;
        std::fs::write(ruta(&n), previa).unwrap();
        assert_eq!(poner(&n, 77), Ok(Puesta::Respetada));
        assert_eq!(std::fs::read_to_string(ruta(&n)).unwrap(), previa);
        for rota in [
            "",
            "no es json",
            r#"{"formato":1}"#,
            r#"{"formato":2,"desde":"x","creada":5}"#,
        ] {
            std::fs::write(ruta(&n), rota).unwrap();
            assert_eq!(poner(&n, 77), Ok(Puesta::Nueva), "{rota}");
            assert!(es_valida(&std::fs::read_to_string(ruta(&n)).unwrap()));
        }
    }

    #[test]
    fn la_ruta_es_data_de_la_raiz_de_node() {
        let c = Carpeta::nueva();
        let n = nodo(&c);
        assert_eq!(ruta(&n), n.raiz().join("data").join("relevo-en-curso.json"));
    }
}
