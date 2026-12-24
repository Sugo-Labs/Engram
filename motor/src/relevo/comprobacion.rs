//! La comprobación final del relevo, antes de darlo por terminado: que la 4.x de verdad se ha
//! quedado quieta desde la copia. Dueño de esa regla y de sus textos.
//!
//! Por qué hace falta: la copia se hace con la 4.x parada, pero después vienen los modelos y la
//! primera instalación, que tardan, y en ese tiempo un cliente que siguiera usando la 4.x podría
//! relanzar su demonio o escribir en su base. Antes el relevo salía con 0 y decía «Relevo
//! terminado» con la 4.x viva y con memorias que se quedaban atrás. Se comprueba:
//! (a) que el demonio de la 4.x no ha vuelto (la misma vigilancia que tras pararlo);
//! (b) que no queda ningún proceso de esa 4.x (el clasificador de [`super::procesos`]);
//! (c) que la base de origen y sus laterales tienen el mismo tamaño y fecha que en la foto (la de
//!     la copia o, en una pasada que no copia, la del plan); si han cambiado, se vuelve a contar y
//!     solo falla si le quedan memorias que no están en la 5.0.
//! Si algo falla: código 3, se nombra qué ha fallado y se dice que lo guardado en la 4.x desde la
//! copia no está en la 5.0, con lo que haya que hacer según cuántas memorias le queden.
//!
//! Si no se pueden listar los procesos no se calla ni se da por bueno:
//! [`Comprobado::SinPoderComprobar`] con la causa, y el relevo se cierra hecho pero con 1.
//!
//! Puerta pública: [`comprobar`], [`Comprobado`], [`Vigilado`], [`salidas_sin_fusion`].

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
pub fn salidas_sin_fusion(
    quedan: Option<u64>,
    origen: &Path,
    orden: &dyn Fn(&str) -> String,
) -> String {
    let empezar = format!(
        "Si lo guardado en la instalación nueva es prescindible, bórrala con `{}` (te pedirá escribir «borrar» para confirmar; sin terminal añade `--confirmo-borrar-datos`; borra TODO lo guardado en la 5.0, sus datos y su .env; no se puede deshacer) y vuelve a trasladar con `{}`.",
        orden("desinstalar --apply --borrar-datos"),
        orden("relevo --apply")
    );
    match quedan {
        Some(n) => format!(
            "Si quieres seguir con la instalación nueva tal como está, repite con --dejar-atras: el relevo se completa sin traer esas {n} memorias, que no se borran y siguen en {}. Todavía no se pueden fusionar dos corpus. {empezar}",
            origen.display()
        ),
        None => empezar,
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
    /// Cómo se teclea en este equipo una orden de la instalación nueva.
    pub orden: &'a dyn Fn(&str) -> String,
}

/// Cómo terminó una comprobación final que no ha encontrado nada vivo de la 4.x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Comprobado {
    /// La 4.x está quieta: ni su demonio, ni sus procesos, ni nada nuevo en su base.
    Quieta,
    /// No se pudieron listar los procesos (la causa): no se puede afirmar que la 4.x esté parada.
    SinPoderComprobar(String),
}

/// La comprobación final (ver la cabecera). `foto` es la de la base de origen tomada al copiar o,
/// si en esta pasada no se copió, al contar en el plan. Si la base cambió desde entonces se vuelve
/// a contar con `desde_ms`: solo es un fallo si le quedan memorias que no están en `base_nueva`.
/// `repetir_lo_arregla`: la nueva es la copia de esta pasada (nadie la ha usado), así que repetir
/// el relevo la sustituiría por una copia nueva con lo que falte.
///
/// # Errors
/// `Err(3)`, ya explicado, si algo de la 4.x se ha movido.
pub fn comprobar(
    v: &Vigilado<'_>,
    foto: Option<&Foto>,
    base_nueva: &Path,
    cuaderno: &Path,
    desde_ms: i64,
    repetir_lo_arregla: bool,
    consola: &mut Consola,
) -> Result<Comprobado, i32> {
    let mut fallos = Vec::new();
    let mut comprobado = Comprobado::Quieta;
    if vuelve_node(v.demonio, v.nodo, v.tiempos, v.tenia_arranque) {
        fallos.push(
            "el demonio de la 4.x ha vuelto a arrancar después de la copia (lo relanza un cliente que sigue usándola o su gestor de arranque)"
                .to_string(),
        );
    }
    match procesos::buscar(v.procesos, v.nodo) {
        Ok(quedan) if !quedan.is_empty() => {
            let nombres: Vec<String> = quedan.iter().map(procesos::Hallado::describir).collect();
            fallos.push(format!(
                "siguen en marcha procesos de la 4.x: {}",
                nombres.join("; ")
            ));
        }
        Ok(_) => {}
        Err(causa) => comprobado = Comprobado::SinPoderComprobar(causa),
    }
    // Una base que ha cambiado no basta (el propio demonio de la 4.x anota usos al cerrarse): lo
    // que no puede ser es que le queden memorias que no están en la nueva.
    let mut quedan = None;
    if let Some(antes) = foto {
        let ahora = Foto::de(&v.nodo.base());
        if antes.escrita_desde(&ahora) {
            let cambios = antes.cambios(&ahora).join(", ");
            match recuento::contar(&v.nodo.base(), base_nueva, cuaderno, Some(desde_ms)) {
                Ok(r) if r.sin_trasladar == 0 => {}
                Ok(r) => {
                    quedan = Some(r.sin_trasladar);
                    fallos.push(format!(
                        "su base ha cambiado desde la copia ({cambios}) y le quedan {} memoria(s) que no están en la 5.0",
                        r.sin_trasladar
                    ));
                }
                Err(e) => fallos.push(format!(
                    "su base ha cambiado desde la copia ({cambios}) y no se ha podido contar lo que falta ({e})"
                )),
            }
        }
    }
    if fallos.is_empty() {
        return Ok(comprobado);
    }
    consola.seccion("Comprobación final");
    consola.log(
        Nivel::Error,
        &format!("El relevo no se da por terminado: {}.", fallos.join("; ")),
    );
    consola.log(
        Nivel::Error,
        "Lo que se guarde en la 4.x desde la copia no estará en la 5.0.",
    );
    // Con la copia de esta pasada intacta, repetir la sustituye por otra con lo que falta; si en
    // esta pasada no se copió, la 5.0 ya era del usuario y solo caben las salidas sin fusión.
    let siguiente = match quedan {
        Some(n) if !repetir_lo_arregla => salidas_sin_fusion(Some(n), &v.nodo.base(), v.orden),
        _ if repetir_lo_arregla => "Después repite este comando: como nadie ha usado todavía la 5.0, su corpus se sustituirá por una copia nueva con todo lo de la 4.x.".to_string(),
        _ => "Después repite este comando: si a la 4.x le quedan memorias que no están en la 5.0, te dirá cómo seguir.".to_string(),
    };
    consola.log(Nivel::Info, &format!("{CIERRA_LOS_CLIENTES} {siguiente}"));
    Err(3)
}
