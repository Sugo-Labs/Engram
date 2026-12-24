//! Cómo se invoca `engram` en este equipo: dueño ÚNICO de dejarlo llamable por su nombre, de
//! retirarlo y de decir a los mensajes si basta el nombre o hace falta la ruta completa.
//!
//! Causa raíz del defecto: el instalador cableaba los clientes con la ruta completa del ejecutable
//! (`<raíz>/bin/engram`) y no tocaba el PATH, pero su cierre sugería teclear `engram doctor`, que en
//! una terminal normal daba «orden no encontrada». Aquí vive la única regla de «cómo se llama»:
//! quien sugiere una orden al usuario se la pide a [`orden`], no decide por su cuenta.
//!
//! Qué se hace en cada sistema ([`Situacion`] la calcula; plan y aplicación la comparten):
//! - Windows: se AÑADE `<raíz>\bin` AL FINAL del PATH DEL USUARIO (valor `Path` de
//!   `HKCU\Environment`). Se conserva el tipo del valor (`REG_EXPAND_SZ` o `REG_SZ`; si se crea,
//!   `REG_EXPAND_SZ`), no se duplica si ya está (sin mayúsculas, con o sin barra final o comillas),
//!   no se reordena ni se limpia nada ajeno. Las entradas con `%variables%` se expanden solo para ver
//!   si la carpeta ya figura (valor `REG_EXPAND_SZ`); nunca se reescriben, y la retirada quita solo
//!   la entrada literal. Nunca se toca el PATH de la máquina (`HKLM`). Tras escribir se difunde el
//!   cambio de entorno para que las terminales NUEVAS lo vean; la actual no lo ve, y por eso [`orden`] sigue dando la ruta
//!   completa hasta que el PATH del proceso lo incluya.
//! - Linux y macOS: un enlace simbólico `engram` en `~/.local/bin`, solo si esa carpeta existe Y
//!   figura en el `PATH` del entorno. Un `engram` que no es enlace nuestro no se toca; uno nuestro a
//!   otra raíz (instalación anterior) se reapunta. Jamás se editan los ficheros de perfil.
//! - Si no se puede (sin carpeta en el PATH, tope superado, error de escritura) la instalación NO
//!   falla: el paso cierra con aviso y los mensajes dan la ruta completa ([`nota_de_cierre`]).
//!
//! La desinstalación retira EXACTAMENTE lo puesto y solo si apunta a ESTA instalación; un fallo al
//! retirar es un aviso, nunca detiene el plan (una entrada de PATH huérfana no rompe nada).
//!
//! El registro de Windows entra por [`MundoPath`], inyectable como el resto del [`Entorno`]: las
//! pruebas jamás leen ni escriben el PATH real. El real solo actúa si el directorio personal del
//! entorno es el del perfil con sesión iniciada: `HKCU` es del usuario real y no de un directorio
//! personal inventado (un banco de pruebas que lance el ejecutable real no debe tocarlo).
//!
//! Puerta pública: [`MundoPath`], [`ValorPath`], [`planificar`], [`aplicar`],
//! [`planificar_retirada`], [`aplicar_retirada`], [`orden`], [`nota_de_cierre`], [`orden_del_proceso`],
//! [`orden_de_la_raiz`], [`orden_de_este_ejecutable`].

use super::accion::{Accion, Cierre, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{nombre_base, norm_path};
use crate::rutas::Rutas;
use crate::tuberia::Plataforma;
use std::path::Path;

/// Clave del entorno del usuario (notación de `reg.exe`).
const CLAVE_ENTORNO: &str = r"HKCU\Environment";
/// Valor de esa clave que lista las carpetas con ejecutables.
const VALOR_PATH: &str = "Path";
/// Tope, en caracteres, del PATH del usuario tras añadir la entrada. Un `cmd.exe` expande las
/// variables en líneas de hasta 8191 caracteres, y por encima de eso un PATH deja de resolverse bien
/// en parte del software; el máximo duro de una variable (32 767) se comparte con el PATH de la
/// máquina, así que 8191 deja un margen holgado. Pasado el tope no se escribe y se cae al aviso.
const TOPE_CARACTERES: usize = 8191;

/// El valor `Path` del usuario tal como está guardado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValorPath {
    /// El texto, sin expandir `%variables%`.
    pub texto: String,
    /// `true` si es `REG_EXPAND_SZ`; `false` si es `REG_SZ`.
    pub expandible: bool,
}

