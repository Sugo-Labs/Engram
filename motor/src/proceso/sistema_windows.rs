//! Frontera con Windows de las utilidades de proceso: manejadores de proceso, tiempos de creación,
//! la instantánea de procesos de Toolhelp, la línea de órdenes de otro proceso, esperas sobre
//! varios manejadores y un evento para despertarlas. FFI directa a `kernel32` y `ntdll`, sin crates.
//!
//! Por qué manejadores y no PIDs: Windows reutiliza los PIDs, y un manejador abierto apunta al
//! proceso concreto (lo mantiene en la tabla del núcleo aunque termine), así que esperar sobre él
//! nunca confunde al proceso vigilado con otro que herede su número. El tiempo de creación es la
//! otra mitad de la identidad: con él se comprueba que el PID que se abre es el que se vio.
//!
//! Las declaraciones son propias de este módulo, como en el resto de fronteras del motor
//! (`tuberia::transporte::windows::ffi`, `colores`, `cifra::aleatorio`): cada una declara solo lo
//! que usa y la lógica, con su `SAFETY`, vive junto a la llamada.

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: manejadores, tiempos y esperas de procesos de la API de Windows"
)]

use std::collections::HashMap;
use std::ffi::c_void;

type Handle = *mut c_void;

const SYNCHRONIZE: u32 = 0x0010_0000;
const PROCESS_TERMINATE: u32 = 0x0001;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const INVALID_HANDLE_VALUE: isize = -1;
const WAIT_OBJECT_0: u32 = 0;
const WAIT_TIMEOUT: u32 = 258;
const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_ACCESS_DENIED: i32 = 5;
const MAX_PATH: usize = 260;
/// `ProcessCommandLineInformation` de `NtQueryInformationProcess` (Windows 8.1 y posteriores): la
/// línea de órdenes con solo `PROCESS_QUERY_LIMITED_INFORMATION`, sin leer la memoria del proceso.
const CLASE_LINEA_DE_ORDENES: u32 = 60;
/// Procesos como mucho en una instantánea: la tabla real no pasa de unos miles; el tope evita un
/// bucle sin fin si el sistema devolviera siempre éxito.
const TOPE_PROCESOS: usize = 1_000_000;
/// Código de salida con que se termina un proceso: cualquiera distinto de 0 y de 2 (el 2 es el del
/// toque de un oído, y un proceso terminado desde fuera nunca debe pasar por uno).
const CODIGO_TERMINADO: u32 = 1;

/// `PROCESSENTRY32W` de Toolhelp.
#[repr(C)]
struct EntradaProceso {
    tamano: u32,
    uso: u32,
    pid: u32,
    monton: usize,
    modulo: u32,
    hilos: u32,
    padre: u32,
    prioridad: i32,
    banderas: u32,
    exe: [u16; MAX_PATH],
}

/// `FILETIME`: centenas de nanosegundos desde 1601 en dos mitades.
#[repr(C)]
#[derive(Default)]
struct TiempoFichero {
    bajo: u32,
    alto: u32,
}

/// `UNICODE_STRING`: `largo` en BYTES (no en letras) y `letras` apuntando dentro del búfer que se
/// pasó a la consulta.
#[repr(C)]
struct TextoUnicode {
    largo: u16,
    capacidad: u16,
    letras: *const u16,
}

/// Bytes del búfer de una línea de órdenes: la cabecera más el máximo que cabe en un
/// `UNICODE_STRING` (su largo es un `u16`). Con él la consulta nunca se queda corta y no hace falta
/// reintentar con otro tamaño.
const BYTES_LINEA: usize = std::mem::size_of::<TextoUnicode>() + u16::MAX as usize + 1;

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(
        h: Handle,
        clase: u32,
        info: *mut c_void,
        largo: u32,
        devuelto: *mut u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(acceso: u32, heredar: i32, pid: u32) -> Handle;
    fn CloseHandle(h: Handle) -> i32;
    fn GetCurrentProcess() -> Handle;
    fn GetProcessTimes(
        h: Handle,
        creacion: *mut TiempoFichero,
        salida: *mut TiempoFichero,
        nucleo: *mut TiempoFichero,
        usuario: *mut TiempoFichero,
    ) -> i32;
    fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
    fn WaitForMultipleObjects(n: u32, handles: *const Handle, todos: i32, ms: u32) -> u32;
    fn TerminateProcess(h: Handle, codigo: u32) -> i32;
    fn CreateToolhelp32Snapshot(banderas: u32, pid: u32) -> Handle;
    fn Process32FirstW(h: Handle, entrada: *mut EntradaProceso) -> i32;
    fn Process32NextW(h: Handle, entrada: *mut EntradaProceso) -> i32;
    fn CreateEventW(
        seguridad: *mut c_void,
        manual: i32,
        inicial: i32,
        nombre: *const u16,
    ) -> Handle;
    fn SetEvent(h: Handle) -> i32;
    fn GetStdHandle(id: u32) -> Handle;
    fn SetHandleInformation(h: Handle, mascara: u32, valores: u32) -> i32;
}

