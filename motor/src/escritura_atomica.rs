//! Escritura atómica de un fichero entero: único dueño de la regla «o queda el contenido viejo
//! completo o el nuevo completo, nunca a medias».
//!
//! Un corte (apagón, proceso matado, disco lleno) a mitad de un `std::fs::write` deja el destino
//! TRUNCADO: ajustes del usuario, instrucciones o el `.env` quedarían ilegibles. Aquí se escribe
//! en un temporal del mismo directorio, se sincroniza a disco y se renombra encima: el renombrado
//! dentro de un volumen reemplaza el destino de una sola vez, también en Windows.
//!
//! También es el dueño de las dos mitades de «dejar un fichero a salvo» que comparten quienes
//! COPIAN un fichero a un temporal vecino y lo verifican antes de colocarlo (descarga de modelos,
//! actualizador, copia previa y restauración de la base, relevo): [`sincronizar_fichero`] (volcar a
//! disco un fichero ya escrito) y [`renombrar_duradero`] (renombrar y hacer duradero el cambio).
//! Qué se verifica, el sufijo del temporal, si un parcial se conserva para reanudar y cuándo se
//! borra el temporal tras un fallo es de cada sitio: depende de su protocolo (diario, reanudación).
//!
//! Puerta pública: [`escribir`], [`escribir_privado`], [`escribir_con_modo`], [`sincronizar_fichero`],
//! [`renombrar_duradero`] y [`sincronizar_directorio_de`]; y, solo
//! dentro del crate, `crear_privado` (la creación exclusiva con permisos restringidos desde el
//! primer instante, que comparten el temporal de [`escribir_privado`] y el testigo del demonio).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Cota de saltos al seguir una cadena de enlaces simbólicos: un ciclo no debe colgar el proceso.
const MAX_SALTOS_ENLACE: usize = 40;

/// Distingue los temporales de varias escrituras simultáneas del mismo proceso.
static CONTADOR: AtomicU64 = AtomicU64::new(0);

/// Escribe `contenido` en `ruta` de forma atómica.
///
/// - Si `ruta` es un enlace simbólico se escribe sobre su destino real: sustituir el enlace por
///   un fichero normal rompería a quien lo apunta (p. ej. ajustes versionados en otro sitio).
/// - Si el destino existía, el temporal hereda sus permisos antes del renombrado: un fichero
///   privado (`0600`) no debe quedar legible por otros tras reescribirlo.
/// - Ante cualquier fallo se borra el temporal y se devuelve el error original; el destino no
///   se toca.
///
/// # Errors
///
/// Devuelve el `io::Error` de la primera operación que falle: carpeta destino inexistente o sin
/// permiso, disco lleno, fallo al sincronizar, o renombrado rechazado (p. ej. destino abierto en
/// exclusiva en Windows).
pub fn escribir(ruta: &Path, contenido: &[u8]) -> io::Result<()> {
    escribir_con(ruta, contenido, Permisos::DelDestino)
}

/// Escribe `contenido` en `ruta` de forma atómica y con un modo EXACTO de Unix (p. ej. `0o644`),
/// para ficheros que otro proceso o usuario debe poder leer (la definición de un servicio).
///
/// Como [`escribir`] salvo en los permisos, por dos causas raíz: con [`escribir`] un fichero nuevo
/// nace con lo que deje la máscara del proceso (`umask` restrictiva ⇒ ilegible para quien lo
/// consume) y uno ya existente arrastra sus permisos viejos. Aquí el modo se fija con `chmod` sobre
/// el temporal ANTES del renombrado, que la máscara no recorta. Pensado para contenido no secreto:
/// el temporal existe un instante con los permisos por defecto (para secretos, [`escribir_privado`]).
///
/// En plataformas sin modos de Unix (Windows) `modo` se ignora y se comporta como [`escribir`].
///
/// # Errors
///
/// Los de [`escribir`], más el del `chmod`.
pub fn escribir_con_modo(ruta: &Path, contenido: &[u8], modo: u32) -> io::Result<()> {
    escribir_con(ruta, contenido, Permisos::Modo(modo))
}

/// Qué permisos tiene el fichero final.
#[derive(Clone, Copy)]
enum Permisos {
    /// Los del destino anterior si existía (los normales del sistema si no).
    DelDestino,
    /// Un modo exacto de Unix, sea cual sea el destino anterior y la máscara del proceso.
    Modo(u32),
    /// Solo el usuario actual, sea cual sea el destino anterior.
    Privados,
}

