//! Prueba de `ERROR_PIPE_BUSY` del transporte de Windows con un servidor de tuberia
//! escrito aqui (FFI de prueba): con UNA instancia ya conectada y ninguna escuchando,
//! `CreateFileW` falla con «ocupada». El cliente debe esperar (`WaitNamedPipeW`) y
//! reintentar DENTRO de su presupuesto: conectar en cuanto aparezca una instancia libre,
//! o `timeout` si no aparece. Node no deja provocar esto de forma determinista.
//!
//! Solo existe en Windows: en los demás sistemas el fichero queda vacío y las expectativas de lint
//! van bajo `cfg_attr(windows, ..)` para que no cuenten como incumplidas allí.

#![cfg(windows)]
#![cfg_attr(
    windows,
    expect(
        clippy::unwrap_used,
        reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
    )
)]
#![cfg_attr(
    windows,
    expect(
        unsafe_code,
        reason = "FFI de prueba contra la API del sistema operativo; cada bloque lleva su `// SAFETY:`"
    )
)]

use engram_motor::tuberia::transporte::Conexion;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn CreateNamedPipeW(
        nombre: *const u16,
        modo_apertura: u32,
        modo_tuberia: u32,
        max_instancias: u32,
        tam_salida: u32,
        tam_entrada: u32,
        espera_defecto: u32,
        seguridad: *mut c_void,
    ) -> *mut c_void;
    fn ConnectNamedPipe(h: *mut c_void, ov: *mut c_void) -> i32;
    fn CloseHandle(h: *mut c_void) -> i32;
}

const PIPE_ACCESS_DUPLEX: u32 = 3;
const PIPE_TYPE_BYTE_WAIT: u32 = 0;

/// Instancia de servidor de la tuberia (se cierra al soltarla).
struct Instancia(*mut c_void);
// SAFETY: el HANDLE solo se usa desde el hilo que lo recibe y se cierra una vez.
unsafe impl Send for Instancia {}

impl Instancia {
    fn crear(nombre: &[u16]) -> Self {
        // SAFETY: `nombre` terminado en nulo y vivo; dos instancias como maximo.
        let h = unsafe {
            CreateNamedPipeW(
                nombre.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE_WAIT,
                2,
                4096,
                4096,
                0,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(h as isize, -1, "no se pudo crear la tuberia de prueba");
        Self(h)
    }

    /// Espera a un cliente; el error «ya conectado» tambien vale.
    fn esperar_cliente(&self) {
        // SAFETY: handle propio y valido; llamada bloqueante sin `OVERLAPPED`.
        unsafe {
            ConnectNamedPipe(self.0, std::ptr::null_mut());
        }
    }
}

impl Drop for Instancia {
    fn drop(&mut self) {
        // SAFETY: handle propio, cerrado una sola vez.
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn nombre() -> (String, Vec<u16>) {
    // Un nombre distinto por prueba: corren en paralelo dentro del mismo proceso.
    static CONTADOR: AtomicUsize = AtomicUsize::new(0);
    let n = format!(
        r"\\.\pipe\sugo-engram-prueba-ocupada-{}-{}",
        std::process::id(),
        CONTADOR.fetch_add(1, Ordering::Relaxed)
    );
    let w = n.encode_utf16().chain(std::iter::once(0)).collect();
    (n, w)
}

/// Deja la unica instancia disponible ya conectada a `primero`.
fn ocupar(n: &str, w: &[u16]) -> (Instancia, Conexion) {
    let a = Instancia::crear(w);
    let a_para_hilo = Instancia(a.0);
    let hilo = std::thread::spawn(move || {
        a_para_hilo.esperar_cliente();
        // El manejador sigue siendo de `a`: se evita cerrarlo dos veces.
        std::mem::forget(a_para_hilo);
    });
    let primero = Conexion::abrir(n, Instant::now() + Duration::from_secs(2)).unwrap();
    hilo.join().unwrap();
    (a, primero)
}

#[test]
fn con_la_tuberia_ocupada_espera_y_conecta_cuando_aparece_una_instancia() {
    let (n, w) = nombre();
    let (_a, _primero) = ocupar(&n, &w);
    let w2 = w.clone();
    let hilo = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let b = Instancia::crear(&w2);
        b.esperar_cliente();
        std::thread::sleep(Duration::from_millis(200));
    });
    let inicio = Instant::now();
    let segundo = Conexion::abrir(&n, Instant::now() + Duration::from_secs(5))
        .expect("debia reintentar tras ERROR_PIPE_BUSY y conectar");
    assert!(
        inicio.elapsed() >= Duration::from_millis(300),
        "conecto sin esperar: {:?}",
        inicio.elapsed()
    );
    segundo.cerrar();
    hilo.join().unwrap();
}

#[test]
fn con_la_tuberia_ocupada_para_siempre_da_timeout_dentro_del_presupuesto() {
    let (n, w) = nombre();
    let (_a, _primero) = ocupar(&n, &w);
    let inicio = Instant::now();
    let err = Conexion::abrir(&n, Instant::now() + Duration::from_millis(500))
        .err()
        .expect("sin instancia libre no puede conectar");
    assert_eq!(err.codigo(), "timeout");
    assert!(
        inicio.elapsed() < Duration::from_secs(3),
        "{:?}",
        inicio.elapsed()
    );
}