/// Lectura del valor `Path`: `Ok(None)` si no existe; `Err` con el motivo si no se puede mirar.
pub type Lectura = Box<dyn Fn() -> Result<Option<ValorPath>, String>>;
/// Escritura del valor `Path` (con el tipo que lleva el [`ValorPath`]).
pub type Escritura = Box<dyn Fn(&ValorPath) -> Result<(), String>>;
/// Aviso a las ventanas abiertas de que el entorno cambió.
pub type Difusion = Box<dyn Fn() -> Result<(), String>>;

/// El PATH del usuario de Windows como mundo exterior del instalador.
pub struct MundoPath {
    /// Lee el valor.
    pub leer: Lectura,
    /// Escribe el valor.
    pub escribir: Escritura,
    /// Difunde el cambio de entorno.
    pub difundir: Difusion,
}

impl MundoPath {
    /// El de producción para el directorio personal `home` (ver la cabecera: solo actúa si `home` es
    /// el del perfil real). Fuera de Windows no hay registro y todo da un motivo, que nadie ve: allí
    /// el paso es un enlace en `~/.local/bin`.
    #[cfg_attr(
        not(windows),
        expect(
            unused_variables,
            reason = "el directorio personal solo lo comprueba la versión de Windows"
        )
    )]
    pub fn real(home: &str) -> Self {
        #[cfg(windows)]
        {
            real_windows::mundo(home)
        }
        #[cfg(not(windows))]
        {
            let sin = || "el PATH del usuario por registro solo existe en Windows".to_string();
            Self {
                leer: Box::new(move || Err(sin())),
                escribir: Box::new(move |_| Err(sin())),
                difundir: Box::new(move || Err(sin())),
            }
        }
    }

    /// El de las pruebas que no son de este paso: un registro en memoria, vacío, que nunca toca el
    /// del sistema.
    #[cfg(test)]
    pub fn de_prueba() -> Self {
        pruebas::RegistroFalso::nuevo(None).mundo()
    }
}

/// El registro real de Windows detrás de [`MundoPath`].
#[cfg(windows)]
mod real_windows {
    use super::{MundoPath, ValorPath, CLAVE_ENTORNO, VALOR_PATH};
    use crate::instalador::estilo_ruta::norm_path;
    use crate::servicio::registro_windows::{
        difundir_entorno, escribir_texto, leer_tipado, leer_valor,
    };
    use crate::servicio::sistema::LecturaRegistro;

    /// Comprueba que `home` es el directorio del perfil con sesión iniciada, que el sistema guarda
    /// en la parte volátil del registro del usuario (no depende de las variables del proceso, que
    /// un banco de pruebas sí cambia).
    fn es_el_perfil_real(home: &str) -> Result<(), String> {
        match leer_valor(r"HKCU\Volatile Environment", "USERPROFILE") {
            LecturaRegistro::Existe(Some(perfil)) if norm_path(&perfil) == norm_path(home) => {
                Ok(())
            }
            LecturaRegistro::Existe(Some(_)) => Err(
                "el directorio personal de esta ejecución no es el del perfil con sesión iniciada, \
                 y el PATH del usuario es de ese perfil: no se toca"
                    .to_string(),
            ),
            _ => Err("no se pudo comprobar el perfil del usuario en el registro".to_string()),
        }
    }

    /// El mundo real para `home`.
    pub(super) fn mundo(home: &str) -> MundoPath {
        let (h1, h2) = (home.to_string(), home.to_string());
        MundoPath {
            leer: Box::new(move || {
                es_el_perfil_real(&h1)?;
                match leer_tipado(CLAVE_ENTORNO, VALOR_PATH) {
                    (LecturaRegistro::NoExiste, _) => Ok(None),
                    (LecturaRegistro::Existe(Some(texto)), expandible) => {
                        Ok(Some(ValorPath { texto, expandible }))
                    }
                    (LecturaRegistro::Existe(None), _) => {
                        Err("el valor Path del usuario no es de texto legible".to_string())
                    }
                    (LecturaRegistro::SinLeer(motivo), _) => Err(motivo),
                }
            }),
            escribir: Box::new(move |v| {
                es_el_perfil_real(&h2)?;
                escribir_texto(CLAVE_ENTORNO, VALOR_PATH, &v.texto, v.expandible)
            }),
            difundir: Box::new(difundir_entorno),
        }
    }
}