/// Ver [`super::aislar_estandar`].
pub(super) fn aislar_estandar() {
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    // STD_INPUT_HANDLE, STD_OUTPUT_HANDLE y STD_ERROR_HANDLE: -10, -11 y -12 como u32.
    for id in [0xFFFF_FFF6_u32, 0xFFFF_FFF5, 0xFFFF_FFF4] {
        // SAFETY: `GetStdHandle` solo lee el estado del proceso y devuelve un manejador (o nulo /
        // INVALID_HANDLE_VALUE); `SetHandleInformation` con un manejador inválido falla sin efectos,
        // y su resultado se ignora a propósito: no poder aislar uno no impide lanzar al hijo.
        unsafe {
            let h = GetStdHandle(id);
            if !h.is_null() && h as isize != INVALID_HANDLE_VALUE {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0);
            }
        }
    }
}

/// Manejador propio (de proceso, de evento o de instantánea) que se cierra al soltarlo.
pub(super) struct Manejador(Handle);

// SAFETY: un HANDLE de Windows es un valor opaco que el núcleo valida en cada uso; esperar sobre él,
// señalarlo, consultarlo o cerrarlo es seguro desde cualquier hilo. Solo se cierra en `Drop`.
unsafe impl Send for Manejador {}
// SAFETY: ver `Send`; compartir la referencia solo permite esperas, consultas y señales, que el
// sistema admite de forma concurrente.
unsafe impl Sync for Manejador {}

