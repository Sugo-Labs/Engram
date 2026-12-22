//! Restauración de una copia previa sobre la base (pieza P6; especificación del actualizador, 3.4
//! paso 10 y 3.8): dueño ÚNICO de los nombres de los ficheros de una restauración (el temporal y
//! los apartados) y de los movimientos que la hacen. Las DECISIONES (si se restaura, qué se hace
//! tras un corte) y el diario son del actualizador ([`crate::actualizador::restauracion`]); aquí
//! solo hay operaciones de fichero, cada una idempotente o guardada por su precondición.
//!
//! Pasos (los encadena, y anota antes de cada uno, el actualizador):
//! 1. [`copiar_a_temporal`]: copia byte a byte de la copia previa a `<base>.restaurando`, en la
//!    MISMA carpeta (solo ahí el renombrado final es atómico), sincronizada y verificada: huella
//!    igual a la anotada (caza una copia truncada o alterada), `integrity_check` de SQLite, y la
//!    huella otra vez (comprobarla no debe haberla cambiado). Si no pasa, se borra el temporal.
//! 2. [`apartar`]: la base y sus `-wal`/`-shm` pasan a `<base>.apartada-<n>` (con sus mismos
//!    sufijos). Se APARTAN, nunca se borran: son los datos del usuario hasta el último byte, y el
//!    conjunto apartado sigue siendo una base abrible. Orden: los laterales primero y la base la
//!    última, para que en ningún instante quede un `-wal` en el sitio de la base sin ella (una
//!    base que se creara entonces lo aplicaría y quedaría corrupta); el estado intermedio es la
//!    base sin parte de sus laterales, que SQLite abre como la instantánea anterior a lo no
//!    volcado.
//! 3. [`colocar`]: con la base y sus laterales ya fuera, renombrado atómico del temporal a la
//!    base. Se niega si queda un `-wal` o un `-shm` en su sitio: un WAL viejo junto a la base
//!    restaurada se aplicaría sobre ella y la corrompería.
//!
//! Para deshacer: [`devolver`] (lo apartado a su sitio, la base la primera) y
//! [`borrar_temporal`]. Para la recuperación tras un corte: [`observar`].
//!
//! Precondiciones (de quien llama): el testigo del cerrojo de la instalación (lo exigen todas las
//! que mutan) y el demonio PARADO. Con el demonio vivo la base está abierta: en Windows el
//! renombrado de un fichero que SQLite tiene abierto falla (no lo comparte para borrado) y la
//! restauración se detiene en [`apartar`] sin mover la base; en POSIX nada lo impide, así que
//! parar el demonio es obligación del flujo (P7). No hay en el proyecto una comprobación barata y
//! fiable de «demonio parado» que se pueda usar desde aquí (sondear su extremo exige el saludo
//! completo con su testigo).
//!
//! Puerta pública: [`copiar_a_temporal`], [`apartar`], [`colocar`], [`devolver`],
//! [`borrar_temporal`], [`observar`] con [`Observacion`], [`apartado_libre`], [`temporal`],
//! [`apartada`], [`MAX_APARTADOS`].

use super::copia_previa::{
    borrar_si_existe, io, lateral, sincronizar, una_cadena, INTEGRITY_CHECK, LATERALES,
};
use crate::actualizador::cerrojo::Testigo;
use crate::almacen::sqlite::{Conexion, ModoApertura, Sincronizacion};
use crate::cifra::Huella;
use crate::error::ErrorAlmacen;
use crate::escritura_atomica::{renombrar_duradero, sincronizar_directorio_de};
use std::fs;
use std::path::{Path, PathBuf};

/// Nombre del paso en los errores de verificación (misma forma que los de la copia previa).
const PASO: &str = "restauración de la copia previa";

/// Números de apartado que se prueban antes de rendirse. Cada restauración deja un apartado que
/// nunca se borra solo; mil son un tope de forma, no un límite real.
pub const MAX_APARTADOS: u32 = 1000;

/// El temporal de una restauración de `base`: `<base>.restaurando`.
pub fn temporal(base: &Path) -> PathBuf {
    lateral(base, ".restaurando")
}

/// La base apartada número `n`: `<base>.apartada-<n>` (sus laterales llevan los sufijos de
/// SQLite detrás, así el conjunto se abre como una base más).
pub fn apartada(base: &Path, n: u32) -> PathBuf {
    lateral(base, &format!(".apartada-{n}"))
}

/// Los ficheros de una base en el orden en que se apartan: laterales primero, base la última.
fn conjunto(base: &Path) -> [PathBuf; 3] {
    [
        lateral(base, LATERALES[0]),
        lateral(base, LATERALES[1]),
        base.to_path_buf(),
    ]
}

/// ¿Existe algo en `ruta`? Sin seguir enlaces: un enlace roto también ocupa el nombre.
fn existe(ruta: &Path) -> Result<bool, ErrorAlmacen> {
    match fs::symlink_metadata(ruta) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io("no se pudo consultar", ruta, &e)),
    }
}

