//! Skills de Engram en `~/.claude/skills`: las que lleva dentro el ejecutable, y solo esas.
//!
//! El servidor MCP de Engram va a nivel de USUARIO, así que la skill que orquesta sus herramientas
//! tiene que estar disponible desde cualquier carpeta. Claude Code carga en todas partes lo que hay
//! en `~/.claude/skills`, y ahí se deja un ENLACE por skill.
//!
//! Las skills incrustadas ([`crate::recursos::skills`]) y las órdenes del asistente como
//! `/engram-panel` ([`crate::recursos::ordenes`]) comparten formato (una carpeta con `SKILL.md`,
//! que Claude Code expone también como `/<nombre>`), y por eso la orden hereda sin código nuevo el
//! registro, la idempotencia y la retirada de solo lo propio. El instalador las materializa en
//! `<raíz>/skills/<nombre>/SKILL.md` (solo si el contenido cambió, así `instalar --apply` las
//! renueva al actualizar el ejecutable) y enlaza `~/.claude/skills/<nombre>` ahí. En un clon de
//! desarrollo se hace lo mismo, en una carpeta que git ignora: quien trabaja en el repositorio usa
//! también las del ejecutable.
//!
//! DIFERENCIA DELIBERADA CON NODE: las skills de la carpeta desde la que se lanza el instalador NO se
//! enlazan. Node las enlazaba todas, y así un repositorio ajeno dejaba instrucciones suyas en todos
//! los proyectos del usuario. Los enlaces que quedaron de entonces no se borran:
//! [`enlaces_a_proyectos`] los reconoce para que `engram verificar` los enseñe, y al desinstalar se
//! retiran los de las carpetas que esta instalación cableó ([`planificar_retirada`]).
//!
//! Nunca se pisa nada del usuario: un directorio o fichero REAL en el destino, o un enlace a algo
//! que no es de Engram, se avisa y no se toca. Un enlace se REAPUNTA solo si es de Engram
//! ([`reapuntable`]): hacia una 4.x o hacia otra instalación, o roto; de ese se retira el enlace,
//! nunca su contenido.
//!
//! Gate: la máquina usa Claude Code (existe `~/.claude`, válido también en setups multi-cliente).
//!
//! Puerta pública: [`decidir_enlace`], [`DecisionEnlace`], [`planificar_incrustadas`],
//! [`aplicar_incrustadas`], [`planificar_retirada`], [`planificar_retirada_incrustadas`],
//! [`aplicar_retirada`], [`enlaces_a_proyectos`], [`EnlaceAProyecto`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::enlace::{crear_enlace_de_carpeta, retirar_enlace};
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{norm_path, resolver};
use super::orden_en_path::orden;
use crate::compat_js::nombres_de_carpeta;
use crate::escritura_atomica;
use crate::lectura_acotada::{leer_acotado, TOPE_CONFIGURACION};
use crate::recursos;
use crate::rutas::{instalacion, Rutas};
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Qué hacer con el enlace global de un skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionEnlace {
    /// No hay nada en el destino: crear el enlace.
    Crear,
    /// Ya es un enlace al destino correcto: no tocar (idempotente).
    Mantener,
    /// Es un enlace de Engram que apunta a OTRO sitio, o uno roto: rehacerlo.
    Reenlazar,
    /// Hay un directorio o fichero REAL del usuario: no pisar, avisar.
    Conflicto,
    /// Es un enlace del usuario a algo que no es de Engram: no pisar, avisar.
    Ajeno,
}

/// Estado de lo que hay en la ruta del enlace.
pub struct EstadoDestino {
    /// ¿Existe algo (aunque sea un enlace roto)?
    pub existe: bool,
    /// ¿Es un enlace?
    pub es_enlace: bool,
    /// A dónde apunta, si es un enlace.
    pub objetivo_actual: Option<String>,
    /// ¿Existe aquello a lo que apunta? `false` en un enlace roto.
    pub objetivo_existe: bool,
    /// ¿Apunta a la carpeta de skills de una instalación o un clon de Engram, con el mismo nombre
    /// que el enlace?
    pub objetivo_de_engram: bool,
}

