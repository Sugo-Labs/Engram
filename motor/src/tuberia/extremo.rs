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
//! [`ruta_registro`], [`carpeta_de_los_hooks`] y, para convivir con la 5.0 y la 5.1, [`anterior`].

pub mod anterior;

use super::compat_node::{ContextoRutas, Plataforma};
use crate::cifra::{hex_codificar, sha256};
use crate::compat_js::a_minusculas;
use crate::config::Config;
use crate::error::ErrorTuberia;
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

/// `run/` junto a la base: el socket de Unix.
const CARPETA_DEL_SOCKET: &str = "run";

/// Carpeta de los cerrojos y buzones de los hooks de la base `ruta_bd`: junto a ella, como el resto
/// del estado del demonio, que los comparte con ellos.
///
/// DIFERENCIA DELIBERADA CON NODE: Node los deja en la carpeta temporal del sistema con un nombre
/// que cualquiera puede calcular; en un equipo con varias cuentas otra podía callar los avisos o
/// meter texto en el buzón que lee el agente.
pub fn carpeta_de_los_hooks(ctx: &ContextoRutas, ruta_bd: &str) -> PathBuf {
    PathBuf::from(carpeta_de_la_base(ctx, ruta_bd)).join("hooks")
}

/// Dónde vive una instancia del demonio: su extremo de tubería y su fichero de token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instancia {
    /// `\\.\pipe\sugo-engram-<hash>` (Windows) o `<carpeta>/sugo-engram-<hash>.sock` (Unix).
    pub extremo: String,
    /// `daemon.token`, junto a la base de datos.
    pub ruta_token: PathBuf,
    /// El socket que usarían la 5.0 y la 5.1 ([`anterior`]), si no es el mismo. Solo Unix.
    pub anterior: Option<String>,
}

