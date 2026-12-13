//! Enlaces a carpetas: junction en Windows, enlace simbólico en el resto.
//!
//! Por qué un junction y no un enlace simbólico en Windows: crear un enlace simbólico exige
//! privilegios (administrador o modo de desarrollador) y el instalador corre como usuario normal;
//! un junction no los necesita. `std` solo sabe crear los simbólicos, así que el junction se crea
//! por FFI directa a kernel32 (sin crates), como el transporte de la tubería: se crea la carpeta
//! vacía y se le pone un punto de reanálisis de tipo `MOUNT_POINT` con el destino.
//!
//! Puerta pública: [`crear_enlace_de_carpeta`], [`retirar_enlace`].

#![cfg_attr(
    windows,
    expect(
        unsafe_code,
        reason = "frontera con el sistema operativo: lectura de enlaces y puntos de reanálisis de Windows"
    )
)]

use std::io;

/// Crea en `enlace` un enlace a la carpeta `destino` (ruta absoluta y normalizada).
///
/// # Errors
///
/// El error de E/S del sistema si no se puede crear el enlace (en Windows, el junction).
pub fn crear_enlace_de_carpeta(destino: &str, enlace: &str) -> io::Result<()> {
    #[cfg(windows)]
    {
        junction::crear(destino, enlace)
    }
    #[cfg(not(windows))]
    {
        std::os::unix::fs::symlink(destino, enlace)
    }
}

/// Retira SOLO el enlace, nunca el contenido al que apunta: `remove_file` y, si el sistema lo
/// exige (un junction o enlace a carpeta en Windows), `remove_dir`, que falla ante una carpeta real
/// no vacía.
///
/// # Errors
///
/// El error de E/S del sistema si no se puede retirar, incluida una carpeta real no vacía.
pub fn retirar_enlace(enlace: &str) -> io::Result<()> {
    std::fs::remove_file(enlace).or_else(|_| std::fs::remove_dir(enlace))
}

#[cfg(windows)]
mod junction {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;

    type Handle = *mut c_void;