/// ¿Se puede reapuntar el enlace sin pisar nada del usuario? Sí si está roto (apunta a nada: no hay
/// contenido de nadie que perder) o si lleva a la skill de Engram de otra instalación. Que la carpeta
/// tenga un `SKILL.md` y el mismo nombre no basta: puede ser una skill suya.
fn reapuntable(estado: &EstadoDestino) -> bool {
    !estado.objetivo_existe || estado.objetivo_de_engram
}

/// Decisión PURA (sin entrada/salida) a partir del estado del destino y del objetivo deseado.
pub fn decidir_enlace(estado: &EstadoDestino, objetivo_deseado: &str) -> DecisionEnlace {
    if !estado.existe {
        return DecisionEnlace::Crear;
    }
    if !estado.es_enlace {
        return DecisionEnlace::Conflicto;
    }
    let actual = estado.objetivo_actual.as_deref().unwrap_or("");
    if norm_path(actual) == norm_path(objetivo_deseado) {
        DecisionEnlace::Mantener
    } else if reapuntable(estado) {
        DecisionEnlace::Reenlazar
    } else {
        DecisionEnlace::Ajeno
    }
}

/// ¿Es `carpeta` la raíz de un Engram: un clon o una 4.x (su `package.json`) o una instalación (su
/// marcador)?
fn es_raiz_de_engram(carpeta: &Path) -> bool {
    Rutas::desde_raiz(carpeta).es_repositorio() || instalacion::es_raiz(carpeta)
}

/// `X` si `destino` es `X/.claude/skills/<nombre>`, las skills propias de un proyecto.
fn proyecto_de_la_skill<'a>(destino: &'a Path, nombre: &str) -> Option<&'a Path> {
    let skills = carpeta_de(destino, nombre)?;
    carpeta_de(carpeta_de(skills, "skills")?, ".claude")
}

/// La carpeta que contiene `ruta`, si `ruta` se llama `nombre`.
fn carpeta_de<'a>(ruta: &'a Path, nombre: &str) -> Option<&'a Path> {
    let suyo = ruta.file_name()?.to_string_lossy();
    (norm_path(&suyo) == norm_path(nombre)).then(|| ruta.parent())?
}

/// ¿Lleva `destino` a la skill `nombre` de un Engram: `X/.claude/skills/<nombre>` (clon o 4.x) o
/// `X/skills/<nombre>` (instalación), con `X` raíz de Engram?
fn es_skill_de_engram(destino: &Path, nombre: &str) -> bool {
    let materializada = || carpeta_de(carpeta_de(destino, nombre)?, "skills");
    proyecto_de_la_skill(destino, nombre)
        .or_else(materializada)
        .is_some_and(es_raiz_de_engram)
}

/// Un enlace global a una skill que es de un proyecto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnlaceAProyecto {
    /// Nombre de la skill (el del enlace).
    pub nombre: String,
    /// Carpeta del proyecto al que lleva.
    pub proyecto: PathBuf,
}

/// Los enlaces de `<hogar>/.claude/skills` que llevan a la skill del mismo nombre de un proyecto
/// ajeno a Engram: la forma exacta que dejaban las versiones que enlazaban las skills de la carpeta
/// de trabajo. El usuario pudo hacer uno igual a mano, y por eso solo se enseñan.
pub fn enlaces_a_proyectos(hogar: &Path) -> Vec<EnlaceAProyecto> {
    let carpeta = hogar.join(".claude").join("skills");
    let hogar = norm_path(&hogar.to_string_lossy());
    nombres_de_carpeta(&carpeta)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|nombre| {
            let destino = destino_del_enlace(&carpeta.join(&nombre))?;
            let proyecto = proyecto_de_la_skill(&destino, &nombre)?;
            let ajeno =
                norm_path(&proyecto.to_string_lossy()) != hogar && !es_raiz_de_engram(proyecto);
            ajeno.then(|| EnlaceAProyecto {
                proyecto: proyecto.to_path_buf(),
                nombre,
            })
        })
        .collect()
}

/// A dónde lleva `enlace`, en absoluto; `None` si no es un enlace. Un destino relativo cuelga de la
/// carpeta del enlace, no del directorio de trabajo.
fn destino_del_enlace(enlace: &Path) -> Option<PathBuf> {
    let destino = std::fs::read_link(enlace).ok()?;
    Some(match enlace.parent() {
        Some(carpeta) => carpeta.join(destino),
        None => destino,
    })
}