impl Instancia {
    /// El extremo en el que hay que buscar al demonio ahora: el suyo o, solo si ahí no hay nada, el
    /// de una versión anterior que siga viva.
    ///
    /// Un sitio ocupado por lo que sea manda siempre sobre el anterior: si no es nuestro demonio,
    /// es un error que se tiene que ver.
    pub(super) fn donde_buscar(&self) -> &str {
        let libre = || {
            std::fs::symlink_metadata(&self.extremo)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        };
        match &self.anterior {
            Some(anterior) if libre() && anterior::hay_socket(anterior) => anterior,
            _ => &self.extremo,
        }
    }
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
/// `config` aporta `XDG_RUNTIME_DIR` y, en macOS, `TMPDIR`; se pasa explícito para no leer el
/// entorno global dentro de la función.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si en Unix la carpeta del socket existe pero no vale (un enlace, de
/// otra cuenta o que no se deja cerrar). Si no existe no se crea aquí ([`crear_carpeta_del_socket`]):
/// no hay demonio, y buscarlo no debe dejar nada en una carpeta que quizá ni es una instalación.
pub fn resolver_instancia(
    ctx: &ContextoRutas,
    usuario: &str,
    ruta_bd: &str,
    config: &Config,
) -> Result<Instancia, ErrorTuberia> {
    let hash = hash_instancia(ctx, usuario, ruta_bd);
    let (extremo, anterior) = match ctx.plataforma {
        Plataforma::Windows => (format!("\\\\.\\pipe\\sugo-engram-{hash}"), None),
        Plataforma::Posix => {
            let nombre = format!("sugo-engram-{hash}.sock");
            let extremo = socket_de_unix(config, &carpeta_de_la_base(ctx, ruta_bd), &nombre)?;
            // Si no cabe, tampoco aquellas versiones podían escuchar ahí.
            let anterior = Some(anterior::socket_anterior(
                config,
                &nombre,
                &carpeta_privada_del_usuario,
            ))
            .filter(|a| cabe_en_sun_path(a) && *a != extremo);
            (extremo, anterior)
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
        anterior,
    })
}

/// Bytes que admite la ruta de un socket de Unix (`sun_path`), con su cero final.
const LARGO_DE_SUN_PATH: usize = if cfg!(target_os = "macos") { 104 } else { 108 };

/// ¿Cabe `ruta` como dirección de un socket? El cero final también ocupa.
fn cabe_en_sun_path(ruta: &str) -> bool {
    ruta.len() < LARGO_DE_SUN_PATH
}

/// Dónde va el socket de Unix: la carpeta y su ruta completa.
///
/// Es una regla pura de la configuración, la base y la longitud de la ruta: cliente y demonio la
/// calculan por separado y tienen que llegar al mismo sitio. Por eso, si la carpeta elegida no
/// sirve, es un error y nunca se prueba otra: quien la ocupara mandaría a cada uno a un sitio
/// distinto, o al suyo.
///
/// 1. `XDG_RUNTIME_DIR`, si `es_privada`.
/// 2. En macOS, `sugo-engram` dentro de `TMPDIR`, si `es_privada`: allí es una carpeta por usuario.
/// 3. `run/` junto a la base.
/// 4. `/tmp/sugo-engram-<uid>/`, si la anterior no cabe en `sun_path`.
///
/// DIFERENCIA DELIBERADA CON NODE: Node cae siempre a `<tmp>/sugo-engram`, un nombre igual para
/// todas las cuentas en una carpeta de todos: la primera que lo crea deja a las demás sin demonio.
fn lugar_del_socket(
    config: &Config,
    carpeta_de_la_base: &str,
    nombre: &str,
    uid: u32,
    en_macos: bool,
    es_privada: &dyn Fn(&str) -> bool,
) -> (String, bool) {
    let en = |dir: &str| format!("{}/{nombre}", dir.trim_end_matches('/'));
    let variable = |clave: &str| {
        config
            .texto(clave)
            .filter(|v| !v.is_empty() && es_privada(v))
    };
    if let Some(ruta) = variable("XDG_RUNTIME_DIR")
        .map(en)
        .filter(|r| cabe_en_sun_path(r))
    {
        return (ruta, false);
    }
    if en_macos {
        let dentro = |t: &str| en(&format!("{}/sugo-engram", t.trim_end_matches('/')));
        if let Some(ruta) = variable("TMPDIR")
            .map(dentro)
            .filter(|r| cabe_en_sun_path(r))
        {
            return (ruta, true);
        }
    }
    let junto_a_la_base = en(&format!(
        "{}/{CARPETA_DEL_SOCKET}",
        carpeta_de_la_base.trim_end_matches('/')
    ));
    if cabe_en_sun_path(&junto_a_la_base) {
        return (junto_a_la_base, true);
    }
    (en(&format!("/tmp/sugo-engram-{uid}")), true)
}

/// La ruta del socket, con su carpeta comprobada si ya existe.
fn socket_de_unix(
    config: &Config,
    carpeta_de_la_base: &str,
    nombre: &str,
) -> Result<String, ErrorTuberia> {
    let (ruta, propia) = lugar_del_socket(
        config,
        carpeta_de_la_base,
        nombre,
        uid_del_proceso(),
        cfg!(target_os = "macos"),
        &carpeta_privada_del_usuario,
    );
    if propia {
        if let Some((carpeta, _)) = ruta.rsplit_once('/') {
            if std::fs::symlink_metadata(carpeta).is_ok() {
                comprobar_directorio_privado(carpeta)?;
            }
        }
    }
    Ok(ruta)
}

#[cfg(unix)]
use super::usuario::uid_real as uid_del_proceso;

/// En Windows el extremo no usa carpetas; la variante POSIX se compila igual para probarla.
#[cfg(not(unix))]
fn uid_del_proceso() -> u32 {
    0
}

/// ¿Es `ruta` una carpeta de verdad, del usuario y cerrada a los demás? Es una variable de entorno:
/// puede apuntar a una carpeta abierta (`/tmp`) en la que otra cuenta plante un socket con nuestro
/// nombre.
#[cfg(unix)]
fn carpeta_privada_del_usuario(ruta: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    crate::carpeta_privada::unix::abrir_sin_seguir(ruta.as_ref())
        .and_then(|f| f.metadata())
        .is_ok_and(|m| m.uid() == uid_del_proceso() && m.mode() & 0o077 == 0)
}

#[cfg(not(unix))]
fn carpeta_privada_del_usuario(_ruta: &str) -> bool {
    true
}

/// Crea la carpeta del socket `extremo`, cerrada desde la propia creación, o comprueba la que haya.
/// Lo llama quien va a escuchar en él.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si no se puede crear o la que hay no vale ([`resolver_instancia`]).
#[cfg(unix)]
pub(super) fn crear_carpeta_del_socket(extremo: &str) -> Result<(), ErrorTuberia> {
    let Some((carpeta, _)) = extremo.rsplit_once('/').filter(|(c, _)| !c.is_empty()) else {
        return Ok(());
    };
    match crate::carpeta_privada::crear(carpeta.as_ref()) {
        Ok(true) => Ok(()),
        Ok(false) => comprobar_directorio_privado(carpeta),
        // Lo que ocupa el sitio lo describe la comprobación; el resto es un fallo del disco.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            comprobar_directorio_privado(carpeta)
        }
        Err(e) => Err(ErrorTuberia::Internal(format!(
            "no se pudo crear la carpeta de la conexión con el demonio {carpeta}: {e}"
        ))),
    }
}

