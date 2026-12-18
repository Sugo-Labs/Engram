//! El sello del traslado: un fichero pequeño en la carpeta de datos de la instalación nueva
//! (`data/relevo-origen.json`) que dice de qué 4.x vienen sus memorias. Dueño único de su nombre,
//! su formato y su lectura.
//!
//! Para qué: después del relevo, cualquiera (la salud, el instalador) puede preguntar si a esa 4.x
//! le quedan memorias que no llegaron, por ejemplo porque el usuario la siguió usando. La cuenta es
//! de [`super::recuento`]; aquí solo se guarda lo que hace falta para repetirla.
//!
//! Cuándo se escribe (lo decide el flujo del relevo): al terminar la copia del corpus, ANTES de la
//! primera instalación (que ya puede leerlo), y en una pasada idempotente que encuentra el corpus
//! completo sin sello (instalaciones trasladadas antes de que existiera). Nunca si el relevo se
//! detiene porque a la 4.x le quedan memorias.
//!
//! `copiada` es un instante en el que el destino tenía TODO lo que la 4.x había creado hasta
//! entonces (el anterior a la copia, o el de la pasada idempotente que lo comprobó). La cuenta solo
//! mira lo creado desde ahí: lo que la 5.0 borre después no debe salir como «sin trasladar».
//!
//! `foto` es la de la base de origen y sus laterales al sellar (tamaño y fecha): mientras siga
//! igual, nadie ha guardado en la 4.x desde el traslado y quien pregunta (la salud, a menudo) se
//! ahorra la cuenta, que abre o copia esa base ([`origen_como_al_sellar`]). Es opcional: un sello
//! anterior se sigue leyendo y entonces se cuenta.
//!
//! Hoja a propósito: no depende de `instalador` (el instalador lo lee a él).
//!
//! Puerta pública: [`Sello`], [`NOMBRE`], [`leer`], [`escribir`], [`memorias_sin_trasladar`],
//! [`origen_como_al_sellar`], [`huella_de_memorias`], [`destino_intacto`].

use super::base::Foto;
use super::recuento;
use crate::almacen::esquema::huella::huella_tabla;
use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use crate::cifra::hex_codificar;
use crate::escritura_atomica;
use crate::json::{self, Valor};
use crate::lectura_acotada::{leer_texto_estricto, TOPE_CONFIGURACION};
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

/// Nombre del fichero dentro de la carpeta `data/` de la instalación nueva.
pub const NOMBRE: &str = "relevo-origen.json";

/// Versión del formato del fichero.
const FORMATO: f64 = 1.0;

/// De dónde vienen las memorias de una instalación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sello {
    /// Raíz de la instalación 4.x de origen.
    pub raiz_origen: PathBuf,
    /// Su base de datos, tal como la localizó el relevo.
    pub base_origen: PathBuf,
    /// Instante (ms) desde el que se cuenta lo que falta (ver la cabecera del módulo).
    pub copiada_ms: i64,
    /// La base de origen y sus laterales (tamaño y fecha) al sellar: si siguen igual, nadie ha
    /// escrito en ella desde entonces y no hace falta contar ([`origen_como_al_sellar`]). `None` en
    /// un sello anterior a este campo.
    pub foto: Option<Foto>,
    /// Huella de la tabla `memories` de la base de la instalación nueva tal como la dejó el relevo
    /// (tras copiar, y rehecha tras la primera instalación, que la migra). Si la de ahora es la
    /// misma, nadie ha usado la 5.0 desde el relevo ([`destino_intacto`]). `None` en un sello
    /// anterior a este campo: entonces no se puede demostrar.
    pub huella_destino: Option<String>,
}

impl Sello {
    /// El día (`AAAA-MM-DD`, en UTC) en que se hizo el traslado, para decírselo al usuario. Es la
    /// fecha del instante `copiada_ms`: el sello se escribe al terminar esa copia.
    pub fn dia(&self) -> String {
        let iso = crate::compat_js::iso_desde_ms(self.copiada_ms);
        iso.get(..10).unwrap_or(&iso).to_string()
    }
}

/// ¿Está la base de origen como al sellar? Solo `stat` de la base y sus laterales, sin abrir nada
/// (el `-shm` no cuenta: lo toca cualquier lectura). `false` si el sello no tiene foto: entonces no
/// se sabe y hay que contar.
pub fn origen_como_al_sellar(sello: &Sello) -> bool {
    sello
        .foto
        .as_ref()
        .is_some_and(|f| !f.escrita_desde(&Foto::de(&sello.base_origen)))
}