/// Lo que hay ahora mismo en la ruta de un enlace.
fn estado_del_destino(enlace: &str) -> EstadoDestino {
    match std::fs::symlink_metadata(enlace) {
        Ok(m) => {
            let objetivo_actual = std::fs::read_link(enlace)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| Some(String::new()));
            let absoluto = destino_del_enlace(Path::new(enlace));
            let nombre = Path::new(enlace)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            EstadoDestino {
                existe: true,
                es_enlace: m.file_type().is_symlink(),
                objetivo_existe: absoluto.as_deref().is_some_and(Path::exists),
                objetivo_de_engram: absoluto
                    .as_deref()
                    .is_some_and(|a| es_skill_de_engram(a, &nombre)),
                objetivo_actual,
            }
        }
        Err(_) => EstadoDestino {
            existe: false,
            es_enlace: false,
            objetivo_actual: None,
            objetivo_existe: false,
            objetivo_de_engram: false,
        },
    }
}

/// Nombres de skills de una carpeta `.claude/skills`: subcarpetas REALES (un enlace no cuenta,
/// como el `isDirectory()` de Node sobre el listado) con un `SKILL.md`. Vacío si no se puede leer.
fn skills_de(carpeta: &str) -> Vec<String> {
    let dir = Path::new(carpeta);
    let Ok(nombres) = nombres_de_carpeta(dir) else {
        return Vec::new();
    };
    nombres
        .into_iter()
        .filter(|n| {
            std::fs::symlink_metadata(dir.join(n)).is_ok_and(|m| m.file_type().is_dir())
                && dir.join(n).join("SKILL.md").exists()
        })
        .collect()
}

/// Mecanismo de enlace de la plataforma, para la descripción del plan.
fn mecanismo(plataforma: Plataforma) -> &'static str {
    if plataforma == Plataforma::Windows {
        "junction"
    } else {
        "symlink"
    }
}

/// Carpeta donde se materializan las skills incrustadas, con la forma de rutas del entorno.
fn carpeta_incrustadas(entorno: &Entorno) -> String {
    let carpeta = Rutas::desde_raiz(&entorno.raiz).carpeta_de_skills();
    entorno.unir(&[&carpeta.to_string_lossy()])
}

/// Planifica el paso de las skills INCRUSTADAS: materializarlas en `<raíz>/skills` y enlazarlas en
/// `~/.claude/skills`, más un «revisar a mano» por cada enlace del usuario que no se toca.
///
/// Vacío si la máquina no usa Claude Code (sin `~/.claude`).
pub fn planificar_incrustadas(entorno: &Entorno) -> Vec<Accion> {
    let nombres: Vec<String> = recursos::skills_instalables()
        .into_iter()
        .map(|(nombre, _)| nombre.to_string())
        .collect();
    let origen = carpeta_incrustadas(entorno);
    let destino = entorno.unir(&[&entorno.home, ".claude", "skills"]);
    let usa_claude = Path::new(&entorno.unir(&[&entorno.home, ".claude"])).exists();
    if nombres.is_empty() || !usa_claude || norm_path(&origen) == norm_path(&destino) {
        return Vec::new();
    }
    let mut acciones = vec![Accion {
        titulo: "Skills de Engram (~/.claude/skills)".to_string(),
        descripcion: format!(
            "materializar {} skill(s) [{}] en {origen} y enlazarlas en ~/.claude/skills ({}; idempotente: solo se reescribe lo que cambió, y un enlace roto o hacia otra instalación de Engram se reapunta; lo tuyo no se toca)",
            nombres.len(),
            nombres.join(", "),
            mecanismo(entorno.plataforma)
        ),
        efecto: Efecto::SkillsIncrustadas {
            origen: origen.clone(),
            destino: destino.clone(),
            nombres: nombres.clone(),
        },
        ruta: destino.clone(),
        tipo: Tipo::Enlazar,
    }];
    let mut reapuntes: Vec<String> = Vec::new();
    for nombre in &nombres {
        let enlace = entorno.unir(&[&destino, nombre]);
        let objetivo = objetivo_de(entorno, &origen, nombre);
        let estado = estado_del_destino(&enlace);
        let decision = decidir_enlace(&estado, &objetivo);
        // Invariante: un enlace que se rehace nunca es silencioso: uno roto pudo ser del usuario, así
        // que el plan dice de dónde a dónde antes de tocarlo.
        if decision == DecisionEnlace::Reenlazar {
            reapuntes.push(format!(
                "«{nombre}» de {} a {objetivo}",
                estado.objetivo_actual.as_deref().unwrap_or("?")
            ));
        }
        if matches!(decision, DecisionEnlace::Conflicto | DecisionEnlace::Ajeno) {
            acciones.push(Accion::manual(
                "Skills de Engram (~/.claude/skills)",
                &enlace,
                &format!("«{nombre}» ya existe y no es un enlace a una skill de Engram (una carpeta tuya o un enlace a otra cosa): no se toca; si quieres la de Engram, quítala y repite {}", orden(entorno, "instalar --apply")),
            ));
        }
    }
    if !reapuntes.is_empty() {
        acciones[0]
            .descripcion
            .push_str(&format!("; se reapuntará: {}", reapuntes.join(", ")));
    }
    acciones
}

