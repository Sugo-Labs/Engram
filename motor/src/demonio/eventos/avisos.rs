//! Avisos de arranque (`buildStartupNotices` y el registro `NOTICES` de `src/notices.js`).
//!
//! Se piden SOLO en el BOOT de una sesión, cada uno con su interruptor y aislado: uno que falle no
//! tumba a los demás (se anota y se sigue). El orden es el del registro de Node. Los interruptores
//! `ENGRAM_DISABLE_UPDATE_CHECK` y `ENGRAM_DISABLE_STARTUP_NOTICES` silencian TODO el arranque (el
//! primero es el nombre histórico del que dependen tests y CI).
//!
//! El de la carpeta abierta a otras cuentas no viene de Node: quien no abre el registro ni `engram
//! verificar` no se enteraría de otra forma. Es de seguridad y por eso no va con los demás: esos
//! entran solo si caben, así que este se pide aparte y va arriba en el bloque. Solo lo callan los
//! dos interruptores generales.
//!
//! Qué se porta: el traspaso de marca, los veredictos del juez continuo y el aviso de versión nueva
//! (que SOLO lee la caché local de [`crate::actualizador::cache`]: el hook jamás toca la red; si
//! está rancia pide el refresco al demonio, que lo hace en un hilo). Qué no: el aviso de telemetría
//! federada (su estado vive en el buzón de Node; en Rust no existe) y los de mantenimiento del corpus
//! (topics casi duplicados, Sparks mal guardados): son tareas del dueño del corpus, no del modelo, y
//! los enseña `engram verificar`.
//!
//! Puerta pública: [`avisos_de_arranque`] y [`aviso_de_carpeta_abierta`].

use super::EntornoEvento;
use crate::actualizador::{aviso_de_version, cache, comprobar, Version};
use crate::almacen::experimentos::veredictos_recientes;
use crate::avisos::aviso_de_traspaso;
use crate::carpeta_privada::{Ambito, Hallazgo};
use crate::herramientas::contexto::Base;
use crate::json::{leer, numero_a_texto, Valor};
use crate::lectura_acotada::{leer_texto_estricto, TOPE_FICHERO_DE_USUARIO};
use crate::rutas::{directorio_personal, Rutas};

/// Ventana de los veredictos que se anuncian (24 h).
const VENTANA_VEREDICTOS_MS: i64 = 86_400_000;

/// ¿Está apagado un aviso? `1` o `true` lo apagan, con la semántica común de [`Config::booleano`]
/// (auditoría 09/12, M1-16). El interruptor de la comprobación de versión conserva su dueño
/// ([`comprobar::desactivada`]) para que el aviso y la comprobación no discrepen (M3-09).
fn apagado(e: &EntornoEvento<'_, impl Base>, variable: &str) -> bool {
    if variable == comprobar::INTERRUPTOR {
        return comprobar::desactivada(e.config);
    }
    e.config.booleano(variable, false)
}

/// Un JSON del disco o `None` si falta, no se puede leer o supera el tope (`readSafe`). Tope de
/// fichero de usuario: `~/.claude.json` lo escribe el cliente y crece con el uso.
fn json_seguro(ruta: &std::path::Path) -> Option<Valor> {
    leer(&leer_texto_estricto(ruta, TOPE_FICHERO_DE_USUARIO).ok()?).ok()
}

/// El aviso del traspaso de marca: lee el `.mcp.json` del proyecto y el `~/.claude.json` del
/// usuario (la migración pudo registrar `engram` a nivel de usuario dejando un residuo en el
/// proyecto: hay que mirar los dos para no avisar en falso).
fn traspaso<B: Base>(e: &EntornoEvento<'_, B>) -> Option<String> {
    let proyecto = e.raiz.join(".mcp.json");
    if !proyecto.exists() {
        return None;
    }
    let usuario = directorio_personal(e.config)
        .and_then(|h| json_seguro(&std::path::Path::new(&h).join(".claude.json")));
    aviso_de_traspaso(json_seguro(&proyecto).as_ref(), usuario.as_ref())
}

/// Versión nueva disponible: lee SOLO la caché que refresca el demonio y decide con el aviso del
/// actualizador. La versión instalada es la del ejecutable en marcha, no la de un `package.json`.
fn version_nueva<B: Base>(e: &EntornoEvento<'_, B>) -> Result<Option<String>, String> {
    let Ok(actual) = Version::del_ejecutable() else {
        return Ok(None);
    };
    let ruta = Rutas::desde_raiz(e.raiz).cache_de_actualizacion();
    let guardada = cache::leer(&ruta);
    // Caché rancia: se pide el refresco a quien lo hace en su propio hilo. Este aviso NO espera ni
    // toca la red (el arranque no puede pagar una consulta); el resultado se verá en el aviso de
    // la sesión siguiente, como en Node. La decisión de «está rancia» es de `cache::esta_rancia`.
    if cache::esta_rancia(guardada.as_ref(), e.ahora) {
        if let Some(refrescar) = e.refrescador {
            refrescar();
        }
    }
    Ok(aviso_de_version(guardada.as_ref(), actual))
}

