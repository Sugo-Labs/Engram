//! Lo que el asistente hizo en un turno, según las herramientas que usó en el transcript: si cambió
//! algo, qué commits guardó y qué pendientes tocó ya él mismo. Lo rellena el recorrido de
//! [`super::turno`], que es el dueño de qué es un turno.
//!
//! Puerta pública: [`Obra`].

use super::coste::es_herramienta_de_engram;
use super::orden_git::{mensaje_de_commit, mensaje_guardado, CONSOLAS};
use super::turno::bloques_de_texto;
use crate::almacen::IdMemoria;
use crate::json::Valor;

/// Herramientas que no cambian nada fuera de la conversación. Lo que no está aquí cuenta como haber
/// hecho algo: también lanzar un subagente, porque el trabajo pudo hacerlo él.
const DE_SOLO_LECTURA: [&str; 13] = [
    "Read",
    "Grep",
    "Glob",
    "LS",
    "NotebookRead",
    "WebFetch",
    "WebSearch",
    "ToolSearch",
    "TodoWrite",
    "TaskOutput",
    "BashOutput",
    "AskUserQuestion",
    "ExitPlanMode",
];
const PENDING: &str = "mcp__engram__pending";

/// Un commit que aún puede resultar fallido: lo dice el resultado de su herramienta.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Commit {
    uso: String,
    mensaje: String,
}

/// Lo hecho en un turno.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Obra {
    /// Usó alguna herramienta que no es de solo lectura.
    pub hizo_algo: bool,
    /// Pendientes que cambió o cerró con `pending`.
    pub pendientes_tocados: Vec<IdMemoria>,
    commits: Vec<Commit>,
}

fn texto<'a>(v: &'a Valor, campo: &str) -> Option<&'a str> {
    v.campo(campo).and_then(Valor::como_texto)
}

impl Obra {
    /// Mensajes de los commits que no consta que fallaran, en su orden y sin los que no se conocen.
    pub fn commits(&self) -> Vec<String> {
        self.commits
            .iter()
            .filter(|c| !c.mensaje.is_empty())
            .map(|c| c.mensaje.clone())
            .collect()
    }

    /// Anota un bloque `tool_use` del asistente.
    pub(super) fn anotar_uso(&mut self, bloque: &Valor) {
        let Some(nombre) = texto(bloque, "name") else {
            return;
        };
        let entrada = bloque.campo("input");
        if nombre == PENDING {
            let id = entrada
                .and_then(|e| e.campo("id"))
                .and_then(Valor::como_numero)
                .and_then(|n| IdMemoria::desde_js(n).ok());
            self.pendientes_tocados.extend(id);
        }
        // Las herramientas de Engram son memoria, no el trabajo del turno.
        if DE_SOLO_LECTURA.contains(&nombre) || es_herramienta_de_engram(nombre) {
            return;
        }
        self.hizo_algo = true;
        if !CONSOLAS.contains(&nombre) {
            return;
        }
        let mensaje = entrada
            .and_then(|e| texto(e, "command"))
            .and_then(mensaje_de_commit);
        if let Some(mensaje) = mensaje {
            self.commits.push(Commit {
                uso: texto(bloque, "id").unwrap_or_default().to_string(),
                mensaje,
            });
        }
    }

