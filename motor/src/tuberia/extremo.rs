//! Extremo de la tubería y ruta del token: porte de `src/daemon/rutas-ipc.js`.
//!
//! FUENTE ÚNICA del lado Rust (contrato `docs/daemon-ipc.md` §1): cliente y, más
//! adelante, servidor derivan el extremo con estas funciones. Si cada lado
//! recalculara el hash por su cuenta, una diferencia mínima (mayúsculas, separadores)
//! los haría buscarse en extremos distintos y el arranque automático levantaría
//! demonios duplicados en silencio.
//!
//! El extremo es `sha256(usuario + "|" + ruta absoluta de la base)` en hexadecimal,
//! 12 primeros caracteres; en Windows la ruta va en minúsculas (el sistema de
//! ficheros no distingue `C:\Users` de `c:\users`: es el mismo corpus). Hay que dar
//! EXACTAMENTE el mismo texto que Node: la ruta pasa por [`ContextoRutas::resolver`],
//! que reproduce `path.resolve`.
//!
//! Puerta pública: [`Instancia`], [`resolver_instancia`], [`hash_instancia`], [`carpeta_de_la_base`],
//! [`ruta_registro`].

use super::compat_node::{ContextoRutas, Plataforma};
use crate::cifra::{hex_codificar, sha256};
use crate::compat_js::a_minusculas;
use crate::config::Config;
use crate::error::ErrorTuberia;
use crate::temporal::directorio_temporal;
use std::path::PathBuf;

/// Carpeta de la base de datos: donde viven el token, el registro y el resto del estado del demonio.
///
/// Por qué una función: la calculan el cliente (token), el demonio (registro) y el servicio de
/// arranque (ficha del registro en `status`); si cada uno recalculara `dirname(resolve(base))`
/// podrían mirar carpetas distintas.
pub fn carpeta_de_la_base(ctx: &ContextoRutas, ruta_bd: &str) -> String {
    ctx.directorio_de(&ctx.resolver(ruta_bd))
}

/// `daemon.log` del demonio que sirve `ruta_bd` (`daemonLogPath` de Node): junto a la base y al
/// token, así que dos corpus dan dos registros que no se mezclan.
pub fn ruta_registro(ctx: &ContextoRutas, ruta_bd: &str) -> PathBuf {
    PathBuf::from(carpeta_de_la_base(ctx, ruta_bd)).join("daemon.log")
}

/// Dónde vive una instancia del demonio: su extremo de tubería y su fichero de token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instancia {
    /// `\\.\pipe\sugo-engram-<hash>` (Windows) o `<directorio>/sugo-engram-<hash>.sock` (Unix).
    pub extremo: String,
    /// `daemon.token`, junto a la base de datos.
    pub ruta_token: PathBuf,
}

/// Hash corto (12 hexadecimales) de usuario + ruta absoluta de la base.
///
/// `ruta_bd` se resuelve con las reglas de Node de la plataforma del contexto y, en
/// Windows, se pasa a minúsculas. Por qué el usuario entra en el hash: aísla a dos
/// usuarios de la misma máquina (dos demonios independientes que no se pisan).
pub fn hash_instancia(ctx: &ContextoRutas, usuario: &str, ruta_bd: &str) -> String {
    let cruda = ctx.resolver(ruta_bd);
    let normal = if ctx.plataforma == Plataforma::Windows {
        a_minusculas(&cruda)
    } else {
        cruda
    };
    let digest = sha256(format!("{usuario}|{normal}").as_bytes());
    hex_codificar(&digest)[..12].to_string()
}

/// Extremo y ruta del token de la instancia que sirve `ruta_bd`.
///
/// `config` aporta `XDG_RUNTIME_DIR` y el directorio temporal (solo Unix); se pasa
/// explícito para no leer el entorno global dentro de la función.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si en Unix el directorio de ejecución existe pero es sospechoso
/// (enlace simbólico, ajeno o con permisos laxos: intento de secuestro del socket) o no se puede
/// crear.
pub fn resolver_instancia(
    ctx: &ContextoRutas,
    usuario: &str,
    ruta_bd: &str,
    config: &Config,
) -> Result<Instancia, ErrorTuberia> {
    let hash = hash_instancia(ctx, usuario, ruta_bd);
    let extremo = match ctx.plataforma {
        Plataforma::Windows => format!("\\\\.\\pipe\\sugo-engram-{hash}"),
        Plataforma::Posix => {
            let dir = directorio_ejecucion(config)?;
            format!("{}/sugo-engram-{hash}.sock", dir.trim_end_matches('/'))
        }
    };
    // Junto a la base a propósito: quien puede leer el token ya puede leer la base,
    // así que el token no amplía el perímetro (solo autentica al mismo dueño).
    let dir = carpeta_de_la_base(ctx, ruta_bd);
    let sep = if ctx.plataforma == Plataforma::Windows {
        '\\'
    } else {
        '/'
    };
    // `path.join(dir, 'daemon.token')`: `dir` ya sale normalizado de `resolver`, así que
    // solo falta no duplicar el separador cuando es una raíz (`C:\`, `/`).
    let ruta_token = if dir.ends_with(sep) {
        format!("{dir}daemon.token")
    } else {
        format!("{dir}{sep}daemon.token")
    };
    Ok(Instancia {
        extremo,
        ruta_token: PathBuf::from(ruta_token),
    })
}

