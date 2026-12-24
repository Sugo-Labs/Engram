//! Servicio por usuario en macOS: LaunchAgent (porte de `ServicioMac.js`).
//!
//! El agente vive en `~/Library/LaunchAgents/es.sugo.engram.plist`. `RunAtLoad` arranca al cargar
//! (o al iniciar sesión) y `KeepAlive` hace que launchd lo relance si muere: supervisión real, a
//! diferencia de la clave `Run` de Windows. La salida va a `data/daemon-service.log`.
//!
//! Se registra con la API moderna `launchctl bootstrap gui/<uid>` y, si falla, con la antigua
//! `launchctl load -w` (macOS anterior a 10.11). Como `KeepAlive` relanzaría el proceso tras un
//! `SIGTERM`, `stop` usa `bootout` (descarga del dominio de la sesión actual): el plist queda en
//! disco y el próximo inicio de sesión lo vuelve a cargar.
//!
//! Puerta pública: [`ServicioMac`], [`artefactos`], [`Artefactos`], [`escapar_xml`], [`ETIQUETA`].

use super::contrato::{escribir_con_carpetas, Registro, Servicio};
use super::definicion::{unir, Definicion};
use super::mensaje::{Emisor, Mensaje};
use super::sistema::Sistema;
use crate::compat_js::recortar_js;
use crate::demonio::modelos::{VALOR_PRECALENTAMIENTO, VARIABLE_PRECALENTAMIENTO};
use crate::error::ErrorServicio;
use std::path::Path;

/// Modo del plist del LaunchAgent: legible por todos, escribible solo por su dueño.
const MODO_PLIST: u32 = 0o644;

/// Etiqueta (`Label`) del LaunchAgent: identifica el servicio en launchd.
pub const ETIQUETA: &str = "es.sugo.engram";

/// Lo que `install` deja en el sistema, calculado sin tocar nada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artefactos {
    /// Ruta del plist.
    pub ruta_plist: String,
    /// Contenido del plist.
    pub contenido_plist: String,
}

/// Escapa un texto para incrustarlo en XML (`& < > " '`). Pura.
///
/// Por qué se escapan las rutas: un `home` o una raíz con `&` o `<` rompería el XML y launchd
/// rechazaría el agente sin una causa legible.
pub fn escapar_xml(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    for c in texto.chars() {
        match c {
            '&' => salida.push_str("&amp;"),
            '<' => salida.push_str("&lt;"),
            '>' => salida.push_str("&gt;"),
            '"' => salida.push_str("&quot;"),
            '\'' => salida.push_str("&apos;"),
            otro => salida.push(otro),
        }
    }
    salida
}

/// Calcula el plist para `def`. Pura. `def.home` debe existir (lo garantiza [`ServicioMac::nuevo`]).
pub fn artefactos(def: &Definicion) -> Artefactos {
    let ruta_plist = unir(
        def.home.as_deref().unwrap_or(""),
        &["Library", "LaunchAgents", &format!("{ETIQUETA}.plist")],
    );
    let programa: String = def
        .orden
        .elementos()
        .map(|e| format!("        <string>{}</string>\n", escapar_xml(e)))
        .collect();
    let raiz = escapar_xml(&def.raiz);
    let log = escapar_xml(&def.log_servicio());
    let contenido_plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
\x20   <key>Label</key>\n\
\x20   <string>{ETIQUETA}</string>\n\
\x20   <key>ProgramArguments</key>\n\
\x20   <array>\n\
{programa}\
\x20   </array>\n\
\x20   <key>EnvironmentVariables</key>\n\
\x20   <dict>\n\
\x20       <key>{VARIABLE_PRECALENTAMIENTO}</key>\n\
\x20       <string>{VALOR_PRECALENTAMIENTO}</string>\n\
\x20   </dict>\n\
\x20   <key>WorkingDirectory</key>\n\
\x20   <string>{raiz}</string>\n\
\x20   <key>RunAtLoad</key>\n\
\x20   <true/>\n\
\x20   <key>KeepAlive</key>\n\
\x20   <true/>\n\
\x20   <key>StandardErrorPath</key>\n\
\x20   <string>{log}</string>\n\
\x20   <key>StandardOutPath</key>\n\
\x20   <string>{log}</string>\n\
</dict>\n\
</plist>\n"
    );
    Artefactos {
        ruta_plist,
        contenido_plist,
    }
}

