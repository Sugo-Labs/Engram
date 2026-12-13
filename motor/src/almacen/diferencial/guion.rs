//! Formato del GUION de operaciones, el mismo en los dos lados (Node lo ejecuta en
//! `comun_guion.mjs`, Rust en [`super::jugador`]):
//!
//! ```json
//! { "nombre": "memorias", "descripcion": "...",
//!   "pasos": [ { "op": "alta", "reloj": 1780000100000, "args": { "trigger": "...", "vector": {"vs": [7, 1024]} } } ] }
//! ```
//!
//! - `op`: nombre de la operación del vocabulario (`operaciones_node.mjs` tiene su `doc`).
//! - `reloj`: milisegundos que vale `Date.now()` en Node y el reloj del almacén en Rust mientras
//!   dura el paso. Causa raíz de que sea explícito: casi todo lo que el almacén escribe lleva marca
//!   de tiempo, y sin reloj fijo en los dos lados ninguna huella coincidiría. El generador lo
//!   escribe siempre; si falta (un guion escrito a mano), vale el del paso anterior más
//!   [`SALTO_DE_RELOJ`] y el primero parte de [`RELOJ_INICIAL`].
//! - `args`: objeto libre de la operación. `{"vs": [semilla, dim]}` es un vector (un vector real
//!   son 4 KiB y los ficheros guardan semillas); Rust lo resuelve con
//!   [`super::operaciones::vector_de_arg`].

use super::{lista, requerido, texto, ErrorArnes};
use crate::json::Valor as Json;

/// Reloj del primer paso de un guion sin `reloj` (el de las bases del generador: `T0`).
pub(super) const RELOJ_INICIAL: i64 = 1_780_000_000_000;
/// Lo que avanza el reloj entre pasos cuando el guion no lo dice (igual que en Node).
pub(super) const SALTO_DE_RELOJ: i64 = 1_000;

/// Una operación del guion.
#[derive(Debug, Clone)]
pub(super) struct Paso {
    /// Nombre de la operación.
    pub op: String,
    /// Reloj explícito, si lo trae.
    pub reloj: Option<i64>,
    /// Argumentos tal cual (los vectores siguen como `{"vs": [...]}`).
    pub args: Json,
}

/// Un guion: lista ordenada de pasos.
#[derive(Debug, Clone)]
pub(super) struct Guion {
    /// Nombre del caso.
    pub nombre: String,
    /// Los pasos, en orden.
    pub pasos: Vec<Paso>,
}

impl Guion {
    /// Lee un guion de su JSON. Un paso sin `op` o con `reloj` que no es número es un error de
    /// formato: mejor parar que reproducir otra cosa de la que se guardó.
    pub(super) fn de_json(j: &Json) -> Result<Guion, ErrorArnes> {
        let mut pasos = Vec::new();
        for (i, p) in lista(j, "pasos")?.iter().enumerate() {
            let reloj = match p.campo("reloj") {
                None | Some(Json::Nulo) => None,
                Some(r) => Some(r.como_numero().map(|n| n as i64).ok_or_else(|| {
                    ErrorArnes::Formato(format!("paso {}: «reloj» no es un número", i + 1))
                })?),
            };
            pasos.push(Paso {
                op: texto(p, "op")
                    .map_err(|e| ErrorArnes::Formato(format!("paso {}: {e}", i + 1)))?
                    .to_owned(),
                reloj,
                args: requerido(p, "args").cloned().unwrap_or(Json::Nulo),
            });
        }
        Ok(Guion {
            nombre: texto(j, "nombre")?.to_owned(),
            pasos,
        })
    }

    /// Operaciones distintas que usa, por orden de aparición.
    pub(super) fn operaciones(&self) -> Vec<&str> {
        let mut vistas: Vec<&str> = Vec::new();
        for p in &self.pasos {
            if !vistas.contains(&p.op.as_str()) {
                vistas.push(&p.op);
            }
        }
        vistas
    }
}