/// Un cambio que el paso puede hacer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Cambio {
    /// Escribir este valor como PATH del usuario.
    Alta(ValorPath),
    /// Crear el enlace `~/.local/bin/engram`.
    CrearEnlace,
    /// Rehacer el enlace, que apunta a otra raíz de Engram.
    ReapuntarEnlace,
}

/// En qué punto está la orden `engram` de este equipo.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Situacion {
    /// Ya queda dejada: nada que hacer.
    Hecha,
    /// Falta y se puede hacer.
    Falta(Cambio),
    /// No se puede (o no se debe) hacer: el motivo.
    NoSePuede(String),
}

/// Resultado de añadir la carpeta a un PATH.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Alta {
    /// Ya figura.
    YaEsta,
    /// El valor nuevo.
    Nuevo(ValorPath),
    /// Pasaría del tope: los caracteres que tendría.
    Tope(usize),
}

/// ¿Es `entrada` la carpeta `bin`? Sin mayúsculas en Windows, con o sin barra final o comillas.
/// Compara el texto tal cual: quien quiera contar las `%variables%` las expande antes ([`expandir`]).
fn es_la_entrada(entrada: &str, bin: &str) -> bool {
    let limpia = entrada.trim().trim_matches('"');
    !limpia.is_empty() && norm_path(limpia) == norm_path(bin)
}

/// Sustituye cada `%nombre%` por el valor que dé `variable`, como lo hace Windows al construir el
/// PATH; una variable desconocida se queda escrita.
fn expandir(texto: &str, variable: &dyn Fn(&str) -> Option<String>) -> String {
    let mut salida = String::new();
    let mut resto = texto;
    while let Some((antes, tras)) = resto.split_once('%') {
        salida.push_str(antes);
        let Some((nombre, despues)) = tras.split_once('%') else {
            salida.push('%');
            resto = tras;
            break;
        };
        if let Some(valor) = variable(nombre).filter(|_| !nombre.is_empty()) {
            salida.push_str(&valor);
            resto = despues;
        } else {
            // El `%` de cierre puede abrir la variable siguiente.
            salida.push('%');
            salida.push_str(nombre);
            resto = tras.strip_prefix(nombre).unwrap_or(despues);
        }
    }
    salida.push_str(resto);
    salida
}

/// Añade `bin` AL FINAL del PATH `actual` conservando su tipo. Solo cuenta lo que ya hay y la
/// longitud resultante: no reordena ni limpia entradas ajenas. `variable` resuelve las
/// `%variables%` de un valor expandible, solo para ver si `bin` ya figura.
fn calcular_alta(
    actual: Option<&ValorPath>,
    bin: &str,
    variable: &dyn Fn(&str) -> Option<String>,
) -> Alta {
    let Some(actual) = actual else {
        return Alta::Nuevo(ValorPath {
            texto: bin.to_string(),
            // Al crear el valor, expandible: es el tipo que el sistema da a su propio PATH y el
            // que admite que el usuario añada `%variables%` después.
            expandible: true,
        });
    };
    let figura = actual.texto.split(';').any(|e| {
        if actual.expandible {
            es_la_entrada(&expandir(e, variable), bin)
        } else {
            es_la_entrada(e, bin)
        }
    });
    if figura {
        return Alta::YaEsta;
    }
    // Un `;` final ya separa: añadir otro dejaría una entrada vacía de por medio.
    let separador = if actual.texto.is_empty() || actual.texto.ends_with(';') {
        ""
    } else {
        ";"
    };
    let texto = format!("{}{separador}{bin}", actual.texto);
    let largo = texto.chars().count();
    if largo > TOPE_CARACTERES {
        return Alta::Tope(largo);
    }
    Alta::Nuevo(ValorPath {
        texto,
        expandible: actual.expandible,
    })
}

