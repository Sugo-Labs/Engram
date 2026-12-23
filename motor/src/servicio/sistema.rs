//! La frontera estrecha entre calcular y tocar el sistema.
//!
//! Los artefactos (texto y rutas) se calculan sin tocar nada; aplicarlos (escribir ficheros,
//! lanzar `reg`, `systemctl` o `launchctl`, hablar con el demonio) pasa SOLO por [`Sistema`]. En
//! producción lo implementa `SistemaReal`; en las pruebas, un doble que anota lo que se le pide.
//! Por eso ninguna prueba necesita (ni puede) tocar el registro de Windows, la carpeta de
//! configuración del usuario ni el demonio en marcha.
//!
//! Cada método es una de las operaciones que hacía `base.js` con `fs`, `spawnSync` o el cliente de
//! la tubería, con el mismo orden de llamada en los servicios.
//!
//! Puerta pública: [`Sistema`], [`Ejecucion`], [`LecturaRegistro`], [`Espera`], [`pid_declarado`],
//! [`demonio_sigue_vivo`].

use crate::compat_js::{es_entero_js, recortar_js};
use crate::error::ErrorServicio;
use crate::json::Valor;
use crate::proceso::{identificar, sigue_vivo_proceso, Proceso};
use crate::programas_sistema::REG;
use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

/// Lo que hay en un valor del registro de Windows. Tres desenlaces y no dos: un fallo al consultar
/// no es un «no existe» (el relevo concluía que Node no tenía arranque automático).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LecturaRegistro {
    /// Ni la clave ni el valor existen.
    NoExiste,
    /// El valor existe. Su dato si es de texto y se pudo interpretar; `None` si existe pero no (otro
    /// tipo, forma desconocida): quien lo usa decide qué hacer sin dato.
    Existe(Option<String>),
    /// No se pudo consultar (permiso, programa ausente, tiempo agotado...); lleva la causa legible.
    SinLeer(String),
}

/// Resultado de lanzar un programa del sistema (el `_run` de `base.js`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ejecucion {
    /// Código de salida; `None` si no terminó con código (señal, tiempo agotado, no se lanzó).
    pub status: Option<i32>,
    /// Salida estándar.
    pub stdout: String,
    /// Error estándar; si no se pudo lanzar, la causa.
    pub stderr: String,
    /// El programa no existe (`ENOENT`): permite un error accionable (p. ej. sin `systemctl`).
    pub no_encontrado: bool,
}

impl Ejecucion {
    /// Terminó con código 0.
    pub fn ok(&self) -> bool {
        self.status == Some(0)
    }

    /// `(stderr || stdout).trim()`: lo que se enseña como causa de un fallo.
    pub fn detalle(&self) -> String {
        let base = if self.stderr.is_empty() {
            &self.stdout
        } else {
            &self.stderr
        };
        recortar_js(base).to_string()
    }
}

/// Todo lo que el servicio hace fuera de calcular texto.
pub trait Sistema {
    /// Lanza `programa` con `args`, SIN shell y con argumentos fijos, y espera a que termine
    /// (con un tope de tiempo). En Windows, un nombre sin ruta es siempre un programa del sistema y
    /// se lanza de su carpeta. Nunca falla: un programa ausente o un tiempo agotado se
    /// describen en la [`Ejecucion`].
    fn ejecutar(&self, programa: &str, args: &[String]) -> Ejecucion;

    /// Cómo hay que escribir el programa del sistema `nombre` en una orden que Windows guarda y
    /// ejecuta después. Por defecto, tal cual (lo que anotan los dobles y registraba Node); la
    /// implementación de producción en Windows da su ruta completa.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Comando`] si el sistema no dice dónde está.
    fn ruta_de_programa(&self, nombre: &str) -> Result<String, ErrorServicio> {
        Ok(nombre.to_string())
    }

    /// Escribe `contenido` (UTF-8, sin marca de orden de bytes, tal cual) en `ruta`,
    /// reemplazando lo que hubiera.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si no se puede crear o escribir el fichero.
    fn escribir_fichero(&self, ruta: &Path, contenido: &str) -> Result<(), ErrorServicio>;

    /// Como [`Sistema::escribir_fichero`] pero dejando el fichero con el modo exacto `modo` de Unix
    /// (p. ej. `0o644`), sin depender de la máscara del proceso ni de los permisos del destino
    /// previo. Por defecto delega en [`Sistema::escribir_fichero`]: los dobles de prueba anotan el
    /// TEXTO escrito; la implementación de producción fija el modo de verdad.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si no se puede crear o escribir el fichero.
    fn escribir_fichero_con_modo(
        &self,
        ruta: &Path,
        contenido: &str,
        _modo: u32,
    ) -> Result<(), ErrorServicio> {
        self.escribir_fichero(ruta, contenido)
    }