impl Drop for Manejador {
    fn drop(&mut self) {
        // SAFETY: el manejador es válido (solo se construye con uno válido) y solo esta estructura
        // lo cierra; tras `Drop` no se vuelve a usar.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

/// Envuelve el valor devuelto por una función de apertura: `None` si es nulo o inválido.
fn propio(h: Handle) -> Option<Manejador> {
    (!h.is_null() && h as isize != INVALID_HANDLE_VALUE).then_some(Manejador(h))
}

/// Qué pasó al abrir un proceso por su PID.
pub(super) enum Apertura {
    /// Abierto con los permisos pedidos.
    Abierto(Manejador),
    /// No existe ningún proceso con ese PID.
    NoExiste,
    /// Existe, pero este usuario no puede abrirlo con esos permisos.
    SinPermiso,
    /// Otro fallo del sistema: no se sabe.
    Fallo,
}

/// Para qué se abre un proceso: cada uso pide solo los permisos que necesita (abrir con permisos
/// de más falla con procesos protegidos o de otro usuario que sí se podrían consultar).
#[derive(Clone, Copy)]
pub(super) enum Uso {
    /// Esperar a que termine y leer su tiempo de creación.
    Vigilar,
    /// Además, terminarlo.
    Terminar,
}

/// Abre el proceso `pid` para `uso`.
pub(super) fn abrir(pid: u32, uso: Uso) -> Apertura {
    let acceso = match uso {
        Uso::Vigilar => SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
        Uso::Terminar => SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
    };
    match abrir_con(pid, acceso) {
        Some(m) => Apertura::Abierto(m),
        // Nada entre `OpenProcess` y aquí toca el último error del hilo.
        None => match std::io::Error::last_os_error().raw_os_error() {
            Some(ERROR_INVALID_PARAMETER) => Apertura::NoExiste,
            Some(ERROR_ACCESS_DENIED) => Apertura::SinPermiso,
            // El código de un PID que ya no existe no es estable: lo documentado es
            // `ERROR_INVALID_PARAMETER`, pero hay versiones de Windows que dan
            // `ERROR_INVALID_HANDLE` para un proceso terminado del todo (visto en Windows 11).
            // Ante un código inesperado decide la tabla de procesos: si el PID no está, no existe.
            _ if padres().is_some_and(|m| !m.contains_key(&pid)) => Apertura::NoExiste,
            _ => Apertura::Fallo,
        },
    }
}

/// Abre el proceso `pid` con exactamente los permisos `acceso`; `None` si el sistema lo rechaza
/// (el motivo queda en el último error del hilo).
fn abrir_con(pid: u32, acceso: u32) -> Option<Manejador> {
    // SAFETY: llamada sin punteros; el manejador devuelto (o nulo) pasa a ser nuestro.
    propio(unsafe { OpenProcess(acceso, 0, pid) })
}

/// Tiempo de creación del proceso del manejador `h` (centenas de ns desde 1601, UTC).
fn creacion_de(h: Handle) -> Option<u64> {
    let (mut c, mut s, mut n, mut u) = (
        TiempoFichero::default(),
        TiempoFichero::default(),
        TiempoFichero::default(),
        TiempoFichero::default(),
    );
    // SAFETY: `h` es un manejador de proceso válido mientras dura la llamada y los cuatro punteros
    // apuntan a estructuras locales con el formato de `FILETIME`.
    let ok = unsafe { GetProcessTimes(h, &mut c, &mut s, &mut n, &mut u) };
    (ok != 0).then(|| (u64::from(c.alto) << 32) | u64::from(c.bajo))
}

impl Manejador {
    /// Tiempo de creación del proceso.
    pub(super) fn creacion(&self) -> Option<u64> {
        creacion_de(self.0)
    }

    /// ¿Ha terminado ya? `None` si la consulta falla.
    pub(super) fn terminado(&self) -> Option<bool> {
        self.esperar_ms(0)
    }

    /// Espera como mucho `ms` a que termine: `Some(true)` si terminó, `Some(false)` si venció.
    pub(super) fn esperar_ms(&self, ms: u32) -> Option<bool> {
        // SAFETY: manejador válido, abierto con `SYNCHRONIZE`.
        match unsafe { WaitForSingleObject(self.0, ms) } {
            WAIT_OBJECT_0 => Some(true),
            WAIT_TIMEOUT => Some(false),
            _ => None,
        }
    }

    /// Termina el proceso. `false` si el sistema lo rechaza.
    pub(super) fn terminar(&self) -> bool {
        // SAFETY: manejador válido, abierto con `PROCESS_TERMINATE` (`Uso::Terminar`).
        unsafe { TerminateProcess(self.0, CODIGO_TERMINADO) != 0 }
    }

    /// Línea de órdenes del proceso (abierto al menos con `PROCESS_QUERY_LIMITED_INFORMATION`),
    /// leída en `bufer` (de [`bufer_de_linea`], que se reutiliza de un proceso a otro). `None` si el
    /// sistema no la da (proceso protegido, del sistema o ya terminado).
    fn linea_de_ordenes(&self, bufer: &mut [u64]) -> Option<String> {
        let bytes = bufer.len().checked_mul(8)?;
        let cabecera = std::mem::size_of::<TextoUnicode>();
        if bytes < cabecera {
            return None;
        }
        let mut devuelto = 0u32;
        // SAFETY: manejador de proceso válido; `bufer` es memoria nuestra, escribible, de `bytes`
        // bytes (el largo que se declara) y alineada a 8, más que lo que pide un `UNICODE_STRING`.
        let estado = unsafe {
            NtQueryInformationProcess(
                self.0,
                CLASE_LINEA_DE_ORDENES,
                bufer.as_mut_ptr().cast(),
                u32::try_from(bytes).ok()?,
                &mut devuelto,
            )
        };
        // Un NTSTATUS negativo es error o aviso (también «búfer corto», imposible con `BYTES_LINEA`).
        if estado < 0 {
            return None;
        }
        // SAFETY: `bufer` está alineado a 8 y tiene al menos `cabecera` bytes, todos inicializados
        // (ceros nuestros o lo que escribió el sistema); `TextoUnicode` admite cualquier patrón.
        let texto = unsafe { std::ptr::read(bufer.as_ptr().cast::<TextoUnicode>()) };
        let largo = usize::from(texto.largo);
        if largo == 0 {
            return Some(String::new());
        }
        // Las letras se copian por posición y no a través del puntero: solo se acepta uno que caiga
        // DENTRO del búfer, alineado y con el largo entero dentro (entrada de otro proceso: no fiable).
        let inicio = (texto.letras as usize).checked_sub(bufer.as_ptr() as usize)?;
        if inicio % 2 != 0 || largo % 2 != 0 || inicio.checked_add(largo)? > bytes {
            return None;
        }
        let crudos: Vec<u8> = bufer
            .iter()
            .flat_map(|palabra| palabra.to_ne_bytes())
            .skip(inicio)
            .take(largo)
            .collect();
        let letras: Vec<u16> = crudos
            .as_chunks::<2>()
            .0
            .iter()
            .map(|par| u16::from_ne_bytes(*par))
            .collect();
        Some(String::from_utf16_lossy(&letras))
    }

    /// Señala el evento (solo para manejadores de [`evento`]).
    pub(super) fn senalar(&self) {
        // SAFETY: manejador de evento válido; señalarlo no tiene otro efecto.
        unsafe {
            SetEvent(self.0);
        }
    }
}

/// Tiempo de creación del proceso actual.
pub(super) fn creacion_propia() -> Option<u64> {
    // SAFETY: el pseudomanejador del proceso actual no se cierra ni caduca.
    creacion_de(unsafe { GetCurrentProcess() })
}

/// Pares (PID, PID del padre) de todos los procesos, según una instantánea de Toolhelp. El padre es
/// el que lo creó y puede haber muerto (y su PID estar reutilizado): quien lo interpreta lo
/// comprueba con el tiempo de creación.
///
/// # Errors
/// Por qué no se pudo tomar o recorrer la instantánea.
fn instantanea() -> Result<Vec<(u32, u32)>, String> {
    // SAFETY: llamada sin punteros; la instantánea devuelta pasa a ser nuestra.
    let Some(instantanea) = propio(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })
    else {
        return Err(format!(
            "el sistema no dio la instantánea de procesos ({})",
            std::io::Error::last_os_error()
        ));
    };
    let mut entrada = EntradaProceso {
        tamano: u32::try_from(std::mem::size_of::<EntradaProceso>())
            .map_err(|_| "la entrada de procesos no cabe en su campo de tamaño".to_string())?,
        uso: 0,
        pid: 0,
        monton: 0,
        modulo: 0,
        hilos: 0,
        padre: 0,
        prioridad: 0,
        banderas: 0,
        exe: [0; MAX_PATH],
    };
    let mut pares = Vec::new();
    // SAFETY: instantánea válida y `entrada` con su `tamano` puesto, como exige la API.
    let mut hay = unsafe { Process32FirstW(instantanea.0, &mut entrada) } != 0;
    while hay {
        // Pasar del tope no es una tabla real sino un sistema que no deja de dar éxito: una lista
        // cortada se tomaría por completa, así que se dice.
        if pares.len() >= TOPE_PROCESOS {
            return Err(format!(
                "la instantánea de procesos pasa de {TOPE_PROCESOS} entradas"
            ));
        }
        pares.push((entrada.pid, entrada.padre));
        // SAFETY: igual que en `Process32FirstW`.
        hay = unsafe { Process32NextW(instantanea.0, &mut entrada) } != 0;
    }
    Ok(pares)
}

/// PID → PID del padre de todos los procesos ([`instantanea`]); `None` si no se pudo tomar.
pub(super) fn padres() -> Option<HashMap<u32, u32>> {
    Some(instantanea().ok()?.into_iter().collect())
}

/// Un proceso en marcha según el sistema, con lo que necesita el listado.
pub(super) struct ProcesoNativo {
    /// Su PID.
    pub(super) pid: u32,
    /// El PID de su padre según Toolhelp (puede ser ya de otro: lo interpreta el listado).
    pub(super) padre: u32,
    /// Tiempo de creación (centenas de ns desde 1601, UTC); `None` si no se deja abrir.
    pub(super) creacion: Option<u64>,
    /// Línea de órdenes tal cual; `None` si no se deja abrir o leer.
    pub(super) linea: Option<String>,
}

/// Búfer para [`Manejador::linea_de_ordenes`]: en palabras de 8 bytes, para que quede alineado
/// para la cabecera `UNICODE_STRING`, y con sitio para la línea más larga posible.
fn bufer_de_linea() -> Vec<u64> {
    vec![0; BYTES_LINEA.div_ceil(8)]
}

/// Lo que se sabe de `pid` (con padre `padre`) abriéndolo solo para consulta: un proceso que no se
/// deja abrir o leer (de otro usuario, protegido, ya terminado) sale sin arranque ni línea, nunca
/// como error del listado entero.
fn leer_proceso(pid: u32, padre: u32, bufer: &mut [u64]) -> ProcesoNativo {
    // Solo consulta limitada: es lo que más procesos ajenos o protegidos conceden, y basta para el
    // tiempo de creación y la línea de órdenes.
    let manejador = abrir_con(pid, PROCESS_QUERY_LIMITED_INFORMATION);
    ProcesoNativo {
        pid,
        padre,
        creacion: manejador.as_ref().and_then(Manejador::creacion),
        linea: manejador.and_then(|m| m.linea_de_ordenes(bufer)),
    }
}

/// Todos los procesos en marcha con su padre, su creación y su línea de órdenes, preguntando al
/// sistema directamente: una instantánea de Toolhelp y, por cada proceso, una consulta limitada.
/// Sustituye a PowerShell con `Get-CimInstance Win32_Process`, que costaba medio segundo o más por
/// listado (decenas en máquinas lentas) y dejaba al relevo sin comprobar si PowerShell estaba
/// bloqueado o no arrancaba.
///
/// # Errors
/// Por qué no se pudo tomar la instantánea (un proceso suelto ilegible no es error).
pub(super) fn procesos() -> Result<Vec<ProcesoNativo>, String> {
    let mut bufer = bufer_de_linea();
    Ok(instantanea()?
        .into_iter()
        .map(|(pid, padre)| leer_proceso(pid, padre, &mut bufer))
        .collect())
}

/// Evento de reinicio manual, sin señalar: lo que despierta a un hilo que espera sobre procesos.
pub(super) fn evento() -> Option<Manejador> {
    // SAFETY: sin atributos ni nombre (punteros nulos admitidos); el evento devuelto es nuestro.
    propio(unsafe { CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) })
}

