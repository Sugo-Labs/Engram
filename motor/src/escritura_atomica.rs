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
//! dentro del crate, `abrir_para_anadir` (registros), `copiar_privada` (bases) y `crear_privado` (la
//! creación exclusiva con permisos restringidos desde el primer instante, que comparten el temporal
//! de toda escritura y el testigo del demonio).

use crate::reintento::con_reintento;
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
/// - Si el destino existía, el temporal recibe sus permisos antes del renombrado (en Windows,
///   también su lista de acceso): un fichero privado no debe quedar legible por otros tras
///   reescribirlo, ni uno compartido dejar de estarlo. Uno nuevo recibe los normales de su carpeta.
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
    // Nace privado sea cual sea el resultado: con los permisos de la carpeta habría un instante en
    // el que otra cuenta lee lo que el destino no deja leer. Y en exclusiva: jamás se pisa un
    // fichero ajeno que casualmente tuviera ese nombre.
    let mut f = crear_privado(temporal)?;
    f.write_all(contenido)?;
    // Sin `sync_all` el renombrado podría llegar a disco antes que los datos y, tras un corte,
    // el destino quedaría vacío.
    f.sync_all()?;
    drop(f);
    match permisos {
        Permisos::DelDestino => poner_los_del_destino(real, temporal)?,
        // Ya nació privado y no se hereda nada del destino anterior (ver `escribir_privado`).
        Permisos::Privados => {}
        Permisos::Modo(modo) => {
            #[cfg(windows)]
            poner_los_del_destino(real, temporal)?;
            poner_modo(temporal, modo)?;
        }
    }
    renombrar_duradero(temporal, real)
}

/// Da al temporal los permisos del destino o, si aún no existe, los normales de un fichero nuevo.
#[cfg(unix)]
fn poner_los_del_destino(real: &Path, temporal: &Path) -> io::Result<()> {
    match fs::metadata(real) {
        Ok(meta) => fs::set_permissions(temporal, meta.permissions()),
        Err(_) => poner_modo(temporal, 0o666 & !mascara::actual()),
    }
}

/// Véase la versión de Unix.
///
/// La lista de acceso es de mejor esfuerzo: un disco o una red que no la admita deja el fichero
/// privado, que es más cerrado que el destino, y eso no debe impedir escribir.
#[cfg(windows)]
fn poner_los_del_destino(real: &Path, temporal: &Path) -> io::Result<()> {
    use crate::carpeta_privada::windows::{copiar_lista, heredar_de_la_carpeta};
    if let Ok(meta) = fs::metadata(real) {
        let _ = copiar_lista(real, temporal);
        fs::set_permissions(temporal, meta.permissions())
    } else {
        let _ = heredar_de_la_carpeta(temporal);
        Ok(())
    }
}

/// La máscara de creación del proceso (`umask`): qué permisos no recibe nadie al crear un fichero.
#[cfg(unix)]
pub(crate) mod mascara {
    #![expect(
        unsafe_code,
        reason = "frontera con el sistema operativo: máscara de creación de ficheros"
    )]

    use crate::sincro::bloquear;
    use std::sync::Mutex;

    /// Solo se puede leer cambiándola: sin turno, dos hilos a la vez dejarían puesta la de paso.
    static TURNO: Mutex<()> = Mutex::new(());

    /// Todo lo que se crea nace solo para el usuario.
    const PRIVADA: u32 = 0o077;

    #[cfg(target_os = "macos")]
    type Modo = u16;
    #[cfg(not(target_os = "macos"))]
    type Modo = u32;

    #[cfg(target_os = "macos")]
    fn ancho(modo: Modo) -> u32 {
        u32::from(modo)
    }
    #[cfg(not(target_os = "macos"))]
    fn ancho(modo: Modo) -> u32 {
        modo
    }

    fn cambiar(mascara: Modo) -> Modo {
        extern "C" {
            fn umask(mascara: Modo) -> Modo;
        }
        // SAFETY: `umask` no toca memoria del proceso y no puede fallar.
        unsafe { umask(mascara) }
    }

    /// La máscara vigente. Mientras se lee está puesta la privada: lo que cree otro hilo en ese
    /// instante nace más cerrado, nunca más abierto.
    pub(crate) fn actual() -> u32 {
        let _turno = bloquear(&TURNO);
        let vigente = cambiar(PRIVADA as Modo);
        cambiar(vigente);
        ancho(vigente)
    }

    /// Pone la privada para el resto de la vida del proceso.
    pub(crate) fn cerrar_la_del_proceso() {
        let _turno = bloquear(&TURNO);
        cambiar(PRIVADA as Modo);
    }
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
    // Un antivirus o un indexador pueden tener el destino abierto un instante.
    con_reintento(|| fs::rename(de, a))?;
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