    /// Escribe `contenido` en UTF-16 LE con marca de orden de bytes en `ruta`, reemplazando lo que
    /// hubiera. Es la codificación que Windows Script Host lee igual en cualquier página de códigos:
    /// sin marca, WSH interpreta el `.vbs` con la página ANSI del sistema y una ruta con «é» o «ñ»
    /// se convierte en otra.
    ///
    /// Por defecto delega en [`Sistema::escribir_fichero`]: los dobles de prueba anotan el TEXTO
    /// (que es lo que se compara con Node), no los bytes. La implementación de producción la
    /// sustituye por la codificación de verdad.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si no se puede crear o escribir el fichero.
    fn escribir_fichero_utf16(&self, ruta: &Path, contenido: &str) -> Result<(), ErrorServicio> {
        self.escribir_fichero(ruta, contenido)
    }

    /// El valor `nombre` de la clave `clave` del registro de Windows (`clave` en la notación de
    /// `reg.exe`: `HKCU\...`).
    ///
    /// Por defecto lo pregunta a `reg query` por [`Sistema::ejecutar`] e interpreta su texto: es lo
    /// que contestan los dobles de prueba y el oráculo de Node. La implementación de producción en
    /// Windows la sustituye por la API del registro en UTF-16, porque `reg.exe` escribe por tubería
    /// en la página de códigos de la consola (850 o 1252 en un Windows en español, no UTF-8) y una
    /// ruta con «é» o «ñ» llegaba rota: la entrada propia se tomaba por la de otra instalación.
    fn leer_valor_registro(&self, clave: &str, nombre: &str) -> LecturaRegistro {
        let r = self.ejecutar(
            REG,
            &[
                "query".to_string(),
                clave.to_string(),
                "/v".to_string(),
                nombre.to_string(),
            ],
        );
        lectura_de_reg_query(&r, nombre)
    }

    /// Crea `ruta` y sus padres (como `mkdir -p`).
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si no se puede crear alguna carpeta.
    fn crear_carpetas(&self, ruta: &Path) -> Result<(), ErrorServicio>;

    /// Borra el fichero `ruta`; que ya no exista no es un error.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si el borrado falla por un motivo distinto de que ya no exista.
    fn borrar_fichero(&self, ruta: &Path) -> Result<(), ErrorServicio>;

    /// ¿Existe `ruta`?
    fn existe(&self, ruta: &Path) -> bool;

    /// Contenido de texto de `ruta` (con tope de tamaño), o `None` si no se puede leer. Solo lo
    /// usa el reconocimiento de DE QUIÉN es una entrada de arranque ya registrada (la unidad de
    /// systemd y el plist citan su raíz). Por defecto no sabe leer: quien no lo implementa hace
    /// que la entrada se trate como propia, que es el comportamiento anterior (ante la duda no se
    /// acusa a otra instalación).
    fn leer_fichero(&self, _ruta: &Path) -> Option<String> {
        None
    }

    /// UID de Unix del usuario, para el dominio `gui/<uid>` de `launchctl`. Error en Windows.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinUid`] en Windows, que no tiene UID.
    fn uid(&self) -> Result<u32, ErrorServicio>;

    /// `admin.status` del demonio vivo, SIN arrancarlo (`status` informa del estado actual, no
    /// lo altera). `None` si no responde por cualquier motivo.
    fn consultar_demonio(&self) -> Option<Valor>;

    /// Pide al demonio un apagado limpio (`admin.shutdown`). `false` si no había demonio que
    /// apagar o cerró la conexión antes de responder (en ambos casos no hay proceso limpio que
    /// apagar; el llamador decide el respaldo).
    fn apagar_demonio(&self, motivo: &str) -> bool;

    /// Lanza el demonio de la instalación como lo lanza un cliente de la tubería y espera a que
    /// salude; si ya responde uno, no lanza otro. Es de quien tiene el cerrojo de la instalación: se
    /// salta el aviso de «en mantenimiento» que frena a los demás clientes.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinArrancar`] con el motivo si no se pudo lanzar o no respondió a tiempo.
    fn lanzar_demonio(&self) -> Result<(), ErrorServicio>;

    /// Termina el proceso `pid` (el demonio que no atendió el apagado limpio y declaró su PID) y
    /// confirma que ha muerto. `false` si no había tal proceso o no se pudo terminar. El dueño de
    /// cómo se termina un proceso es `crate::proceso::terminar`; aquí solo se cruza la frontera.
    fn terminar_proceso(&self, pid: u32) -> bool;

