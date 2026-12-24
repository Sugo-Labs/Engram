//! Servicio por usuario en Linux: unidad de usuario de systemd (porte de `ServicioLinux.js`).
//!
//! La unidad vive en `<XDG_CONFIG_HOME o ~/.config>/systemd/user/engram.service`.
//! `Restart=on-failure` y `RestartSec=5` hacen que systemd relance el demonio si cae por error; un
//! apagado limpio (salida 0, `admin.shutdown`) o una parada manual NO cuentan como fallo y no se
//! relanza. Tampoco se relanza la salida «esta base ya la sirve otro demonio»
//! (`RestartPreventExitStatus`): reintentar cada 5 s no la arreglaría y llenaría el registro. `ExecStart` lleva rutas absolutas entrecomilladas (por si viven con espacios).
//!
//! `status` recuerda `loginctl enable-linger <usuario>` para mantener el demonio 24/7 sin sesión
//! abierta: es informativo, el instalador NO lo ejecuta (decide el dueño: implica que su usuario
//! corra servicios sin estar conectado).
//!
//! WSL y contenedores sin systemd: `systemctl --user` falla con «Failed to connect to bus». Se
//! detecta y se da un error accionable en vez de una traza opaca.
//!
//! Puerta pública: [`ServicioLinux`], [`artefactos`], [`artefactos_de`], [`Artefactos`], [`UNIDAD`].

use super::contrato::{escribir_con_carpetas, Registro, Servicio};
use super::definicion::{unir, Definicion};
use super::mensaje::{Emisor, Mensaje};
use super::sistema::Sistema;
use crate::demonio::modelos::{VALOR_PRECALENTAMIENTO, VARIABLE_PRECALENTAMIENTO};
use crate::error::ErrorServicio;
use crate::regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// Nombre de la unidad (sin `.service`): es el que se le pasa a `systemctl`.
pub const UNIDAD: &str = "engram";

/// Lo que `install` deja en el sistema, calculado sin tocar nada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artefactos {
    /// Ruta de la unidad.
    pub ruta_unidad: String,
    /// Contenido de la unidad.
    pub contenido_unidad: String,
}

/// Dónde va a parar un texto dentro de la unidad: decide qué se escapa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Campo {
    /// Una palabra entrecomillada de `ExecStart=`: systemd expande `%` y `$`.
    PalabraDeOrden,
    /// Un valor de ruta (`WorkingDirectory=`, `StandardOutput=append:`): solo expande `%`; `$` es
    /// literal ahí y duplicarlo rompería la ruta.
    Ruta,
}

/// Escapa `texto` para el `campo` de la unidad. ÚNICO dueño del escapado de systemd.
///
/// En `ExecStart=` también escapa `\` (a `\\`) y `"` (a `\"`): cada palabra va entre comillas y
/// systemd interpreta ahí las secuencias con barra, así que sin escapar, una ruta con comillas
/// cerraría la palabra antes de tiempo y una con barras perdería caracteres (Node no los escapa). En
/// los campos `Ruta` (sin comillas, sin secuencias de barra) esos caracteres son literales.
///
/// También escapa `%` (`%h`, `%t`...), que systemd expande como especificador, y `$` (`$HOME`) en
/// `ExecStart`, que sustituye: sin ello el servicio arrancaría otra ruta. Las rutas normales no
/// tienen ninguno de estos caracteres y salen idénticas a las de Node.
fn escapar_systemd(texto: &str, campo: Campo) -> String {
    let mut salida = String::with_capacity(texto.len());
    for c in texto.chars() {
        match (c, campo) {
            ('%', _) => salida.push_str("%%"),
            ('$', Campo::PalabraDeOrden) => salida.push_str("$$"),
            ('\\', Campo::PalabraDeOrden) => salida.push_str("\\\\"),
            ('"', Campo::PalabraDeOrden) => salida.push_str("\\\""),
            (otro, _) => salida.push(otro),
        }
    }
    salida
}

/// Calcula la unidad para `def`. Pura. `def.home` debe existir (lo garantiza [`ServicioLinux::nuevo`]).
pub fn artefactos(def: &Definicion) -> Artefactos {
    artefactos_de(def, UNIDAD)
}