/// El PATH `actual` sin las entradas que son `bin` (y nada más, ni siquiera entradas vacías);
/// `None` si no estaba.
fn calcular_baja(actual: &ValorPath, bin: &str) -> Option<ValorPath> {
    let piezas: Vec<&str> = actual.texto.split(';').collect();
    let quedan: Vec<&str> = piezas
        .iter()
        .copied()
        .filter(|e| !es_la_entrada(e, bin))
        .collect();
    (quedan.len() != piezas.len()).then(|| ValorPath {
        texto: quedan.join(";"),
        expandible: actual.expandible,
    })
}

/// `~/.local/bin`.
fn carpeta_local(entorno: &Entorno) -> String {
    entorno.unir(&[&entorno.home, ".local", "bin"])
}

/// `~/.local/bin/engram`, el enlace.
fn ruta_del_enlace(entorno: &Entorno) -> String {
    entorno.unir(&[&carpeta_local(entorno), entorno.nombre_ejecutable()])
}

/// ¿Figura `carpeta` entre las entradas del `PATH` del entorno?
fn path_del_entorno_contiene(entorno: &Entorno, carpeta: &str) -> bool {
    let separador = if entorno.plataforma == Plataforma::Windows {
        ';'
    } else {
        ':'
    };
    entorno
        .variable("PATH")
        .is_some_and(|p| p.split(separador).any(|e| es_la_entrada(e, carpeta)))
}

/// ¿Es `destino` el de un enlace de Engram (`.../bin/engram`) aunque sea de otra raíz? Es el
/// criterio para reapuntar sin pisar lo ajeno: el nombre y la carpeta contenedora de nuestro
/// ejecutable. Un instalador anterior ya borrado deja ese mismo enlace roto y debe poder
/// reapuntarse.
fn es_destino_de_engram(entorno: &Entorno, destino: &str) -> bool {
    let p = entorno.plataforma;
    nombre_base(p, destino) == entorno.nombre_ejecutable()
        && nombre_base(p, &super::estilo_ruta::directorio_de(p, destino)) == "bin"
}

/// Lo que pasa con el enlace de `~/.local/bin` hoy.
fn situacion_posix(entorno: &Entorno) -> Situacion {
    let carpeta = carpeta_local(entorno);
    if !Path::new(&carpeta).is_dir() {
        return Situacion::NoSePuede(format!("{carpeta} no existe"));
    }
    if !path_del_entorno_contiene(entorno, &carpeta) {
        return Situacion::NoSePuede(format!("{carpeta} no figura en tu PATH"));
    }
    let enlace = ruta_del_enlace(entorno);
    let objetivo = entorno.ejecutable_instalado();
    let Ok(meta) = std::fs::symlink_metadata(&enlace) else {
        return Situacion::Falta(Cambio::CrearEnlace);
    };
    if !meta.file_type().is_symlink() {
        return Situacion::NoSePuede(format!(
            "ya hay un {enlace} que no es un enlace de Engram: no se toca"
        ));
    }
    let Ok(destino) = std::fs::read_link(&enlace) else {
        return Situacion::NoSePuede(format!("no se pudo leer a dónde apunta {enlace}"));
    };
    let destino = destino.to_string_lossy().into_owned();
    if norm_path(&destino) == norm_path(&objetivo) {
        Situacion::Hecha
    } else if es_destino_de_engram(entorno, &destino) {
        Situacion::Falta(Cambio::ReapuntarEnlace)
    } else {
        Situacion::NoSePuede(format!(
            "{enlace} es un enlace a otra cosa ({destino}): no se toca"
        ))
    }
}