    /// Anota los bloques `tool_result` de una línea: un commit que falló no se guardó.
    pub(super) fn anotar_resultados(&mut self, contenido: Option<&Valor>) {
        if self.commits.is_empty() {
            return;
        }
        for bloque in contenido.and_then(Valor::como_lista).unwrap_or_default() {
            let Some(uso) = texto(bloque, "tool_use_id") else {
                continue;
            };
            let Some(i) = self.commits.iter().position(|c| c.uso == uso) else {
                continue;
            };
            let Commit { uso, mensaje } = self.commits.remove(i);
            if bloque.campo("is_error") == Some(&Valor::Booleano(true)) {
                continue;
            }
            let salida = bloques_de_texto(bloque.campo("content")).join("\n");
            if let Some(mensaje) = mensaje_guardado(mensaje, &salida) {
                self.commits.insert(i, Commit { uso, mensaje });
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::id::idm;
    use crate::json::leer;

    fn uso(nombre: &str, entrada: &str) -> Valor {
        leer(&format!(
            r#"{{"type":"tool_use","id":"u1","name":"{nombre}","input":{entrada}}}"#
        ))
        .unwrap()
    }

    fn tras(usos: &[Valor]) -> Obra {
        let mut o = Obra::default();
        for u in usos {
            o.anotar_uso(u);
        }
        o
    }

    #[test]
    fn leer_no_es_hacer_y_encargar_si() {
        for nombre in [
            "Read",
            "Grep",
            "mcp__engram__recall",
            "mcp__engram__pending",
            "mcp__miura-recall__recall",
        ] {
            assert!(!tras(&[uso(nombre, "{}")]).hizo_algo, "{nombre}");
        }
        for nombre in ["Edit", "Bash", "Agent", "Task", "mcp__otro__escribir"] {
            assert!(tras(&[uso(nombre, "{}")]).hizo_algo, "{nombre}");
        }
    }

    #[test]
    fn se_apuntan_los_pendientes_que_ya_toco() {
        let o = tras(&[
            uso(PENDING, r#"{"op":"done","id":7,"proof":"x"}"#),
            uso(PENDING, r#"{"op":"list"}"#),
        ]);
        assert_eq!(o.pendientes_tocados, [idm(7)]);
    }

    #[test]
    fn un_commit_cuenta_salvo_que_fallara() {
        let commit = uso("Bash", r#"{"command":"git commit -m \"Uno\""}"#);
        let mut o = tras(std::slice::from_ref(&commit));
        assert_eq!(o.commits(), ["Uno"]);
        let bien =
            r#"[{"type":"tool_result","tool_use_id":"u1","content":"[master 1234567] Uno"}]"#;
        o.anotar_resultados(leer(bien).ok().as_ref());
        assert_eq!(o.commits(), ["Uno"]);
        let mal = r#"[{"type":"tool_result","tool_use_id":"u1","is_error":true,"content":"x"}]"#;
        o.anotar_resultados(leer(mal).ok().as_ref());
        assert!(o.commits().is_empty());
        assert!(o.hizo_algo);
    }

    #[test]
    fn el_mensaje_que_no_esta_en_la_orden_sale_de_lo_que_imprime_git() {
        let mut o = tras(&[uso("Bash", r#"{"command":"git commit -F m.txt"}"#)]);
        assert!(o.commits().is_empty());
        let bien =
            r#"[{"type":"tool_result","tool_use_id":"u1","content":"[master 1234567] Uno"}]"#;
        o.anotar_resultados(leer(bien).ok().as_ref());
        assert_eq!(o.commits(), ["Uno"]);
    }

    #[test]
    fn la_salida_puede_venir_en_bloques_y_desmentir_el_commit() {
        let resultado = |texto: &str| {
            leer(&format!(
                r#"[{{"type":"tool_result","tool_use_id":"u1","content":[{{"type":"text","text":"aviso"}},{{"type":"text","text":"{texto}"}}]}}]"#
            ))
            .ok()
        };
        let mut o = tras(&[uso("Bash", r#"{"command":"git commit -F m.txt"}"#)]);
        o.anotar_resultados(resultado("[master 1234567] Uno").as_ref());
        assert_eq!(o.commits(), ["Uno"]);
        let orden = r#"{"command":"git commit -m 'Uno'; git status"}"#;
        let mut o = tras(&[uso("PowerShell", orden)]);
        o.anotar_resultados(resultado("no changes added to commit").as_ref());
        assert!(o.commits().is_empty());
    }
}