/// Ruta absoluta y normalizada de la skill `nombre` bajo `origen`: lo que debe señalar su enlace.
fn objetivo_de(entorno: &Entorno, origen: &str, nombre: &str) -> String {
    resolver(
        entorno.plataforma,
        &entorno.cwd,
        &entorno.unir(&[origen, nombre]),
    )
}

/// Escribe en `origen/<nombre>/SKILL.md` cada skill incrustada de `nombres`, SOLO si falta o su
/// contenido difiere (escritura atómica). Devuelve cuántas escribió: una segunda pasada devuelve 0
/// y no toca ni la fecha de los ficheros.
fn materializar(
    origen: &str,
    nombres: &[String],
    ejecutable: &str,
) -> Result<usize, ErrorInstalador> {
    let mut escritas = 0;
    for (nombre, crudo) in recursos::skills_instalables() {
        if !nombres.iter().any(|n| n == nombre) {
            continue;
        }
        // Las órdenes del asistente llaman al ejecutable por su ruta, que solo se sabe aquí: se
        // resuelve al escribir y no al compilar. Comparar y escribir el texto YA resuelto hace que
        // mover la instalación renueve la orden y que una segunda pasada no toque nada.
        let contenido = crudo.replace(recursos::MARCA_EJECUTABLE, ejecutable);
        let fichero = Path::new(origen).join(nombre).join("SKILL.md");
        if leer_acotado(&fichero, TOPE_CONFIGURACION).is_ok_and(|b| b == contenido.as_bytes()) {
            continue;
        }
        let ruta = fichero.to_string_lossy();
        if let Some(carpeta) = fichero.parent() {
            std::fs::create_dir_all(carpeta).map_err(|e| ErrorInstalador::io(&*ruta, e))?;
        }
        escritura_atomica::escribir(&fichero, contenido.as_bytes())
            .map_err(|e| ErrorInstalador::io(&*ruta, e))?;
        escritas += 1;
    }
    Ok(escritas)
}

/// Aplica el paso de las skills incrustadas: materializa `nombres` en `origen` y las enlaza en
/// `destino`.
///
/// # Errors
///
/// [`ErrorInstalador`] de E/S si no se puede escribir una skill, crear el destino, retirar un
/// enlace previo o crear el enlace.
pub fn aplicar_incrustadas(
    cx: &mut Contexto,
    origen: &str,
    destino: &str,
    nombres: &[String],
) -> Result<(), ErrorInstalador> {
    let escritas = materializar(origen, nombres, &cx.entorno.ejecutable_instalado())?;
    cx.consola.log(
        Nivel::Info,
        &format!("skills: {escritas} materializada(s) en {origen}."),
    );
    enlazar(cx, origen, nombres, destino)
}