/// Lo que pasa con el PATH del usuario de Windows hoy.
fn situacion_windows(entorno: &Entorno) -> Situacion {
    let bin = entorno.bin();
    match (entorno.path_usuario.leer)() {
        Err(motivo) => Situacion::NoSePuede(motivo),
        Ok(actual) => match calcular_alta(actual.as_ref(), &bin, &|n| {
            entorno.variable(n).map(str::to_string)
        }) {
            Alta::YaEsta => Situacion::Hecha,
            Alta::Nuevo(v) => Situacion::Falta(Cambio::Alta(v)),
            Alta::Tope(n) => Situacion::NoSePuede(format!(
                "el PATH del usuario pasaría a {n} caracteres, más que el tope de {TOPE_CARACTERES}: no se amplía"
            )),
        },
    }
}

impl Situacion {
    /// Mira el equipo (sin escribir nada).
    fn de(entorno: &Entorno) -> Self {
        match entorno.plataforma {
            Plataforma::Windows => situacion_windows(entorno),
            Plataforma::Posix => situacion_posix(entorno),
        }
    }
}

/// Título de la acción, según el sistema.
fn titulo(entorno: &Entorno) -> &'static str {
    match entorno.plataforma {
        Plataforma::Windows => "Orden engram en el PATH del usuario",
        Plataforma::Posix => "Orden engram en ~/.local/bin",
    }
}

/// Ruta que enseña la acción: el valor del registro o el enlace.
fn ruta_de_la_accion(entorno: &Entorno) -> String {
    match entorno.plataforma {
        Plataforma::Windows => format!(r"{CLAVE_ENTORNO}\{VALOR_PATH}"),
        Plataforma::Posix => ruta_del_enlace(entorno),
    }
}

/// Calcula la acción del plan de `instalar` (no escribe nada). Siempre hay una: «ya está», «se
/// hará» o «revisar a mano», para que el plan diga la verdad de cómo quedará `engram`.
pub fn planificar(entorno: &Entorno) -> Accion {
    let (tipo, efecto, descripcion) = match Situacion::de(entorno) {
        Situacion::Hecha => (
            Tipo::Omitir,
            Efecto::Ninguno,
            match entorno.plataforma {
                Plataforma::Windows => format!("{} ya está en el PATH del usuario", entorno.bin()),
                Plataforma::Posix => "el enlace ya apunta a este ejecutable".to_string(),
            },
        ),
        Situacion::Falta(cambio) => (
            if entorno.plataforma == Plataforma::Windows {
                Tipo::Fusionar
            } else {
                Tipo::Enlazar
            },
            Efecto::OrdenEnPath,
            match cambio {
                Cambio::Alta(_) => format!(
                    "añadir {} al final del PATH del usuario, sin tocar el resto, para llamar a engram por su nombre (hará falta abrir una terminal nueva)",
                    entorno.bin()
                ),
                Cambio::CrearEnlace => format!(
                    "enlazar {} a {} para llamar a engram por su nombre",
                    ruta_del_enlace(entorno),
                    entorno.ejecutable_instalado()
                ),
                Cambio::ReapuntarEnlace => format!(
                    "reapuntar {} (de otra instalación de Engram) a {}",
                    ruta_del_enlace(entorno),
                    entorno.ejecutable_instalado()
                ),
            },
        ),
        Situacion::NoSePuede(motivo) => (
            Tipo::Manual,
            Efecto::Ninguno,
            format!(
                "no se puede dejar engram en el PATH ({motivo}); llámalo con su ruta completa: {}",
                ruta_completa(entorno)
            ),
        ),
    };
    Accion {
        titulo: titulo(entorno).to_string(),
        ruta: ruta_de_la_accion(entorno),
        tipo,
        descripcion,
        efecto,
    }
}

/// Avisa de que el paso no se pudo hacer y deja el cierre con aviso.
fn cerrar_con_aviso(cx: &mut Contexto, motivo: &str) -> Cierre {
    cx.consola.log(
        Nivel::Aviso,
        &format!(
            "No se ha dejado engram en el PATH: {motivo}. Llámalo con su ruta completa: {}",
            ruta_completa(cx.entorno)
        ),
    );
    Cierre::ConAviso
}

/// Crea un enlace simbólico a un fichero. Fuera de Unix no hay: el paso de Unix solo corre allí.
fn enlazar_fichero(destino: &str, enlace: &str) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(destino, enlace)
    }
    #[cfg(not(unix))]
    {
        let _ = (destino, enlace);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "los enlaces de fichero son de Unix",
        ))
    }
}

