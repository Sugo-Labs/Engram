//! Mantenimiento del almacén al apagar el demonio (porte de `src/cierre-motor.js`).
//!
//! Dueño ÚNICO de la secuencia: poda del co-recall, refresco del PMI, retejido de las aristas
//! semánticas, purga de sesiones y barrido de handoffs caducados. Aquí vive la POLÍTICA (cuántos
//! días, qué umbral, en qué orden); el SQL es del almacén. El orden importa: la poda va ANTES del
//! refresco para que el PMI se recalcule ya sin los tags provisionales no capturados, y las aristas
//! semánticas van tras el PMI para que la tabla llegue fresca a la siguiente sesión.
//!
//! Cada paso es una transacción propia y va aislado: un error o un pánico de uno se registra con el
//! texto de Node y NO impide los siguientes ni el cierre posterior (el almacén queda coherente
//! porque cada transacción se deshace entera si falla).
//!
//! Sin tope de tiempo propio: el coste crece con el corpus (el retejido es el lote más largo, del
//! orden de medio segundo con el corpus real) y SQLite no se puede interrumpir desde fuera con el
//! envoltorio actual. El apagado general sí tiene tope en todo lo demás.
//!
//! Puerta pública: `ejecutar`.

use super::base_datos::BaseDelDemonio;
use super::opciones::Opciones;
use super::registro::Registro;
use crate::almacen::grafo::{podar_corecall, reconstruir_aristas_semanticas, refrescar_pmi};
use crate::almacen::pendientes::handoff::barrer_handoffs;
use crate::almacen::{meta, sesiones};
use crate::error::ErrorAlmacen;
use crate::panico;
use crate::recall::anclajes::umbral_de_aristas_sellado;

/// Días sin reforzarse tras los que un tag de co-recall no capturado se poda (`graceDays` de Node).
const DIAS_GRACIA_COORRECALL: f64 = 30.0;
/// Vecinos máximos por nodo al retejer las aristas semánticas (`max_per_node` de Node).
const MAX_VECINOS_POR_NODO: usize = 10;
/// Plazo del handoff en ms, del dueño de la regla
/// ([`crate::herramientas::entorno::ttl_handoff_ms`]). La conversión de `f64` a entero satura: un
/// plazo absurdo no desborda, solo no caduca nada.
fn ttl_handoff_ms(opciones: &Opciones) -> i64 {
    crate::herramientas::entorno::ttl_handoff_ms(&opciones.config) as i64
}

/// Corre un paso aislado: su `Ok(Some(frase))` se registra, su error o pánico se registra con
/// `prefijo_error` y la secuencia sigue.
fn paso(
    registro: &Registro,
    prefijo_error: &str,
    f: impl FnOnce() -> Result<Option<String>, ErrorAlmacen>,
) {
    match panico::capturar(f) {
        Ok(Ok(Some(frase))) => registro.escribir(&frase),
        Ok(Ok(None)) => {}
        Ok(Err(e)) => registro.escribir(&format!("{prefijo_error}: {e}")),
        // La causa (auditoría 09/12, M1-09) va en la línea: el gancho de pánico no existe fuera
        // del proceso del demonio.
        Err(causa) => registro.escribir(&format!("{prefijo_error}: pánico en el paso: {causa}")),
    }
}

/// Corre la secuencia de cierre sobre el almacén del demonio.
pub(super) fn ejecutar(base: &BaseDelDemonio, opciones: &Opciones, registro: &Registro) {
    paso(registro, "[engram corecall] error poda", || {
        let borrados = base.con(|a| {
            a.escribir(|t| {
                let ahora = t.lectura().ahora();
                podar_corecall(t, DIAS_GRACIA_COORRECALL, ahora)
            })
        })?;
        Ok((borrados > 0)
            .then(|| format!("[engram corecall] podados {borrados} tags rancios (count=1, >30d)")))
    });

    paso(registro, "[engram pmi] error en shutdown", || {
        let r = base.con(|a| {
            a.escribir(|t| {
                let ahora = t.lectura().ahora();
                refrescar_pmi(t, ahora)
            })
        })?;
        Ok(Some(format!(
            "[engram pmi] refresh al shutdown: {} creados, {} actualizados",
            r.creadas, r.actualizadas
        )))
    });

    paso(registro, "[engram semantic] error en shutdown", || {
        let anclajes = crate::rutas::datos_de(&opciones.raiz);
        let r = base.con(|a| {
            // El corte es el del backend SELLADO en el corpus (su dueño explica por qué).
            let sellado = a.leer(|l| meta::leer(l, "embed_backend"))?;
            let umbral = umbral_de_aristas_sellado(sellado.as_deref(), Some(&anclajes));
            a.escribir(|t| {
                let ahora = t.lectura().ahora();
                reconstruir_aristas_semanticas(t, umbral, MAX_VECINOS_POR_NODO, ahora)
            })
        })?;
        Ok(Some(format!(
            "[engram semantic] aristas semánticas reconstruidas al shutdown: {} sobre {} nodos",
            r.aristas, r.nodos
        )))
    });

    paso(registro, "[engram sessions] error purga sesiones", || {
        let borradas = base.con(|a| {
            a.escribir(|t| {
                let ahora = t.lectura().ahora();
                sesiones::podar(t, None, ahora)
            })
        })?;
        Ok((borradas > 0)
            .then(|| format!("[engram sessions] purgadas {borradas} sesiones inactivas")))
    });

    paso(registro, "[engram handoff] error barrido", || {
        let ttl = ttl_handoff_ms(opciones);
        let borrados = base.con(|a| {
            a.escribir(|t| {
                let ahora = t.lectura().ahora();
                barrer_handoffs(t, ttl, ahora)
            })
        })?;
        Ok((borrados > 0)
            .then(|| format!("[engram handoff] barridos {borrados} handoffs rancios (>TTL)")))
    });
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;

    fn con_ttl(valor: Option<&str>) -> i64 {
        let pares: Vec<(&str, &str)> = valor
            .map(|v| ("ENGRAM_HANDOFF_TTL_DAYS", v))
            .into_iter()
            .collect();
        let o = Opciones::nuevas("x.db", ".", Config::desde_pares(pares));
        ttl_handoff_ms(&o)
    }

    #[test]
    fn el_plazo_del_handoff_sigue_al_catalogo_o_catorce_dias() {
        assert_eq!(con_ttl(None), 14 * 86_400_000);
        assert_eq!(con_ttl(Some("7")), 7 * 86_400_000);
        assert_eq!(con_ttl(Some("2.5")), 216_000_000);
        // Lo que el catálogo no admite cae al defecto (D-731), nunca a un cero que borraría
        // todos los handoffs: basura detrás, sin número, vacío o por debajo de 1 día.
        for malo in ["2.5abc", "x", "", "0", "-3"] {
            assert_eq!(con_ttl(Some(malo)), 14 * 86_400_000, "{malo:?}");
        }
    }
}