/// Crea, reapunta o deja cada enlace de `nombres` (skills de `origen`) en `destino`, y cuenta lo
/// hecho.
fn enlazar(
    cx: &mut Contexto,
    origen: &str,
    nombres: &[String],
    destino: &str,
) -> Result<(), ErrorInstalador> {
    let (mut creados, mut reenlazados, mut mantenidos, mut conflictos) = (0, 0, 0, 0);
    std::fs::create_dir_all(destino).map_err(|e| ErrorInstalador::io(destino, e))?;
    for nombre in nombres {
        let objetivo = objetivo_de(cx.entorno, origen, nombre);
        let enlace = cx.entorno.unir(&[destino, nombre]);
        let estado = estado_del_destino(&enlace);
        match decidir_enlace(&estado, &objetivo) {
            DecisionEnlace::Mantener => mantenidos += 1,
            DecisionEnlace::Conflicto => {
                conflictos += 1;
                cx.consola.log(
                    Nivel::Aviso,
                    &format!("skill \"{nombre}\": hay un directorio REAL en {enlace} (no es enlace) → no se toca."),
                );
            }
            DecisionEnlace::Ajeno => {
                conflictos += 1;
                cx.consola.log(
                    Nivel::Aviso,
                    &format!(
                        "skill \"{nombre}\": {enlace} es un enlace tuyo a {} (no es una skill de Engram) → no se toca.",
                        estado.objetivo_actual.as_deref().unwrap_or("?")
                    ),
                );
            }
            decision => {
                if decision == DecisionEnlace::Reenlazar {
                    // Es un enlace (no un directorio real): se retira SOLO el enlace.
                    // Si no se retira, `crear_enlace_de_carpeta` falla después con un error
                    // confuso («ya existe»); propagar la causa real (M8b-17).
                    retirar_enlace(&enlace).map_err(|e| ErrorInstalador::io(&enlace, e))?;
                }
                crear_enlace_de_carpeta(&objetivo, &enlace)
                    .map_err(|e| ErrorInstalador::io(&enlace, e))?;
                if decision == DecisionEnlace::Reenlazar {
                    reenlazados += 1;
                    // Nunca en silencio: un enlace roto pudo ser del usuario (ver el plan).
                    cx.consola.log(
                        Nivel::Aviso,
                        &format!(
                            "skill \"{nombre}\": enlace {enlace} reapuntado de {} a {objetivo}.",
                            estado.objetivo_actual.as_deref().unwrap_or("?")
                        ),
                    );
                } else {
                    creados += 1;
                }
            }
        }
    }
    cx.consola.log(
        Nivel::Info,
        &format!(
            "skills: {creados} creados · {reenlazados} re-enlazados · {mantenidos} ya OK · {conflictos} en conflicto."
        ),
    );
    Ok(())
}

/// Los enlaces de `destino` que creó el instalador: uno por skill de `origen`, que apunta
/// exactamente a ese skill (la misma decisión [`DecisionEnlace::Mantener`] que usa al enlazar).
/// Un enlace con ese nombre que apunta a otro sitio, o un directorio real, es del usuario y no
/// entra. Devuelve (ruta del enlace, nombre).
fn enlaces_propios(entorno: &Entorno, origen: &str, destino: &str) -> Vec<(String, String)> {
    skills_de(origen)
        .into_iter()
        .filter_map(|nombre| {
            let objetivo = objetivo_de(entorno, origen, &nombre);
            let enlace = entorno.unir(&[destino, &nombre]);
            (decidir_enlace(&estado_del_destino(&enlace), &objetivo) == DecisionEnlace::Mantener)
                .then_some((enlace, nombre))
        })
        .collect()
}

/// Planifica la retirada de los enlaces de `destino` que apuntan a las skills de `origen` (`a_que`
/// lo dice en la descripción); `None` si no hay ninguno nuestro.
fn planificar_retirada_de(entorno: &Entorno, origen: String, a_que: &str) -> Option<Accion> {
    let destino = entorno.unir(&[&entorno.home, ".claude", "skills"]);
    let propios = enlaces_propios(entorno, &origen, &destino);
    if propios.is_empty() {
        return None;
    }
    let nombres: Vec<&str> = propios.iter().map(|(_, n)| n.as_str()).collect();
    Some(Accion {
        titulo: "Skills globales (~/.claude/skills)".to_string(),
        descripcion: format!(
            "retirar {} enlace(s) [{}] que apuntan a {a_que}; solo el enlace, nunca el skill ni nada tuyo",
            nombres.len(),
            nombres.join(", ")
        ),
        efecto: Efecto::RetirarSkills {
            origen,
            destino: destino.clone(),
        },
        ruta: destino,
        tipo: Tipo::Retirar,
    })
}