/// Deja el enlace `enlace` apuntando a `destino`, creándolo o sustituyendo uno anterior de forma
/// atómica: un enlace temporal vecino y `rename` sobre el definitivo. Quitar y crear dejaría un
/// instante sin `engram` (y sin nada si falla a medias).
fn colocar_enlace(destino: &str, enlace: &str, reapuntar: bool) -> std::io::Result<()> {
    if !reapuntar {
        return enlazar_fichero(destino, enlace);
    }
    let temporal = format!("{enlace}.nuevo-{}", std::process::id());
    let _ = std::fs::remove_file(&temporal);
    enlazar_fichero(destino, &temporal)?;
    std::fs::rename(&temporal, enlace).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporal);
    })
}

/// Aplica el cambio de la situación actual. El `Err` es el motivo legible.
fn ejecutar(entorno: &Entorno, cambio: &Cambio) -> Result<(), String> {
    match cambio {
        Cambio::Alta(valor) => (entorno.path_usuario.escribir)(valor),
        Cambio::CrearEnlace | Cambio::ReapuntarEnlace => colocar_enlace(
            &entorno.ejecutable_instalado(),
            &ruta_del_enlace(entorno),
            *cambio == Cambio::ReapuntarEnlace,
        )
        .map_err(|e| format!("{}: {e}", ruta_del_enlace(entorno))),
    }
}

/// Aplica el paso. Se vuelve a mirar el equipo (entre planificar y aplicar el PATH puede haber
/// cambiado). Nunca falla: si no se puede, avisa y cierra con aviso.
///
/// # Errors
///
/// Ninguno hoy: devuelve `Result` por la firma común de las acciones del plan.
pub fn aplicar(cx: &mut Contexto) -> Result<Cierre, ErrorInstalador> {
    match Situacion::de(cx.entorno) {
        Situacion::Hecha => Ok(Cierre::Completo),
        Situacion::NoSePuede(motivo) => Ok(cerrar_con_aviso(cx, &motivo)),
        Situacion::Falta(cambio) => {
            if let Err(motivo) = ejecutar(cx.entorno, &cambio) {
                return Ok(cerrar_con_aviso(cx, &motivo));
            }
            // Invariante: con el valor ya guardado, un fallo al avisar a las ventanas abiertas NO
            // es «no se ha dejado en el PATH» (sería falso): solo retrasa el efecto en las
            // terminales ya abiertas, y así se dice.
            if matches!(cambio, Cambio::Alta(_)) {
                if let Err(motivo) = (cx.entorno.path_usuario.difundir)() {
                    cx.consola.log(
                        Nivel::Aviso,
                        &format!(
                            "engram se ha añadido al PATH del usuario, pero no se ha podido avisar a las ventanas abiertas ({motivo}): las terminales que ya estaban abiertas pueden no verlo hasta que las cierres y las abras de nuevo (o reinicies la sesión). Mientras, llámalo con su ruta completa: {}",
                            ruta_completa(cx.entorno)
                        ),
                    );
                    return Ok(Cierre::ConAviso);
                }
            }
            Ok(Cierre::Completo)
        }
    }
}

/// Qué retiraría la desinstalación.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Retirada {
    /// Escribir este PATH sin nuestra entrada.
    Path(ValorPath),
    /// Borrar el enlace.
    Enlace,
    /// No se pudo mirar el PATH (el motivo): no se sabe si queda algo nuestro. Se dice, no se calla.
    SinMirar(String),
}

/// Lo que hay de NUESTRO en el equipo, si algo.
fn por_retirar(entorno: &Entorno) -> Option<Retirada> {
    match entorno.plataforma {
        // Un PATH que no se puede leer no es «nada que quitar»: callar dejaba una entrada quizá
        // viva sin que el usuario lo supiera. Sin valor (`Ok(None)`) sí es que no hay nada.
        Plataforma::Windows => match (entorno.path_usuario.leer)() {
            Ok(Some(actual)) => calcular_baja(&actual, &entorno.bin()).map(Retirada::Path),
            Ok(None) => None,
            Err(motivo) => Some(Retirada::SinMirar(motivo)),
        },
        Plataforma::Posix => {
            let enlace = ruta_del_enlace(entorno);
            let es_enlace =
                std::fs::symlink_metadata(&enlace).is_ok_and(|m| m.file_type().is_symlink());
            let es_nuestro = std::fs::read_link(&enlace).is_ok_and(|d| {
                norm_path(&d.to_string_lossy()) == norm_path(&entorno.ejecutable_instalado())
            });
            (es_enlace && es_nuestro).then_some(Retirada::Enlace)
        }
    }
}