/// Cuerpo común de [`escribir`] y [`escribir_privado`]: un solo dueño del flujo temporal,
/// sincronizado y renombrado.
fn escribir_con(ruta: &Path, contenido: &[u8], permisos: Permisos) -> io::Result<()> {
    let real = resolver_enlaces(ruta)?;
    let temporal = ruta_temporal(&real);
    match escribir_y_renombrar(&real, &temporal, contenido, permisos) {
        Ok(()) => Ok(()),
        Err(e) => {
            // El temporal es un resto nuestro: se limpia. Si tampoco se puede borrar, el error
            // que importa es el original, no este.
            let _ = fs::remove_file(&temporal);
            Err(e)
        }
    }
}

/// Escribe `contenido` en `ruta` de forma atómica y PRIVADA: para ficheros con secretos (la clave
/// privada del nodo de la Colmena).
///
/// Como [`escribir`] (mismo temporal, sincronizado y renombrado, mismo trato de enlaces
/// simbólicos) salvo en los permisos, por dos causas raíz:
///
/// - El temporal nace con permisos restringidos EN LA PROPIA CREACIÓN (`crear_privado`: `0600` en
///   Unix; en Windows, un descriptor que solo concede acceso al usuario actual). Crearlo normal y
///   restringirlo después dejaría una ventana en la que otro usuario puede leer el secreto, y en
///   Windows el modo de Unix no existe.
/// - NO se copian los permisos del destino anterior (al revés que [`escribir`]): el renombrado
///   sustituye el fichero y también su ACL, de modo que un fichero heredado con permisos abiertos
///   (el que escribía la versión de Node con la ACL de la carpeta) queda privado tras la primera
///   reescritura en lugar de arrastrar su apertura para siempre.
///
/// # Errors
///
/// Los de [`escribir`].
pub fn escribir_privado(ruta: &Path, contenido: &[u8]) -> io::Result<()> {
    escribir_con(ruta, contenido, Permisos::Privados)
}

/// Sigue los enlaces simbólicos hasta el destino real (aunque este aún no exista).
///
/// `canonicalize` fallaría con un enlace colgante, y ese caso (el destino aún no creado) es
/// válido al escribir; por eso se sigue la cadena a mano con cota.
fn resolver_enlaces(ruta: &Path) -> io::Result<PathBuf> {
    let mut actual = ruta.to_path_buf();
    for _ in 0..MAX_SALTOS_ENLACE {
        match fs::symlink_metadata(&actual) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let destino = fs::read_link(&actual)?;
                // Un destino relativo se interpreta desde la carpeta del propio enlace.
                actual = match actual.parent() {
                    Some(padre) => padre.join(destino),
                    None => destino,
                };
            }
            // No es enlace, no existe todavía u otro error de lectura de metadatos: la escritura
            // posterior informará de lo que corresponda.
            _ => return Ok(actual),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "demasiados enlaces simbólicos encadenados",
    ))
}

/// Nombre único del temporal, en el MISMO directorio que el destino (el renombrado atómico no
/// cruza volúmenes) y oculto para no ensuciar listados.
fn ruta_temporal(destino: &Path) -> PathBuf {
    let nombre = destino
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
    let temporal = format!(".{nombre}.{}.{n}.tmp", std::process::id());
    match destino.parent() {
        Some(padre) => padre.join(temporal),
        None => PathBuf::from(temporal),
    }
}

/// Cuerpo de [`escribir_con`]: temporal, volcado, sincronizado, permisos y renombrado.
fn escribir_y_renombrar(
    real: &Path,
    temporal: &Path,
    contenido: &[u8],
    permisos: Permisos,
) -> io::Result<()> {
    // Creación exclusiva en las TRES variantes de `Permisos` (dos con `create_new` directo y
    // `Privados` con `crear_privado`, que también es exclusiva): jamás se pisa un fichero ajeno
    // que casualmente tuviera ese nombre.
    let mut f = match permisos {
        Permisos::DelDestino | Permisos::Modo(_) => fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(temporal)?,
        Permisos::Privados => crear_privado(temporal)?,
    };
    f.write_all(contenido)?;
    // Sin `sync_all` el renombrado podría llegar a disco antes que los datos y, tras un corte,
    // el destino quedaría vacío.
    f.sync_all()?;
    drop(f);
    match permisos {
        Permisos::DelDestino => {
            if let Ok(meta) = fs::metadata(real) {
                fs::set_permissions(temporal, meta.permissions())?;
            }
        }
        // Ya nació privado y no se hereda nada del destino anterior (ver `escribir_privado`).
        Permisos::Privados => {}
        Permisos::Modo(modo) => poner_modo(temporal, modo)?,
    }
    renombrar_duradero(temporal, real)
}

