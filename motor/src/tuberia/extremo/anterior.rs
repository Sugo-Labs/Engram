//! El sitio del socket de la 5.0 y la 5.1 en Unix, para que esas versiones y esta se encuentren.
//!
//! Por qué existe: al actualizar conviven las dos. Quien sustituye el programa es el viejo, y busca
//! al demonio nuevo donde escuchaba el suyo; los clientes y los ganchos que siguen abiertos, igual.
//! Y al revés, el programa nuevo tiene que ver y parar a un demonio viejo que sigue vivo. Por eso el
//! demonio deja en el sitio anterior un enlace a su socket ([`EnlaceAnterior`]) y el cliente mira
//! ahí cuando en el sitio de ahora no hay ninguno ([`hay_socket`]).
//!
//! Se puede quitar entero (este fichero y `Instancia::anterior`) cuando no queden instalaciones 5.0
//! ni 5.1 que actualizar.
//!
//! No abre ninguna puerta nueva: la carpeta tiene que ser del usuario y estar cerrada, como exigían
//! esas versiones, y el saludo con el testigo es el mismo en los dos sitios.

use crate::config::Config;
use std::path::PathBuf;

/// Socket en el que escucha un demonio 5.0 o 5.1: en `XDG_RUNTIME_DIR` si `es_privada` y, si no, en
/// `sugo-engram` dentro de la carpeta temporal. Reproduce su regla tal cual, con sus defectos:
/// tiene que dar la misma ruta que ellas.
pub(super) fn socket_anterior(
    config: &Config,
    nombre: &str,
    es_privada: &dyn Fn(&str) -> bool,
) -> String {
    let definida = |clave: &&str| config.texto(clave).filter(|v| !v.is_empty());
    let carpeta = match definida(&"XDG_RUNTIME_DIR").filter(|v| es_privada(v)) {
        Some(xdg) => xdg.to_string(),
        None => {
            let temporal = ["TMPDIR", "TMP", "TEMP"]
                .iter()
                .find_map(definida)
                .unwrap_or("/tmp");
            // Una sola barra final, y nunca la de la raíz.
            let sin_barra = temporal.strip_suffix('/').filter(|t| !t.is_empty());
            format!("{}/sugo-engram", sin_barra.unwrap_or(temporal))
        }
    };
    format!("{}/{nombre}", carpeta.trim_end_matches('/'))
}

/// ¿Hay un socket en el sitio anterior `ruta`, en una carpeta que vale? Si no vale, ahí no hay
/// demonio y ya está: como error, a otra cuenta le bastaría con ocupar la carpeta para dejar sin
/// conexión a todos los clientes. Un enlace tampoco cuenta: lo puso un demonio de ahora, y el sitio
/// al que lleva ya se ha mirado.
#[cfg(unix)]
pub(super) fn hay_socket(ruta: &str) -> bool {
    use std::os::unix::fs::FileTypeExt;
    ruta.rsplit_once('/')
        .is_some_and(|(carpeta, _)| comprobar_carpeta(carpeta).is_ok())
        && std::fs::symlink_metadata(ruta).is_ok_and(|m| m.file_type().is_socket())
}

#[cfg(not(unix))]
pub(super) fn hay_socket(_ruta: &str) -> bool {
    false
}

/// El enlace que deja el demonio en el sitio anterior mientras escucha. Al caer se retira, solo si
/// sigue llevando a su socket.
#[derive(Debug)]
pub struct EnlaceAnterior {
    enlace: PathBuf,
    socket: String,
}

impl EnlaceAnterior {
    /// Deja en `anterior` un enlace a `socket`, en lugar del socket o el enlace muertos que hubiera:
    /// quien llama ya sabe que ningún otro demonio sirve la misma base, y el nombre lleva su huella.
    /// `None` si los dos sitios son la misma carpeta y no hace falta.
    ///
    /// # Errors
    ///
    /// El motivo, en llano, si la carpeta no vale, si el nombre lo ocupa otra cosa o si no se puede
    /// dejar el enlace.
    pub fn poner(anterior: &str, socket: &str) -> Result<Option<Self>, String> {
        Ok(enlazar(anterior, socket)?.then(|| Self {
            enlace: PathBuf::from(anterior),
            socket: socket.to_string(),
        }))
    }
}

