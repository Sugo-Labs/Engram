//! Carga en marcha de bibliotecas compartidas del sistema y resolución de sus símbolos: el ÚNICO
//! dueño de `LoadLibraryExW`/`GetProcAddress` y `dlopen`/`dlsym`/`dlerror` del crate. Lo usan la
//! GPU (controlador NVIDIA, `inferencia::gpu::carga`), el TLS de Linux (`libssl`,
//! `red::tls::linux`) y la pregunta por el dominio de Windows (`netapi32`, `carpeta_privada`);
//! cada uno se queda solo con la conversión tipada de sus símbolos.
//!
//! Por qué en marcha y no enlazadas al compilar: el motor debe arrancar en cualquier máquina,
//! tenga o no la biblioteca, y usar la que ya trae el sistema; si falta, [`abrir`] devuelve el
//! motivo y quien llama degrada limpio.
//!
//! Dónde se busca:
//! - Windows: `LoadLibraryExW` con `LOAD_LIBRARY_SEARCH_SYSTEM32`, SOLO en la carpeta del
//!   sistema. La búsqueda normal mira también la carpeta actual y el `PATH`: una DLL plantada ahí
//!   entraría en el proceso del demonio con los permisos del usuario.
//! - POSIX: `dlopen(nombre, RTLD_NOW | RTLD_LOCAL)`. `RTLD_NOW` hace que un símbolo roto falle al
//!   abrir y no a mitad de una operación, y `RTLD_LOCAL` que sus símbolos no se mezclen con los
//!   del resto del proceso. [`Biblioteca::simbolo`] busca en la biblioteca y en las dependencias
//!   que se cargaron con ella (por ejemplo, `libcrypto` a través de `libssl`).
//!
//! Una biblioteca abierta NO se cierra nunca: descargarla con objetos suyos vivos es peligroso y
//! no ahorra nada; el manejador del sistema se abandona a propósito.

#![expect(
    unsafe_code,
    reason = "frontera con el cargador de bibliotecas del sistema operativo"
)]

pub(crate) use so::{abrir, Biblioteca};

/// Desde aquí, este proceso solo busca en la carpeta del sistema las bibliotecas que alguien pida
/// por su nombre, aunque no use [`abrir`]: la biblioteca estándar de Rust pide así `dbghelp.dll`
/// al escribir la traza de un fallo. No afecta a los procesos hijos. Fuera de Windows no hace
/// nada: `dlopen` no mira la carpeta del ejecutable.
///
/// Es lo primero que hace `main`. Las importaciones del propio ejecutable se resuelven antes y las
/// protege el enlace (`engram/build.rs`).
///
/// # Errors
/// El motivo, si Windows rechaza el límite.
pub fn limitar_bibliotecas_al_sistema() -> Result<(), String> {
    so::limitar_al_sistema()
}

