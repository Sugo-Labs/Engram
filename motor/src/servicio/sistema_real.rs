//! La implementación de producción de la frontera [`Sistema`]: toca de verdad el disco, lanza
//! los programas del sistema y habla con el demonio por la tubería.
//!
//! Las pruebas NO usan esta pieza (usan un doble que anota lo que se le pide): ejecutar sus
//! operaciones registra, desregistra y para el servicio real del usuario. Solo el ejecutable
//! (`engram servicio`) la construye.
//!
//! Puerta pública: [`SistemaReal`].

use super::proceso::{lanzar, TOPE};
use super::sistema::{Ejecucion, Sistema};
use crate::config::Config;
use crate::error::ErrorServicio;
use crate::json::{Objeto, Valor};
use crate::tuberia::{Cliente, Opciones, TipoCliente};
use std::path::{Path, PathBuf};

/// El sistema real.
#[derive(Debug, Clone)]
pub struct SistemaReal {
    raiz: PathBuf,
    ruta_bd: PathBuf,
    config: Config,
}

impl SistemaReal {
    /// `raiz` es el directorio de trabajo de los programas que se lanzan (la raíz de instalación,
    /// como el `cwd` de `_run` en Node); `ruta_bd` y `config` fijan a qué demonio se habla (el
    /// extremo sale de la ruta de la base).
    pub fn nuevo(raiz: PathBuf, ruta_bd: PathBuf, config: Config) -> Self {
        Self {
            raiz,
            ruta_bd,
            config,
        }
    }

    /// Conecta como cliente de consola SIN arrancar el demonio: informar del estado o pararlo no
    /// debe resucitarlo. `None` si nadie escucha o el saludo falla.
    fn conectar(&self) -> Option<Cliente> {
        let mut opciones = Opciones::nuevas(self.ruta_bd.clone(), TipoCliente::Cli);
        opciones.arrancar_demonio = false;
        opciones.raiz = Some(self.raiz.clone());
        opciones.config = self.config.clone();
        Cliente::conectar(opciones).ok()
    }
}

impl Sistema for SistemaReal {
    fn ejecutar(&self, programa: &str, args: &[String]) -> Ejecucion {
        // Causa raíz: la raíz de una instalación que aún no existe (el relevo consulta antes de crearla)
        // hacía fallar el lanzamiento y la consulta se leía como «no hay entrada». Solo se usa como
        // directorio de trabajo si existe; si no, el del proceso (los programas lanzados no lo
        // necesitan).
        let cwd = self.raiz.is_dir().then_some(self.raiz.as_path());
        lanzar(programa, args, cwd, TOPE)
    }

    fn escribir_fichero(&self, ruta: &Path, contenido: &str) -> Result<(), ErrorServicio> {
        // Atómica: una definición de servicio truncada impediría arrancar el demonio.
        crate::escritura_atomica::escribir(ruta, contenido.as_bytes()).map_err(|e| {
            ErrorServicio::Escritura {
                ruta: ruta.to_string_lossy().into_owned(),
                detalle: e.to_string(),
            }
        })
    }

    fn crear_carpetas(&self, ruta: &Path) -> Result<(), ErrorServicio> {
        std::fs::create_dir_all(ruta).map_err(|e| ErrorServicio::Escritura {
            ruta: ruta.to_string_lossy().into_owned(),
            detalle: e.to_string(),
        })
    }

