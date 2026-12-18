//! La comprobación final del relevo, antes de darlo por terminado: que la 4.x de verdad se ha
//! quedado quieta desde la copia. Dueño de esa regla y de sus textos.
//!
//! Por qué hace falta: la copia se hace con la 4.x parada, pero después vienen los modelos y la
//! primera instalación, que tardan, y en ese tiempo un cliente que siguiera usando la 4.x podría
//! relanzar su demonio o escribir en su base. Antes el relevo salía con 0 y decía «Relevo
//! terminado» con la 4.x viva y con memorias que se quedaban atrás. Se comprueba:
//! (a) que el demonio de la 4.x no ha vuelto (la misma vigilancia que tras pararlo);
//! (b) que no queda ningún proceso de esa 4.x (el clasificador de [`super::procesos`]);
//! (c) que la base de origen y sus laterales tienen el mismo tamaño y fecha que al copiarla.
//! Si algo falla: código 3, se nombra qué ha fallado y se dice que lo guardado en la 4.x desde la
//! copia no está en la 5.0, con lo que haya que hacer según cuántas memorias le queden.
//!
//! Puerta pública: [`comprobar`], [`Vigilado`], [`salidas_sin_fusion`].

use super::base::Foto;
use super::hallazgo::InstalacionNode;
use super::parada::{vuelve_node, Demonio, Tiempos};
use super::procesos::{self, Procesos};
use super::recuento;
use crate::instalador::consola::{Consola, Nivel};
use std::path::Path;

/// Qué hacer cuando la instalación nueva ya tiene memorias y a la 4.x le quedan otras: dos corpus
/// todavía no se fusionan. Una sola redacción para el plan y para la comprobación final. Con
/// `quedan` (cuántas, si se sabe) se ofrece primero `--dejar-atras`; sin él (la base nueva no se
/// puede examinar) solo cabe empezar de cero. No se ofrece `engram importar`: la 4.x no tiene
/// ninguna orden que vuelque sus memorias a un fichero que importar.
pub fn salidas_sin_fusion(quedan: Option<u64>, origen: &Path) -> String {
    let empezar = "Si lo guardado en la instalación nueva es prescindible, bórrala con `engram desinstalar --apply --borrar-datos` (borra sus datos y su .env; no se puede deshacer) y vuelve a trasladar con `engram relevo --apply`.";
    match quedan {
        Some(n) => format!(
            "Si quieres seguir con la instalación nueva tal como está, repite con --dejar-atras: el relevo se completa sin traer esas {n} memorias, que no se borran y siguen en {}. Todavía no se pueden fusionar dos corpus. {empezar}",
            origen.display()
        ),
        None => empezar.to_string(),
    }
}

/// Lo primero tras un fallo de la comprobación: que nada siga usando la 4.x.
const CIERRA_LOS_CLIENTES: &str =
    "Cierra todos los clientes que siguen usando la 4.x (Claude Code, Antigravity, Cursor, VS Code…).";

/// Lo que se vigila de la 4.x.
pub struct Vigilado<'a> {
    /// La instalación 4.x.
    pub nodo: &'a InstalacionNode,
    /// Su demonio.
    pub demonio: &'a dyn Demonio,
    /// Los procesos del sistema.
    pub procesos: &'a dyn Procesos,
    /// Plazos de la vigilancia.
    pub tiempos: Tiempos,
    /// ¿Tenía arranque automático? (la vigilancia es más larga).
    pub tenia_arranque: bool,
}

/// La comprobación final (ver la cabecera). `foto` es la de la base de origen tomada al terminar la
/// copia (`None` si en esta pasada no se copió nada: no hay con qué comparar). `base_nueva`,
/// `cuaderno` y `desde_ms` sirven para decir cuántas memorias le quedan a la 4.x si algo falla.
///
/// # Errors
/// `Err(3)`, ya explicado, si algo de la 4.x se ha movido.
pub fn comprobar(
    v: &Vigilado<'_>,
    foto: Option<&Foto>,
    base_nueva: &Path,
    cuaderno: &Path,
    desde_ms: i64,
    consola: &mut Consola,
) -> Result<(), i32> {
    let mut fallos = Vec::new();
    if vuelve_node(v.demonio, v.nodo, v.tiempos, v.tenia_arranque) {
        fallos.push(
            "el demonio de la 4.x ha vuelto a arrancar después de la copia (lo relanza un cliente que sigue usándola o su gestor de arranque)"
                .to_string(),
        );
    }
    if let Some(quedan) = procesos::buscar(v.procesos, v.nodo).filter(|h| !h.is_empty()) {
        let nombres: Vec<String> = quedan.iter().map(procesos::Hallado::describir).collect();
        fallos.push(format!(
            "siguen en marcha procesos de la 4.x: {}",
            nombres.join("; ")
        ));
    }
    if let Some(antes) = foto {
        let cambios = antes.cambios(&Foto::de(&v.nodo.base()));
        if !cambios.is_empty() {
            fallos.push(format!(
                "su base ha cambiado desde la copia ({})",
                cambios.join(", ")
            ));
        }
    }
    if fallos.is_empty() {
        return Ok(());
    }
    consola.seccion("Comprobación final");
    consola.log(
        Nivel::Error,
        &format!("El relevo no se da por terminado: {}.", fallos.join("; ")),
    );
    // Solo se mandan las salidas del código 5 si la nueva tiene algo propio: sin nada propio, repetir
    // el relevo sustituye su corpus por una copia nueva con lo que falte.
    let quedan = recuento::contar(&v.nodo.base(), base_nueva, cuaderno, Some(desde_ms))
        .ok()
        .filter(|r| r.propias > 0)
        .map(|r| r.sin_trasladar);
    match quedan {
        Some(n) if n > 0 => {
            consola.log(
                Nivel::Error,
                &format!(
                    "Lo que se ha guardado en la 4.x desde la copia no está en la 5.0: le quedan {n} memoria(s) que no están en ella."
                ),
            );
            consola.log(
                Nivel::Info,
                &format!(
                    "{CIERRA_LOS_CLIENTES} {}",
                    salidas_sin_fusion(Some(n), &v.nodo.base())
                ),
            );
        }
        _ => {
            consola.log(
                Nivel::Error,
                "Lo que se guarde en la 4.x desde la copia no estará en la 5.0.",
            );
            consola.log(
                Nivel::Info,
                &format!(
                    "{CIERRA_LOS_CLIENTES} Después repite este comando: si a la 4.x le quedan memorias que no están en la 5.0, te dirá cómo seguir."
                ),
            );
        }
    }
    Err(3)
}