#[cfg(windows)]
mod so {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(nombre: *const u16, reservado: *mut c_void, banderas: u32)
            -> *mut c_void;
        fn GetProcAddress(modulo: *mut c_void, nombre: *const c_char) -> *mut c_void;
        fn GetLastError() -> u32;
        fn SetDefaultDllDirectories(banderas: u32) -> i32;
    }

    /// Busca solo en la carpeta del sistema (`System32`), nunca en la actual ni en el `PATH`.
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

    /// Ver [`super::limitar_bibliotecas_al_sistema`].
    pub(super) fn limitar_al_sistema() -> Result<(), String> {
        // SAFETY: sin punteros; solo fija una opción del cargador para este proceso.
        if unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } != 0 {
            return Ok(());
        }
        // SAFETY: solo lee el último error del hilo, que acaba de fijar la llamada anterior.
        Err(format!("error de Windows {}", unsafe { GetLastError() }))
    }

    /// Manejador de la biblioteca abierta. Sin `Drop`: no se cierra nunca (ver la cabecera).
    pub(crate) struct Biblioteca(*mut c_void);

    /// Abre `nombre` desde la carpeta del sistema; el error es el motivo en texto.
    pub(crate) fn abrir(nombre: &str) -> Result<Biblioteca, String> {
        if nombre.contains('\0') {
            return Err(format!(
                "nombre de biblioteca con un carácter nulo: {nombre:?}"
            ));
        }
        let ancho: Vec<u16> = nombre.encode_utf16().chain(Some(0)).collect();
        // SAFETY: `ancho` es UTF-16 terminado en cero (sin nulos intermedios, comprobado arriba)
        // y vive durante la llamada; el segundo argumento debe ser nulo. Con la bandera de
        // búsqueda en `System32` el cargador no mira la carpeta actual ni el `PATH`. Ejecutar
        // el `DllMain` de la biblioteca es el efecto buscado.
        let h = unsafe {
            LoadLibraryExW(
                ancho.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if h.is_null() {
            // SAFETY: solo lee el último error del hilo, que acaba de fijar `LoadLibraryExW`.
            let codigo = unsafe { GetLastError() };
            Err(format!(
                "{nombre} no está en la carpeta del sistema (error de Windows {codigo})"
            ))
        } else {
            Ok(Biblioteca(h))
        }
    }

    impl Biblioteca {
        /// Dirección del símbolo `nombre`, o nula si no existe.
        pub(crate) fn simbolo(&self, nombre: &CStr) -> *mut c_void {
            // SAFETY: `self.0` es un módulo cargado que no se descarga nunca y `nombre` es una
            // cadena terminada en cero viva durante la llamada; si no existe devuelve nulo.
            unsafe { GetProcAddress(self.0, nombre.as_ptr()) }
        }
    }
}

#[cfg(unix)]
mod so {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};

    extern "C" {
        fn dlopen(nombre: *const c_char, banderas: c_int) -> *mut c_void;
        fn dlsym(biblioteca: *mut c_void, nombre: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }

    // Valores de `<dlfcn.h>`: `RTLD_NOW` es 2 en glibc y en las BSD (macOS incluido);
    // `RTLD_LOCAL` es 0 en glibc y 4 en macOS (contrastado con las cabeceras de glibc y con las
    // constantes de las dos plataformas).
    const RTLD_NOW: c_int = 2;
    #[cfg(target_os = "macos")]
    const RTLD_LOCAL: c_int = 4;
    #[cfg(not(target_os = "macos"))]
    const RTLD_LOCAL: c_int = 0;

    /// Ver [`super::limitar_bibliotecas_al_sistema`].
    #[expect(
        clippy::unnecessary_wraps,
        reason = "la firma es la misma en todos los sistemas; en Windows sí puede fallar"
    )]
    pub(super) fn limitar_al_sistema() -> Result<(), String> {
        Ok(())
    }

    /// Manejador de la biblioteca abierta. Sin `Drop`: no se cierra nunca (ver la cabecera).
    pub(crate) struct Biblioteca(*mut c_void);

    /// Abre `nombre` con `dlopen`; el error es el texto de `dlerror`.
    pub(crate) fn abrir(nombre: &str) -> Result<Biblioteca, String> {
        let c = CString::new(nombre)
            .map_err(|_| format!("nombre de biblioteca con un carácter nulo: {nombre:?}"))?;
        // SAFETY: `c` es una cadena terminada en cero viva durante la llamada y las banderas son
        // valores válidos de `<dlfcn.h>`. Ejecutar los constructores de la biblioteca es el
        // efecto buscado.
        let h = unsafe { dlopen(c.as_ptr(), RTLD_NOW | RTLD_LOCAL) };
        if !h.is_null() {
            return Ok(Biblioteca(h));
        }
        // SAFETY: `dlerror` devuelve nulo o una cadena terminada en cero propia de la biblioteca
        // del sistema (por hilo en glibc y en macOS), válida hasta la siguiente llamada `dl*` de
        // este hilo: se copia en el acto.
        let detalle = unsafe {
            let p = dlerror();
            if p.is_null() {
                String::from("dlopen falló sin detalle")
            } else {
                CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        };
        Err(detalle)
    }

    impl Biblioteca {
        /// Dirección del símbolo `nombre`, o nula si no existe.
        pub(crate) fn simbolo(&self, nombre: &CStr) -> *mut c_void {
            // SAFETY: `self.0` es una biblioteca abierta que no se cierra nunca y `nombre` es una
            // cadena terminada en cero viva durante la llamada; si no existe devuelve nulo.
            unsafe { dlsym(self.0, nombre.as_ptr()) }
        }
    }
}

#[cfg(all(test, windows))]
pub(crate) mod pruebas {
    use std::ffi::{c_char, c_void};

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(nombre: *const c_char) -> *mut c_void;
    }

    const SENUELO: &str = "engram-senuelo.dll";
    const ERROR_MOD_NOT_FOUND: i32 = 126;
    const ERROR_BAD_EXE_FORMAT: i32 = 193;

    /// Lo que hace el proceso hijo de la prueba de abajo: el límite no se puede deshacer y no debe
    /// quedarse puesto en el proceso de las demás pruebas.
    #[test]
    #[ignore = "la lanza el_limite_deja_fuera_la_carpeta_del_ejecutable como proceso aparte"]
    fn hijo_que_pide_una_biblioteca_por_su_nombre() {
        let pedir = || {
            // SAFETY: literal terminado en cero; el fichero es texto y Windows no llega a cargarlo.
            let h = unsafe { LoadLibraryA(c"engram-senuelo.dll".as_ptr()) };
            assert!(h.is_null());
            std::io::Error::last_os_error().raw_os_error()
        };
        assert_eq!(
            pedir(),
            Some(ERROR_BAD_EXE_FORMAT),
            "sin límite, lo encuentra"
        );
        super::limitar_bibliotecas_al_sistema().unwrap();
        assert_eq!(pedir(), Some(ERROR_MOD_NOT_FOUND), "con límite, ni lo mira");
    }

    #[test]
    fn el_limite_deja_fuera_la_carpeta_del_ejecutable() {
        entre_senuelos(
            "biblioteca::pruebas::hijo_que_pide_una_biblioteca_por_su_nombre",
            &[SENUELO],
        );
    }

    /// Pasa la prueba ignorada `hijo` en un proceso aparte con DLL falsas al lado de su ejecutable.
    #[expect(
        clippy::unwrap_used,
        reason = "ayudante de pruebas: un pánico es el fallo de la prueba"
    )]
    pub(crate) fn entre_senuelos(hijo: &str, senuelos: &[&str]) {
        let base = std::env::temp_dir().join(format!(
            "engram-limite-{}-{}",
            hijo.len(),
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for senuelo in senuelos {
            std::fs::write(base.join(senuelo), "no soy una DLL").unwrap();
        }
        let copia = base.join("pruebas.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &copia).unwrap();
        let salida = std::process::Command::new(&copia)
            .args(["--ignored", "--exact"])
            .arg(hijo)
            .output()
            .unwrap();
        let texto = String::from_utf8_lossy(&salida.stdout).into_owned();
        let _ = std::fs::remove_dir_all(&base);
        assert!(
            salida.status.success() && texto.contains("1 passed"),
            "{texto}"
        );
    }
}
