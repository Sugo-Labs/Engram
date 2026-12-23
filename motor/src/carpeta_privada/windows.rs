//! Dueño y lista de acceso de ficheros y carpetas de Windows, siempre sobre el manejador abierto.
//!
//! Quién es el usuario y cómo se construye un descriptor lo sabe
//! [`crate::tuberia::transporte::windows::seguridad`]; aquí solo se leen y ponen en ficheros.
//!
//! Puerta (del módulo padre): [`Objeto`], [`crear_carpeta`], [`orden_de_posesion`],
//! [`orden_de_cierre`]; y para la escritura atómica, [`copiar_lista`] y [`heredar_de_la_carpeta`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: dueño y lista de acceso de ficheros de Windows"
)]

use super::decision::{
    la_cuenta_ya_no_existe, sid_de_confianza, sid_que_no_cuenta_como_ajeno, Acceso, Dueno,
};
use super::{Cierre, Forma, Tipo};
use crate::biblioteca;
use crate::tuberia::transporte::windows::ffi::{
    utf16_nul, AtributosSeguridad, CreateDirectoryW, GetAce, GetSecurityDescriptorControl,
    GetSecurityDescriptorDacl, GetSecurityInfo, GetVolumeInformationByHandleW, LocalFree,
    LookupAccountSidW, SetSecurityInfo, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, SE_FILE_OBJECT, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use crate::tuberia::transporte::windows::seguridad::{sid_del_proceso, texto_de_sid};
use crate::tuberia::transporte::DescriptorUsuario;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

/// `READ_CONTROL | SYNCHRONIZE | FILE_READ_ATTRIBUTES`: leer dueño, permisos y atributos.
const LEER_PERMISOS: u32 = 0x0002_0000 | 0x0010_0000 | 0x0080;
/// `WRITE_DAC`: cambiar la lista de acceso.
const CAMBIAR_PERMISOS: u32 = 0x0004_0000;
/// `FILE_FLAG_BACKUP_SEMANTICS`: sin él Windows no abre carpetas.
const ABRIR_CARPETAS: u32 = 0x0200_0000;
/// `FILE_FLAG_OPEN_REPARSE_POINT`: abre el enlace o la unión, no su destino.
const NO_SEGUIR: u32 = 0x0020_0000;
const COMPARTIR_TODO: u32 = 0x7;
/// `FILE_PERSISTENT_ACLS`: el volumen guarda listas de acceso.
const VOLUMEN_CON_PERMISOS: u32 = 0x8;
/// `SE_DACL_PROTECTED`: la lista no hereda de la carpeta.
const LISTA_PROTEGIDA: u16 = 0x1000;
const ERROR_NONE_MAPPED: i32 = 1332;

/// Bloque que el sistema reservó con LocalAlloc: se libera al soltarlo.
struct Descriptor(*mut c_void);

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: el bloque lo reservó el sistema para `leer_seguridad` y nadie más lo libera.
        unsafe {
            LocalFree(self.0);
        }
    }
}

/// Dueño y lista de acceso leídos de un manejador. Los punteros apuntan dentro de `_descriptor`.
struct Seguridad {
    descriptor: Descriptor,
    dueno: *mut c_void,
    lista: *mut c_void,
}

