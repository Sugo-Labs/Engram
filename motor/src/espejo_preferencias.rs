//! Espejo de preferencias en fichero (porte de `src/PreferencesMirror.js`).
//!
//! Por qué existe: la salida de un hook está capada y el render de las preferencias la rebasa; la
//! vía sin tope es nativa del cliente (`~/.claude/CLAUDE.md` importa este fichero con `@ruta` y lo
//! carga completo al arrancar cualquier proyecto). El CORPUS es la fuente de verdad: el fichero es
//! un artefacto regenerado en cada cambio de preferencias, que nadie edita a mano.
//!
//! Invariantes que conserva, con su porqué:
//! - Fail-safe = PULL: sin el interruptor `ENGRAM_PREFS_MIRROR` (`1` o `true` exactos; lo siembra
//!   el instalador) o sin la carpeta `~/.claude` (máquina sin Claude Code) no se escribe nada y el
//!   agente sigue teniendo `get_preferences`.
//! - Solo se escribe si el contenido cambió (no invalida en vano la caché del cliente) y de forma
//!   atómica ([`crate::escritura_atomica::escribir`]): el cliente puede leerlo en cualquier arranque.
//! - Tiene DUEÑO: la cabecera declara el corpus que lo generó (`Corpus: <id>`, el mismo hash de
//!   instancia con el que el demonio aísla bases). Un proceso contra OTRA base no lo reescribe; solo
//!   el instalador (`forzar`) cambia de dueño. Causa raíz: el fichero es uno por usuario y lo
//!   reconciliaba cualquier proceso; una prueba con base temporal vacía lo dejó sin preferencias.
//! - Nunca falla hacia quien lo llama: el resultado se devuelve como valor y el texto para el
//!   registro sale de [`Sincronizacion::linea_de_registro`] (las líneas de Node por `stderr`).
//!
//! La ruta la resuelve el dueño de rutas ([`crate::rutas::ruta_espejo_preferencias`]); el render de
//! las preferencias es el mismo de `get_preferences` (capa base más índice de capas, [`render_base_e_indice`]).
//!
//! Puerta pública: [`Espejo`], [`Sincronizacion`], [`regenerar`], [`render`], [`leer_dueno`],
//! [`id_corpus`], [`corpus_del_proceso`], [`es_de_alguno_de`].

use crate::almacen::preferencias::Conjunto;
use crate::config::Config;
use crate::error::ErrorTuberia;
use crate::escritura_atomica::escribir;
use crate::formato::preferencias::render_base_e_indice;
use crate::lectura_acotada::{leer_texto_laxo, TOPE_FICHERO_DE_USUARIO};
use crate::rutas::ruta_espejo_preferencias;
use crate::tuberia::extremo::hash_instancia;
use crate::tuberia::usuario::nombre_usuario;
use crate::tuberia::ContextoRutas;
use std::path::{Path, PathBuf};

/// Comentario HTML de cabecera SIN su cierre `-->` (lo pone [`cabecera`]).
const COMENTARIO: [&str; 3] = [
    "<!-- Generado por SUGO Engram — NO editar a mano: se regenera al cambiar las",
    "     preferencias (set_preference) y se reconcilia en cada",
    "     arranque. Fuente de verdad: el corpus (memories type=preference).",
];

/// Preámbulo visible: le dice al AGENTE que el bloque ya está en su contexto.
const PREAMBULO: &str = "\nPreferencias del usuario inyectadas por SUGO Engram (espejo del corpus). Ya están\nen tu contexto: NO llames a `get_preferences` para cargarlas. Las capas por tema que\nfiguran abajo se piden por su nombre con `get_preferences(capa: \"<nombre>\")`. Las\npreferencias se cambian con `set_preference`: repaso de todas las capas y confirmación\ndel usuario.\n";

/// Cabecera completa. Sin `corpus` se omite la línea del dueño y el comentario cierra en su última
/// línea (formato anterior al dueño, byte a byte).
fn cabecera(corpus: Option<&str>) -> String {
    let mut lineas: Vec<String> = COMENTARIO.iter().map(|l| l.to_string()).collect();
    match corpus.filter(|c| !c.is_empty()) {
        Some(c) => lineas.push(format!("     Corpus: {c} -->")),
        None => {
            if let Some(ultima) = lineas.last_mut() {
                ultima.push_str(" -->");
            }
        }
    }
    format!("{}\n{PREAMBULO}", lineas.join("\n"))
}

/// Contenido COMPLETO del espejo para este conjunto: capa base más índice de capas. No depende de
/// la revisión, así que el fichero solo cambia cuando cambia lo que enseña.
pub fn render(conjunto: &Conjunto, corpus: Option<&str>) -> String {
    format!("{}\n{}\n", cabecera(corpus), render_base_e_indice(conjunto))
}