/// Acción de desinstalación: quitar solo lo puesto por ESTA instalación; `None` si no hay nada.
pub fn planificar_retirada(entorno: &Entorno) -> Option<Accion> {
    let descripcion = match por_retirar(entorno)? {
        Retirada::Path(_) => format!(
            "quitar {} del PATH del usuario (solo esa entrada)",
            entorno.bin()
        ),
        Retirada::Enlace => format!("quitar el enlace {}", ruta_del_enlace(entorno)),
        Retirada::SinMirar(motivo) => {
            // Informativa: no detiene la desinstalación (una entrada huérfana no rompe nada).
            return Some(Accion::manual(
                titulo(entorno),
                &ruta_de_la_accion(entorno),
                &format!(
                    "no se ha podido mirar el PATH del usuario ({motivo}): si queda {} en él, quítalo a mano",
                    entorno.bin()
                ),
            ));
        }
    };
    Some(Accion {
        titulo: titulo(entorno).to_string(),
        ruta: ruta_de_la_accion(entorno),
        tipo: Tipo::Retirar,
        descripcion,
        efecto: Efecto::RetirarOrdenEnPath,
    })
}

/// Aplica la retirada. Un fallo es un aviso y no un error: una entrada de PATH o un enlace
/// huérfanos no impiden borrar el motor ni dejan a ningún cliente apuntando a algo roto.
///
/// # Errors
///
/// Ninguno hoy: devuelve `Result` por la firma común de las acciones del plan.
pub fn aplicar_retirada(cx: &mut Contexto) -> Result<Cierre, ErrorInstalador> {
    let Some(que) = por_retirar(cx.entorno) else {
        return Ok(Cierre::Completo);
    };
    let aviso = |cx: &mut Contexto, motivo: &str| -> Result<Cierre, ErrorInstalador> {
        cx.consola.log(
            Nivel::Aviso,
            &format!("No se ha podido retirar engram del PATH: {motivo}. Quítalo a mano."),
        );
        Ok(Cierre::ConAviso)
    };
    match que {
        Retirada::SinMirar(motivo) => aviso(cx, &format!("no se pudo mirar el PATH ({motivo})")),
        Retirada::Path(valor) => {
            if let Err(motivo) = (cx.entorno.path_usuario.escribir)(&valor) {
                return aviso(cx, &motivo);
            }
            match (cx.entorno.path_usuario.difundir)() {
                Ok(()) => Ok(Cierre::Completo),
                Err(motivo) => aviso(cx, &motivo),
            }
        }
        Retirada::Enlace => match super::enlace::retirar_enlace(&ruta_del_enlace(cx.entorno)) {
            Ok(()) => Ok(Cierre::Completo),
            Err(e) => aviso(cx, &e.to_string()),
        },
    }
}

/// ¿Resuelve `engram` por su nombre AHORA, en el PATH de este proceso (el de la terminal desde la
/// que se lanzó)? Es lo que importa a un mensaje que el usuario va a teclear en esa misma terminal.
fn se_llama_por_su_nombre(entorno: &Entorno) -> bool {
    if path_del_entorno_contiene(entorno, &entorno.bin()) {
        return true;
    }
    if entorno.plataforma == Plataforma::Windows {
        return false;
    }
    // El recorrido es el del dueño de la búsqueda en el PATH: gana la PRIMERA carpeta absoluta que
    // tiene un `engram`, que es lo que resolvería la terminal. Un `engram` ajeno antes del nuestro
    // lo tapa, y entonces el nombre a secas llevaría a otro programa. Solo la comparación (¿ese
    // fichero es NUESTRO ejecutable, aunque sea a través de un enlace?) es de aquí.
    let Ok(propio) = std::fs::canonicalize(entorno.ejecutable_instalado()) else {
        return false;
    };
    super::ejecutables::en_path(
        entorno.plataforma,
        entorno.variable("PATH"),
        None,
        entorno.nombre_ejecutable(),
    )
    .and_then(|hallado| std::fs::canonicalize(hallado).ok())
    .is_some_and(|hallado| hallado == propio)
}