fn leer_seguridad(f: &File) -> io::Result<Seguridad> {
    let mut descriptor: *mut c_void = std::ptr::null_mut();
    let mut dueno: *mut c_void = std::ptr::null_mut();
    let mut lista: *mut c_void = std::ptr::null_mut();
    // SAFETY: el manejador es válido mientras viva `f`; los punteros de salida son variables
    // locales vivas; grupo y SACL no se piden (nulos).
    let estado = unsafe {
        GetSecurityInfo(
            f.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut dueno,
            std::ptr::null_mut(),
            &mut lista,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if estado != 0 {
        return Err(io::Error::from_raw_os_error(estado as i32));
    }
    Ok(Seguridad {
        descriptor: Descriptor(descriptor),
        dueno,
        lista,
    })
}

impl Seguridad {
    /// ¿Concede la lista acceso a otra cuenta? Una lista nula concede todo a cualquiera.
    fn da_acceso_a_otros(&self, propio: &str) -> io::Result<bool> {
        if self.lista.is_null() {
            return Ok(true);
        }
        // SAFETY: `lista` apunta a una ACL válida dentro del descriptor vivo; sus 8 primeros
        // bytes son la cabecera y `AceCount` es el tercer u16.
        let entradas = unsafe { *self.lista.cast::<u16>().add(2) };
        for i in 0..u32::from(entradas) {
            let mut entrada: *mut c_void = std::ptr::null_mut();
            // SAFETY: `lista` es una ACL válida, `i` está dentro de su cuenta y `entrada` es un
            // puntero local donde el sistema deja la dirección de la entrada.
            if unsafe { GetAce(self.lista, i, &mut entrada) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: toda entrada empieza por su cabecera, cuyo primer byte es el tipo.
            let tipo = unsafe { *entrada.cast::<u8>() };
            match tipo {
                // Permiso normal o con condición: cabecera (4), máscara (4) y el SID.
                0 | 9 => {
                    // SAFETY: en estos dos tipos el SID empieza en el byte 8 de la entrada, que
                    // sigue viva con el descriptor.
                    let sid = unsafe { texto_de_sid(entrada.cast::<u8>().add(8).cast()) }
                        .ok_or_else(io::Error::last_os_error)?;
                    if !sid_que_no_cuenta_como_ajeno(&sid, propio) {
                        return Ok(true);
                    }
                }
                // Permisos con objeto o compuestos: no se dan en ficheros. Si aparecen, no se
                // sabe a quién conceden y lo prudente es tenerlos por ajenos.
                4 | 5 | 11 => return Ok(true),
                // Las entradas que deniegan, vigilan o etiquetan no conceden nada.
                _ => {}
            }
        }
        Ok(false)
    }

    fn sin_entradas(&self) -> bool {
        // SAFETY: como en `da_acceso_a_otros`: con la lista no nula, su tercer u16 es la cuenta.
        !self.lista.is_null() && unsafe { *self.lista.cast::<u16>().add(2) } == 0
    }

    fn protegida(&self) -> io::Result<bool> {
        let (mut control, mut revision) = (0u16, 0u32);
        // SAFETY: el descriptor está vivo y las dos salidas son variables locales.
        let ok =
            unsafe { GetSecurityDescriptorControl(self.descriptor.0, &mut control, &mut revision) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(control & LISTA_PROTEGIDA != 0)
    }
}

/// Un fichero, carpeta o enlace abierto para mirar sus permisos y, si se puede, cambiarlos.
pub(super) struct Objeto {
    f: File,
}

impl Objeto {
    /// Abre `ruta`; con `seguir` falso, un enlace o una unión se abre como tal, no su destino.
    /// Con `cambiar`, además con permiso para cerrarlo.
    pub(super) fn abrir(ruta: &Path, seguir: bool, cambiar: bool) -> io::Result<Self> {
        let f = OpenOptions::new()
            .access_mode(LEER_PERMISOS | if cambiar { CAMBIAR_PERMISOS } else { 0 })
            .share_mode(COMPARTIR_TODO)
            .custom_flags(ABRIR_CARPETAS | if seguir { 0 } else { NO_SEGUIR })
            .open(ruta)?;
        Ok(Self { f })
    }

    pub(super) fn tipo(&self) -> io::Result<Tipo> {
        let t = self.f.metadata()?.file_type();
        Ok(if t.is_symlink() {
            Tipo::Enlace
        } else if t.is_dir() {
            Tipo::Carpeta
        } else {
            Tipo::Fichero
        })
    }

    pub(super) fn dueno(&self) -> io::Result<Dueno> {
        let s = leer_seguridad(&self.f)?;
        // SAFETY: `s.dueno` apunta a un SID dentro del descriptor que `s` mantiene vivo.
        let sid = unsafe { texto_de_sid(s.dueno) }.ok_or_else(io::Error::last_os_error)?;
        if sid_de_confianza(&sid, &propio()?) {
            return Ok(Dueno::DeConfianza);
        }
        Ok(match nombre_de_cuenta(s.dueno) {
            Cuenta::Existe(nombre) => Dueno::OtraCuenta(nombre),
            Cuenta::SinNombre if la_cuenta_ya_no_existe(&sid, en_un_dominio()) => {
                Dueno::Huerfano(sid)
            }
            // Si no se puede saber si existe, se trata como viva: es lo prudente.
            Cuenta::SinNombre | Cuenta::SinSaber => Dueno::OtraCuenta(sid),
        })
    }

    pub(super) fn acceso(&self) -> io::Result<Acceso> {
        if !self.volumen_con_permisos() {
            return Ok(Acceso::SinPermisosReales);
        }
        let ajeno = leer_seguridad(&self.f)?.da_acceso_a_otros(&propio()?)?;
        Ok(if ajeno {
            Acceso::Abierto
        } else {
            Acceso::Cerrado
        })
    }

    fn volumen_con_permisos(&self) -> bool {
        let mut banderas = 0u32;
        let nulo16: *mut u16 = std::ptr::null_mut();
        let nulo32: *mut u32 = std::ptr::null_mut();
        // SAFETY: el manejador vive con `self`; los nombres no se piden (nulos con largo 0) y
        // `banderas` es una variable local viva.
        let ok = unsafe {
            GetVolumeInformationByHandleW(
                self.f.as_raw_handle(),
                nulo16,
                0,
                nulo32,
                nulo32,
                &mut banderas,
                nulo16,
                0,
            )
        };
        // Una consulta fallida no demuestra que falten permisos: se sigue como disco normal.
        ok == 0 || banderas & VOLUMEN_CON_PERMISOS != 0
    }

    /// Quita el acceso de las demás cuentas. La lista nueva la reparte el sistema a lo que hay
    /// dentro y la hereda; los permisos puestos a mano en cada hijo no los toca.
    pub(super) fn cerrar(&self, forma: Forma) -> io::Result<Cierre> {
        match forma {
            Forma::Heredada => {
                poner_lista(&self.f, "D:", UNPROTECTED_DACL_SECURITY_INFORMATION)?;
            }
            Forma::Propia => {
                let carpeta = self.tipo()? == Tipo::Carpeta;
                poner_lista(
                    &self.f,
                    &sddl_privada(carpeta)?,
                    PROTECTED_DACL_SECURITY_INFORMATION,
                )?;
            }
        }
        Ok(Cierre::Hecho)
    }
}

/// El SID del usuario del proceso, con la forma de error de este módulo.
fn propio() -> io::Result<String> {
    sid_del_proceso().map_err(|e| io::Error::other(e.to_string()))
}

/// Acceso total para el usuario, SYSTEM y Administradores, sin heredar nada de fuera. En una
/// carpeta, además, lo hereda lo que se cree dentro.
fn sddl_privada(carpeta: bool) -> io::Result<String> {
    let sid = propio()?;
    let h = if carpeta { "OICI" } else { "" };
    Ok(format!(
        "D:P(A;{h};FA;;;{sid})(A;{h};FA;;;SY)(A;{h};FA;;;BA)"
    ))
}

fn poner_lista(f: &File, sddl: &str, proteccion: u32) -> io::Result<()> {
    let d = DescriptorUsuario::desde_sddl(sddl).map_err(|e| io::Error::other(e.to_string()))?;
    let (mut presente, mut por_defecto) = (0i32, 0i32);
    let mut lista: *mut c_void = std::ptr::null_mut();
    // SAFETY: el descriptor vive en `d` durante toda la función; las salidas son locales. La lista
    // apunta dentro del descriptor.
    let ok = unsafe {
        GetSecurityDescriptorDacl(
            d.atributos().descriptor,
            &mut presente,
            &mut lista,
            &mut por_defecto,
        )
    };
    // Una lista nula daría acceso a cualquiera: nunca se pone por accidente.
    if ok == 0 || presente == 0 || lista.is_null() {
        return Err(io::Error::other(
            "el sistema no dio la lista de acceso que se le pidió",
        ));
    }
    // SAFETY: `lista` sigue viva con `d`.
    unsafe { aplicar_lista(f, lista, proteccion) }
}

/// # Safety
///
/// `lista` es nula o apunta a una ACL válida que sigue viva durante la llamada.
unsafe fn aplicar_lista(f: &File, lista: *mut c_void, proteccion: u32) -> io::Result<()> {
    // SAFETY: el manejador vive con `f`; `lista` es válida por contrato; dueño, grupo y SACL no
    // se cambian (nulos y sin su bandera).
    let estado = unsafe {
        SetSecurityInfo(
            f.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | proteccion,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            lista,
            std::ptr::null_mut(),
        )
    };
    if estado != 0 {
        return Err(io::Error::from_raw_os_error(estado as i32));
    }
    Ok(())
}

enum Cuenta {
    Existe(String),
    /// El sistema no le encuentra nombre: o ya no existe, o no ha podido preguntar a su dominio.
    SinNombre,
    SinSaber,
}

/// ¿Está este equipo unido a un dominio? `None` si el sistema no lo dice.
fn en_un_dominio() -> Option<bool> {
    const NO_SE_SABE: i32 = 0;
    const UNIDO_A_UN_DOMINIO: i32 = 3;
    type Preguntar = unsafe extern "system" fn(*const u16, *mut *mut u16, *mut i32) -> u32;
    type Liberar = unsafe extern "system" fn(*mut c_void) -> u32;
    // Se abre en marcha y no se enlaza: `netapi32` reenvía estas funciones a otras dos DLL, y
    // Windows las busca antes de `main` junto al ejecutable, donde cualquiera puede ponerlas.
    let red = biblioteca::abrir("netapi32.dll").ok()?;
    let (preguntar, liberar) = (
        red.simbolo(c"NetGetJoinInformation"),
        red.simbolo(c"NetApiBufferFree"),
    );
    if preguntar.is_null() || liberar.is_null() {
        return None;
    }
    // SAFETY: las dos direcciones son de esas funciones, no nulas y de una biblioteca que no se
    // descarga; los tipos copian su declaración en `lmjoin.h` y `lmapibuf.h`.
    let (preguntar, liberar) = unsafe {
        (
            std::mem::transmute::<*mut c_void, Preguntar>(preguntar),
            std::mem::transmute::<*mut c_void, Liberar>(liberar),
        )
    };
    let (mut nombre, mut estado) = (std::ptr::null_mut::<u16>(), NO_SE_SABE);
    // SAFETY: servidor nulo es este equipo y las dos salidas son variables locales. El nombre lo
    // reserva el sistema y se libera aquí mismo (con uno nulo, liberar no hace nada).
    let error = unsafe {
        let error = preguntar(std::ptr::null(), &mut nombre, &mut estado);
        liberar(nombre.cast());
        error
    };
    (error == 0 && estado != NO_SE_SABE).then_some(estado == UNIDO_A_UN_DOMINIO)
}

fn nombre_de_cuenta(sid: *mut c_void) -> Cuenta {
    let (mut nombre, mut dominio) = ([0u16; 257], [0u16; 257]);
    let (mut largo_nombre, mut largo_dominio, mut uso) = (257u32, 257u32, 0u32);
    // SAFETY: `sid` lo mantiene vivo quien llama; los dos búferes miden lo que declaran sus
    // largos y todas las salidas son locales.
    let ok = unsafe {
        LookupAccountSidW(
            std::ptr::null(),
            sid,
            nombre.as_mut_ptr(),
            &mut largo_nombre,
            dominio.as_mut_ptr(),
            &mut largo_dominio,
            &mut uso,
        )
    };
    if ok == 0 {
        return match io::Error::last_os_error().raw_os_error() {
            Some(ERROR_NONE_MAPPED) => Cuenta::SinNombre,
            _ => Cuenta::SinSaber,
        };
    }
    let texto =
        |b: &[u16], n: u32| String::from_utf16_lossy(b.get(..n as usize).unwrap_or_default());
    let dominio = texto(&dominio, largo_dominio);
    let nombre = texto(&nombre, largo_nombre);
    Cuenta::Existe(if dominio.is_empty() {
        nombre
    } else {
        format!("{dominio}\\{nombre}")
    })
}

/// Crea las carpetas que falten hasta `ruta`: lo que contengan ya se protege por su cuenta.
pub(super) fn crear_padres(ruta: &Path) -> io::Result<()> {
    std::fs::create_dir_all(ruta)
}

/// Crea la carpeta ya cerrada: los permisos van en la propia llamada, sin un instante abierta.
pub(super) fn crear_carpeta(ruta: &Path) -> io::Result<()> {
    let d = DescriptorUsuario::desde_sddl(&sddl_privada(true)?)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let nombre = utf16_nul(&ruta.to_string_lossy());
    let mut atributos: AtributosSeguridad = d.atributos();
    // SAFETY: `nombre` termina en nulo y vive durante la llamada; `atributos` apunta al
    // descriptor de `d`, vivo también, que el sistema copia.
    if unsafe { CreateDirectoryW(nombre.as_ptr(), &mut atributos) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Pone en `a` la lista de acceso de `de` (los dos en la misma carpeta): lo heredado se vuelve a
/// heredar y lo puesto a mano se copia.
pub(crate) fn copiar_lista(de: &Path, a: &Path) -> io::Result<()> {
    let origen = Objeto::abrir(de, true, false)?;
    let destino = Objeto::abrir(a, false, true)?;
    let s = leer_seguridad(&origen.f)?;
    let proteccion = if s.protegida()? {
        PROTECTED_DACL_SECURITY_INFORMATION
    } else {
        UNPROTECTED_DACL_SECURITY_INFORMATION
    };
    // SAFETY: la lista vive dentro del descriptor de `s`.
    unsafe { aplicar_lista(&destino.f, s.lista, proteccion) }
}

/// Da a `ruta`, que nació privada, los permisos que habría heredado de su carpeta. Si la carpeta
/// no reparte ninguno se queda privada: vacía, la lista dejaría fuera hasta a su dueño.
pub(crate) fn heredar_de_la_carpeta(ruta: &Path) -> io::Result<()> {
    let o = Objeto::abrir(ruta, false, true)?;
    o.cerrar(Forma::Heredada)?;
    if leer_seguridad(&o.f)?.sin_entradas() {
        o.cerrar(Forma::Propia)?;
    }
    Ok(())
}

/// La orden que, en una consola de administrador, hace al usuario dueño de `ruta` y de lo que
/// contiene.
pub(super) fn orden_de_posesion(ruta: &Path) -> String {
    let quien = propio().map_or_else(|_| "%USERNAME%".to_string(), |s| format!("*{s}"));
    format!(
        "icacls \"{}\" /setowner \"{quien}\" /T /C /L /Q",
        ruta.display()
    )
}

/// La orden que deja `ruta` solo para el usuario, SYSTEM y Administradores.
pub(super) fn orden_de_cierre(ruta: &Path) -> String {
    let quien = propio().map_or_else(|_| "%USERNAME%".to_string(), |s| format!("*{s}"));
    let h = if ruta.is_dir() { "(OI)(CI)" } else { "" };
    format!(
        "icacls \"{}\" /inheritance:r /grant:r \"{quien}:{h}F\" \"*S-1-5-18:{h}F\" \"*S-1-5-32-544:{h}F\"",
        ruta.display()
    )
}

/// Apaga en este proceso los privilegios de copia y restauración: con ellos, el modo en que se abren
/// las carpetas se salta toda denegación. Un administrador los hereda encendidos de Git Bash.
#[cfg(test)]
pub(super) fn soltar_privilegios_de_copia() {
    use crate::tuberia::transporte::windows::ffi::{
        AdjustTokenPrivileges, GetCurrentProcess, Manejador, OpenProcessToken,
    };
    const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
    const SE_BACKUP_PRIVILEGE: u32 = 17;
    const SE_RESTORE_PRIVILEGE: u32 = 18;
    // `TOKEN_PRIVILEGES`: cuántos y, de cada uno, su número en dos mitades y su estado (0, apagado).
    let apagados: [u32; 7] = [2, SE_BACKUP_PRIVILEGE, 0, 0, SE_RESTORE_PRIVILEGE, 0, 0];
    let mut token = std::ptr::null_mut();
    // SAFETY: el seudomanejador del proceso no se cierra; `token` es una variable local viva.
    let abierto =
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) };
    assert_ne!(abierto, 0, "{}", io::Error::last_os_error());
    let token = Manejador(token);
    // SAFETY: `token` está abierto con ese permiso; `apagados` tiene la forma de `TOKEN_PRIVILEGES`
    // con dos entradas y vive durante la llamada; el estado anterior no se pide.
    let hecho = unsafe {
        AdjustTokenPrivileges(
            token.0,
            0,
            apagados.as_ptr().cast(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_ne!(hecho, 0, "{}", io::Error::last_os_error());
}

#[cfg(test)]
mod pruebas {
    #[test]
    #[ignore = "la lanza preguntar_por_el_dominio_no_carga_nada_de_fuera_del_sistema aparte"]
    fn hijo_que_pregunta_por_el_dominio() {
        crate::biblioteca::limitar_bibliotecas_al_sistema().unwrap();
        assert!(super::en_un_dominio().is_some());
    }

    #[test]
    fn preguntar_por_el_dominio_no_carga_nada_de_fuera_del_sistema() {
        crate::biblioteca::pruebas::entre_senuelos(
            "carpeta_privada::windows::pruebas::hijo_que_pregunta_por_el_dominio",
            &["netapi32.dll", "wkscli.dll", "netutils.dll"],
        );
    }
}