/// Huella (en hexadecimal) de la tabla `memories` de la base `base`, leída en solo lectura en su
/// sitio, con el mismo dueño que verifica copias y migraciones (`huella_tabla`): cubre cada
/// columna de cada fila, así que la cambia cualquier uso de la 5.0 (un recall sube sus contadores,
/// `mark_useful`, sustituir, olvidar, cumplir una pendiente…). `None` si no se puede leer.
pub fn huella_de_memorias(base: &Path) -> Option<String> {
    let c = Conexion::abrir(base, ModoApertura::SoloLectura, Sincronizacion::Completa).ok()?;
    huella_tabla(&c, "memories")
        .ok()
        .map(|h| format!("{}:{}", h.filas, hex_codificar(&h.huella)))
}

/// ¿Está la base de la instalación nueva `base_destino` exactamente como la dejó el relevo, es
/// decir, nadie ha usado la 5.0 desde entonces? Solo si el sello guarda su huella y la de ahora es
/// la misma: sin huella no se puede demostrar y la respuesta es «no».
pub fn destino_intacto(sello: &Sello, base_destino: &Path) -> bool {
    sello
        .huella_destino
        .as_ref()
        .is_some_and(|h| huella_de_memorias(base_destino).as_ref() == Some(h))
}

/// Ruta del sello de la instalación `raiz_nueva`.
fn ruta(raiz_nueva: &Path) -> PathBuf {
    Rutas::desde_raiz(raiz_nueva).datos().join(NOMBRE)
}

/// Lee el sello de la instalación `raiz_nueva`. `Ok(None)` si no tiene.
///
/// # Errors
/// El motivo si existe pero no se puede leer o no tiene el formato del sello.
pub fn leer(raiz_nueva: &Path) -> Result<Option<Sello>, String> {
    let ruta = ruta(raiz_nueva);
    let texto = match leer_texto_estricto(&ruta, TOPE_CONFIGURACION) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("no se puede leer {}: {e}", ruta.display())),
    };
    let mal = || {
        format!(
            "{} no tiene el formato del sello del traslado",
            ruta.display()
        )
    };
    let v = json::leer(&texto).map_err(|_| mal())?;
    let texto_de = |campo: &str| {
        v.campo(campo)
            .and_then(Valor::como_texto)
            .map(PathBuf::from)
    };
    let (Some(raiz_origen), Some(base_origen), Some(copiada)) = (
        texto_de("raiz"),
        texto_de("base"),
        v.campo("copiada").and_then(Valor::como_numero),
    ) else {
        return Err(mal());
    };
    if v.campo("formato").and_then(Valor::como_numero) != Some(FORMATO)
        || !copiada.is_finite()
        || copiada.fract() != 0.0
    {
        return Err(mal());
    }
    Ok(Some(Sello {
        raiz_origen,
        base_origen,
        // Entero y finito: cabe exacto en i64 (los ms de una fecha están muy por debajo de 2^53).
        copiada_ms: copiada as i64,
        // Opcional: un sello anterior no la tiene y sigue valiendo (se cuenta, sin atajo).
        foto: v.campo("foto").and_then(Foto::de_json),
        huella_destino: v
            .campo("huella_destino")
            .and_then(Valor::como_texto)
            .map(str::to_string),
    }))
}

/// Escribe (o sustituye) el sello de la instalación `raiz_nueva`, de forma atómica.
///
/// # Errors
/// El motivo si no se puede crear la carpeta o escribir el fichero.
pub fn escribir(raiz_nueva: &Path, sello: &Sello) -> Result<(), String> {
    let ruta = ruta(raiz_nueva);
    let ruta_texto = |p: &Path| Valor::Texto(p.to_string_lossy().into_owned());
    let contenido = json::objeto([
        ("formato", Valor::Numero(FORMATO)),
        ("raiz", ruta_texto(&sello.raiz_origen)),
        ("base", ruta_texto(&sello.base_origen)),
        ("copiada", Valor::Numero(sello.copiada_ms as f64)),
        (
            "foto",
            sello.foto.as_ref().map_or(Valor::Nulo, Foto::a_json),
        ),
        (
            "huella_destino",
            sello
                .huella_destino
                .as_ref()
                .map_or(Valor::Nulo, |h| Valor::Texto(h.clone())),
        ),
    ]);
    let texto = json::escribir(&contenido).map_err(|e| format!("{e:?}"))?;
    if let Some(carpeta) = ruta.parent() {
        std::fs::create_dir_all(carpeta).map_err(|e| format!("{}: {e}", carpeta.display()))?;
    }
    escritura_atomica::escribir(&ruta, texto.as_bytes())
        .map_err(|e| format!("no se pudo escribir {}: {e}", ruta.display()))
}