/// Fija el modo exacto de `ruta` (Unix); sin efecto donde no existen los modos.
#[cfg(unix)]
fn poner_modo(ruta: &Path, modo: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(ruta, fs::Permissions::from_mode(modo))
}

/// Véase la versión de Unix.
#[cfg(not(unix))]
fn poner_modo(_ruta: &Path, _modo: u32) -> io::Result<()> {
    Ok(())
}

/// Vuelca a disco el contenido de un fichero YA escrito y cerrado.
///
/// En Windows `FlushFileBuffers` exige un manejador con permiso de escritura, y un fichero recién
/// copiado (`fs::copy`) no deja ninguno abierto: por eso se reabre así. Sin este vuelco el
/// renombrado posterior podría llegar a disco antes que los datos y, tras un corte, el destino
/// quedaría vacío.
///
/// # Errors
///
/// El `io::Error` al abrirlo o al sincronizarlo.
pub fn sincronizar_fichero(ruta: &Path) -> io::Result<()> {
    fs::OpenOptions::new().write(true).open(ruta)?.sync_all()
}

/// Renombra `de` a `a` (sustituyéndolo si existe, atómico dentro de un volumen) y sincroniza la
/// carpeta de `a`: sin esto, en POSIX el renombrado puede perderse tras un corte. No borra `de`
/// si falla: el sitio que llama decide si el temporal se limpia o se conserva (reanudación,
/// diario).
///
/// # Errors
///
/// El `io::Error` del renombrado; la sincronización de la carpeta es de mejor esfuerzo.
pub fn renombrar_duradero(de: &Path, a: &Path) -> io::Result<()> {
    fs::rename(de, a)?;
    sincronizar_directorio_de(a);
    Ok(())
}

/// Crea `ruta` EN EXCLUSIVA (falla si existe) con permisos restringidos al usuario actual desde la
/// propia llamada de creación, y la abre para escribir.
///
/// Unix: `O_CREAT|O_EXCL` con modo `0600`. Windows: `CREATE_NEW` con un descriptor de seguridad que
/// solo concede acceso al usuario del proceso (el modo de Unix no existe allí). La exclusividad
/// impide además seguir un enlace simbólico dejado en su sitio.
///
/// # Errors
///
/// El `io::Error` del sistema (`AlreadyExists` si el fichero ya estaba).
#[cfg(unix)]
pub(crate) fn crear_privado(ruta: &Path) -> io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(ruta)
}

/// Véase la versión de Unix.
///
/// # Errors
///
/// El `io::Error` del sistema (`AlreadyExists` si el fichero ya estaba).
#[cfg(windows)]
pub(crate) fn crear_privado(ruta: &Path) -> io::Result<fs::File> {
    use crate::tuberia::transporte::DescriptorUsuario;
    DescriptorUsuario::del_usuario_actual()
        .map_err(|e| io::Error::other(e.to_string()))?
        .crear_fichero_exclusivo(ruta)
}

