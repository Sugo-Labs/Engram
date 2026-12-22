//! Los programas que trae Windows (`reg`, `cmd`, `rundll32`, `wscript`) y su ruta completa: dueño
//! ÚNICO de dónde están.
//!
//! Lanzados por su nombre, Windows los busca antes en la carpeta del ejecutable que en la suya: un
//! `reg.exe` puesto junto a `engram.exe` (o en la carpeta desde la que se lanza) se ejecutaría con
//! los permisos del usuario. Aquí salen siempre de la carpeta del sistema, que solo cambia un
//! administrador. Si Windows no la dice, hay error: nunca se cae al nombre suelto.
//!
//! Lo que no trae Windows (`git`, `code`, `claude`...) no pasa por aquí: lo busca
//! `instalador::ejecutables`, que también da rutas completas.
//!
//! La prueba `motor/tests/programas_del_sistema.rs` impide nombrarlos o lanzarlos en otro sitio.
//!
//! Puerta (para el resto del crate): [`REG`], [`CMD`], [`RUNDLL32`], [`WSCRIPT`] y, en Windows, [`ruta`].

#![cfg_attr(
    windows,
    expect(
        unsafe_code,
        reason = "frontera con el sistema operativo: carpeta del sistema de Windows"
    )
)]

/// El registro de Windows por línea de órdenes.
pub(crate) const REG: &str = "reg";
/// El intérprete de órdenes.
#[cfg(windows)]
pub(crate) const CMD: &str = "cmd";
/// Lanza una función de una biblioteca del sistema.
#[cfg(windows)]
pub(crate) const RUNDLL32: &str = "rundll32";
/// Windows Script Host sin consola. Con extensión porque así se nombra en la entrada de arranque.
pub(crate) const WSCRIPT: &str = "wscript.exe";

/// Ruta completa del programa del sistema `nombre` (con o sin `.exe`). No mira si existe: que falte
/// lo dice el lanzamiento, como con cualquier otro programa.
///
/// # Errors
///
/// El motivo, si `nombre` no es un nombre suelto o Windows no dice cuál es su carpeta.
#[cfg(windows)]
pub(crate) fn ruta(nombre: &str) -> Result<std::path::PathBuf, String> {
    if nombre.is_empty() || nombre.contains(['\\', '/', ':', '\0']) {
        return Err(format!(
            "{nombre:?} no es el nombre de un programa del sistema"
        ));
    }
    let mut fichero = nombre.to_string();
    if !nombre.to_ascii_lowercase().ends_with(".exe") {
        fichero.push_str(".exe");
    }
    Ok(carpeta_del_sistema()?.join(fichero))
}

#[cfg(windows)]
fn carpeta_del_sistema() -> Result<std::path::PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemDirectoryW(bufer: *mut u16, tamano: u32) -> u32;
    }
    let mut bufer = vec![0u16; 260];
    // Dos vueltas bastan (la primera dice cuánto hace falta); la tercera es margen.
    for _ in 0..3 {
        let tamano = u32::try_from(bufer.len()).unwrap_or(u32::MAX);
        // SAFETY: `bufer` está vivo y tiene al menos `tamano` unidades; la función escribe como
        // mucho esas y no guarda el puntero.
        let n = unsafe { GetSystemDirectoryW(bufer.as_mut_ptr(), tamano) } as usize;
        if n == 0 {
            return Err(format!(
                "Windows no dice cuál es su carpeta del sistema: {}",
                std::io::Error::last_os_error()
            ));
        }
        // Si cabe, `n` es la longitud sin el cero final; si no, el tamaño que hace falta con él.
        if n < bufer.len() {
            return Ok(std::ffi::OsString::from_wide(&bufer[..n]).into());
        }
        bufer = vec![0u16; n];
    }
    Err("Windows no dice cuál es su carpeta del sistema: su tamaño cambia en cada intento".into())
}

#[cfg(all(test, windows))]
mod pruebas {
    use super::*;

    #[test]
    fn cada_programa_sale_de_la_carpeta_del_sistema() {
        let sistema =
            std::path::Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32");
        for nombre in [REG, CMD, RUNDLL32, WSCRIPT] {
            let r = ruta(nombre).unwrap();
            assert!(r.is_absolute(), "{r:?}");
            let carpeta = r.parent().unwrap().to_string_lossy().to_lowercase();
            assert_eq!(carpeta, sistema.to_string_lossy().to_lowercase());
        }
        assert!(ruta(REG).unwrap().ends_with("reg.exe"));
        assert!(ruta(WSCRIPT).unwrap().ends_with("wscript.exe"));
        assert!(ruta(CMD).unwrap().is_file());
    }

    /// Lo que hace el proceso hijo de la prueba de abajo; por su cuenta no comprueba nada nuevo.
    #[test]
    #[ignore = "la lanza un_senuelo_junto_al_ejecutable_no_se_ejecuta como proceso aparte"]
    fn hijo_que_lanza_programas_del_sistema() {
        use crate::servicio::sistema::Sistema;
        let tope = std::time::Duration::from_secs(20);
        let r = crate::proceso::lanzar_linea_cmd("echo hola", None, tope);
        assert_eq!(r.stdout.trim(), "hola", "{r:?}");
        let aqui = std::env::current_dir().unwrap();
        let sistema = crate::servicio::sistema_real::SistemaReal::nuevo(
            aqui.clone(),
            aqui.join("m.db"),
            crate::config::Config::desde_pares::<_, &str, &str>([]),
        );
        let r = sistema.ejecutar(REG, &["/?".to_string()]);
        assert!(r.ok(), "{r:?}");
        assert!(sistema.ruta_de_programa(WSCRIPT).unwrap().contains('\\'));
    }

    /// Con ficheros de texto llamados como los programas de Windows junto al ejecutable y en la
    /// carpeta de trabajo, se lanzan los de Windows: uno de esos señuelos no llegaría ni a arrancar.
    #[test]
    fn un_senuelo_junto_al_ejecutable_no_se_ejecuta() {
        let base = std::env::temp_dir().join(format!("engram-senuelos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (junto, actual) = (base.join("junto"), base.join("actual"));
        for carpeta in [&junto, &actual] {
            std::fs::create_dir_all(carpeta).unwrap();
            for nombre in ["reg", "cmd", "rundll32", "wscript"] {
                std::fs::write(carpeta.join(format!("{nombre}.exe")), "no soy un programa")
                    .unwrap();
            }
        }
        let copia = junto.join("pruebas.exe");
        std::fs::copy(std::env::current_exe().unwrap(), &copia).unwrap();
        let salida = std::process::Command::new(&copia)
            .args(["--ignored", "--exact"])
            .arg("programas_sistema::pruebas::hijo_que_lanza_programas_del_sistema")
            .current_dir(&actual)
            .output()
            .unwrap();
        let texto = String::from_utf8_lossy(&salida.stdout).into_owned();
        let _ = std::fs::remove_dir_all(&base);
        assert!(
            salida.status.success() && texto.contains("1 passed"),
            "{texto}"
        );
    }

    #[test]
    fn lo_que_no_es_un_nombre_suelto_es_un_error() {
        for malo in ["", r"..\reg", "a/reg", r"C:\x\reg.exe", "reg:x", "reg\0"] {
            assert!(ruta(malo).is_err(), "{malo:?}");
        }
    }
}