/// Abre `ruta` para añadir al final. Si no existe nace solo para el usuario (en Windows, con los
/// permisos de su carpeta): los registros cuentan en qué se trabaja.
///
/// # Errors
///
/// El `io::Error` del sistema.
pub(crate) fn abrir_para_anadir(ruta: &Path) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.create(true).append(true).open(ruta)
}

/// Copia los bytes de una base (o de lo que lleve la memoria) sin arrastrar los permisos del origen,
/// que puede ser de cuando nacían abiertos. En Unix nace solo para el usuario; en Windows, con los
/// permisos de su carpeta.
///
/// # Errors
///
/// El `io::Error` del sistema.
pub(crate) fn copiar_privada(de: &Path, a: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut origen = fs::File::open(de)?;
        let mut destino = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(a)?;
        io::copy(&mut origen, &mut destino).map(|_| ())
    }
    #[cfg(not(unix))]
    fs::copy(de, a).map(|_| ())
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

    /// Reescribir un fichero no cambia quién puede entrar en él: ni pierde un permiso puesto a mano
    /// ni recupera los de la carpeta si tenía la herencia cortada.
    #[cfg(windows)]
    #[test]
    fn la_lista_de_acceso_del_destino_se_conserva() {
        let d = carpeta("lista");
        super::apoyo_pruebas::hacer_heredable(&d);
        let ver = |f: &Path, args: &[&str]| {
            let s = std::process::Command::new("icacls")
                .arg(f)
                .args(args)
                .output()
                .unwrap();
            assert!(s.status.success(), "icacls {args:?} falló");
            String::from_utf8_lossy(&s.stdout).into_owned()
        };
        let compartido = d.join("compartido");
        fs::write(&compartido, "a").unwrap();
        ver(&compartido, &["/grant", "*S-1-5-32-545:R"]);
        let cortado = d.join("cortado");
        fs::write(&cortado, "a").unwrap();
        ver(&cortado, &["/inheritance:d"]);
        ver(&cortado, &["/remove", "*S-1-5-18"]);
        for f in [&compartido, &cortado] {
            let antes = ver(f, &[]);
            escribir(f, b"b").unwrap();
            assert_eq!(fs::read(f).unwrap(), b"b");
            assert_eq!(ver(f, &[]), antes);
        }
        assert!(hereda_acl(&compartido) && !hereda_acl(&cortado));
        let _ = fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn la_copia_de_una_base_no_arrastra_los_permisos_del_origen() {
        use std::os::unix::fs::PermissionsExt;
        let d = carpeta("copia");
        let (de, a) = (d.join("vieja.db"), d.join("copia.db"));
        fs::write(&de, "memoria").unwrap();
        fs::set_permissions(&de, fs::Permissions::from_mode(0o644)).unwrap();
        copiar_privada(&de, &a).unwrap();
        assert_eq!(fs::read(&a).unwrap(), b"memoria");
        assert_eq!(
            fs::metadata(&a).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let _ = fs::remove_dir_all(&d);
    }

    /// El temporal nace privado, pero un fichero nuevo acaba con el modo normal del proceso.
    #[cfg(unix)]
    #[test]
    fn un_fichero_nuevo_tiene_el_modo_normal_del_proceso() {
        use std::os::unix::fs::PermissionsExt;
        let d = carpeta("modo-nuevo");
        let modo = |f: &Path| fs::metadata(f).unwrap().permissions().mode() & 0o777;
        fs::write(d.join("control"), "a").unwrap();
        escribir(&d.join("nuevo"), b"a").unwrap();
        assert_eq!(modo(&d.join("nuevo")), modo(&d.join("control")));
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