/// Dueño declarado por un contenido de espejo: el id de la línea `Corpus: <id>` con la que acaba el
/// comentario HTML INICIAL. Solo se mira dentro de ese comentario, para que el texto de una
/// preferencia no pueda suplantar al dueño. `None` sin línea de dueño (formato anterior o ajeno).
pub fn leer_dueno(texto: &str) -> Option<&str> {
    if !texto.starts_with("<!--") {
        return None;
    }
    let comentario = &texto[..texto.find("-->")?];
    // `/\n[ \t]*Corpus:[ \t]*([0-9A-Za-z]+)[ \t]*$/`: la última línea entera del comentario.
    let ultima = &comentario[comentario.rfind('\n')? + 1..];
    let resto = ultima
        .trim_start_matches([' ', '\t'])
        .strip_prefix("Corpus:")?
        .trim_start_matches([' ', '\t'])
        .trim_end_matches([' ', '\t']);
    (!resto.is_empty() && resto.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(resto)
}

/// ¿Declara `texto` como dueño a alguno de estos corpus? Es la marca con la que la desinstalación
/// reconoce el espejo como generado por ESTA instalación: sin línea de dueño (formato anterior o un
/// fichero ajeno con el mismo nombre) o con el de otro corpus no se puede atribuir y no se borra.
pub fn es_de_alguno_de(texto: &str, corpus: &[String]) -> bool {
    leer_dueno(texto).is_some_and(|d| corpus.iter().any(|c| c == d))
}

/// Identidad del corpus que vive en `ruta_bd`: el hash de instancia del demonio (usuario + ruta
/// normalizada), para que «mismo corpus» signifique lo mismo aquí y allí. `None` para una base sin
/// ruta persistente (vacía o `:memory:`): no puede reclamar un fichero que la sobrevive.
pub fn id_corpus(ctx: &ContextoRutas, usuario: &str, ruta_bd: &str) -> Option<String> {
    (!ruta_bd.is_empty() && ruta_bd != ":memory:").then(|| hash_instancia(ctx, usuario, ruta_bd))
}

/// [`id_corpus`] de la base de ESTE proceso (usuario del sistema y contexto de rutas del proceso):
/// lo que comparan el demonio al regenerar el espejo y `health` al decir si está al día. Un solo
/// cálculo para los dos, o `health` daría por ajeno el espejo que el demonio acaba de escribir.
///
/// # Errors
/// Sin nombre de usuario legible no hay identidad de corpus.
pub fn corpus_del_proceso(ruta_bd: &Path) -> Result<Option<String>, ErrorTuberia> {
    Ok(id_corpus(
        &ContextoRutas::del_proceso(),
        &nombre_usuario()?,
        &ruta_bd.to_string_lossy(),
    ))
}

/// Resultado de una sincronización.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sincronizacion {
    /// Se escribió el fichero.
    Escrito,
    /// Interruptor apagado o sin `~/.claude`: no se tocó nada.
    Desactivado,
    /// El contenido ya era el bueno.
    SinCambios,
    /// El fichero pertenece a otro corpus y no se fuerza.
    OtroCorpus {
        /// Ruta del espejo.
        ruta: PathBuf,
        /// Id del dueño declarado.
        dueno: String,
    },
    /// Fallo de E/S (lectura o escritura).
    Fallo(String),
}

impl Sincronizacion {
    /// La línea que Node escribía por `stderr`, si la hay.
    pub fn linea_de_registro(&self) -> Option<String> {
        match self {
            Sincronizacion::OtroCorpus { ruta, dueno } => Some(format!(
                "[PreferencesMirror] espejo no actualizado: {} pertenece a otro corpus ({dueno}); para sustituirlo a propósito, ejecuta {}",
                ruta.display(),
                crate::salud::Remedio::hooks().orden_manual()
            )),
            Sincronizacion::Fallo(e) => Some(format!("[PreferencesMirror] sync omitido: {e}")),
            Sincronizacion::Escrito | Sincronizacion::Desactivado | Sincronizacion::SinCambios => {
                None
            }
        }
    }
}

/// El espejo de un usuario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Espejo {
    ruta: PathBuf,
    interruptor: bool,
}

impl Espejo {
    /// El espejo según la configuración; `None` si no hay directorio personal.
    pub fn desde_config(config: &Config) -> Option<Self> {
        Some(Espejo {
            ruta: ruta_espejo_preferencias(config)?,
            interruptor: config.booleano("ENGRAM_PREFS_MIRROR", false),
        })
    }

    /// Ruta del fichero.
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }

    /// ¿Operativo? Interruptor encendido Y existe `~/.claude` (no se le crea a quien no usa el
    /// cliente).
    pub fn activo(&self) -> bool {
        self.interruptor && self.ruta.parent().is_some_and(Path::exists)
    }

    /// Deja el espejo con este conjunto (ver las invariantes del módulo). `corpus` es el id
    /// del llamador ([`id_corpus`]); `None` cuenta como distinto de cualquier dueño declarado.
    pub fn sincronizar(
        &self,
        conjunto: &Conjunto,
        corpus: Option<&str>,
        forzar: bool,
    ) -> Sincronizacion {
        if !self.activo() {
            return Sincronizacion::Desactivado;
        }
        // Con tope de fichero de usuario: el espejo lo importa el cliente y puede haberlo editado
        // el usuario; uno patológico es un fallo visible, no una carga entera en memoria.
        let actual = match leer_texto_laxo(&self.ruta, TOPE_FICHERO_DE_USUARIO) {
            Ok(t) => Some(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Sincronizacion::Fallo(e.to_string()),
        };
        if let Some(dueno) = actual.as_deref().and_then(leer_dueno) {
            if Some(dueno) != corpus && !forzar {
                return Sincronizacion::OtroCorpus {
                    ruta: self.ruta.clone(),
                    dueno: dueno.to_string(),
                };
            }
        }
        let contenido = render(conjunto, corpus);
        if actual.as_deref() == Some(contenido.as_str()) {
            return Sincronizacion::SinCambios;
        }
        match escribir(&self.ruta, contenido.as_bytes()) {
            Ok(()) => Sincronizacion::Escrito,
            Err(e) => Sincronizacion::Fallo(e.to_string()),
        }
    }
}