    /// PID que declara el demonio vivo en su `admin.status`; `None` si no responde o no lo trae.
    /// Se lee ANTES de pedirle el cierre: tras dejar de contestar ya no hay a quién preguntárselo
    /// y el proceso todavía cierra la base. Los dobles lo sustituyen para no anotar una consulta
    /// que Node no hace.
    fn pid_del_demonio(&self) -> Option<u32> {
        self.consultar_demonio().as_ref().and_then(pid_declarado)
    }

    /// Espera, con tope, a que el demonio haya SALIDO: su tubería ya no contesta y su proceso (el
    /// `pid` previo o el último que declaró) ya no vive. `false` si sigue ahí al vencer `espera`.
    /// Es el único sitio donde «parado» deja de significar «aceptó el cierre»; los dobles lo
    /// sustituyen para no dormir en tiempo real.
    fn esperar_salida_del_demonio(&self, pid: Option<u32>, espera: Espera) -> bool {
        let recordado = Cell::new(pid.and_then(identificar));
        crate::plazos::esperar_hasta(espera.tope, espera.sondeo, || {
            !demonio_sigue_vivo(self, &recordado)
        })
    }

    /// Espera, con tope, a que el demonio recién lanzado RESPONDA por su tubería. `false` si no lo
    /// hace a tiempo. Los dobles lo sustituyen para no dormir en tiempo real.
    fn esperar_respuesta_del_demonio(&self, espera: Espera) -> bool {
        crate::plazos::esperar_hasta(espera.tope, espera.sondeo, || {
            self.consultar_demonio().is_some()
        })
    }
}

/// Cuánto se espera a un demonio y cada cuánto se le mira: el tope vale para parar y para arrancar,
/// con los valores que ya usaban el actualizador, el instalador y el relevo (ahora de un solo dueño).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Espera {
    /// Plazo máximo.
    pub tope: Duration,
    /// Intervalo de sondeo.
    pub sondeo: Duration,
}

impl Espera {
    /// Parar: al cerrar, el demonio rehace aristas y purga sesiones antes de soltar la base.
    pub const PARADA: Espera = Espera {
        tope: Duration::from_secs(30),
        sondeo: Duration::from_millis(200),
    };

    /// Arrancar: en frío tras una migración (carga del modelo, apertura de una base grande).
    pub const ARRANQUE: Espera = Espera {
        tope: Duration::from_secs(60),
        sondeo: Duration::from_millis(200),
    };
}

/// El PID de un `admin.status`: entero positivo que cabe en un `u32`. Cualquier otra cosa (`1.5`,
/// texto, ausente) no es de ningún proceso y no se actúa sobre ella. Única lectura del campo.
pub fn pid_declarado(estado: &Valor) -> Option<u32> {
    estado
        .campo("pid")
        .and_then(Valor::como_numero)
        .filter(|p| es_entero_js(*p) && *p > 0.0 && *p <= f64::from(u32::MAX))
        .map(|p| p as u32)
}

/// ¿Sigue vivo el demonio de `sistema`? Responde por su tubería o, ya sin respuesta, sigue en marcha
/// el último proceso que declaró (`recordado`, que se actualiza en cada respuesta): cierra la base
/// DESPUÉS de dejar de contestar, y copiarla o sustituirla antes sería tocarla en caliente. Se
/// compara la identidad y no solo el PID, porque el sistema reutiliza el número. Un proceso que no
/// se puede identificar o consultar cuenta como terminado. Solo lee: preguntar no lo arranca.
pub fn demonio_sigue_vivo(
    sistema: &(impl Sistema + ?Sized),
    recordado: &Cell<Option<Proceso>>,
) -> bool {
    if let Some(estado) = sistema.consultar_demonio() {
        if let Some(pid) = pid_declarado(&estado) {
            recordado.set(identificar(pid));
        }
        return true;
    }
    recordado
        .get()
        .is_some_and(|p| sigue_vivo_proceso(p) == Some(true))
}

/// Interpreta lo que dejó `reg query <clave> /v <nombre>`: código 0 es que el valor existe; otro
/// código, que no (así lo trata Node; `reg` no distingue en el código «no existe» de «denegado»);
/// sin código, que no llegó a ejecutarse.
fn lectura_de_reg_query(r: &Ejecucion, nombre: &str) -> LecturaRegistro {
    match r.status {
        Some(0) => {
            LecturaRegistro::Existe(dato_de_reg_query(&r.stdout, nombre).map(str::to_string))
        }
        Some(_) => LecturaRegistro::NoExiste,
        None => LecturaRegistro::SinLeer(r.stderr.trim().to_string()),
    }
}

