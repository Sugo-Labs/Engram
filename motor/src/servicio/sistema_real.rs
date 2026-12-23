//! La implementación de producción de la frontera [`Sistema`]: toca de verdad el disco, lanza
//! los programas del sistema y habla con el demonio por la tubería.
//!
//! Las pruebas NO usan esta pieza (usan un doble que anota lo que se le pide): ejecutar sus
//! operaciones registra, desregistra y para el servicio real del usuario. Solo el ejecutable
//! (`engram servicio`) la construye.
//!
//! Puerta pública: [`SistemaReal`].

use super::proceso::{lanzar, TOPE};
#[cfg(windows)]
use super::sistema::LecturaRegistro;
use super::sistema::{Ejecucion, Espera, Sistema};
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

    #[cfg(windows)]
    fn ruta_de_programa(&self, nombre: &str) -> Result<String, ErrorServicio> {
        ruta_completa(nombre).map_err(|detalle| ErrorServicio::Comando {
            orden: nombre.to_string(),
            codigo: None,
            detalle,
        })
    }

    fn escribir_fichero(&self, ruta: &Path, contenido: &str) -> Result<(), ErrorServicio> {
        escribir_bytes(ruta, contenido.as_bytes())
    }

    fn escribir_fichero_con_modo(
        &self,
        ruta: &Path,
        contenido: &str,
        modo: u32,
    ) -> Result<(), ErrorServicio> {
        crate::escritura_atomica::escribir_con_modo(ruta, contenido.as_bytes(), modo).map_err(|e| {
            ErrorServicio::Escritura {
                ruta: ruta.to_string_lossy().into_owned(),
                detalle: e.to_string(),
            }
        })
    }

    fn escribir_fichero_utf16(&self, ruta: &Path, contenido: &str) -> Result<(), ErrorServicio> {
        escribir_bytes(ruta, &utf16_con_marca(contenido))
    }

    /// La API del registro en UTF-16, no el texto de `reg query` (ver [`Sistema::leer_valor_registro`]).
    /// Fuera de Windows queda la de por defecto: `reg` no existe y la lectura sale «sin leer».
    #[cfg(windows)]
    fn leer_valor_registro(&self, clave: &str, nombre: &str) -> LecturaRegistro {
        super::registro_windows::leer_valor(clave, nombre)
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

    fn lanzar_demonio(&self) -> Result<(), ErrorServicio> {
        let mut opciones = self.opciones();
        opciones.arrancar_demonio = true;
        // El presupuesto de un hook (3 s) no basta: aquí arranca en frío, quizá tras una migración.
        opciones.presupuesto_arranque = Espera::ARRANQUE.tope;
        opciones.bajo_cerrojo_del_actualizador = true;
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

/// Escribe `bytes` en `ruta` de forma atómica: una definición de servicio o un lanzador truncados
/// impedirían arrancar el demonio.
fn escribir_bytes(ruta: &Path, bytes: &[u8]) -> Result<(), ErrorServicio> {
    crate::escritura_atomica::escribir(ruta, bytes).map_err(|e| ErrorServicio::Escritura {
        ruta: ruta.to_string_lossy().into_owned(),
        detalle: e.to_string(),
    })
}

/// `texto` en UTF-16 LE precedido de la marca de orden de bytes (`FF FE`).
fn utf16_con_marca(texto: &str) -> Vec<u8> {
    [0xFEFF_u16]
        .into_iter()
        .chain(texto.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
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
        // UTF-8 sin marca de orden de bytes y con `\r\n` intactos: la unidad de systemd y el plist
        // lo necesitan así.
        s.escribir_fichero(&f, "a\r\nb\r\n").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"a\r\nb\r\n");
        assert!(s.existe(&f));
        // El lanzador de Windows: UTF-16 LE con marca, `\r\n` intactos y la «ñ» en una unidad.
        s.escribir_fichero_utf16(&f, "ñ\r\n").unwrap();
        assert_eq!(
            std::fs::read(&f).unwrap(),
            [0xFF, 0xFE, 0xF1, 0x00, 0x0D, 0x00, 0x0A, 0x00]
        );
        s.borrar_fichero(&f).unwrap();
        assert!(!s.existe(&f));
        // Borrar lo que ya no está no es un error (`rmSync` con `force`).
        s.borrar_fichero(&f).unwrap();
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Borra la carpeta de una prueba al soltarse, también si la prueba falla a medias.
    #[cfg(windows)]
    struct Borrar(PathBuf);

    #[cfg(windows)]
    impl Drop for Borrar {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Validación real del lanzador: el `.vbs` de `servicio install` (plantilla real, escrito en
    /// UTF-16 con marca) bajo una carpeta con «ñ», «ú» y «é» lo ejecuta Windows Script Host y lanza
    /// la orden con la ruta íntegra; la orden es aquí un `.cmd` propio que deja un marcador junto a
    /// sí. Con UTF-8 como página ANSI (la máquina de desarrollo) un `.vbs` sin marca también
    /// funciona: lo que se comprueba es que WSH acepta el UTF-16 con marca y resuelve la ruta.
    #[cfg(windows)]
    #[test]
    fn wsh_ejecuta_el_lanzador_utf16_bajo_una_ruta_con_acentos() {
        use crate::programas_sistema::WSCRIPT;
        use crate::servicio::definicion::{Definicion, OrdenLanzada};
        use crate::servicio::windows::artefactos;
        use std::time::{Duration, Instant};
        let base = temporal("vbs");
        let _borrar = Borrar(base.clone());
        let raiz = base.join("Peña ñandú José");
        std::fs::create_dir_all(raiz.join("data")).unwrap();
        let marca = raiz.join("marca.cmd");
        std::fs::write(&marca, "@echo ok> \"%~dp0marcador.txt\"\r\n").unwrap();
        let def = Definicion {
            raiz: raiz.to_string_lossy().into_owned(),
            orden: OrdenLanzada::nueva(marca.to_string_lossy(), Vec::new()),
            home: None,
            xdg_config: None,
            log_demonio: String::new(),
        };
        let a = artefactos(&def, WSCRIPT);
        sistema(&base)
            .escribir_fichero_utf16(Path::new(&a.ruta_vbs), &a.contenido_vbs)
            .unwrap();
        assert!(std::fs::read(&a.ruta_vbs)
            .unwrap()
            .starts_with(&[0xFF, 0xFE]));
        let r = sistema(&base).ejecutar(
            "cscript",
            &["//nologo".into(), "//B".into(), a.ruta_vbs.clone()],
        );
        if r.no_encontrado {
            eprintln!("AVISO: este Windows no tiene cscript; prueba omitida");
            return;
        }
        assert!(r.ok(), "{r:?}");
        // `Run(..., 0, False)` no espera a la orden: se sondea el marcador con tope.
        // Se espera al texto completo y no a que exista: así `cmd` ya lo soltó al borrar la carpeta.
        let marcador = raiz.join("marcador.txt");
        let escrito = || std::fs::read_to_string(&marcador).is_ok_and(|t| t.trim() == "ok");
        let limite = Instant::now() + Duration::from_secs(30);
        while !escrito() && Instant::now() < limite {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(escrito(), "WSH no lanzó {}", marca.display());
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

    /// Causa raíz: el plist del LaunchAgent se escribía con los permisos que dejara la máscara del
    /// proceso, o con los del fichero previo si existía: un destino privado (0600) lo dejaba ilegible
    /// para launchd cuando el servicio corre en otra sesión. Debe quedar siempre en 0644.
    #[cfg(unix)]
    #[test]
    fn el_plist_queda_en_0644_aunque_el_destino_previo_fuese_privado() {
        use super::super::contrato::escribir_con_carpetas;
        use std::os::unix::fs::PermissionsExt;
        let d = temporal("plist-0644");
        let ruta = d.join("LaunchAgents").join("agente.plist");
        let s = sistema(&d);
        escribir_con_carpetas(&s, &ruta, "uno", Some(0o644)).unwrap();
        std::fs::set_permissions(&ruta, std::fs::Permissions::from_mode(0o600)).unwrap();
        escribir_con_carpetas(&s, &ruta, "dos", Some(0o644)).unwrap();
        let modo = std::fs::metadata(&ruta).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo, 0o644);
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "dos");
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