    fn borrar_fichero(&self, ruta: &Path) -> Result<(), ErrorServicio> {
        match std::fs::remove_file(ruta) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(ErrorServicio::Escritura {
                ruta: ruta.to_string_lossy().into_owned(),
                detalle: e.to_string(),
            }),
        }
    }

    fn existe(&self, ruta: &Path) -> bool {
        ruta.exists()
    }

    fn leer_fichero(&self, ruta: &Path) -> Option<String> {
        // Una unidad o un plist miden unos cientos de bytes; lo leído de disco es entrada no
        // fiable y un fichero enorme con ese nombre no debe cargarse entero (pasado el tope se
        // rechaza, no se lee truncado: un recorte daría por «distinta» una unidad válida).
        const TOPE: u64 = 64 * 1024;
        crate::lectura_acotada::leer_texto_laxo(ruta, TOPE).ok()
    }

    #[cfg(unix)]
    fn uid(&self) -> Result<u32, ErrorServicio> {
        Ok(crate::tuberia::usuario::uid_real())
    }

    #[cfg(not(unix))]
    fn uid(&self) -> Result<u32, ErrorServicio> {
        Err(ErrorServicio::SinUid)
    }

    fn consultar_demonio(&self) -> Option<Valor> {
        let cliente = self.conectar()?;
        let respuesta = cliente.llamar_por_defecto("admin.status", Valor::Objeto(Objeto::new()));
        cliente.cerrar();
        respuesta.ok()
    }

    fn apagar_demonio(&self, motivo: &str) -> bool {
        let Some(cliente) = self.conectar() else {
            return false;
        };
        let mut params = Objeto::new();
        params.insertar("reason", Valor::Texto(motivo.to_string()));
        let ok = cliente
            .llamar_por_defecto("admin.shutdown", Valor::Objeto(params))
            .is_ok();
        cliente.cerrar();
        ok
    }

    fn terminar_proceso(&self, pid: u32) -> bool {
        /// Tope para confirmar que murió.
        const TOPE_TERMINAR: std::time::Duration = std::time::Duration::from_secs(10);
        // Un PID que ya no existe no se ha terminado aquí: `false`, para que el mensaje diga que no
        // había demonio que detener y no que se terminó.
        crate::proceso::identificar(pid).is_some_and(|p| crate::proceso::terminar(p, TOPE_TERMINAR))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Causa raíz: con la raíz aún sin crear (el relevo consulta antes de instalar) el programa no
    /// se lanzaba y la consulta se leía como una respuesta negativa. Debe lanzarse con el
    /// directorio del proceso.
    #[test]
    fn con_la_raiz_sin_crear_el_programa_se_lanza_igual() {
        let ausente =
            std::env::temp_dir().join(format!("engram-sr-sin-crear-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ausente);
        let sistema = SistemaReal::nuevo(
            ausente.clone(),
            ausente.join("m.db"),
            Config::desde_proceso(),
        );
        let yo = std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let r = sistema.ejecutar(&yo, &["--list".to_string()]);
        assert!(r.ok() && !r.no_encontrado, "{r:?}");
    }
    fn temporal(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "engram-motor-sistema-real-{nombre}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn sistema(d: &Path) -> SistemaReal {
        SistemaReal::nuevo(
            d.to_path_buf(),
            d.join("memories.db"),
            Config::desde_pares::<_, &str, &str>([]),
        )
    }

    #[test]
    fn escribe_crea_y_borra_ficheros_en_una_carpeta_temporal() {
        let d = temporal("ficheros");
        let s = sistema(&d);
        let anidada = d.join("a").join("b");
        s.crear_carpetas(&anidada).unwrap();
        let f = anidada.join("x.txt");
        // Sin marca de orden de bytes y con `\r\n` intactos: el VBS lo necesita así.
        s.escribir_fichero(&f, "a\r\nb\r\n").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"a\r\nb\r\n");
        assert!(s.existe(&f));
        s.borrar_fichero(&f).unwrap();
        assert!(!s.existe(&f));
        // Borrar lo que ya no está no es un error (`rmSync` con `force`).
        s.borrar_fichero(&f).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn escribir_en_una_carpeta_inexistente_da_error_tipado() {
        let d = temporal("sin-carpeta");
        let e = sistema(&d)
            .escribir_fichero(&d.join("no").join("x"), "")
            .unwrap_err();
        assert!(matches!(e, ErrorServicio::Escritura { .. }));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn sin_demonio_no_hay_estado_ni_apagado() {
        // Una base en una carpeta temporal propia: su extremo no tiene a nadie escuchando.
        let d = temporal("sin-demonio");
        let s = sistema(&d);
        assert!(s.consultar_demonio().is_none());
        assert!(!s.apagar_demonio("prueba"));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