/// El dato (`REG_SZ`) del valor `nombre` en la salida de `reg query`, que lo imprime como
/// `    <nombre>    REG_SZ    <dato>`. `None` si no hay tal línea (el nombre del tipo no se
/// traduce, a diferencia de los mensajes de error).
fn dato_de_reg_query<'a>(stdout: &'a str, nombre: &str) -> Option<&'a str> {
    stdout.lines().find_map(|l| {
        let (_, dato) = l.trim().strip_prefix(nombre)?.split_once("REG_SZ")?;
        let dato = dato.trim();
        (!dato.is_empty()).then_some(dato)
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_pid_declarado_solo_es_un_entero_positivo_que_cabe_en_u32() {
        let con = |t: &str| crate::json::leer(t).unwrap();
        assert_eq!(pid_declarado(&con(r#"{"pid":42}"#)), Some(42));
        for malo in [
            r#"{"pid":1.5}"#,
            r#"{"pid":0}"#,
            r#"{"pid":-3}"#,
            r#"{"pid":"7"}"#,
            r#"{"pid":5000000000}"#,
            "{}",
        ] {
            assert_eq!(pid_declarado(&con(malo)), None, "{malo}");
        }
    }

    /// Responder por la tubería es estar vivo y recuerda el proceso; sin respuesta, vive mientras
    /// viva este (cierra la base DESPUÉS de callar); un PID que no existe cuenta como terminado.
    #[test]
    fn el_demonio_sigue_vivo_por_su_tuberia_o_por_su_proceso() {
        use crate::servicio::doble::SistemaFalso;
        let falso = SistemaFalso::nuevo(None, std::rc::Rc::default());
        let yo = identificar(std::process::id()).unwrap();
        let recordado = Cell::new(None);
        assert!(!demonio_sigue_vivo(&falso, &recordado));
        recordado.set(Some(yo));
        assert!(
            demonio_sigue_vivo(&falso, &recordado),
            "su proceso aún vive"
        );
        recordado.set(Some(Proceso {
            pid: u32::MAX - 1,
            arranque: None,
        }));
        assert!(!demonio_sigue_vivo(&falso, &recordado), "PID inexistente");
        falso.demonio_vivo.set(true);
        falso.terco.set(true);
        falso.pid.set(yo.pid);
        assert!(demonio_sigue_vivo(&falso, &recordado));
        assert_eq!(recordado.get(), Some(yo), "recuerda el proceso que declara");
    }

    /// El mismo PID con otro arranque es otro programa: el demonio ya terminó. En macOS no hay
    /// instante de arranque que comparar.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn un_pid_reutilizado_no_cuenta_como_el_demonio() {
        use crate::servicio::doble::SistemaFalso;
        let falso = SistemaFalso::nuevo(None, std::rc::Rc::default());
        let mut otro = identificar(std::process::id()).unwrap();
        otro.arranque = Some(otro.arranque.unwrap().wrapping_add(50_000_000));
        assert!(!demonio_sigue_vivo(&falso, &Cell::new(Some(otro))));
    }

    #[test]
    fn el_texto_de_reg_query_da_los_tres_desenlaces() {
        let con = |status, stdout: &str, stderr: &str| Ejecucion {
            status,
            stdout: stdout.into(),
            stderr: stderr.into(),
            no_encontrado: false,
        };
        let salida = "\r\nHKEY_CURRENT_USER\\X\r\n    Mi Valor    REG_SZ    wscript.exe \"C:\\a b\\l.vbs\"\r\n\r\n";
        assert_eq!(
            lectura_de_reg_query(&con(Some(0), salida, ""), "Mi Valor"),
            LecturaRegistro::Existe(Some("wscript.exe \"C:\\a b\\l.vbs\"".into()))
        );
        // Existe pero con otra forma (otro tipo): sin dato, no inventado.
        let dword = "    Mi Valor    REG_DWORD    0x1\r\n";
        assert_eq!(
            lectura_de_reg_query(&con(Some(0), dword, ""), "Mi Valor"),
            LecturaRegistro::Existe(None)
        );
        assert_eq!(
            lectura_de_reg_query(&con(Some(1), "", "no se encontró"), "Mi Valor"),
            LecturaRegistro::NoExiste
        );
        assert_eq!(
            lectura_de_reg_query(&con(None, "", " spawn reg ENOENT \r\n"), "Mi Valor"),
            LecturaRegistro::SinLeer("spawn reg ENOENT".into())
        );
    }

    #[test]
    fn el_detalle_prefiere_stderr_y_recorta() {
        let e = Ejecucion {
            status: Some(1),
            stdout: "salida".into(),
            stderr: "  fallo \r\n".into(),
            no_encontrado: false,
        };
        assert_eq!(e.detalle(), "fallo");
        let solo_stdout = Ejecucion {
            stderr: String::new(),
            ..e
        };
        assert_eq!(solo_stdout.detalle(), "salida");
    }

    #[test]
    fn solo_el_codigo_cero_es_ok() {
        assert!(Ejecucion {
            status: Some(0),
            ..Default::default()
        }
        .ok());
        assert!(!Ejecucion::default().ok());
    }
}
