//! `engram colmena quien`: la identidad pública del nodo y el estado real de su carnet
//! (`whoami` de `bin/hive.js`). Lee el fichero de identidad sin red y, si hay demonio vivo, le
//! pregunta el estado del carnet del proceso que de verdad mantiene la conexión: el fichero no
//! sabe si la ÚLTIMA renovación falló, ese dato solo lo tiene el demonio.

use std::io::Write;
use std::time::Duration;

use super::mundo::Mundo;
use crate::argumentos::Gramatica;
use crate::colmena::identidad::Identidad;
use crate::compat_js::hora_local::fecha_hora_local;
use crate::compat_js::redondear_js;
use crate::json::Valor;

/// Plazo de la consulta de estado al demonio.
const PLAZO_DE_ESTADO: Duration = Duration::from_secs(10);

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica =
    Gramatica::nueva("colmena quien", "identidad del nodo y estado de su carnet");

/// Ejecuta la orden. No tiene argumentos: la gramática ya rechazó cualquiera.
pub(super) fn ejecutar(mundo: &Mundo<'_>, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    // El enlace de Rust solo admite el carnet del alta: un `ENGRAM_HIVE_ID_TOKEN` (override manual
    // de Node) no se honra, y callarlo haría creer que la identidad que se enseña es la que se usa.
    if mundo.config.definida("ENGRAM_HIVE_ID_TOKEN").is_some() {
        let _ = writeln!(
            out,
            "[hive] aviso: ENGRAM_HIVE_ID_TOKEN ya no se usa (solo se admite el carnet del alta); se ignora."
        );
    }
    let identidad = match Identidad::cargar(&mundo.ruta_identidad) {
        Ok(Some(i)) => i,
        Ok(None) => {
            let _ = writeln!(
                out,
                "[hive] este nodo no está dado de alta. Ejecuta `{}`.",
                (mundo.orden)("colmena unir <clave>")
            );
            return 0;
        }
        Err(e) => {
            let _ = writeln!(err, "[hive] la identidad del nodo no se puede leer: {e}");
            return 1;
        }
    };
    let fecha = |ms: i64| {
        fecha_hora_local(ms, mundo.zona).unwrap_or_else(|| "(fecha fuera de rango)".to_owned())
    };
    let exp = identidad.carnet_exp();
    let _ = writeln!(
        out,
        "[hive] nodo {} — carnet caduca {} (alta {}).",
        identidad.node_id(),
        fecha(exp.saturating_mul(1000)),
        fecha(identidad.joined_at().div_euclid(1000) * 1000),
    );
    let _ = writeln!(out, "[hive] panel: {}", identidad.panel_url());
    // Veredicto explícito y no solo la fecha: el carnet dura media hora, y «caduca a las 10:31»
    // leído a las 11:00 obliga a una resta mental que en el incidente de agosto nadie hizo.
    let restante_ms = exp.saturating_mul(1000).saturating_sub((mundo.ahora_ms)());
    if restante_ms > 0 {
        let _ = writeln!(
            out,
            "[hive] carnet VIGENTE (le quedan {} s; se renueva solo mientras el nodo esté en marcha).",
            redondear_js(restante_ms as f64 / 1000.0)
        );
    } else {
        let _ = writeln!(
            out,
            "[hive] carnet CADUCADO: se renueva solo al arrancar el enlace (el demonio). Si no se renueva, revisa que este equipo llegue al panel y que la hora del sistema sea correcta."
        );
    }
    carnet_del_demonio(mundo, out);
    0
}

/// Si hay un demonio vivo, imprime el estado de SU carnet. Sin demonio, o con un estado
/// inservible, no dice nada (como Node: la consulta es un extra, no un fallo).
fn carnet_del_demonio(mundo: &Mundo<'_>, out: &mut dyn Write) {
    let Ok(estado) = mundo.demonio.llamar(
        "admin.status",
        Valor::Objeto(Default::default()),
        PLAZO_DE_ESTADO,
        false,
    ) else {
        return;
    };
    let Some(c) = estado.campo("hive").and_then(|h| h.campo("carnet")) else {
        return;
    };
    let texto = |k: &str| c.campo(k).and_then(Valor::como_texto);
    let numero = |k: &str| c.campo(k).and_then(Valor::como_numero);
    let motivo = texto("motivo").unwrap_or("desconocido");
    if c.campo("ok") == Some(&Valor::Booleano(true)) {
        let _ = writeln!(
            out,
            "[hive] demonio: carnet {motivo} (renueva solo; caduca en {} s).",
            redondear_js(numero("expira_en_ms").unwrap_or(0.0) / 1000.0)
        );
        return;
    }
    let fallos = numero("fallos").unwrap_or(0.0);
    // `sin_resolver` sin fallos NO es un problema: el carnet se pide AL FIRMAR y el demonio aún no
    // ha firmado nada; pintarlo como avería confundió ya a un operador tras un despliegue.
    if motivo == "sin_resolver" && fallos == 0.0 {
        let _ = writeln!(
            out,
            "[hive] demonio: carnet aún no solicitado (se pide al firmar el primer mensaje; el de esta orden ya se verificó arriba)."
        );
        return;
    }
    let _ = writeln!(
        out,
        "[hive] demonio: PROBLEMA con el carnet ({motivo}, {fallos} fallo[s]): {}",
        texto("ultimo_error").unwrap_or("null")
    );
    if let Some(pista) = texto("pista") {
        let _ = writeln!(out, "[hive] {pista}");
    }
}