impl Drop for EnlaceAnterior {
    fn drop(&mut self) {
        if std::fs::read_link(&self.enlace).is_ok_and(|a| a.as_os_str() == self.socket.as_str()) {
            let _ = std::fs::remove_file(&self.enlace);
        }
    }
}

/// `Ok(false)` si no hace falta enlace.
#[cfg(unix)]
fn enlazar(anterior: &str, socket: &str) -> Result<bool, String> {
    use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt};

    let (Some((carpeta, _)), Some((la_del_socket, _))) =
        (anterior.rsplit_once('/'), socket.rsplit_once('/'))
    else {
        return Ok(false);
    };
    // En exclusiva: si ya está, o alguien la crea antes, se comprueba la que haya.
    match std::fs::DirBuilder::new().mode(0o700).create(carpeta) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
            return Err(format!("no se pudo crear {carpeta}: {e}"));
        }
        _ => {}
    }
    let meta = comprobar_carpeta(carpeta)?;
    // La misma carpeta escrita de otra forma (`//`): el enlace ocuparía el sitio del propio socket.
    if std::fs::metadata(la_del_socket)
        .is_ok_and(|s| (s.dev(), s.ino()) == (meta.dev(), meta.ino()))
    {
        return Ok(false);
    }
    if std::fs::symlink_metadata(anterior)
        .is_ok_and(|m| !m.file_type().is_socket() && !m.is_symlink())
    {
        return Err(format!("{anterior} no es de Engram y no se toca"));
    }
    // Se crea aparte y se le cambia el nombre: en el sitio nunca falta algo ni hay nada a medias.
    let aparte = format!("{anterior}.{}", std::process::id());
    let _ = std::fs::remove_file(&aparte);
    std::os::unix::fs::symlink(socket, &aparte)
        .and_then(|()| std::fs::rename(&aparte, anterior))
        .map_err(|e| {
            let _ = std::fs::remove_file(&aparte);
            format!("no se pudo dejar el enlace {anterior}: {e}")
        })?;
    Ok(true)
}

#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "misma firma que en Unix, donde el enlace puede fallar"
)]
fn enlazar(_anterior: &str, _socket: &str) -> Result<bool, String> {
    Ok(false)
}