/// Veredictos del juez continuo de las últimas 24 h.
fn veredictos<B: Base>(e: &EntornoEvento<'_, B>) -> Result<Option<String>, String> {
    let filas = e
        .base
        .con(|a| a.leer(|l| veredictos_recientes(l, e.ahora - VENTANA_VEREDICTOS_MS)))
        .map_err(|x| x.mensaje_cliente())?;
    if filas.is_empty() {
        return Ok(None);
    }
    let mut lineas = vec![
        "## 🧠📈 SUGO Engram — veredictos del juez continuo".to_string(),
        String::new(),
    ];
    for r in &filas {
        let marca = if r.status == "judge_broken" {
            "🚨 EL JUEZ ESTÁ ROTO (A/A con ganador)"
        } else {
            r.status.as_str()
        };
        lineas.push(format!(
            "- [{}] «{}» → **{marca}** (A {} · B {}). AVISA al usuario.",
            r.kind,
            r.name,
            numero_a_texto(r.wins_a),
            numero_a_texto(r.wins_b)
        ));
    }
    Ok(Some(lineas.join("\n")))
}

/// Lo que el demonio no pudo cerrar al arrancar y sigue abierto a otras cuentas. Se vuelve a mirar en
/// cada sesión para que el aviso calle en cuanto se arregla.
pub(super) fn aviso_de_carpeta_abierta<B: Base>(e: &EntornoEvento<'_, B>) -> Option<String> {
    if arranque_silenciado(e) {
        return None;
    }
    let visto = Ambito::de_la_instalacion(e.raiz)
        .con_base(e.ruta_bd)
        // A fondo solo en Unix, donde distingue un disco que no guarda permisos; en Windows solo
        // recorrería los permisos de cada fichero, y esto se espera al empezar la sesión.
        .examinar(cfg!(unix));
    texto_de_carpeta_abierta(&visto.hallazgos)
}

/// El texto del aviso, o `None` si nada de lo visto es un fallo. Acotado: va por delante de todo lo
/// demás, así que solo lleva el primer fallo con su orden y cuenta los que quedan.
fn texto_de_carpeta_abierta(hallazgos: &[Hallazgo]) -> Option<String> {
    let mut fallos = hallazgos.iter().filter(|h| h.es_fallo());
    let primero = fallos.next()?.texto();
    let resto = match fallos.count() {
        0 => String::new(),
        1 => "\nHay 1 más: `engram verificar` lo enseña.".to_string(),
        n => format!("\nHay {n} más: `engram verificar` los enseña."),
    };
    Some(format!(
        "## 🔒 SUGO Engram: la carpeta está abierta a otras cuentas\n\nAVISA al usuario, con la orden exacta:\n- {primero}{resto}"
    ))
}

/// ¿Está callado todo el arranque por alguno de los dos interruptores generales?
fn arranque_silenciado<B: Base>(e: &EntornoEvento<'_, B>) -> bool {
    apagado(e, comprobar::INTERRUPTOR) || apagado(e, "ENGRAM_DISABLE_STARTUP_NOTICES")
}

/// Los avisos de arranque habilitados, en el orden del registro y cada uno aislado.
pub fn avisos_de_arranque<B: Base>(e: &EntornoEvento<'_, B>) -> Vec<String> {
    if arranque_silenciado(e) {
        return Vec::new();
    }
    type Aviso<B> = fn(&EntornoEvento<'_, B>) -> Result<Option<String>, String>;
    let registro: [(&str, &str, Aviso<B>); 3] = [
        ("rebrand-sle", "ENGRAM_DISABLE_REBRAND_NOTICE", |e| {
            Ok(traspaso(e))
        }),
        ("update-check", comprobar::INTERRUPTOR, version_nueva),
        (
            "experiments",
            "ENGRAM_DISABLE_EXPERIMENT_NOTICE",
            veredictos,
        ),
    ];
    let mut salida = Vec::new();
    for (id, interruptor, construir) in registro {
        if apagado(e, interruptor) {
            continue;
        }
        match construir(e) {
            Ok(Some(texto)) if !texto.is_empty() => salida.push(texto),
            Ok(_) => {}
            Err(m) => e.avisar(format!("[notices] warn: aviso «{id}» fallido: {m}")),
        }
    }
    salida
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::carpeta_privada::Que;
    use std::path::PathBuf;

    fn hallazgo(ruta: &str, que: Que) -> Hallazgo {
        Hallazgo {
            ruta: PathBuf::from(ruta),
            que,
        }
    }

    #[test]
    fn el_aviso_lleva_el_primer_fallo_con_su_orden_y_cuenta_los_demas() {
        assert_eq!(texto_de_carpeta_abierta(&[]), None);
        // Lo que Engram tolera no es un fallo y no avisa ni cuenta.
        let tolerado = hallazgo("disco", Que::DiscoSinPermisos);
        assert_eq!(
            texto_de_carpeta_abierta(std::slice::from_ref(&tolerado)),
            None
        );

        let uno = hallazgo("primera", Que::Abierta);
        let texto = texto_de_carpeta_abierta(&[tolerado, uno.clone()]).unwrap();
        assert!(texto.ends_with(&format!("- {}", uno.texto())), "{texto}");
        assert!(texto.contains("engram instalar --apply"), "{texto}");

        let otro = hallazgo("segunda", Que::PermisosNegados);
        let dos = texto_de_carpeta_abierta(&[uno.clone(), otro.clone()]).unwrap();
        assert!(
            dos.ends_with("\nHay 1 más: `engram verificar` lo enseña."),
            "{dos}"
        );
        assert!(!dos.contains("segunda"), "{dos}");
        let tres = texto_de_carpeta_abierta(&[uno, otro.clone(), otro]).unwrap();
        assert!(
            tres.ends_with("\nHay 2 más: `engram verificar` los enseña."),
            "{tres}"
        );
    }
}
