//! Enlace global de skills (`~/.claude/skills`).
//!
//! Un skill en `<workspace>/.claude/skills/` es de ámbito PROYECTO: Claude Code solo lo carga
//! cuando el workspace activo es ese proyecto. El servidor MCP de Engram va a nivel USUARIO
//! (transversal), así que desde otra carpeta se tienen las herramientas pero no el skill que las
//! orquesta. Se enlaza cada skill en `~/.claude/skills/`: un ENLACE y no una copia, de modo que un
//! cambio del skill se refleja solo, sin deriva.
//!
//! Gate: la máquina usa Claude Code (existe `~/.claude`, válido también en setups
//! multi-cliente) y el workspace tiene skills (subcarpetas con `SKILL.md`); nunca si el workspace
//! YA es `~/.claude` (no enlazarse a sí mismo). Los skills son los del WORKSPACE donde se ejecuta
//! el instalador, no los del repositorio (rareza R-4 de Node conservada: desde otro proyecto se
//! enlazarían los skills de ese proyecto).
//!
//! Nunca se pisa nada del usuario: un directorio o fichero REAL en el destino es un conflicto que
//! se avisa y no se toca; solo se rehace un enlace que apunta a otro sitio (rancio tras mover el
//! repositorio), y de ese solo se retira el enlace, nunca su contenido.
//!
//! Las skills INCRUSTADAS en el ejecutable ([`crate::recursos::skills`]) y las órdenes del
//! asistente como `/engram-panel` ([`crate::recursos::ordenes`]) comparten formato (una carpeta con
//! `SKILL.md`, que Claude Code expone también como `/<nombre>`), y por eso la orden hereda sin
//! código nuevo el registro, la idempotencia y la retirada de solo lo propio. Tienen su propio paso
//! ([`planificar_incrustadas`]): el instalador las materializa en `<raíz>/skills/<nombre>/SKILL.md`
//! (solo si el contenido cambió, así `instalar --apply` las renueva al actualizar el ejecutable) y
//! enlaza `~/.claude/skills/<nombre>` ahí. Causa raíz: quien venía de la 4.x tenía ese enlace
//! apuntando a la carpeta de Node, y la 5 no tenía carpeta de skills a la que reapuntarlo (las
//! sirve como prompt MCP desde memoria), de modo que el enlace quedaba sobre una skill vieja o roto
//! al borrar la 4.x. Aquí un enlace se REAPUNTA solo si es de una skill nuestra ([`reapuntable`]):
//! la de la 4.x o uno roto; un enlace del usuario a otra cosa se enseña como «revisar a mano».
//!
//! Puerta pública: [`planificar`], [`aplicar`], [`decidir_enlace`], [`DecisionEnlace`],
//! [`planificar_incrustadas`], [`aplicar_incrustadas`], [`planificar_retirada`],
//! [`planificar_retirada_incrustadas`], [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::enlace::{crear_enlace_de_carpeta, retirar_enlace};
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{nombre_base, norm_path, resolver};
use crate::compat_js::nombres_de_carpeta;
use crate::escritura_atomica;
use crate::lectura_acotada::{leer_acotado, TOPE_CONFIGURACION};
use crate::recursos;
use crate::rutas::Rutas;
use crate::tuberia::Plataforma;
use std::path::Path;

/// Qué hacer con el enlace global de un skill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecisionEnlace {
    /// No hay nada en el destino: crear el enlace.
    Crear,
    /// Ya es un enlace al destino correcto: no tocar (idempotente).
    Mantener,
    /// Es un enlace que apunta a OTRO sitio: rehacerlo.
    Reenlazar,
    /// Hay un directorio o fichero REAL del usuario: no pisar, avisar.
    Conflicto,
    /// Es un enlace del usuario a algo que no es una skill nuestra (solo en las skills
    /// incrustadas, que son las que se reapuntan con criterio): no pisar, avisar.
    Ajeno,
}

/// Quién fija qué enlaces se pueden rehacer: las skills del workspace rehacen cualquier enlace que
/// apunte a otro sitio (rareza R-4 de Node conservada); las incrustadas, solo los suyos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Regla {
    /// Skills de `<workspace>/.claude/skills`.
    Workspace,
    /// Skills incrustadas en el ejecutable, materializadas en `<raíz>/skills`.
    Incrustada,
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
    /// ¿Lleva aquello a lo que apunta un `SKILL.md` (es una carpeta de skill)?
    pub objetivo_es_skill: bool,
}