/// El valor de la clave `WorkingDirectory` de un plist (la `<string>` que sigue a su `<key>`).
fn directorio_de_trabajo(plist: &str) -> Option<String> {
    let tras = plist.split("<key>WorkingDirectory</key>").nth(1)?;
    let valor = tras
        .split("<string>")
        .nth(1)?
        .split("</string>")
        .next()?
        .trim();
    (!valor.is_empty()).then(|| valor.to_string())
}

/// Servicio de macOS.
#[derive(Debug, Clone)]
pub struct ServicioMac {
    def: Definicion,
}

impl ServicioMac {
    /// Servicio sobre una definición ya resuelta.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinDirectorioPersonal`] si no hay `home` del que colgar el agente.
    pub fn nuevo(def: Definicion) -> Result<Self, ErrorServicio> {
        if def.home.is_none() {
            return Err(ErrorServicio::SinDirectorioPersonal);
        }
        Ok(Self { def })
    }

    /// `launchctl <args...>`.
    fn launchctl(sistema: &dyn Sistema, partes: &[&str]) -> super::sistema::Ejecucion {
        let args: Vec<String> = partes.iter().map(|s| s.to_string()).collect();
        sistema.ejecutar("launchctl", &args)
    }

    /// Descarga el agente con `bootout` y, si falla, con `unload` (macOS antiguo).
    ///
    /// Causa raíz (M7-12): el resultado del segundo intento se descartaba, así que si ninguna
    /// orden descargaba un agente que SÍ seguía cargado (con `KeepAlive` lo relanzaría), `stop` y
    /// `uninstall` daban por hecho lo que no había pasado. Cuando las dos fallan se mira el estado
    /// real con `launchctl print` (por código de salida, no por texto, que depende del idioma): si
    /// launchd ya no conoce el agente no había nada que descargar; si lo conoce, es un fallo.
    ///
    /// Devuelve `true` si lo descargó `bootout` (la vía moderna); `false` si lo hizo `unload` o ya
    /// no estaba cargado, casos en los que `stop` avisa en lugar de dar un éxito limpio.
    ///
    /// # Errors
    /// [`ErrorServicio::Comando`] si `unload` falla y el agente sigue cargado.
    fn descargar(sistema: &dyn Sistema, ruta: &str) -> Result<bool, ErrorServicio> {
        let objetivo = Self::objetivo(sistema)?;
        if Self::launchctl(sistema, &["bootout", &objetivo]).ok() {
            return Ok(true);
        }
        let descarga = Self::launchctl(sistema, &["unload", ruta]);
        if descarga.ok() {
            return Ok(false);
        }
        if !Self::launchctl(sistema, &["print", &objetivo]).ok() {
            return Ok(false);
        }
        Err(ErrorServicio::Comando {
            orden: "launchctl unload".to_string(),
            codigo: descarga.status,
            detalle: descarga.detalle(),
        })
    }

    /// Objetivo `gui/<uid>/<etiqueta>` del agente en el dominio de la sesión.
    fn objetivo(sistema: &dyn Sistema) -> Result<String, ErrorServicio> {
        Ok(format!("gui/{}/{ETIQUETA}", sistema.uid()?))
    }
}

impl Servicio for ServicioMac {
    fn definicion(&self) -> &Definicion {
        &self.def
    }