/// Comprueba la carpeta del socket: una carpeta de verdad (sin seguir un enlace), del usuario y
/// cerrada. Todo se mira sobre lo abierto, así que nadie la puede cambiar entre la comprobación y
/// la respuesta.
#[cfg(unix)]
fn comprobar_directorio_privado(carpeta: &str) -> Result<(), ErrorTuberia> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let no_vale = |motivo: String| {
        ErrorTuberia::Internal(format!(
            "no se puede usar {carpeta} para la conexión con el demonio: {motivo}. Otra cuenta de este equipo podría hacerse pasar por Engram ahí, así que no se busca otro sitio. Quítala con `sudo rm -rf '{carpeta}'` y vuelve a intentarlo"
        ))
    };
    let abierta = crate::carpeta_privada::unix::abrir_sin_seguir(carpeta.as_ref())
        .map_err(|e| no_vale(format!("es un enlace o no es una carpeta ({e})")))?;
    let leer = || {
        abierta
            .metadata()
            .map_err(|e| no_vale(format!("no se pudo mirar ({e})")))
    };
    let meta = leer()?;
    let uid = uid_del_proceso();
    if meta.uid() != uid {
        return Err(no_vale(format!(
            "es de otra cuenta (uid {} y tú eres {uid})",
            meta.uid()
        )));
    }
    if meta.mode() & 0o077 == 0 {
        return Ok(());
    }
    // Es nuestra: se cierra. Un disco que no guarda permisos la deja igual.
    let _ = abierta.set_permissions(std::fs::Permissions::from_mode(0o700));
    let modo = leer()?.mode() & 0o777;
    if modo & 0o077 == 0 {
        Ok(())
    } else {
        Err(ErrorTuberia::Internal(en_otro_disco(
            carpeta,
            &format!("no guarda los permisos y la deja abierta a otras cuentas ({modo:o})"),
        )))
    }
}

/// Lo que se dice cuando el disco de `carpeta` (exFAT, `/mnt/c` en WSL, un volumen compartido) no
/// sirve para la conexión: `motivo` es lo que no hace. Quitar la carpeta ahí no arregla nada.
#[cfg(unix)]
pub(super) fn en_otro_disco(carpeta: &str, motivo: &str) -> String {
    format!(
        "no se puede usar {carpeta} para la conexión con el demonio: ese disco {motivo}. Usa una carpeta tuya y cerrada en otro disco: créala con `mkdir -m 700 \"$HOME/.engram-run\"`, pon `export XDG_RUNTIME_DIR=\"$HOME/.engram-run\"` en el arranque de tu sesión y vuelve a intentarlo"
    )
}