/// ¿Es el enlace de una skill NUESTRA, o sea, se puede reapuntar sin pisar nada del usuario? Sí si
/// está roto (apunta a nada: no hay contenido de nadie que perder) o si apunta a una carpeta de skill
/// que se llama igual que la nuestra (la de la 4.x o la de otra instalación). Un enlace a otra cosa
/// (otro nombre, una carpeta sin `SKILL.md`) es del usuario.
fn reapuntable(estado: &EstadoDestino, plataforma: Plataforma, nombre: &str) -> bool {
    if !estado.objetivo_existe {
        return true;
    }
    let actual = estado.objetivo_actual.as_deref().unwrap_or("");
    estado.objetivo_es_skill && norm_path(&nombre_base(plataforma, actual)) == norm_path(nombre)
}

/// Decisión de [`decidir_enlace`] afinada por la [`Regla`]: con la incrustada, un enlace a otro
/// sitio solo se rehace si es nuestro ([`reapuntable`]).
fn decidir(
    regla: Regla,
    estado: &EstadoDestino,
    objetivo_deseado: &str,
    plataforma: Plataforma,
    nombre: &str,
) -> DecisionEnlace {
    match decidir_enlace(estado, objetivo_deseado) {
        DecisionEnlace::Reenlazar
            if regla == Regla::Incrustada && !reapuntable(estado, plataforma, nombre) =>
        {
            DecisionEnlace::Ajeno
        }
        otra => otra,
    }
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
    } else {
        DecisionEnlace::Reenlazar
    }
}

