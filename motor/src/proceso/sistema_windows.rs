//! Frontera con Windows de las utilidades de proceso: manejadores de proceso, tiempos de creación,
//! la instantánea de procesos de Toolhelp, esperas sobre varios manejadores y un evento para
//! despertarlas. FFI directa a `kernel32`, sin crates.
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
    // SAFETY: llamada sin punteros; el manejador devuelto (o nulo) pasa a ser nuestro.
    let h = unsafe { OpenProcess(acceso, 0, pid) };
    match propio(h) {
        Some(m) => Apertura::Abierto(m),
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

/// PID → PID del padre de todos los procesos, según una instantánea de Toolhelp. El padre es el que
/// lo creó y puede haber muerto (y su PID estar reutilizado): quien recorre la cadena lo comprueba
/// con el tiempo de creación.
pub(super) fn padres() -> Option<HashMap<u32, u32>> {
    // SAFETY: llamada sin punteros; la instantánea devuelta pasa a ser nuestra.
    let instantanea = propio(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entrada = EntradaProceso {
        tamano: u32::try_from(std::mem::size_of::<EntradaProceso>()).ok()?,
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
    let mut mapa = HashMap::new();
    // SAFETY: instantánea válida y `entrada` con su `tamano` puesto, como exige la API.
    let mut hay = unsafe { Process32FirstW(instantanea.0, &mut entrada) } != 0;
    // Cota: la tabla de procesos no pasa de unos miles; el tope evita un bucle sin fin si el
    // sistema devolviera siempre éxito.
    let mut vueltas = 0u32;
    while hay && vueltas < 1_000_000 {
        mapa.insert(entrada.pid, entrada.padre);
        vueltas += 1;
        // SAFETY: igual que en `Process32FirstW`.
        hay = unsafe { Process32NextW(instantanea.0, &mut entrada) } != 0;
    }
    Some(mapa)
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