#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "misma firma que en Unix, donde la carpeta puede no valer"
)]
fn comprobar_directorio_privado(_carpeta: &str) -> Result<(), ErrorTuberia> {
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

    /// Carpeta de prueba con el modo dado (en Windows no hay modos y no se toca). Corta: si el socket
    /// no cabe en ella, su sitio es otro.
    fn carpeta_con_modo(modo: u32) -> crate::almacen::pruebas_comunes::Carpeta {
        let c = crate::almacen::pruebas_comunes::Carpeta::corta("extremo");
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

    fn lugar(pares: &[(&str, &str)], base: &str, en_macos: bool) -> (String, bool) {
        let config = Config::desde_pares(pares.iter().copied());
        // Privadas, las que lo dicen en su nombre.
        lugar_del_socket(&config, base, "s.sock", 1000, en_macos, &|r| {
            r.contains("privada")
        })
    }

    #[test]
    fn el_lugar_del_socket_depende_solo_de_lo_que_ven_cliente_y_demonio() {
        let xdg = ("XDG_RUNTIME_DIR", "/privada/1000/");
        let tmp = ("TMPDIR", "/privada/T/");
        assert_eq!(lugar(&[xdg], "/d", false).0, "/privada/1000/s.sock");
        assert_eq!(lugar(&[xdg, tmp], "/d", true).0, "/privada/1000/s.sock");
        // Sin `XDG_RUNTIME_DIR` que valga, junto a la base: ni el `TMPDIR` de Linux cuenta.
        for pares in [&[][..], &[tmp], &[("XDG_RUNTIME_DIR", "/tmp"), tmp]] {
            assert_eq!(lugar(pares, "/d", false), ("/d/run/s.sock".into(), true));
        }
        assert_eq!(lugar(&[], "/", false).0, "/run/s.sock");
        // En macOS, su `TMPDIR` si es privado; si no, la misma regla.
        assert_eq!(
            lugar(&[tmp], "/d", true),
            ("/privada/T/sugo-engram/s.sock".into(), true)
        );
        assert_eq!(lugar(&[("TMPDIR", "/tmp")], "/d", true).0, "/d/run/s.sock");
    }

    #[test]
    fn una_ruta_que_no_cabe_va_a_la_carpeta_del_usuario_en_tmp() {
        // `/` + relleno + `/run/s.sock`: la última que cabe deja sitio para el cero final.
        let base =
            |largo: usize| format!("/{}", "a".repeat(largo - "/".len() - "/run/s.sock".len()));
        let justa = lugar(&[], &base(LARGO_DE_SUN_PATH - 1), false).0;
        assert_eq!(justa.len(), LARGO_DE_SUN_PATH - 1);
        assert_eq!(
            lugar(&[], &base(LARGO_DE_SUN_PATH), false),
            ("/tmp/sugo-engram-1000/s.sock".into(), true)
        );
        let larga = format!("/privada/{}", "x".repeat(LARGO_DE_SUN_PATH));
        assert_eq!(
            lugar(
                &[("XDG_RUNTIME_DIR", &larga), ("TMPDIR", &larga)],
                "/d",
                true
            )
            .0,
            "/d/run/s.sock"
        );
    }

    /// La carpeta de `XDG_RUNTIME_DIR` abierta o inexistente no se usa. Buscar al demonio no crea
    /// nada; al escuchar, la de reserva nace cerrada y el cliente calcula lo mismo que antes.
    #[cfg(unix)]
    #[test]
    fn un_xdg_que_no_vale_lleva_el_socket_junto_a_la_base() {
        use std::os::unix::fs::PermissionsExt;
        let casa = carpeta_con_modo(0o755);
        let casa_ruta = casa.ruta().to_string_lossy().into_owned();
        let base = format!("{casa_ruta}/data/m.db");
        let ctx = ContextoRutas::nuevo(Plataforma::Posix, "/x");
        for xdg in [casa_ruta.clone(), format!("{casa_ruta}/no-existe")] {
            let cfg = Config::desde_pares([("XDG_RUNTIME_DIR", xdg.as_str())]);
            let i = resolver_instancia(&ctx, "u", &base, &cfg).unwrap();
            assert!(i
                .extremo
                .starts_with(&format!("{casa_ruta}/data/run/sugo-engram-")));
            assert!(!casa.ruta().join("data").exists());
            crear_carpeta_del_socket(&i.extremo).unwrap();
            assert_eq!(resolver_instancia(&ctx, "u", &base, &cfg).unwrap(), i);
            crear_carpeta_del_socket(&i.extremo).unwrap();
            for c in ["data", "data/run"] {
                let m = std::fs::metadata(casa.ruta().join(c)).unwrap();
                assert_eq!(m.permissions().mode() & 0o077, 0, "{c}");
            }
            std::fs::remove_dir_all(casa.ruta().join("data")).unwrap();
        }
    }

    /// Una carpeta nuestra que se quedó abierta se cierra; un enlace o un fichero en su sitio, no.
    #[cfg(unix)]
    #[test]
    fn la_carpeta_del_socket_ocupada_es_un_error_claro() {
        use std::os::unix::fs::PermissionsExt;
        let c = carpeta_con_modo(0o700);
        let en = |n: &str| c.ruta().join(n).to_string_lossy().into_owned();
        std::fs::create_dir(en("abierta")).unwrap();
        std::fs::set_permissions(en("abierta"), std::fs::Permissions::from_mode(0o755)).unwrap();
        comprobar_directorio_privado(&en("abierta")).unwrap();
        let modo = std::fs::metadata(en("abierta"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(modo & 0o777, 0o700);
        std::os::unix::fs::symlink(en("abierta"), en("enlace")).unwrap();
        std::fs::write(en("fichero"), "x").unwrap();
        for ocupada in ["enlace", "fichero"] {
            for e in [
                comprobar_directorio_privado(&en(ocupada)).unwrap_err(),
                crear_carpeta_del_socket(&en(&format!("{ocupada}/s.sock"))).unwrap_err(),
            ] {
                let e = e.to_string();
                assert!(e.contains(&en(ocupada)) && e.contains("sudo rm -rf"), "{e}");
            }
        }
        // Lo que falla es el disco: quitar la carpeta no arregla nada.
        let e = en_otro_disco(&en("run"), "no guarda los permisos");
        assert!(e.contains("XDG_RUNTIME_DIR") && !e.contains("sudo"), "{e}");
        // De otra cuenta: la raíz del sistema es de root (si la prueba no corre como root).
        if uid_del_proceso() != 0 {
            let e = comprobar_directorio_privado("/").unwrap_err().to_string();
            assert!(e.contains("otra cuenta"), "{e}");
        }
    }
}