fn no_se_pisa(ruta: &Path, detalle: &str) -> ErrorAlmacen {
    ErrorAlmacen::Io {
        operacion: "no se pisa".to_owned(),
        ruta: ruta.display().to_string(),
        detalle: detalle.to_owned(),
    }
}

/// Mueve `de` a `a` si `de` existe; jamás pisa `a` (en POSIX `rename` sustituiría el destino en
/// silencio).
fn mover(de: &Path, a: &Path) -> Result<(), ErrorAlmacen> {
    if !existe(de)? {
        return Ok(());
    }
    if existe(a)? {
        return Err(no_se_pisa(a, "el destino ya existe"));
    }
    fs::rename(de, a).map_err(|e| io("no se pudo renombrar", de, &e))
}

/// El primer número de apartado cuyo conjunto (base y laterales) está libre.
///
/// # Errors
/// [`ErrorAlmacen::Io`] si no se puede consultar un nombre o no queda ninguno libre.
pub fn apartado_libre(base: &Path) -> Result<u32, ErrorAlmacen> {
    for n in 0..MAX_APARTADOS {
        let mut libre = true;
        for f in conjunto(&apartada(base, n)) {
            if existe(&f)? {
                libre = false;
                break;
            }
        }
        if libre {
            return Ok(n);
        }
    }
    Err(ErrorAlmacen::Io {
        operacion: "no queda nombre libre para apartar la base".to_owned(),
        ruta: base.display().to_string(),
        detalle: format!("hay {MAX_APARTADOS} apartados sin retirar"),
    })
}

/// Exige que `ruta` tenga la huella `esperada`.
fn comprobar_huella(ruta: &Path, esperada: Huella, que: &str) -> Result<(), ErrorAlmacen> {
    let huella = Huella::de_fichero(ruta).map_err(|e| io("no se pudo leer", ruta, &e))?;
    if huella == esperada {
        Ok(())
    } else {
        Err(ErrorAlmacen::Migracion {
            paso: PASO.to_owned(),
            detalle: format!("{que} no coincide con la huella anotada de la copia"),
        })
    }
}

/// Paso 1: copia `copia` a [`temporal`] junto a `base` y lo verifica (ver la cabecera). Borra
/// antes los restos de un temporal anterior y, si algo falla, el temporal a medias.
///
/// # Errors
/// [`ErrorAlmacen::Io`] si la copia o la sincronización fallan; [`ErrorAlmacen::Migracion`] si el
/// temporal no tiene la huella anotada o no pasa `integrity_check`; [`ErrorAlmacen::Sqlite`] si no
/// se puede abrir como base.
pub fn copiar_a_temporal(
    cerrojo: &Testigo,
    copia: &Path,
    huella: Huella,
    base: &Path,
) -> Result<(), ErrorAlmacen> {
    borrar_temporal(cerrojo, base)?;
    let tmp = temporal(base);
    let hecho = crate::escritura_atomica::copiar_privada(copia, &tmp)
        .map_err(|e| io("no se pudo copiar la copia previa a", &tmp, &e))
        .and_then(|_| sincronizar(&tmp))
        .and_then(|()| verificar(&tmp, huella));
    if hecho.is_err() {
        // Un temporal que no pasó la verificación no debe poder colocarse nunca.
        let _ = borrar_temporal(cerrojo, base);
    }
    hecho
}

/// Verifica el temporal: huella, integridad y huella otra vez.
fn verificar(tmp: &Path, huella: Huella) -> Result<(), ErrorAlmacen> {
    comprobar_huella(tmp, huella, "el temporal")?;
    {
        // En solo lectura: comprobarla no puede escribir en ella. Deja sus laterales vacíos, que
        // se borran justo después (son del temporal, no de la base).
        let c = Conexion::abrir(tmp, ModoApertura::SoloLectura, Sincronizacion::Completa)?;
        let estado = una_cadena(&c, INTEGRITY_CHECK)?;
        if estado.as_deref() != Some("ok") {
            return Err(ErrorAlmacen::Migracion {
                paso: PASO.to_owned(),
                detalle: format!("la copia no pasa integrity_check: {estado:?}"),
            });
        }
    }
    for sufijo in LATERALES {
        borrar_si_existe(&lateral(tmp, sufijo))?;
    }
    comprobar_huella(tmp, huella, "el temporal tras verificarlo")
}