/// Como [`artefactos`] para una unidad con otro nombre. Existe para la prueba real contra systemd de
/// usuario: nunca puede usar el nombre de producción, que es el del servicio del dueño de la máquina.
pub fn artefactos_de(def: &Definicion, unidad: &str) -> Artefactos {
    let config = def
        .xdg_config
        .clone()
        .unwrap_or_else(|| unir(def.home.as_deref().unwrap_or(""), &[".config"]));
    let ruta_unidad = unir(&config, &["systemd", "user", &format!("{unidad}.service")]);
    let ejecutar = def
        .orden
        .elementos()
        .map(|e| format!("\"{}\"", escapar_systemd(e, Campo::PalabraDeOrden)))
        .collect::<Vec<_>>()
        .join(" ");
    let log = escapar_systemd(&def.log_servicio(), Campo::Ruta);
    let raiz = escapar_systemd(&def.raiz, Campo::Ruta);
    let contenido_unidad = format!(
        "[Unit]\n\
Description=SUGO Engram — daemon de memoria asociativa local\n\
Documentation=https://github.com/sugo-labs/engram\n\
After=default.target\n\
\n\
[Service]\n\
Type=simple\n\
ExecStart={ejecutar}\n\
WorkingDirectory={raiz}\n\
Environment={var_precalentamiento}={valor_precalentamiento}\n\
Restart=on-failure\n\
RestartSec=5\n\
RestartPreventExitStatus={base_ocupada}\n\
StandardOutput=append:{log}\n\
StandardError=append:{log}\n\
\n\
[Install]\n\
WantedBy=default.target\n",
        var_precalentamiento = VARIABLE_PRECALENTAMIENTO,
        valor_precalentamiento = VALOR_PRECALENTAMIENTO,
        base_ocupada = crate::demonio::proceso::CODIGO_BASE_OCUPADA
    );
    Artefactos {
        ruta_unidad,
        contenido_unidad,
    }
}

/// `connect to.*bus` sin distinguir mayúsculas: el mensaje de `systemctl --user` sin bus de usuario.
fn patron_bus() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, "connect to.*bus", "i")
}

/// El `WorkingDirectory=` de una unidad de systemd, si lo trae.
fn directorio_de_trabajo(unidad: &str) -> Option<String> {
    unidad.lines().find_map(|l| {
        let v = l.trim().strip_prefix("WorkingDirectory=")?.trim();
        // Se invierte el `%%` de `escapar_systemd`: si no, una raíz con `%` se vería «ajena».
        (!v.is_empty()).then(|| v.trim_matches('"').replace("%%", "%"))
    })
}

/// Servicio de Linux.
#[derive(Debug, Clone)]
pub struct ServicioLinux {
    def: Definicion,
    unidad: String,
}

impl ServicioLinux {
    /// Servicio sobre una definición ya resuelta.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinDirectorioPersonal`] si no hay `home` ni `XDG_CONFIG_HOME` de los que
    /// colgar la unidad.
    pub fn nuevo(def: Definicion) -> Result<Self, ErrorServicio> {
        Self::con_unidad(def, UNIDAD)
    }