/// Directorio del socket Unix: `XDG_RUNTIME_DIR` si es una carpeta privada del usuario actual
/// o, si no, una subcarpeta `sugo-engram` 0700 del directorio temporal. En Windows no se usa:
/// las tuberías con nombre no viven en el sistema de ficheros.
///
/// Por qué se valida `XDG_RUNTIME_DIR`: es una variable de entorno y cualquiera que lance el
/// proceso puede apuntarla a una carpeta ajena o abierta (p. ej. `/tmp`), donde otro usuario
/// plantaría un socket con nuestro nombre (el hash es derivable). Una carpeta que no pasa la
/// validación no es un error: se cae al camino de reserva, que ya se crea y valida. Cliente y
/// servidor calculan el extremo aquí, así que ambos hacen siempre la misma elección.
fn directorio_ejecucion(config: &Config) -> Result<String, ErrorTuberia> {
    if let Some(xdg) = config.texto("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        if validar_directorio_existente(
            xdg,
            sin_permisos_de_grupo_ni_otros,
            "sin permisos de grupo ni de otros",
        )
        .is_ok()
        {
            return Ok(xdg.to_string());
        }
    }
    let base = format!(
        "{}/sugo-engram",
        directorio_temporal(config, Plataforma::Posix)
    );
    asegurar_directorio_privado(&base)?;
    Ok(base)
}

/// Modo que acepta `XDG_RUNTIME_DIR`: lo crea el sistema (normalmente 0700) y basta con que
/// grupo y otros no tengan ningún permiso.
#[cfg(unix)]
fn sin_permisos_de_grupo_ni_otros(modo: u32) -> bool {
    modo & 0o077 == 0
}

/// Modo exacto de la carpeta de reserva que creamos nosotros.
#[cfg(unix)]
fn exactamente_0700(modo: u32) -> bool {
    modo & 0o777 == 0o700
}

/// Crea (o valida) el directorio del socket. Solo Unix: en Windows no hay nada que hacer.
///
/// FIX heredado de la revisión de seguridad de Node (TOCTOU y enlaces): el directorio
/// se crea de forma NO recursiva y EXCLUSIVA. Si ya existía (o un tercero ganó la
/// carrera) se valida con `symlink_metadata` —sin seguir enlaces— que es un
/// directorio real, del usuario actual y 0700; nunca se acepta a ciegas. Un
/// `tmp/sugo-engram` ajeno, laxo o enlazado permitiría plantar un socket con nuestro
/// nombre (el hash es derivable) y hacer de intermediario.
#[cfg(unix)]
fn asegurar_directorio_privado(base: &str) -> Result<(), ErrorTuberia> {
    use std::os::unix::fs::DirBuilderExt;

    match std::fs::DirBuilder::new().mode(0o700).create(base) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            return Err(ErrorTuberia::Internal(format!(
                "no se pudo crear el directorio del socket {base}: {e}"
            )))
        }
    }
    validar_directorio_existente(base, exactamente_0700, "700")
}