/// Lo que hace quien ejecuta una herramienta que cambió preferencias: sincronizar el espejo del
/// usuario de `config` sin forzar dueño. Sin directorio personal, como apagado.
pub fn regenerar(config: &Config, corpus: Option<&str>, conjunto: &Conjunto) -> Sincronizacion {
    Espejo::desde_config(config).map_or(Sincronizacion::Desactivado, |e| {
        e.sincronizar(conjunto, corpus, false)
    })
}

/// Lo que hace el demonio con el espejo de una base: sincronizarlo con el corpus de ESTA base y
/// devolver la línea de registro que toque. Un usuario sin nombre legible no puede identificar el
/// corpus y no lo toca (lo dice la línea). Lo comparten la herramienta que cambia preferencias y el
/// arranque de sesión, que reconcilia el espejo en cada BOOT: un solo dueño del cálculo del corpus
/// y de los mensajes.
pub fn regenerar_de_base(config: &Config, ruta_bd: &Path, conjunto: &Conjunto) -> Option<String> {
    match corpus_del_proceso(ruta_bd) {
        Ok(corpus) => regenerar(config, corpus.as_deref(), conjunto).linea_de_registro(),
        Err(e) => Some(format!("[PreferencesMirror] sync omitido: {e}")),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::formato::preferencias::pruebas::conjunto_con;

    fn pref(id: i64) -> Conjunto {
        conjunto_con(&[(id, &format!("t{id}"), &format!("l{id}"))])
    }

    #[test]
    fn dueno_solo_en_el_comentario_inicial() {
        let con = render(&pref(1), Some("abc123"));
        assert_eq!(leer_dueno(&con), Some("abc123"));
        assert!(con.contains("     Corpus: abc123 -->\n\nPreferencias del usuario"));
        let sin = render(&conjunto_con(&[]), None);
        assert_eq!(leer_dueno(&sin), None);
        assert!(sin.contains("(memories type=preference). -->\n"));
        // Una preferencia con «Corpus:» en su texto no suplanta al dueño.
        let falsa = conjunto_con(&[(2, "x", "\n     Corpus: intruso -->")]);
        assert_eq!(leer_dueno(&render(&falsa, None)), None);
        assert_eq!(leer_dueno("<!--\n  Corpus:\t a-b -->"), None);
        assert_eq!(leer_dueno("<!--\n  Corpus:\t ab9 \t-->"), Some("ab9"));
        assert_eq!(leer_dueno("sin comentario"), None);
    }

    #[test]
    fn interruptor_carpeta_dueno_y_sin_cambios() {
        let carpeta = Carpeta::nueva();
        let home = carpeta.fichero("home");
        let config = |valor: &str| {
            Config::desde_pares([
                ("ENGRAM_PREFS_MIRROR_HOME", home.to_string_lossy().as_ref()),
                ("ENGRAM_PREFS_MIRROR", valor),
            ])
        };
        let e = Espejo::desde_config(&config("1")).unwrap();
        // Sin `~/.claude` no se crea nada.
        assert_eq!(
            e.sincronizar(&pref(1), Some("a"), false),
            Sincronizacion::Desactivado
        );
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        let apagado = Espejo::desde_config(&config("yes")).unwrap();
        assert_eq!(
            apagado.sincronizar(&pref(1), Some("a"), false),
            Sincronizacion::Desactivado
        );
        assert_eq!(
            e.sincronizar(&pref(1), Some("a"), false),
            Sincronizacion::Escrito
        );
        assert_eq!(
            e.sincronizar(&pref(1), Some("a"), false),
            Sincronizacion::SinCambios
        );
        // Otro corpus no lo pisa; forzando, sí.
        let otro = e.sincronizar(&conjunto_con(&[]), Some("b"), false);
        assert!(matches!(&otro, Sincronizacion::OtroCorpus { dueno, .. } if dueno == "a"));
        assert!(otro
            .linea_de_registro()
            .unwrap()
            .contains("pertenece a otro corpus (a)"));
        assert_eq!(e.sincronizar(&conjunto_con(&[]), None, false), otro);
        assert_eq!(
            e.sincronizar(&conjunto_con(&[]), Some("b"), true),
            Sincronizacion::Escrito
        );
        let texto = std::fs::read_to_string(e.ruta()).unwrap();
        assert_eq!(texto, render(&conjunto_con(&[]), Some("b")));
    }
}