/// Lo que la 5.0 y la 5.1 exigían a la carpeta: de verdad (sin seguir un enlace), del usuario y con
/// permisos 0700 exactos. A diferencia de la carpeta de ahora, aquí no se corrige nada: no es de
/// esta versión.
#[cfg(unix)]
fn comprobar_carpeta(carpeta: &str) -> Result<std::fs::Metadata, String> {
    use std::os::unix::fs::MetadataExt;

    let meta = crate::carpeta_privada::unix::abrir_sin_seguir(carpeta.as_ref())
        .and_then(|f| f.metadata())
        .map_err(|e| format!("{carpeta} es un enlace o no es una carpeta ({e})"))?;
    if meta.uid() != super::uid_del_proceso() {
        return Err(format!("{carpeta} es de otra cuenta (uid {})", meta.uid()));
    }
    match meta.mode() & 0o777 {
        0o700 => Ok(meta),
        modo => Err(format!(
            "{carpeta} está abierta a otras cuentas (permisos {modo:o})"
        )),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Los casos salen de la regla de aquellas versiones, no de la de ahora.
    #[test]
    fn el_sitio_anterior_es_el_que_calculaban_aquellas_versiones() {
        let sitio = |pares: &[(&str, &str)]| {
            let config = Config::desde_pares(pares.iter().copied());
            socket_anterior(&config, "s.sock", &|r| r.contains("privada"))
        };
        let xdg = ("XDG_RUNTIME_DIR", "/privada/1000/");
        assert_eq!(sitio(&[xdg, ("TMPDIR", "/t")]), "/privada/1000/s.sock");
        for pares in [
            &[][..],
            &[("XDG_RUNTIME_DIR", "/abierta"), ("TMPDIR", "")],
            &[("XDG_RUNTIME_DIR", "")],
        ] {
            assert_eq!(sitio(pares), "/tmp/sugo-engram/s.sock");
        }
        assert_eq!(sitio(&[("TMPDIR", "/t/")]), "/t/sugo-engram/s.sock");
        assert_eq!(sitio(&[("TMPDIR", "/t//")]), "/t//sugo-engram/s.sock");
        assert_eq!(sitio(&[("TMPDIR", "/")]), "//sugo-engram/s.sock");
        assert_eq!(
            sitio(&[("TEMP", "/c"), ("TMP", "/b")]),
            "/b/sugo-engram/s.sock"
        );
    }

    #[cfg(unix)]
    mod en_disco {
        use super::super::super::Instancia;
        use super::*;
        use crate::almacen::pruebas_comunes::Carpeta;
        use std::fs;
        use std::os::unix::fs::{symlink, PermissionsExt};
        use std::os::unix::net::UnixListener;

        /// Una carpeta con el socket de ahora en `run/` y el sitio anterior en `vieja/`, sin crear.
        struct Sitios {
            _carpeta: Carpeta,
            instancia: Instancia,
        }

        impl Sitios {
            fn nuevos() -> Self {
                let carpeta = Carpeta::corta("anterior");
                let en = |n: &str| carpeta.ruta().join(n).to_string_lossy().into_owned();
                fs::create_dir(en("run")).unwrap();
                Self {
                    instancia: Instancia {
                        extremo: en("run/s.sock"),
                        ruta_token: en("daemon.token").into(),
                        anterior: Some(en("vieja/s.sock")),
                    },
                    _carpeta: carpeta,
                }
            }

            fn anterior(&self) -> &str {
                self.instancia.anterior.as_deref().unwrap()
            }

            fn carpeta_anterior(&self) -> &str {
                self.anterior().rsplit_once('/').unwrap().0
            }

            fn crear_la_anterior(&self, modo: u32) {
                fs::create_dir(self.carpeta_anterior()).unwrap();
                fs::set_permissions(self.carpeta_anterior(), fs::Permissions::from_mode(modo))
                    .unwrap();
            }

            fn poner(&self) -> Result<Option<EnlaceAnterior>, String> {
                EnlaceAnterior::poner(self.anterior(), &self.instancia.extremo)
            }

            fn destino(&self) -> Option<String> {
                let destino = fs::read_link(self.anterior()).ok()?;
                Some(destino.to_string_lossy().into_owned())
            }
        }

        #[test]
        fn el_enlace_se_crea_en_una_carpeta_cerrada_y_sustituye_lo_que_hubiera() {
            let s = Sitios::nuevos();
            let enlace = s.poner().unwrap();
            assert!(enlace.is_some());
            assert_eq!(s.destino().as_ref(), Some(&s.instancia.extremo));
            let modo = fs::metadata(s.carpeta_anterior())
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(modo & 0o777, 0o700);
            drop(enlace);
            assert!(fs::symlink_metadata(s.anterior()).is_err(), "se retira");
            // Restos: el socket de un demonio muerto y el enlace de otro.
            drop(UnixListener::bind(s.anterior()).unwrap());
            for resto in ["socket", "enlace"] {
                let enlace = s.poner().unwrap();
                assert_eq!(s.destino().as_ref(), Some(&s.instancia.extremo), "{resto}");
                drop(enlace);
                symlink("/no/existe", s.anterior()).unwrap();
            }
            let quedan = fs::read_dir(s.carpeta_anterior()).unwrap().count();
            assert_eq!(quedan, 1, "solo el último resto, nada a medias");
        }

        #[test]
        fn al_caer_no_se_retira_el_enlace_de_otro() {
            let s = Sitios::nuevos();
            let enlace = s.poner().unwrap();
            fs::remove_file(s.anterior()).unwrap();
            symlink("/otro.sock", s.anterior()).unwrap();
            drop(enlace);
            assert_eq!(s.destino().as_deref(), Some("/otro.sock"));
        }

        #[test]
        fn en_una_carpeta_que_no_vale_no_se_toca_nada() {
            let s = Sitios::nuevos();
            // Abierta: es nuestra, pero aquellas versiones tampoco entrarían.
            s.crear_la_anterior(0o755);
            assert!(s.poner().unwrap_err().contains("755"));
            assert_eq!(fs::read_dir(s.carpeta_anterior()).unwrap().count(), 0);
            // Un enlace a una carpeta buena.
            fs::remove_dir(s.carpeta_anterior()).unwrap();
            let buena = format!("{}-buena", s.carpeta_anterior());
            fs::create_dir(&buena).unwrap();
            fs::set_permissions(&buena, fs::Permissions::from_mode(0o700)).unwrap();
            symlink(&buena, s.carpeta_anterior()).unwrap();
            assert!(s.poner().unwrap_err().contains("enlace"));
            assert_eq!(fs::read_dir(&buena).unwrap().count(), 0);
            // El nombre lo ocupa algo que no es ni un socket ni un enlace.
            fs::remove_file(s.carpeta_anterior()).unwrap();
            s.crear_la_anterior(0o700);
            fs::write(s.anterior(), "ajeno").unwrap();
            assert!(s.poner().unwrap_err().contains("no se toca"));
            assert_eq!(fs::read_to_string(s.anterior()).unwrap(), "ajeno");
            // De otra cuenta (si la prueba no corre como root). En macOS `/etc` es un enlace.
            if super::super::super::uid_del_proceso() != 0 {
                let ajena = fs::canonicalize("/etc").unwrap().join("s.sock");
                let e = EnlaceAnterior::poner(ajena.to_str().unwrap(), "/run/s.sock").unwrap_err();
                assert!(e.contains("otra cuenta"), "{e}");
            }
        }

        /// La misma carpeta escrita de otra forma: el enlace borraría el socket al que lleva.
        #[test]
        fn el_enlace_nunca_ocupa_el_sitio_del_propio_socket() {
            let s = Sitios::nuevos();
            fs::set_permissions(
                s.instancia.extremo.rsplit_once('/').unwrap().0,
                fs::Permissions::from_mode(0o700),
            )
            .unwrap();
            let _escucha = UnixListener::bind(&s.instancia.extremo).unwrap();
            let otra_forma = s.instancia.extremo.replace("/run/", "//run/");
            let enlace = EnlaceAnterior::poner(&otra_forma, &s.instancia.extremo).unwrap();
            assert!(enlace.is_none());
            assert!(!fs::symlink_metadata(&s.instancia.extremo)
                .unwrap()
                .is_symlink());
        }

        #[test]
        fn el_cliente_cae_al_sitio_anterior_solo_si_en_el_de_ahora_no_hay_nada() {
            let s = Sitios::nuevos();
            let i = &s.instancia;
            assert_eq!(i.donde_buscar(), i.extremo, "ninguno");
            s.crear_la_anterior(0o700);
            let vieja = UnixListener::bind(s.anterior()).unwrap();
            assert_eq!(i.donde_buscar(), s.anterior(), "solo el anterior");
            // Ocupado, por lo que sea, manda el de ahora.
            fs::write(&i.extremo, "").unwrap();
            assert_eq!(i.donde_buscar(), i.extremo, "ocupado");
            fs::remove_file(&i.extremo).unwrap();
            symlink("/no/existe", &i.extremo).unwrap();
            assert_eq!(i.donde_buscar(), i.extremo, "ocupado por un enlace colgado");
            fs::remove_file(&i.extremo).unwrap();
            // Abierta a otros, ahí podría escuchar cualquiera.
            fs::set_permissions(s.carpeta_anterior(), fs::Permissions::from_mode(0o777)).unwrap();
            assert_eq!(i.donde_buscar(), i.extremo, "carpeta abierta");
            fs::set_permissions(s.carpeta_anterior(), fs::Permissions::from_mode(0o700)).unwrap();
            // Un enlace, ni aunque lleve a un socket vivo, ni algo que no es un socket.
            let vivo = format!("{}.vivo", s.anterior());
            fs::rename(s.anterior(), &vivo).unwrap();
            symlink(&vivo, s.anterior()).unwrap();
            assert_eq!(i.donde_buscar(), i.extremo, "enlace");
            drop(vieja);
            fs::remove_file(s.anterior()).unwrap();
            fs::write(s.anterior(), "").unwrap();
            assert_eq!(i.donde_buscar(), i.extremo, "un fichero");
        }
    }
}