/// Qué despertó a [`esperar_cualquiera`].
pub(super) enum Despertar {
    /// Se señaló el manejador de esa posición.
    Senalado(usize),
    /// Venció el plazo sin que se señalara ninguno.
    Vencio,
    /// La espera falló: no se puede seguir esperando.
    Fallo,
}

/// Espera como mucho `ms` a que se señale cualquiera de `manejadores` (como mucho 64, el límite del
/// sistema: quien llama lo respeta).
pub(super) fn esperar_cualquiera(manejadores: &[&Manejador], ms: u32) -> Despertar {
    let crudos: Vec<Handle> = manejadores.iter().map(|m| m.0).collect();
    let Ok(n) = u32::try_from(crudos.len()) else {
        return Despertar::Fallo;
    };
    // SAFETY: `crudos` vive durante la llamada y todos son manejadores válidos con `SYNCHRONIZE`
    // (procesos) o de evento.
    let r = unsafe { WaitForMultipleObjects(n, crudos.as_ptr(), 0, ms) };
    if r == WAIT_TIMEOUT {
        return Despertar::Vencio;
    }
    // `WAIT_OBJECT_0 + i` señala el i-ésimo; cualquier otro valor (`WAIT_FAILED`) es un fallo.
    match usize::try_from(r.wrapping_sub(WAIT_OBJECT_0)) {
        Ok(i) if i < crudos.len() => Despertar::Senalado(i),
        _ => Despertar::Fallo,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Un PID que no existe (múltiplo de 4, como todos los de Windows, que ignora los dos bits bajos)
    /// y uno que no se deja leer (el proceso inactivo del sistema) salen sin línea ni arranque, sin
    /// romper nada; el propio proceso sale entero.
    #[test]
    fn un_proceso_inexistente_o_inaccesible_sale_vacio_y_el_propio_entero() {
        let mut bufer = bufer_de_linea();
        for pid in [u32::MAX - 3, 0] {
            let p = leer_proceso(pid, 7, &mut bufer);
            assert_eq!((p.pid, p.padre), (pid, 7));
            assert_eq!((p.creacion, p.linea), (None, None), "PID {pid}");
        }
        let yo = leer_proceso(std::process::id(), 0, &mut bufer);
        assert_eq!(yo.creacion, creacion_propia());
        let linea = yo.linea.unwrap_or_default();
        let exe = std::env::current_exe().unwrap();
        let nombre = exe.file_name().unwrap().to_string_lossy();
        assert!(linea.contains(nombre.as_ref()), "{linea}");
    }
}