/// La ruta completa de `engram`: el ejecutable instalado si existe y, si no, este mismo. Con
/// espacios, en Windows la corta que dé el sistema SIN comillas (entre comillas, pegada en
/// PowerShell, no se ejecuta sin `&`); si no hay corta o fuera de Windows, entre comillas.
fn ruta_completa(entorno: &Entorno) -> String {
    let instalado = entorno.ejecutable_instalado();
    let ruta = if Path::new(&instalado).is_file() {
        instalado
    } else {
        entorno.exe_actual.clone()
    };
    if let Some(corta) = super::nombre_corto::sin_espacios(entorno, &ruta) {
        return corta;
    }
    if ruta.contains(char::is_whitespace) {
        format!("\"{ruta}\"")
    } else {
        ruta
    }
}

/// La orden `engram <resto>` tal como el usuario puede teclearla AHORA: el nombre a secas si el
/// PATH de esta terminal lo resuelve y, si no, la ruta completa (entre comillas si lleva espacios).
/// Es la única puerta de los mensajes que sugieren una orden: ninguno decide por su cuenta.
pub fn orden(entorno: &Entorno, resto: &str) -> String {
    let base = if se_llama_por_su_nombre(entorno) {
        "engram".to_string()
    } else {
        ruta_completa(entorno)
    };
    if resto.is_empty() {
        base
    } else {
        format!("{base} {resto}")
    }
}

/// [`orden`] sobre el entorno del proceso en marcha para la instalación de `raiz`, para quien no
/// tiene un [`Entorno`] a mano (el relevo, que habla de la instalación NUEVA). Si el entorno no se
/// puede construir, el nombre a secas, que es lo que se sugería antes de que existiera este dueño.
pub fn orden_del_proceso(raiz: &Path, resto: &str) -> String {
    match Entorno::del_proceso(
        raiz.to_string_lossy().into_owned(),
        super::version_claude::ejecutor_claude_real(),
    ) {
        Ok(entorno) => orden(&entorno, resto),
        Err(_) => format!("engram {resto}"),
    }
}

/// [`orden_del_proceso`] cuando la raíz puede no haberse localizado: sin ella, el nombre a secas.
pub fn orden_de_la_raiz(raiz: Option<&Path>, resto: &str) -> String {
    match raiz {
        Some(raiz) => orden_del_proceso(raiz, resto),
        None => format!("engram {resto}"),
    }
}

/// [`orden_del_proceso`] para la instalación de este ejecutable, para quien no tiene ni [`Entorno`]
/// ni raíz a mano.
pub fn orden_de_este_ejecutable(resto: &str) -> String {
    let rutas = Rutas::detectar().ok();
    orden_de_la_raiz(rutas.as_ref().map(|r| r.raiz()), resto)
}

/// La nota del cierre de `instalar` sobre cómo llamar a `engram`; `None` si ya basta el nombre.
pub fn nota_de_cierre(entorno: &Entorno) -> Option<String> {
    if se_llama_por_su_nombre(entorno) {
        return None;
    }
    Some(match Situacion::de(entorno) {
        Situacion::Hecha => {
            "engram ya está en el PATH, pero esta terminal no lo ve: abre una terminal nueva para llamarlo por su nombre (mientras, usa la ruta completa)".to_string()
        }
        Situacion::Falta(_) => format!(
            "engram aún no está en el PATH: llámalo con su ruta completa ({})",
            ruta_completa(entorno)
        ),
        Situacion::NoSePuede(motivo) => format!(
            "no se ha podido dejar engram en el PATH ({motivo}): llámalo con su ruta completa ({})",
            ruta_completa(entorno)
        ),
    })
}

#[cfg(test)]
mod pruebas;