    const GENERIC_WRITE: u32 = 0x4000_0000;
    const OPEN_EXISTING: u32 = 3;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const INVALID_HANDLE_VALUE: isize = -1;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            nombre: *const u16,
            acceso: u32,
            compartir: u32,
            seguridad: *mut c_void,
            disposicion: u32,
            banderas: u32,
            plantilla: Handle,
        ) -> Handle;
        fn DeviceIoControl(
            dispositivo: Handle,
            codigo: u32,
            entrada: *const c_void,
            tam_entrada: u32,
            salida: *mut c_void,
            tam_salida: u32,
            devueltos: *mut u32,
            superpuesto: *mut c_void,
        ) -> i32;
        fn CloseHandle(h: Handle) -> i32;
    }

    /// Cabecera + datos de un `REPARSE_DATA_BUFFER` de punto de montaje, serializados a mano (el
    /// diseño en memoria es el del documento de Windows: etiqueta, longitud de datos, reservado,
    /// cuatro desplazamientos/longitudes de nombre y el búfer de rutas en UTF-16).
    fn buffer_de_reanalisis(destino: &str) -> io::Result<Vec<u8>> {
        // Nombre de sustitución (forma del núcleo, `\??\C:\…`) y nombre visible (`C:\…`).
        let sustituto: Vec<u16> = format!("\\??\\{destino}").encode_utf16().collect();
        let visible: Vec<u16> = destino.encode_utf16().collect();
        let mut rutas: Vec<u8> = Vec::new();
        for unidad in sustituto
            .iter()
            .chain([&0u16])
            .chain(visible.iter())
            .chain([&0u16])
        {
            rutas.extend_from_slice(&unidad.to_le_bytes());
        }
        let datos = 8 + rutas.len();
        let (Ok(datos_u16), Ok(sust_len), Ok(vis_len), Ok(vis_off)) = (
            u16::try_from(datos),
            u16::try_from(sustituto.len() * 2),
            u16::try_from(visible.len() * 2),
            u16::try_from((sustituto.len() + 1) * 2),
        ) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "la ruta del destino es demasiado larga para un junction",
            ));
        };
        let mut b = Vec::with_capacity(8 + datos);
        b.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
        b.extend_from_slice(&datos_u16.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes()); // reservado
        b.extend_from_slice(&0u16.to_le_bytes()); // desplazamiento del nombre de sustitución
        b.extend_from_slice(&sust_len.to_le_bytes());
        b.extend_from_slice(&vis_off.to_le_bytes());
        b.extend_from_slice(&vis_len.to_le_bytes());
        b.extend_from_slice(&rutas);
        Ok(b)
    }

    /// Crea el junction `enlace` → `destino`. Si falla tras crear la carpeta, la retira: no deja un
    /// directorio vacío que luego se confundiría con una carpeta REAL del usuario.
    pub fn crear(destino: &str, enlace: &str) -> io::Result<()> {
        let buffer = buffer_de_reanalisis(destino)?;
        std::fs::create_dir(enlace)?;
        let resultado = poner_punto_de_reanalisis(enlace, &buffer);
        if resultado.is_err() {
            let _ = std::fs::remove_dir(enlace);
        }
        resultado
    }

    fn poner_punto_de_reanalisis(enlace: &str, buffer: &[u8]) -> io::Result<()> {
        let nombre: Vec<u16> = std::ffi::OsStr::new(enlace)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `nombre` es una cadena UTF-16 terminada en cero que vive durante la llamada; el
        // resto de punteros son nulos, que `CreateFileW` admite.
        let h = unsafe {
            CreateFileW(
                nombre.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if h as isize == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let mut devueltos = 0u32;
        let Ok(tam) = u32::try_from(buffer.len()) else {
            // SAFETY: `h` es un descriptor válido recién abierto.
            unsafe { CloseHandle(h) };
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "búfer demasiado grande",
            ));
        };
        // SAFETY: `h` es válido; `buffer` es un búfer de entrada de `tam` bytes con el formato de
        // `REPARSE_DATA_BUFFER`; no hay búfer de salida ni estructura superpuesta (llamada
        // síncrona), y `devueltos` vive durante la llamada.
        let ok = unsafe {
            DeviceIoControl(
                h,
                FSCTL_SET_REPARSE_POINT,
                buffer.as_ptr().cast::<c_void>(),
                tam,
                std::ptr::null_mut(),
                0,
                &mut devueltos,
                std::ptr::null_mut(),
            )
        };
        let error = (ok == 0).then(io::Error::last_os_error);
        // SAFETY: `h` es un descriptor válido que se cierra una sola vez.
        unsafe { CloseHandle(h) };
        error.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn carpeta(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("engram-enlace-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn crea_y_retira_un_enlace_sin_tocar_el_destino() {
        let base = carpeta("a");
        let destino = base.join("destino");
        std::fs::create_dir_all(&destino).unwrap();
        std::fs::write(destino.join("SKILL.md"), "x").unwrap();
        let enlace = base.join("enlace");
        crear_enlace_de_carpeta(&destino.to_string_lossy(), &enlace.to_string_lossy()).unwrap();
        // El contenido es visible a través del enlace y el enlace es un enlace (no una carpeta real).
        assert!(enlace.join("SKILL.md").exists());
        let meta = std::fs::symlink_metadata(&enlace).unwrap();
        assert!(
            meta.file_type().is_symlink(),
            "debe reconocerse como enlace"
        );
        let objetivo = std::fs::read_link(&enlace).unwrap();
        assert_eq!(
            super::super::estilo_ruta::norm_path(&objetivo.to_string_lossy()),
            super::super::estilo_ruta::norm_path(&destino.to_string_lossy())
        );
        retirar_enlace(&enlace.to_string_lossy()).unwrap();
        assert!(!enlace.exists());
        assert!(
            destino.join("SKILL.md").exists(),
            "el destino sigue intacto"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn no_retira_una_carpeta_real_con_contenido() {
        let base = carpeta("b");
        let real = base.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("a"), "x").unwrap();
        assert!(retirar_enlace(&real.to_string_lossy()).is_err());
        assert!(real.join("a").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