/// Planifica la retirada de los enlaces a las skills de `workspace` que dejaron las versiones que las
/// enlazaban; `None` si no hay ninguno.
pub fn planificar_retirada(entorno: &Entorno, workspace: &str) -> Option<Accion> {
    planificar_retirada_de(
        entorno,
        entorno.unir(&[workspace, ".claude", "skills"]),
        "los skills del workspace",
    )
}

/// Planifica la retirada de los enlaces a las skills incrustadas (inverso de
/// [`planificar_incrustadas`]); `None` si no hay ninguno nuestro. La carpeta materializada se
/// borra con el motor (`ejecutable::restos_del_motor`), después de retirar estos enlaces.
pub fn planificar_retirada_incrustadas(entorno: &Entorno) -> Option<Accion> {
    planificar_retirada_de(
        entorno,
        carpeta_incrustadas(entorno),
        "las skills incluidas en la instalación",
    )
}

/// Aplica la retirada: quita cada enlace propio (el enlace, no su destino).
///
/// # Errors
///
/// [`ErrorInstalador`] de E/S si no se puede retirar algún enlace.
pub fn aplicar_retirada(
    cx: &mut Contexto,
    origen: &str,
    destino: &str,
) -> Result<(), ErrorInstalador> {
    let mut retirados = 0;
    for (enlace, _) in enlaces_propios(cx.entorno, origen, destino) {
        retirar_enlace(&enlace).map_err(|e| ErrorInstalador::io(&enlace, e))?;
        retirados += 1;
    }
    cx.consola.log(
        Nivel::Info,
        &format!("skills: {retirados} enlace(s) retirados."),
    );
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn estado(existe: bool, enlace: bool, objetivo: Option<&str>) -> EstadoDestino {
        EstadoDestino {
            existe,
            es_enlace: enlace,
            objetivo_actual: objetivo.map(str::to_string),
            objetivo_existe: enlace && objetivo.is_some(),
            objetivo_de_engram: false,
        }
    }

    #[test]
    fn decision_vector_12_5() {
        let d = "C:\\repo\\.claude\\skills\\a";
        assert_eq!(
            decidir_enlace(&estado(false, false, None), d),
            DecisionEnlace::Crear
        );
        assert_eq!(
            decidir_enlace(&estado(true, true, Some(d)), d),
            DecisionEnlace::Mantener
        );
        assert_eq!(
            decidir_enlace(&estado(true, true, Some("c:/REPO/.claude/skills/a/")), d),
            DecisionEnlace::Mantener
        );
        assert_eq!(
            decidir_enlace(
                &estado(true, true, Some("\\\\?\\C:\\repo\\.claude\\skills\\a")),
                d
            ),
            DecisionEnlace::Mantener
        );
        assert_eq!(
            decidir_enlace(&estado(true, true, Some("C:\\otro\\a")), d),
            DecisionEnlace::Ajeno
        );
        assert_eq!(
            decidir_enlace(&estado(true, false, None), d),
            DecisionEnlace::Conflicto
        );
    }

    /// Un enlace a otro sitio solo se rehace si está roto o es de Engram; lo demás es del usuario.
    #[test]
    fn solo_se_reapunta_lo_roto_o_lo_de_engram() {
        let enlace = |existe: bool, de_engram: bool| EstadoDestino {
            existe: true,
            es_enlace: true,
            objetivo_actual: Some("/n/.claude/skills/a".to_string()),
            objetivo_existe: existe,
            objetivo_de_engram: de_engram,
        };
        for (existe, de_engram, esperado) in [
            (true, true, DecisionEnlace::Reenlazar),
            (false, false, DecisionEnlace::Reenlazar),
            (true, false, DecisionEnlace::Ajeno),
        ] {
            assert_eq!(
                decidir_enlace(&enlace(existe, de_engram), "/opt/engram/skills/a"),
                esperado
            );
        }
    }
}