    fn plataforma(&self) -> &'static str {
        "macos"
    }

    fn instalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        let a = artefactos(&self.def);
        // Modo exacto: launchd exige que el plist de un LaunchAgent no sea escribible por otros y
        // el usuario debe poder leerlo; lo que deje la máscara del proceso o un destino previo
        // privado (0600) no vale.
        escribir_con_carpetas(
            sistema,
            Path::new(&a.ruta_plist),
            &a.contenido_plist,
            Some(MODO_PLIST),
        )?;
        // API moderna (macOS 10.11 o posterior); si el sistema es viejo, `load` como respaldo.
        let dominio = format!("gui/{}", sistema.uid()?);
        let arranque = Self::launchctl(sistema, &["bootstrap", &dominio, &a.ruta_plist]);
        if !arranque.ok() {
            let carga = Self::launchctl(sistema, &["load", "-w", &a.ruta_plist]);
            if !carga.ok() {
                return Err(ErrorServicio::CargaLaunchd {
                    primero: recortar_js(&arranque.stderr).to_string(),
                    segundo: recortar_js(&carga.stderr).to_string(),
                });
            }
        }
        emitir(Mensaje::exito(format!(
            "LaunchAgent «{ETIQUETA}» instalado y cargado (arranca al login, relanza si muere)."
        )));
        emitir(Mensaje::detalle(format!("Plist: {}", a.ruta_plist)));
        Ok(())
    }

    fn desinstalar(&self, sistema: &dyn Sistema, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
        self.quitar_entrada(sistema, emitir)
    }

    // `bootout` descarga el agente del dominio: no mata por PID.
    fn quitar_entrada(
        &self,
        sistema: &dyn Sistema,
        emitir: Emisor<'_>,
    ) -> Result<(), ErrorServicio> {
        let ruta = artefactos(&self.def).ruta_plist;
        // Se tolera que ya no estuviera cargado (desinstalar es idempotente), pero no que siga
        // cargado tras fallar las dos órdenes: ver `descargar`.
        Self::descargar(sistema, &ruta)?;
        let _ = sistema.borrar_fichero(Path::new(&ruta));
        emitir(Mensaje::exito(format!(
            "LaunchAgent «{ETIQUETA}» descargado y plist eliminado."
        )));
        Ok(())
    }

    fn pedir_arranque(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio> {
        let ruta = artefactos(&self.def).ruta_plist;
        let uid = sistema.uid()?;
        // Se asegura que esté cargado (tolerando «already bootstrapped») y `kickstart -k` lo
        // (re)arranca al instante sin esperar a un nuevo inicio de sesión. Se descarta el resultado
        // del `bootstrap` porque `kickstart` lo verifica justo después: si no quedó cargado, falla.
        Self::launchctl(sistema, &["bootstrap", &format!("gui/{uid}"), &ruta]);
        let r = Self::launchctl(
            sistema,
            &["kickstart", "-k", &format!("gui/{uid}/{ETIQUETA}")],
        );
        if !r.ok() {
            return Err(ErrorServicio::ArranqueLaunchd {
                detalle: recortar_js(&r.stderr).to_string(),
            });
        }
        Ok(Mensaje::exito("daemon arrancado (launchctl kickstart)."))
    }

    fn pedir_parada(&self, sistema: &dyn Sistema) -> Result<Mensaje, ErrorServicio> {
        // Con KeepAlive un SIGTERM se relanzaría; `bootout` lo descarga de la sesión actual (el plist
        // queda en disco y vuelve en el próximo login). Es la única parada efectiva sin desinstalar.
        Ok(
            if Self::descargar(sistema, &artefactos(&self.def).ruta_plist)? {
                Mensaje::exito("daemon detenido (launchctl bootout; volverá al próximo login).")
            } else {
                Mensaje::aviso(
                    "solicitud de parada enviada (el agente no estaba cargado o ya se detuvo).",
                )
            },
        )
    }

    fn esta_registrado(&self, sistema: &dyn Sistema) -> Registro {
        let ruta = artefactos(&self.def).ruta_plist;
        if sistema.existe(Path::new(&ruta)) {
            // Causa raíz: la etiqueta del agente es la misma para todas las instalaciones del
            // usuario, así que el plist puede ser el de otra (el de Node). Su `WorkingDirectory`
            // dice de quién es.
            let citada = sistema
                .leer_fichero(Path::new(&ruta))
                .and_then(|t| directorio_de_trabajo(&t));
            if let Some(otra) = citada.and_then(|c| self.def.raiz_ajena(&c)) {
                return Registro::de_otra_instalacion(otra);
            }
            return Registro {
                registrado: true,
                detalle: format!("LaunchAgent «{ETIQUETA}» ({ruta})"),
                ajeno: None,
                sin_comprobar: false,
            };
        }
        Registro {
            registrado: false,
            detalle: format!(
                "sin plist en {ruta} (instálalo: {})",
                self.def.orden_de_engram("servicio install")
            ),
            ajeno: None,
            sin_comprobar: false,
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn escapar_xml_cubre_los_cinco_caracteres() {
        assert_eq!(
            escapar_xml("a&b<c>d\"e'f"),
            "a&amp;b&lt;c&gt;d&quot;e&apos;f"
        );
        assert_eq!(escapar_xml("sin nada"), "sin nada");
        // El `&` primero: lo ya escapado no se vuelve a escapar dentro de la misma pasada.
        assert_eq!(escapar_xml("&lt;"), "&amp;lt;");
    }
}