/// Lo que hay ahora mismo en la ruta de un enlace.
fn estado_del_destino(enlace: &str) -> EstadoDestino {
    match std::fs::symlink_metadata(enlace) {
        Ok(m) => {
            let objetivo_actual = std::fs::read_link(enlace)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| Some(String::new()));
            // Un destino relativo cuelga de la carpeta del enlace, no del directorio de trabajo.
            let absoluto = objetivo_actual
                .as_deref()
                .filter(|o| !o.is_empty())
                .map(|o| match Path::new(enlace).parent() {
                    Some(carpeta) => carpeta.join(o),
                    None => Path::new(o).to_path_buf(),
                });
            EstadoDestino {
                existe: true,
                es_enlace: m.file_type().is_symlink(),
                objetivo_existe: absoluto.as_deref().is_some_and(Path::exists),
                objetivo_es_skill: absoluto
                    .as_deref()
                    .is_some_and(|a| a.join("SKILL.md").is_file()),
                objetivo_actual,
            }
        }
        Err(_) => EstadoDestino {
            existe: false,
            es_enlace: false,
            objetivo_actual: None,
            objetivo_existe: false,
            objetivo_es_skill: false,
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

/// Planifica la acción; `None` si no procede (ver el gate en la cabecera del módulo).
pub fn planificar(entorno: &Entorno, workspace: &str) -> Option<Accion> {
    let origen = entorno.unir(&[workspace, ".claude", "skills"]);
    let destino = entorno.unir(&[&entorno.home, ".claude", "skills"]);
    let nombres = skills_de(&origen);
    let usa_claude = Path::new(&entorno.unir(&[&entorno.home, ".claude"])).exists();
    if nombres.is_empty() || !usa_claude || norm_path(&origen) == norm_path(&destino) {
        return None;
    }
    Some(Accion {
        titulo: "Skills globales (~/.claude/skills)".to_string(),
        descripcion: format!(
            "enlazar {} skill(s) [{}] para usarlos desde CUALQUIER workspace ({}; idempotente)",
            nombres.len(),
            nombres.join(", "),
            mecanismo(entorno.plataforma)
        ),
        efecto: Efecto::Skills {
            origen,
            destino: destino.clone(),
        },
        ruta: destino,
        tipo: Tipo::Enlazar,
    })
}

/// Carpeta donde se materializan las skills incrustadas, con la forma de rutas del entorno.
fn carpeta_incrustadas(entorno: &Entorno) -> String {
    let carpeta = Rutas::desde_raiz(&entorno.raiz).carpeta_de_skills();
    entorno.unir(&[&carpeta.to_string_lossy()])
}

/// Planifica el paso de las skills INCRUSTADAS: materializarlas en `<raíz>/skills` y enlazarlas en
/// `~/.claude/skills`, más un «revisar a mano» por cada enlace del usuario que no se toca.
///
/// Vacío si no procede: la máquina no usa Claude Code (sin `~/.claude`), la raíz es un clon de
/// desarrollo (ahí las skills ya son las del repositorio y materializar ensuciaría su árbol) o el
/// workspace aporta todas (las del workspace mandan en su nombre, para que los dos pasos no se
/// disputen el mismo enlace en cada pasada).
pub fn planificar_incrustadas(entorno: &Entorno, workspace: &str) -> Vec<Accion> {
    if Rutas::desde_raiz(&entorno.raiz).es_repositorio() {
        return Vec::new();
    }
    let del_workspace = skills_de(&entorno.unir(&[workspace, ".claude", "skills"]));
    let nombres: Vec<String> = recursos::skills_instalables()
        .into_iter()
        .map(|(nombre, _)| nombre.to_string())
        .filter(|n| !del_workspace.contains(n))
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
            "materializar {} skill(s) [{}] en {origen} y enlazarlas en ~/.claude/skills ({}; idempotente: solo se reescribe lo que cambió, y un enlace roto o hacia la 4.x se reapunta; lo tuyo no se toca)",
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
        let decision = decidir(
            Regla::Incrustada,
            &estado,
            &objetivo,
            entorno.plataforma,
            nombre,
        );
        // Invariante: un enlace que se rehace nunca es silencioso. Un enlace del usuario a otra
        // carpeta suya con `SKILL.md` y el mismo nombre se reconoce como reapuntable (es
        // indistinguible del de la 4.x), así que el plan dice de dónde a dónde antes de tocarlo.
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
                &format!("«{nombre}» ya existe y no es un enlace a una skill de Engram (una carpeta tuya o un enlace a otra cosa): no se toca; si quieres la de Engram, quítala y repite engram instalar --apply"),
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

/// Aplica el enlazado de las skills del workspace y cuenta lo hecho.
///
/// # Errors
///
/// [`ErrorInstalador`] de E/S si no se puede crear el destino, retirar un enlace previo o crear el
/// enlace.
pub fn aplicar(cx: &mut Contexto, origen: &str, destino: &str) -> Result<(), ErrorInstalador> {
    enlazar(cx, origen, &skills_de(origen), destino, Regla::Workspace)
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
    enlazar(cx, origen, nombres, destino, Regla::Incrustada)
}

/// Crea, reapunta o deja cada enlace de `nombres` (skills de `origen`) en `destino`, según la
/// [`Regla`], y cuenta lo hecho. Único dueño del bucle: las dos familias de skills difieren solo en
/// qué enlaces se pueden rehacer.
fn enlazar(
    cx: &mut Contexto,
    origen: &str,
    nombres: &[String],
    destino: &str,
    regla: Regla,
) -> Result<(), ErrorInstalador> {
    let (mut creados, mut reenlazados, mut mantenidos, mut conflictos) = (0, 0, 0, 0);
    std::fs::create_dir_all(destino).map_err(|e| ErrorInstalador::io(destino, e))?;
    for nombre in nombres {
        let objetivo = objetivo_de(cx.entorno, origen, nombre);
        let enlace = cx.entorno.unir(&[destino, nombre]);
        let estado = estado_del_destino(&enlace);
        match decidir(regla, &estado, &objetivo, cx.entorno.plataforma, nombre) {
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
                    // Nunca en silencio: puede ser un enlace del usuario (ver el plan). Solo en las
                    // incrustadas: el reenlazado del workspace es el de Node (R-4) y su salida
                    // está fijada por los vectores del instalador.
                    if regla == Regla::Incrustada {
                        cx.consola.log(
                            Nivel::Aviso,
                            &format!(
                                "skill \"{nombre}\": enlace {enlace} reapuntado de {} a {objetivo}.",
                                estado.objetivo_actual.as_deref().unwrap_or("?")
                            ),
                        );
                    }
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

/// Planifica la retirada de los enlaces globales de skills (inverso de [`planificar`]); `None` si
/// no hay ninguno nuestro.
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
            objetivo_es_skill: false,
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
            DecisionEnlace::Reenlazar
        );
        assert_eq!(
            decidir_enlace(&estado(true, false, None), d),
            DecisionEnlace::Conflicto
        );
    }

    /// Un enlace a otro sitio: las skills del workspace lo rehacen siempre (R-4), las incrustadas
    /// solo si es roto o es una skill de ese nombre; lo demás es del usuario.
    #[test]
    fn la_regla_incrustada_solo_reapunta_lo_nuestro() {
        let p = Plataforma::Posix;
        let nuestro = "/opt/engram/skills/a";
        let enlace = |objetivo: &str, existe: bool, es_skill: bool| EstadoDestino {
            existe: true,
            es_enlace: true,
            objetivo_actual: Some(objetivo.to_string()),
            objetivo_existe: existe,
            objetivo_es_skill: es_skill,
        };
        let vieja = enlace("/n/.claude/skills/a", true, true);
        let rota = enlace("/n/.claude/skills/a", false, false);
        let ajena = enlace("/mis/otra", true, true);
        let sin_skill = enlace("/mis/a", true, false);
        for (e, esperado) in [
            (&vieja, DecisionEnlace::Reenlazar),
            (&rota, DecisionEnlace::Reenlazar),
            (&ajena, DecisionEnlace::Ajeno),
            (&sin_skill, DecisionEnlace::Ajeno),
        ] {
            assert_eq!(decidir(Regla::Incrustada, e, nuestro, p, "a"), esperado);
            assert_eq!(
                decidir(Regla::Workspace, e, nuestro, p, "a"),
                DecisionEnlace::Reenlazar
            );
        }
    }
}