/// Paso 2: aparta la base y sus laterales al apartado `n` (ver la cabecera). Idempotente: lo ya
/// apartado no se vuelve a mover; nunca pisa un apartado.
///
/// # Errors
/// [`ErrorAlmacen::Io`] si un renombrado falla (en Windows, con la base abierta por otro proceso)
/// o un destino está ocupado; si al final no está la base apartada (no había base).
pub fn apartar(_cerrojo: &Testigo, base: &Path, n: u32) -> Result<(), ErrorAlmacen> {
    let destino = apartada(base, n);
    for (de, a) in conjunto(base).iter().zip(conjunto(&destino).iter()) {
        mover(de, a)?;
    }
    sincronizar_directorio_de(base);
    if existe(&destino)? {
        Ok(())
    } else {
        Err(ErrorAlmacen::Io {
            operacion: "no hay base que apartar".to_owned(),
            ruta: base.display().to_string(),
            detalle: "ni en su sitio ni apartada".to_owned(),
        })
    }
}

/// Paso 3: renombra el temporal a la base. Exige que la base y sus laterales estén fuera y que el
/// temporal conserve la huella anotada.
///
/// # Errors
/// [`ErrorAlmacen::Io`] si la base o un lateral siguen en su sitio, o si el renombrado falla;
/// [`ErrorAlmacen::Migracion`] si el temporal no tiene la huella.
pub fn colocar(_cerrojo: &Testigo, base: &Path, huella: Huella) -> Result<(), ErrorAlmacen> {
    for f in conjunto(base) {
        if existe(&f)? {
            // Un `-wal` viejo junto a la base restaurada se aplicaría sobre ella.
            return Err(no_se_pisa(
                &f,
                "la base o un lateral suyo sigue en su sitio",
            ));
        }
    }
    let tmp = temporal(base);
    comprobar_huella(&tmp, huella, "el temporal")?;
    renombrar_duradero(&tmp, base)
        .map_err(|e| io("no se pudo renombrar el temporal a", base, &e))?;
    Ok(())
}

/// Deshace [`apartar`]: devuelve lo apartado `n` a su sitio, la base la primera (así nunca queda
/// un lateral devuelto sin su base). Idempotente; nunca pisa.
///
/// # Errors
/// [`ErrorAlmacen::Io`] si un sitio está ocupado o un renombrado falla.
pub fn devolver(_cerrojo: &Testigo, base: &Path, n: u32) -> Result<(), ErrorAlmacen> {
    let origen = apartada(base, n);
    for (de, a) in conjunto(&origen)
        .iter()
        .rev()
        .zip(conjunto(base).iter().rev())
    {
        mover(de, a)?;
    }
    sincronizar_directorio_de(base);
    Ok(())
}

/// Borra el temporal de una restauración de `base` y sus laterales, si existen. Es lo único que
/// borra este módulo: una copia de la copia, que sigue intacta en su carpeta `pre-<versión>/`.
///
/// # Errors
/// [`ErrorAlmacen::Io`] si un borrado falla.
pub fn borrar_temporal(_cerrojo: &Testigo, base: &Path) -> Result<(), ErrorAlmacen> {
    let tmp = temporal(base);
    for sufijo in ["", LATERALES[0], LATERALES[1]] {
        borrar_si_existe(&lateral(&tmp, sufijo))?;
    }
    Ok(())
}

/// Lo que hay en disco de una restauración, para decidir tras un corte. Datos planos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observacion {
    /// La base: `None` si no está; `Some(es la copia)`, con «es la copia» = su huella es la de la
    /// copia anotada.
    pub base: Option<bool>,
    /// ¿Está el `-wal` o el `-shm` de la base en su sitio?
    pub laterales: bool,
    /// El temporal: `None` si no está; `Some(intacto)`, con «intacto» = tiene la huella anotada.
    pub temporal: Option<bool>,
    /// ¿Está la base apartada `n` (su fichero principal)?
    pub apartada: bool,
    /// ¿Hay algún fichero apartado cuyo sitio de vuelta está ocupado? (Devolver pisaría.)
    pub conflicto: bool,
}

/// Observa la restauración de `base` con apartado `n` y copia de huella `huella`. Lee las huellas
/// de la base y del temporal si existen (una vez cada una).
///
/// # Errors
/// [`ErrorAlmacen::Io`] si un fichero existe pero no se puede consultar o leer.
pub fn observar(base: &Path, n: u32, huella: Huella) -> Result<Observacion, ErrorAlmacen> {
    let es_la_copia = |ruta: &Path| -> Result<Option<bool>, ErrorAlmacen> {
        if !existe(ruta)? {
            return Ok(None);
        }
        let h = Huella::de_fichero(ruta).map_err(|e| io("no se pudo leer", ruta, &e))?;
        Ok(Some(h == huella))
    };
    let mut laterales = false;
    for sufijo in LATERALES {
        laterales |= existe(&lateral(base, sufijo))?;
    }
    let apartado = apartada(base, n);
    let mut conflicto = false;
    for (de, a) in conjunto(&apartado).iter().zip(conjunto(base).iter()) {
        conflicto |= existe(de)? && existe(a)?;
    }
    Ok(Observacion {
        base: es_la_copia(base)?,
        laterales,
        temporal: es_la_copia(&temporal(base))?,
        apartada: existe(&apartado)?,
        conflicto,
    })
}