/// Cuántas memorias de la 4.x de origen no están en `base_destino` (la base de la instalación
/// `raiz_nueva`), contando desde el instante del sello. `Ok(None)` si la base de origen ya no existe
/// en disco. La base vieja se lee en SOLO LECTURA y sin migrarla (la política de lectura del origen
/// de `super::base`: sin escribir en su carpeta); el destino, en solo lectura en su sitio.
///
/// # Errors
/// El motivo si la instalación no tiene sello, el sello no se puede leer o alguna de las dos bases no
/// se puede leer.
pub fn memorias_sin_trasladar(
    raiz_nueva: &Path,
    base_destino: &Path,
) -> Result<Option<u64>, String> {
    let sello = leer(raiz_nueva)?
        .ok_or_else(|| "esta instalación no tiene sello del traslado desde la 4.x".to_string())?;
    if !sello.base_origen.is_file() {
        return Ok(None);
    }
    // Un cuaderno por proceso (el nombre es de `base`): dos consultas a la vez no se pisan.
    let cuaderno = super::base::cuaderno_en(&Rutas::desde_raiz(raiz_nueva).datos());
    recuento::contar(
        &sello.base_origen,
        base_destino,
        &cuaderno,
        Some(sello.copiada_ms),
    )
    .map(|r| Some(r.sin_trasladar))
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
    use crate::relevo::base::pruebas::base_de_node;

    #[test]
    fn se_escribe_se_lee_y_sin_sello_no_hay_nada() {
        let c = Carpeta::nueva();
        let nueva = c.fichero("nueva");
        assert_eq!(leer(&nueva), Ok(None));
        let s = Sello {
            raiz_origen: c.fichero("nodo"),
            base_origen: c.fichero("nodo").join("data").join("memories.db"),
            copiada_ms: 1_765_000_000_123,
            foto: None,
            huella_destino: None,
        };
        escribir(&nueva, &s).unwrap();
        assert_eq!(leer(&nueva), Ok(Some(s.clone())));
        // Con foto del origen: viaja y se lee igual.
        let origen = c.fichero("base.db");
        std::fs::write(&origen, b"base").unwrap();
        let con_foto = Sello {
            foto: Some(Foto::de(&origen)),
            huella_destino: None,
            base_origen: origen,
            ..s
        };
        escribir(&nueva, &con_foto).unwrap();
        assert_eq!(leer(&nueva), Ok(Some(con_foto.clone())));
        assert!(origen_como_al_sellar(&con_foto));
        std::fs::write(&con_foto.base_origen, b"base cambiada").unwrap();
        assert!(!origen_como_al_sellar(&con_foto));
        for malo in [
            "",
            "{}",
            r#"{"formato":2,"raiz":"a","base":"b","copiada":1}"#,
        ] {
            std::fs::write(ruta(&nueva), malo).unwrap();
            assert!(leer(&nueva).is_err(), "{malo}");
        }
    }

    #[test]
    fn cuenta_lo_creado_en_la_4x_desde_el_sello_y_dice_si_el_origen_ya_no_esta() {
        let c = Carpeta::nueva();
        let (nodo, nueva) = (c.fichero("nodo"), c.fichero("nueva"));
        std::fs::create_dir_all(&nodo).unwrap();
        std::fs::create_dir_all(nueva.join("data")).unwrap();
        let (origen, destino) = (
            nodo.join("memories.db"),
            nueva.join("data").join("memories.db"),
        );
        base_de_node(&origen, 2);
        base_de_node(&destino, 2);
        assert!(
            memorias_sin_trasladar(&nueva, &destino).is_err(),
            "sin sello"
        );
        escribir(
            &nueva,
            &Sello {
                raiz_origen: nodo.clone(),
                base_origen: origen.clone(),
                copiada_ms: 1_000,
                foto: None,
                huella_destino: None,
            },
        )
        .unwrap();
        assert_eq!(memorias_sin_trasladar(&nueva, &destino), Ok(Some(0)));
        // La 4.x sigue en uso tras el traslado: dos altas nuevas.
        let e = Conexion::abrir(
            &origen,
            ModoApertura::LecturaEscritura,
            Sincronizacion::Normal,
        )
        .unwrap();
        e.ejecutar("INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (8, 't', 'l', 'n8', 2000, 2000, NULL), (9, 't', 'l', 'n9', 3000, 3000, NULL)").unwrap();
        drop(e);
        assert_eq!(memorias_sin_trasladar(&nueva, &destino), Ok(Some(2)));
        assert!(
            !std::fs::read_dir(nueva.join("data")).unwrap().any(|f| f
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".relevo-cuaderno")),
            "el cuaderno no queda"
        );
        std::fs::remove_file(&origen).unwrap();
        for lateral in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{lateral}", origen.display()));
        }
        assert_eq!(memorias_sin_trasladar(&nueva, &destino), Ok(None));
    }
}
