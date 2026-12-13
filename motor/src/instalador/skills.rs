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
//! Puerta pública: [`planificar`], [`aplicar`], [`decidir_enlace`], [`DecisionEnlace`],
//! [`planificar_retirada`], [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::enlace::{crear_enlace_de_carpeta, retirar_enlace};
use super::entorno::Entorno;
use super::error::ErrorInstalador;
use super::estilo_ruta::{norm_path, resolver};
use crate::compat_js::nombres_de_carpeta;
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
}

/// Estado de lo que hay en la ruta del enlace.
pub struct EstadoDestino {
    /// ¿Existe algo (aunque sea un enlace roto)?
    pub existe: bool,
    /// ¿Es un enlace?
    pub es_enlace: bool,
    /// A dónde apunta, si es un enlace.
    pub objetivo_actual: Option<String>,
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
        Ok(m) => EstadoDestino {
            existe: true,
            es_enlace: m.file_type().is_symlink(),
            objetivo_actual: std::fs::read_link(enlace)
                .ok()
                .map(|p| p.to_string_lossy().into_owned())
                .or_else(|| Some(String::new())),
        },
        Err(_) => EstadoDestino {
            existe: false,
            es_enlace: false,
            objetivo_actual: None,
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

/// Planifica la acción; `None` si no procede (ver el gate en la cabecera del módulo).
pub fn planificar(entorno: &Entorno, workspace: &str) -> Option<Accion> {
    let origen = entorno.unir(&[workspace, ".claude", "skills"]);
    let destino = entorno.unir(&[&entorno.home, ".claude", "skills"]);
    let nombres = skills_de(&origen);
    let usa_claude = Path::new(&entorno.unir(&[&entorno.home, ".claude"])).exists();
    if nombres.is_empty() || !usa_claude || norm_path(&origen) == norm_path(&destino) {
        return None;
    }
    let mecanismo = if entorno.plataforma == Plataforma::Windows {
        "junction"
    } else {
        "symlink"
    };
    Some(Accion {
        titulo: "Skills globales (~/.claude/skills)".to_string(),
        descripcion: format!(
            "enlazar {} skill(s) [{}] para usarlos desde CUALQUIER workspace ({mecanismo}; idempotente)",
            nombres.len(),
            nombres.join(", ")
        ),
        efecto: Efecto::Skills {
            origen,
            destino: destino.clone(),
        },
        ruta: destino,
        tipo: Tipo::Enlazar,
    })
}

/// Aplica el enlazado y cuenta lo hecho.
///
/// # Errors
///
/// [`ErrorInstalador`] de E/S si no se puede crear el destino, retirar un enlace previo o crear el
/// enlace.
pub fn aplicar(cx: &mut Contexto, origen: &str, destino: &str) -> Result<(), ErrorInstalador> {
    let (mut creados, mut reenlazados, mut mantenidos, mut conflictos) = (0, 0, 0, 0);
    std::fs::create_dir_all(destino).map_err(|e| ErrorInstalador::io(destino, e))?;
    for nombre in skills_de(origen) {
        let objetivo = resolver(
            cx.entorno.plataforma,
            &cx.entorno.cwd,
            &cx.entorno.unir(&[origen, &nombre]),
        );
        let enlace = cx.entorno.unir(&[destino, &nombre]);
        match decidir_enlace(&estado_del_destino(&enlace), &objetivo) {
            DecisionEnlace::Mantener => mantenidos += 1,
            DecisionEnlace::Conflicto => {
                conflictos += 1;
                cx.consola.log(
                    Nivel::Aviso,
                    &format!("skill \"{nombre}\": hay un directorio REAL en {enlace} (no es enlace) → no se toca."),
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

/// Los enlaces de `destino` que creó el instalador: uno por skill del workspace `origen`, que
/// apunta exactamente a ese skill (la misma decisión [`DecisionEnlace::Mantener`] que usa al
/// enlazar). Un enlace con ese nombre que apunta a otro sitio, o un directorio real, es del
/// usuario y no entra. Devuelve (ruta del enlace, nombre).
fn enlaces_propios(entorno: &Entorno, origen: &str, destino: &str) -> Vec<(String, String)> {
    skills_de(origen)
        .into_iter()
        .filter_map(|nombre| {
            let objetivo = resolver(
                entorno.plataforma,
                &entorno.cwd,
                &entorno.unir(&[origen, &nombre]),
            );
            let enlace = entorno.unir(&[destino, &nombre]);
            (decidir_enlace(&estado_del_destino(&enlace), &objetivo) == DecisionEnlace::Mantener)
                .then_some((enlace, nombre))
        })
        .collect()
}

/// Planifica la retirada de los enlaces globales de skills (inverso de [`planificar`]); `None` si
/// no hay ninguno nuestro.
pub fn planificar_retirada(entorno: &Entorno, workspace: &str) -> Option<Accion> {
    let origen = entorno.unir(&[workspace, ".claude", "skills"]);
    let destino = entorno.unir(&[&entorno.home, ".claude", "skills"]);
    let propios = enlaces_propios(entorno, &origen, &destino);
    if propios.is_empty() {
        return None;
    }
    let nombres: Vec<&str> = propios.iter().map(|(_, n)| n.as_str()).collect();
    Some(Accion {
        titulo: "Skills globales (~/.claude/skills)".to_string(),
        descripcion: format!(
            "retirar {} enlace(s) [{}] que apuntan a los skills del workspace; solo el enlace, nunca el skill ni nada tuyo",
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
}
