//! La implementación de producción de la frontera [`Sistema`]: toca de verdad el disco, lanza
//! los programas del sistema y habla con el demonio por la tubería.
//!
//! Las pruebas NO usan sus operaciones de supervisor (usan un doble que anota lo que se le pide):
//! tocarían la entrada de arranque y el demonio reales del usuario.
//!
//! Puerta pública: [`SistemaReal`].

use super::proceso::{lanzar, TOPE};
#[cfg(windows)]
use super::sistema::LecturaRegistro;
use super::sistema::{Cerrojo, Ejecucion, Espera, Sistema};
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

    /// Cómo conecta un cliente de consola SIN arrancar el demonio: informar del estado o pararlo no
    /// debe resucitarlo.
    fn opciones(&self) -> Opciones {
        let mut opciones = Opciones::nuevas(self.ruta_bd.clone(), TipoCliente::Cli);
        opciones.arrancar_demonio = false;
        opciones.raiz = Some(self.raiz.clone());
        opciones.config = self.config.clone();
        opciones
    }

    /// `None` si nadie escucha o el saludo falla.
    fn conectar(&self) -> Option<Cliente> {
        Cliente::conectar(self.opciones()).ok()
    }
}

impl Sistema for SistemaReal {
    fn ejecutar(&self, programa: &str, args: &[String]) -> Ejecucion {
        // Causa raíz: la raíz de una instalación que aún no existe (el relevo consulta antes de crearla)
        // hacía fallar el lanzamiento y la consulta se leía como «no hay entrada». Solo se usa como
        // directorio de trabajo si existe; si no, el del proceso (los programas lanzados no lo
        // necesitan).
        let cwd = self.raiz.is_dir().then_some(self.raiz.as_path());
        #[cfg(windows)]
        let completa = match ruta_completa(programa) {
            Ok(ruta) => ruta,
            Err(causa) => {
                return Ejecucion {
                    stderr: causa,
                    ..Ejecucion::default()
                }
            }
        };
        #[cfg(windows)]
        let programa = completa.as_str();
        lanzar(programa, args, cwd, TOPE)
    }

    /// La API del registro en UTF-16, no el texto de `reg query` (ver [`Sistema::leer_valor_registro`]).
    /// Fuera de Windows queda la de por defecto: `reg` no existe y la lectura sale «sin leer».
    #[cfg(windows)]
    fn leer_valor_registro(&self, clave: &str, nombre: &str) -> LecturaRegistro {
        super::registro_windows::leer_valor(clave, nombre)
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

    fn lanzar_demonio(&self, cerrojo: Cerrojo) -> Result<(), ErrorServicio> {
        let mut opciones = self.opciones();
        opciones.arrancar_demonio = true;
        // El presupuesto de un hook (3 s) no basta: aquí arranca en frío, quizá tras una migración.
        opciones.presupuesto_arranque = Espera::ARRANQUE.tope;
        opciones.bajo_cerrojo_del_actualizador = cerrojo == Cerrojo::Tomado;
        let cliente = Cliente::conectar(opciones).map_err(|e| ErrorServicio::SinArrancar {
            detalle: e.to_string(),
        })?;
        cliente.cerrar();
        Ok(())
    }

    fn terminar_proceso(&self, pid: u32) -> bool {
        /// Tope para confirmar que murió.
        const TOPE_TERMINAR: std::time::Duration = std::time::Duration::from_secs(10);
        // Un PID que ya no existe no se ha terminado aquí: `false`, para que el mensaje diga que no
        // había demonio que detener y no que se terminó.
        crate::proceso::identificar(pid).is_some_and(|p| crate::proceso::terminar(p, TOPE_TERMINAR))
    }
}

/// `programa` tal cual si ya es una ruta; si es un nombre, la ruta del programa del sistema.
#[cfg(windows)]
fn ruta_completa(programa: &str) -> Result<String, String> {
    if Path::new(programa).is_absolute() {
        return Ok(programa.to_string());
    }
    let ruta = crate::programas_sistema::ruta(programa)?;
    ruta.into_os_string()
        .into_string()
        .map_err(|r| format!("la ruta de {programa} no es texto válido: {r:?}"))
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
    fn borra_un_fichero_y_que_ya_no_este_no_es_un_error() {
        let d = temporal("ficheros");
        let s = sistema(&d);
        let f = d.join("x.txt");
        std::fs::write(&f, "a").unwrap();
        assert!(s.existe(&f));
        assert_eq!(s.leer_fichero(&f).as_deref(), Some("a"));
        s.borrar_fichero(&f).unwrap();
        assert!(!s.existe(&f));
        s.borrar_fichero(&f).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Arrancar a mano respeta el mantenimiento; quien tiene el cerrojo, no. Con él tomado, el
    /// segundo llega a intentar el lanzamiento y falla porque en la raíz no hay ejecutable.
    #[test]
    fn lanzar_respeta_el_cerrojo_salvo_que_se_tenga() {
        use crate::servicio::sistema::Cerrojo;
        let d = temporal("cerrojo");
        let s = sistema(&d);
        let testigo =
            crate::actualizador::cerrojo::tomar(&crate::rutas::Rutas::desde_raiz(&d).datos())
                .unwrap();
        let frenado = s.lanzar_demonio(Cerrojo::Respetar).unwrap_err().to_string();
        assert!(frenado.contains("en mantenimiento"), "{frenado}");
        let intentado = s.lanzar_demonio(Cerrojo::Tomado).unwrap_err().to_string();
        assert!(intentado.contains("no se pudo lanzar"), "{intentado}");
        drop(testigo);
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