/// Sincroniza a disco el directorio que contiene `ruta`, para que un renombrado reciente sea
/// duradero.
///
/// En POSIX el renombrado solo está en la carpeta, no en disco, hasta sincronizarla: sin esto,
/// tras un corte el destino puede seguir siendo el viejo (o no existir). Es de mejor esfuerzo:
/// el renombrado ya ocurrió y un fallo aquí no debe invalidarlo. En Windows no se puede abrir un
/// directorio para sincronizarlo y NTFS persiste los renombrados por su diario: no-op.
pub fn sincronizar_directorio_de(ruta: &Path) {
    #[cfg(unix)]
    {
        if let Some(Ok(d)) = ruta.parent().map(fs::File::open) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    {
        let _ = ruta;
    }
}

/// Ayudas de prueba compartidas con otros módulos del crate (un solo dueño del truco de `icacls`).
#[cfg(test)]
pub(crate) mod apoyo_pruebas {
    /// ¿Tiene `ruta` entradas de ACL HEREDADAS de su carpeta (`(I)` en `icacls`)? Un fichero
    /// privado de verdad lleva un DACL protegido, sin ninguna.
    #[cfg(windows)]
    pub(crate) fn hereda_acl(ruta: &std::path::Path) -> bool {
        let salida = std::process::Command::new("icacls")
            .arg(ruta)
            .output()
            .unwrap();
        assert!(salida.status.success(), "icacls falló");
        String::from_utf8_lossy(&salida.stdout).contains("(I)")
    }

    /// Da a `carpeta` una entrada de ACL heredable (`(OI)(CI)`, control total) para el usuario
    /// actual, de modo que lo que se cree dentro herede ACL de verdad.
    ///
    /// Causa raíz: las pruebas de privacidad usan un fichero normal como CONTROL («este sí hereda»),
    /// pero la carpeta temporal de algunos ejecutores (CI de Windows) no trae entradas heredables y
    /// el control fallaba sin que el producto tuviera culpa. La carpeta prepara su propia premisa
    /// en vez de depender de la máquina.
    #[cfg(windows)]
    pub(crate) fn hacer_heredable(carpeta: &std::path::Path) {
        let quien = std::process::Command::new("whoami").output().unwrap();
        assert!(quien.status.success(), "whoami falló");
        let usuario = String::from_utf8_lossy(&quien.stdout).trim().to_string();
        let salida = std::process::Command::new("icacls")
            .arg(carpeta)
            .arg("/grant")
            .arg(format!("{usuario}:(OI)(CI)F"))
            .output()
            .unwrap();
        assert!(salida.status.success(), "icacls /grant falló");
    }
}

#[cfg(test)]
mod pruebas {
    #[cfg(windows)]
    use super::apoyo_pruebas::hereda_acl;
    use super::*;

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-atomica-{nombre}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn entradas(d: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn renombrar_duradero_sustituye_y_sincronizar_fichero_acepta_uno_cerrado() {
        let d = carpeta("duradero");
        let (tmp, real) = (d.join("t.tmp"), d.join("real"));
        fs::write(&tmp, "nuevo").unwrap();
        fs::write(&real, "viejo").unwrap();
        sincronizar_fichero(&tmp).unwrap();
        renombrar_duradero(&tmp, &real).unwrap();
        assert_eq!(fs::read(&real).unwrap(), b"nuevo");
        assert!(!tmp.exists());
        // Origen inexistente: falla y no toca el destino.
        assert!(renombrar_duradero(&tmp, &real).is_err());
        assert!(sincronizar_fichero(&tmp).is_err());
        assert_eq!(fs::read(&real).unwrap(), b"nuevo");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn crea_un_fichero_nuevo() {
        let d = carpeta("nuevo");
        let f = d.join("a.txt");
        escribir(&f, b"hola").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"hola");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn sustituye_uno_existente_y_no_deja_temporal() {
        let d = carpeta("sustituye");
        let f = d.join("a.txt");
        fs::write(&f, "viejo y mas largo").unwrap();
        escribir(&f, b"nuevo").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"nuevo");
        assert_eq!(entradas(&d), vec!["a.txt".to_owned()]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn si_falla_no_deja_resto_y_devuelve_el_error() {
        let d = carpeta("falla");
        let f = d.join("no-existe").join("a.txt");
        let e = escribir(&f, b"x").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(entradas(&d).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn conserva_los_permisos_del_destino() {
        use std::os::unix::fs::PermissionsExt;
        let d = carpeta("permisos");
        let f = d.join("secreto");
        fs::write(&f, "a").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
        escribir(&f, b"b").unwrap();
        let modo = fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo, 0o600);
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn respeta_el_enlace_simbolico() {
        let d = carpeta("enlace");
        let real = d.join("real.txt");
        let enlace = d.join("enlace.txt");
        fs::write(&real, "a").unwrap();
        std::os::unix::fs::symlink(&real, &enlace).unwrap();
        escribir(&enlace, b"b").unwrap();
        assert!(fs::symlink_metadata(&enlace)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read(&real).unwrap(), b"b");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn el_privado_crea_sustituye_y_no_deja_temporal() {
        let d = carpeta("privado-basico");
        let f = d.join("identidad.json");
        escribir_privado(&f, b"uno").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"uno");
        escribir_privado(&f, b"dos y mas largo").unwrap();
        assert_eq!(fs::read(&f).unwrap(), b"dos y mas largo");
        assert_eq!(entradas(&d), vec!["identidad.json".to_owned()]);
        let _ = fs::remove_dir_all(&d);
    }

    /// El modo pedido es el exacto, nuevo o sobre un destino con otro modo, y no queda temporal.
    #[cfg(unix)]
    #[test]
    fn el_modo_explicito_se_aplica_al_nuevo_y_al_existente() {
        use std::os::unix::fs::PermissionsExt;
        let d = carpeta("modo-explicito");
        let f = d.join("def.plist");
        let modo = |f: &Path| fs::metadata(f).unwrap().permissions().mode() & 0o777;
        escribir_con_modo(&f, b"a", 0o644).unwrap();
        assert_eq!(modo(&f), 0o644);
        fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).unwrap();
        escribir_con_modo(&f, b"b", 0o644).unwrap();
        assert_eq!(modo(&f), 0o644);
        assert_eq!(fs::read(&f).unwrap(), b"b");
        assert_eq!(entradas(&d), vec!["def.plist".to_owned()]);
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn el_privado_fallido_no_deja_resto_ni_toca_el_destino() {
        let d = carpeta("privado-falla");
        let e = escribir_privado(&d.join("no-existe").join("a"), b"x").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        assert!(entradas(&d).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    /// Un fichero heredado con permisos abiertos (el de Node) queda privado tras reescribirlo: no
    /// se copian los permisos del destino anterior.
    #[cfg(unix)]
    #[test]
    fn el_privado_es_0600_nuevo_y_tambien_sobre_uno_abierto() {
        use std::os::unix::fs::PermissionsExt;
        let d = carpeta("privado-modo");
        let nuevo = d.join("nuevo");
        escribir_privado(&nuevo, b"a").unwrap();
        assert_eq!(
            fs::metadata(&nuevo).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let abierto = d.join("abierto");
        fs::write(&abierto, "viejo").unwrap();
        fs::set_permissions(&abierto, fs::Permissions::from_mode(0o644)).unwrap();
        escribir_privado(&abierto, b"b").unwrap();
        assert_eq!(
            fs::metadata(&abierto).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // Y `escribir` normal SÍ conserva los del destino (el contraste que justifica la función).
        fs::set_permissions(&abierto, fs::Permissions::from_mode(0o644)).unwrap();
        escribir(&abierto, b"c").unwrap();
        assert_eq!(
            fs::metadata(&abierto).unwrap().permissions().mode() & 0o777,
            0o644
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(windows)]
    #[test]
    fn el_privado_no_hereda_acl_nueva_ni_sobre_uno_heredado() {
        let d = carpeta("privado-acl");
        super::apoyo_pruebas::hacer_heredable(&d);
        // Control: un fichero normal SÍ hereda la ACL de la carpeta (si no, la prueba no vale).
        let normal = d.join("normal");
        escribir(&normal, b"a").unwrap();
        assert!(hereda_acl(&normal), "el control debería heredar la ACL");
        let nuevo = d.join("nuevo");
        escribir_privado(&nuevo, b"a").unwrap();
        assert!(
            !hereda_acl(&nuevo),
            "el fichero nuevo hereda la ACL de la carpeta"
        );
        // Uno heredado de Node (ACL de la carpeta) queda privado tras reescribirlo.
        let heredado = d.join("heredado");
        fs::write(&heredado, "viejo").unwrap();
        assert!(hereda_acl(&heredado));
        escribir_privado(&heredado, b"b").unwrap();
        assert_eq!(fs::read(&heredado).unwrap(), b"b");
        assert!(
            !hereda_acl(&heredado),
            "el reemplazo conserva la ACL abierta"
        );
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn crear_privado_es_exclusivo() {
        let d = carpeta("crear-privado");
        let f = d.join("t");
        drop(crear_privado(&f).unwrap());
        assert_eq!(
            crear_privado(&f).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let _ = fs::remove_dir_all(&d);
    }
}