    /// Como [`ServicioLinux::nuevo`] con otro nombre de unidad (solo para la prueba real: ver
    /// [`artefactos_de`]).
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinDirectorioPersonal`] si no hay `home` ni `XDG_CONFIG_HOME` de los que
    /// colgar la unidad.
    pub fn con_unidad(def: Definicion, unidad: &str) -> Result<Self, ErrorServicio> {
        if def.home.is_none() && def.xdg_config.is_none() {
            return Err(ErrorServicio::SinDirectorioPersonal);
        }
        Ok(Self {
            def,
            unidad: unidad.to_string(),
        })
    }

    /// Comprueba que `systemctl --user` es utilizable; si no, error con el remedio (típico en WSL
    /// sin systemd o en contenedores). Cualquier OTRO fallo de `--version` se ignora, como en Node.
    fn verificar_systemd(&self, sistema: &dyn Sistema) -> Result<(), ErrorServicio> {
        let r = sistema.ejecutar("systemctl", &args(&["--user", "--version"]));
        if r.no_encontrado {
            return Err(ErrorServicio::SinSystemd);
        }
        let sin_bus = !r.ok()
            && patron_bus()
                .and_then(|p| p.coincide(&r.stderr).ok())
                .unwrap_or(false);
        if sin_bus {
            return Err(ErrorServicio::SinBusDeUsuario);
        }
        Ok(())
    }

    /// `systemctl --user <args>` que falla con el stderr real si no sale con 0.
    fn systemctl(
        &self,
        sistema: &dyn Sistema,
        resto: &[&str],
        accion: &str,
    ) -> Result<(), ErrorServicio> {
        let mut todos = vec!["--user"];
        todos.extend_from_slice(resto);
        let r = sistema.ejecutar("systemctl", &args(&todos));
        if r.ok() {
            return Ok(());
        }
        Err(ErrorServicio::Comando {
            orden: format!("systemctl --user {accion}"),
            codigo: r.status,
            detalle: r.detalle(),
        })
    }
}

/// `&[&str]` a la lista de `String` que pide [`Sistema::ejecutar`].
fn args(partes: &[&str]) -> Vec<String> {
    partes.iter().map(|s| s.to_string()).collect()
}

impl Servicio for ServicioLinux {
    fn definicion(&self) -> &Definicion {
        &self.def
    }

    fn plataforma(&self) -> &'static str {
        "linux"
    }

    fn instalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        self.verificar_systemd(sistema)?;
        let a = artefactos_de(&self.def, &self.unidad);
        escribir_con_carpetas(
            sistema,
            Path::new(&a.ruta_unidad),
            &a.contenido_unidad,
            None,
        )?;
        self.systemctl(sistema, &["daemon-reload"], "daemon-reload")?;
        self.systemctl(sistema, &["enable", "--now", &self.unidad], "enable --now")?;
        emitir(Mensaje::exito(format!(
            "unit «{}.service» instalada, habilitada y arrancada (relanza si falla).",
            self.unidad
        )));
        emitir(Mensaje::detalle(format!("Unit: {}", a.ruta_unidad)));
        emitir(Mensaje::detalle(
            "Para 24/7 sin sesión abierta: loginctl enable-linger $USER (opcional, decides tú).",
        ));
        Ok(())
    }

    fn desinstalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        self.quitar_entrada(sistema, emitir)
    }

    // `disable --now` para el servicio por SIGTERM de systemd (cierre limpio): no mata por PID.
    fn quitar_entrada(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        self.verificar_systemd(sistema)?;
        // `disable --now` para el servicio y quita el enlace de arranque. Se tolera que ya no
        // existiera (desinstalar es idempotente), por eso no se mira su resultado.
        let _ = sistema.ejecutar(
            "systemctl",
            &args(&["--user", "disable", "--now", &self.unidad]),
        );
        let _ = sistema.borrar_fichero(Path::new(
            &artefactos_de(&self.def, &self.unidad).ruta_unidad,
        ));
        let _ = sistema.ejecutar("systemctl", &args(&["--user", "daemon-reload"]));
        emitir(Mensaje::exito(format!(
            "unit «{}.service» deshabilitada y eliminada.",
            self.unidad
        )));
        Ok(())
    }

    fn pedir_arranque(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio> {
        self.verificar_systemd(sistema)?;
        self.systemctl(sistema, &["start", &self.unidad], "start")?;
        Ok(Mensaje::exito("daemon arrancado (systemctl --user start)."))
    }

    fn pedir_parada(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio> {
        self.verificar_systemd(sistema)?;
        // `stop` envía SIGTERM: el demonio lo trata como cierre limpio y systemd distingue una
        // parada manual de un fallo, así que no lo relanza.
        self.systemctl(sistema, &["stop", &self.unidad], "stop")?;
        Ok(Mensaje::exito("daemon detenido (systemctl --user stop)."))
    }

    fn esta_registrado(&self, sistema: &dyn Sistema) -> Registro {
        let ruta = artefactos_de(&self.def, &self.unidad).ruta_unidad;
        if !sistema.existe(Path::new(&ruta)) {
            return Registro {
                registrado: false,
                detalle: format!(
                    "sin unit en {ruta} (instálala: {})",
                    self.def.orden_de_engram("servicio install")
                ),
                ajeno: None,
                sin_comprobar: false,
            };
        }
        // La unidad está en disco; se añade el estado enable/disable si systemd responde.
        let en = sistema.ejecutar("systemctl", &args(&["--user", "is-enabled", &self.unidad]));
        let salida = crate::compat_js::recortar_js(&en.stdout);
        let estado = if en.ok() || !salida.is_empty() {
            salida
        } else {
            "desconocido"
        };
        // Causa raíz: la unidad se llama igual para todas las instalaciones del usuario, así que
        // la que hay puede ser la de otra (la de Node). Su `WorkingDirectory` dice de quién es.
        let citada = sistema
            .leer_fichero(Path::new(&ruta))
            .and_then(|t| directorio_de_trabajo(&t));
        match citada.and_then(|c| self.def.raiz_ajena(&c)) {
            Some(otra) => Registro::de_otra_instalacion(otra),
            None => Registro {
                registrado: true,
                detalle: format!("unit «{}.service» ({estado})", self.unidad),
                ajeno: None,
                sin_comprobar: false,
            },
        }
    }

    fn recordatorio_estado(&self) -> Option<&'static str> {
        Some("24/7 sin sesión abierta: loginctl enable-linger $USER (opcional).")
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::servicio::definicion::OrdenLanzada;

    #[test]
    fn la_deteccion_del_bus_casa_como_la_expresion_de_node() {
        let p = patron_bus().unwrap();
        assert!(p
            .coincide("Failed to connect to bus: No medium found")
            .unwrap());
        assert!(p.coincide("CONNECT TO the user BUS").unwrap());
        assert!(!p.coincide("connect to\nbus").unwrap());
        assert!(!p.coincide("otro error").unwrap());
    }

    fn def_con(raiz: &str, ejecutable: &str) -> Definicion {
        Definicion {
            raiz: raiz.into(),
            orden: OrdenLanzada::demonio_de_rust(ejecutable),
            home: Some("/home/u".into()),
            xdg_config: None,
            log_demonio: "/x/daemon.log".into(),
        }
    }

    #[test]
    fn el_escapado_de_systemd_distingue_palabra_de_orden_y_ruta() {
        assert_eq!(escapar_systemd("a%b$c", Campo::PalabraDeOrden), "a%%b$$c");
        assert_eq!(escapar_systemd("a%b$c", Campo::Ruta), "a%%b$c");
        assert_eq!(escapar_systemd("/opt/engram", Campo::Ruta), "/opt/engram");
    }

    #[test]
    fn la_palabra_de_orden_escapa_barra_y_comillas_y_la_ruta_no() {
        assert_eq!(
            escapar_systemd(r#"a\b"c"#, Campo::PalabraDeOrden),
            r#"a\\b\"c"#
        );
        assert_eq!(escapar_systemd(r#"a\b"c"#, Campo::Ruta), r#"a\b"c"#);
        let u = artefactos(&def_con(r#"/opt/"x"\y"#, r#"/opt/"x"\y/bin/engram"#)).contenido_unidad;
        assert!(u.contains(r#"ExecStart="/opt/\"x\"\\y/bin/engram" "demonio""#));
    }

    #[test]
    fn toda_ruta_de_la_unidad_sale_escapada_y_la_raiz_vuelve_a_leerse_igual() {
        let u = artefactos(&def_con(
            "/opt/50%/en $gram",
            "/opt/50%/en $gram/bin/engram",
        ))
        .contenido_unidad;
        assert!(u.contains("ExecStart=\"/opt/50%%/en $$gram/bin/engram\" \"demonio\"\n"));
        assert!(u.contains("WorkingDirectory=/opt/50%%/en $gram\n"));
        // El separador del log depende del sistema anfitrión (`unir`): solo importa el escapado.
        let salida = u
            .lines()
            .find(|l| l.starts_with("StandardOutput=append:"))
            .unwrap();
        assert!(salida.contains("50%%") && salida.contains("$gram"));
        assert_eq!(
            directorio_de_trabajo(&u).as_deref(),
            Some("/opt/50%/en $gram")
        );
    }

    #[test]
    fn sin_home_ni_xdg_no_hay_servicio() {
        let def = Definicion {
            raiz: "/opt/engram".into(),
            orden: OrdenLanzada::demonio_de_rust("/opt/engram/bin/engram"),
            home: None,
            xdg_config: None,
            log_demonio: "/opt/engram/data/daemon.log".into(),
        };
        assert_eq!(
            ServicioLinux::nuevo(def).unwrap_err(),
            ErrorServicio::SinDirectorioPersonal
        );
    }
}