/// Valida SIN seguir enlaces que `base` es un directorio real, del usuario actual y con un modo
/// que `modo_valido` acepta (`esperado` solo se cita en el mensaje). Dueño único de esta
/// comprobación: la usan la carpeta de reserva y `XDG_RUNTIME_DIR`.
#[cfg(unix)]
fn validar_directorio_existente(
    base: &str,
    modo_valido: fn(u32) -> bool,
    esperado: &str,
) -> Result<(), ErrorTuberia> {
    use std::os::unix::fs::MetadataExt;

    let st = std::fs::symlink_metadata(base)
        .map_err(|e| ErrorTuberia::Internal(format!("no se pudo inspeccionar {base}: {e}")))?;
    if st.file_type().is_symlink() {
        return Err(ErrorTuberia::Internal(format!(
            "el directorio del socket {base} es un enlace simbólico: posible secuestro del canal local"
        )));
    }
    if !st.is_dir() {
        return Err(ErrorTuberia::Internal(format!(
            "{base} no es un directorio: posible manipulación del directorio del socket"
        )));
    }
    let uid = super::usuario::uid_real();
    if st.uid() != uid {
        return Err(ErrorTuberia::Internal(format!(
            "el directorio del socket {base} no es del usuario actual (uid {} frente a {uid})",
            st.uid()
        )));
    }
    if !modo_valido(st.mode() & 0o777) {
        return Err(ErrorTuberia::Internal(format!(
            "el directorio del socket {base} tiene permisos {:o} en vez de {esperado}",
            st.mode() & 0o777
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
fn validar_directorio_existente(
    _base: &str,
    _modo_valido: fn(u32) -> bool,
    _esperado: &str,
) -> Result<(), ErrorTuberia> {
    Ok(())
}

#[cfg(not(unix))]
fn sin_permisos_de_grupo_ni_otros(_modo: u32) -> bool {
    true
}

/// En Windows el extremo no usa directorio: esta rama no se alcanza nunca, pero el
/// código de la variante POSIX de `resolver_instancia` se compila en todas partes.
#[cfg(not(unix))]
fn asegurar_directorio_privado(_base: &str) -> Result<(), ErrorTuberia> {
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn hash_estable_para_vector_conocido() {
        // sha256("usuario|c:\datos\m.db")[..12]: el vector lo fija la prueba
        // diferencial contra Node; aquí solo se comprueba forma y determinismo.
        let ctx = ContextoRutas::nuevo(Plataforma::Windows, r"C:\x");
        let a = hash_instancia(&ctx, "u", r"C:\Datos\M.db");
        let b = hash_instancia(&ctx, "u", r"c:\datos\m.DB");
        assert_eq!(a, b, "Windows no distingue mayúsculas");
        assert_eq!(a.len(), 12);
        let p = ContextoRutas::nuevo(Plataforma::Posix, "/x");
        assert_ne!(
            hash_instancia(&p, "u", "/Datos/M.db"),
            hash_instancia(&p, "u", "/datos/m.db"),
            "POSIX sí distingue mayúsculas"
        );
    }

    #[test]
    fn instancia_windows() {
        let ctx = ContextoRutas::nuevo(Plataforma::Windows, r"C:\x");
        let i = resolver_instancia(&ctx, "u", r"C:\d\m.db", &Config::default()).unwrap();
        assert!(i.extremo.starts_with(r"\\.\pipe\sugo-engram-"));
        assert_eq!(i.ruta_token, PathBuf::from(r"C:\d\daemon.token"));
        let raiz = resolver_instancia(&ctx, "u", r"C:\m.db", &Config::default()).unwrap();
        assert_eq!(raiz.ruta_token, PathBuf::from(r"C:\daemon.token"));
    }

    /// Carpeta de prueba con el modo dado (en Windows no hay modos y no se toca).
    fn carpeta_con_modo(modo: u32) -> crate::almacen::pruebas_comunes::Carpeta {
        let c = crate::almacen::pruebas_comunes::Carpeta::nueva();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(c.ruta(), std::fs::Permissions::from_mode(modo)).unwrap();
        }
        #[cfg(not(unix))]
        let _ = modo;
        c
    }

    #[test]
    fn instancia_posix_con_xdg() {
        let xdg = carpeta_con_modo(0o700);
        let ctx = ContextoRutas::nuevo(Plataforma::Posix, "/x");
        let ruta = xdg.ruta().to_string_lossy().into_owned();
        let cfg = Config::desde_pares([("XDG_RUNTIME_DIR", ruta.as_str())]);
        let i = resolver_instancia(&ctx, "u", "/d/m.db", &cfg).unwrap();
        assert!(i.extremo.starts_with(&format!("{ruta}/sugo-engram-")));
        assert!(i.extremo.ends_with(".sock"));
        assert_eq!(i.ruta_token, PathBuf::from("/d/daemon.token"));
    }

    /// Una carpeta de `XDG_RUNTIME_DIR` con permisos para grupo u otros (o que no existe) no se
    /// usa: el socket cae a la reserva `<tmp>/sugo-engram`, igual para cliente y servidor.
    #[cfg(unix)]
    #[test]
    fn xdg_abierto_o_inexistente_cae_a_la_reserva() {
        let tmp = carpeta_con_modo(0o700);
        let abierta = carpeta_con_modo(0o755);
        let ctx = ContextoRutas::nuevo(Plataforma::Posix, "/x");
        let tmp_ruta = tmp.ruta().to_string_lossy().into_owned();
        let reserva = format!("{tmp_ruta}/sugo-engram/sugo-engram-");
        for xdg in [
            abierta.ruta().to_string_lossy().into_owned(),
            format!("{tmp_ruta}/no-existe"),
        ] {
            let cfg = Config::desde_pares([
                ("XDG_RUNTIME_DIR", xdg.as_str()),
                ("TMPDIR", tmp_ruta.as_str()),
            ]);
            let i = resolver_instancia(&ctx, "u", "/d/m.db", &cfg).unwrap();
            assert!(i.extremo.starts_with(&reserva), "{xdg}: {}", i.extremo);
            let de_nuevo = resolver_instancia(&ctx, "u", "/d/m.db", &cfg).unwrap();
            assert_eq!(i.extremo, de_nuevo.extremo, "cliente y servidor coinciden");
        }
    }
}
