//! `engram afinar`: el lazo de autorregulación de la profundidad automática, fuera de línea (porte
//! de `bin/autodepth-tune.js`). Sensor (la telemetría del canario), cruce (los ids devueltos con
//! `last_useful_at`, señal limpia de `mark_useful`), controlador (`regulador_profundidad`, dueño
//! de la regla) y actuador (el dial `auto_depth_alpha` de `corpus_meta`, que el recall lee en la
//! siguiente consulta).
//!
//! Con `--dry-run` mide y propone sin persistir (y abre la base en solo lectura: el modo es la
//! garantía, no solo una condición). La señal es escasa: el lazo es lento a propósito y con poca
//! muestra no mueve el dial.
//!
//! Códigos de salida: 0 hecho (también sin registro: aún no hay con qué regular), 1 falló una
//! lectura o escritura, 2 error de uso, 3 la base no existe.

use std::io::Write;
use std::path::PathBuf;

use super::numeros::opcional_json;
use super::profundidad::analizar as analizar_profundidad;
use super::registro::leer_archivo;
use super::{abrir_base, Entorno, OPCION_LOG};
use crate::almacen::telemetria::por_ids;
use crate::almacen::{meta, ModoAlmacen};
use crate::argumentos::{Gramatica, Opcion};
use crate::compat_js::{a_fijo_js, analizar_flotante_js};
use crate::json::{escribir_sangrado, numero_a_texto, objeto, Valor};
use crate::recall::orquestador::CLAVE_ALFA_PERSISTIDO;
use crate::recall::profundidad_auto::ALFA_PREDETERMINADO;
use crate::recall::regulador_profundidad::{decidir_alfa, MotivoRegulador, ParametrosRegulador};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. Escribe el dial
/// por defecto; con `--dry-run` solo mide y propone.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "afinar",
    "lazo de autorregulación de la profundidad automática (fuera de línea)",
)
.con_detalle(
    "Mide con el registro del canario y mueve el dial `auto_depth_alpha` salvo con --dry-run.",
)
.con_opciones(&[
    Opcion::DRY_RUN.ocultos(&["seco"]),
    OPCION_LOG,
    Opcion::DB,
    Opcion::JSON,
]);

/// Ejecuta la orden con `args` (lo que sigue a `afinar`).
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(a) => a,
        Err(codigo) => return codigo,
    };
    let (json, seco) = (a.hay("json"), a.hay("dry-run"));
    let ruta: Option<PathBuf> = match a.valor("log").filter(|v| !v.is_empty()) {
        Some(r) => Some(PathBuf::from(r)),
        None => match (entorno.ruta_registro)() {
            Ok(r) => r,
            Err(m) => {
                let _ = writeln!(err, "{}✗{} {m}", p.red, p.reset);
                return 1;
            }
        },
    };
    let Some(ruta) = ruta.filter(|r| r.exists()) else {
        // No es un error: simplemente aún no hay con qué regular.
        let donde = a
            .valor("log")
            .filter(|v| !v.is_empty())
            .map_or_else(|| "ENGRAM_HOOK_LOG off".to_owned(), str::to_owned);
        let m = format!("Canary sin log ({donde}) → no hay señal; dial intacto.");
        if json {
            let v = objeto([("error", Valor::Texto(m))]);
            let _ = writeln!(out, "{}", escribir_sangrado(&v).unwrap_or_default());
        } else {
            let _ = writeln!(err, "{}{m}{}", p.yellow, p.reset);
        }
        return 0;
    };
    let registro = match leer_archivo(&ruta) {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(
                err,
                "{}✗{} no se pudo leer el registro: {e}",
                p.red, p.reset
            );
            return 1;
        }
    };
    // Sobre todo lo que conserva el registro (sondas incluidas): el agregado solo mira `auto_depth` e
    // `injected`.
    let todos: Vec<&Valor> = registro.eventos.iter().collect();
    let ad = analizar_profundidad(&todos);
    let modo = if seco {
        ModoAlmacen::SoloLectura
    } else {
        ModoAlmacen::Mantenimiento
    };
    let mut almacen = match abrir_base(a.valor("db"), modo, entorno, err) {
        Ok(al) => al,
        Err(c) => return c,
    };
    let leido = almacen.leer_coherente(|l| {
        let filas = por_ids(l, &ad.ids_disparados)?;
        let dial = meta::leer(l, CLAVE_ALFA_PERSISTIDO).unwrap_or(None);
        Ok((filas, dial))
    });
    let (filas, dial) = match leido {
        Ok(x) => x,
        Err(e) => {
            let _ = writeln!(err, "{}✗ lectura de la base falló:{} {e}", p.red, p.reset);
            return 1;
        }
    };
    // Los ids vivos son el denominador; los borrados no cuentan como evaluados.
    let n_eval = filas.len();
    let utiles = filas
        .values()
        .filter(|f| f.last_useful_at.is_some())
        .count();
    let tasa = if n_eval > 0 {
        utiles as f64 / n_eval as f64
    } else {
        0.0
    };
    let actual = dial
        .map(|t| analizar_flotante_js(&t))
        .filter(|n| n.is_finite())
        .unwrap_or(ALFA_PREDETERMINADO);
    let par = ParametrosRegulador::default();
    let dec = decidir_alfa(actual, n_eval as f64, tasa, &par);
    let persistido = dec.movido && !seco;
    if persistido {
        let texto = numero_a_texto(dec.alfa);
        if let Err(e) = almacen.escribir(|t| meta::fijar(t, CLAVE_ALFA_PERSISTIDO, &texto)) {
            let _ = writeln!(
                err,
                "{}✗ no se pudo persistir el dial:{} {e}",
                p.red, p.reset
            );
            return 1;
        }
    }
    // `+usefulRate.toFixed(3)`.
    let tasa3 = analizar_flotante_js(&a_fijo_js(tasa, 3));
    if json {
        let resultado = objeto([
            ("turns", Valor::Numero(registro.eventos.len() as f64)),
            (
                "auto_depth",
                objeto([
                    ("fired", Valor::Numero(ad.disparos as f64)),
                    ("fired_pct", opcional_json(ad.disparos_pct)),
                    ("avg_returned_fired", opcional_json(ad.devueltos_medios)),
                ]),
            ),
            (
                "signal",
                objeto([
                    ("n_eval", Valor::Numero(n_eval as f64)),
                    ("useful", Valor::Numero(utiles as f64)),
                    ("useful_rate", Valor::Numero(tasa3)),
                    ("target_low", Valor::Numero(par.objetivo_bajo)),
                    ("target_high", Valor::Numero(par.objetivo_alto)),
                    ("min_sample", Valor::Numero(par.muestra_minima)),
                ]),
            ),
            (
                "alpha",
                objeto([
                    ("from", Valor::Numero(actual)),
                    ("to", Valor::Numero(dec.alfa)),
                    ("moved", Valor::Booleano(dec.movido)),
                    ("reason", Valor::Texto(dec.motivo.nombre().to_owned())),
                    ("persisted", Valor::Booleano(persistido)),
                ]),
            ),
        ]);
        let _ = writeln!(out, "{}", escribir_sangrado(&resultado).unwrap_or_default());
        return 0;
    }
    let n = numero_a_texto;
    let _ = writeln!(
        out,
        "\n{}— Auto-depth · lazo de autorregulación —{}",
        p.bold, p.reset
    );
    let _ = writeln!(
        out,
        "  canary: {} turnos · disparó {} ({}%) · devueltos/disparo {}",
        registro.eventos.len(),
        ad.disparos,
        n(ad.disparos_pct.unwrap_or(0.0)),
        ad.devueltos_medios.map_or_else(|| "–".to_owned(), n)
    );
    let _ = writeln!(
        out,
        "  señal:  pata-negra evaluados {n_eval} · útiles {utiles} · tasa-útil {}{}{}  {}(bandas {}/{}, mín muestra {}){}",
        p.bold,
        n(tasa3),
        p.reset,
        p.gray,
        n(par.objetivo_bajo),
        n(par.objetivo_alto),
        n(par.muestra_minima),
        p.reset
    );
    let flecha = if dec.movido {
        format!("{} → {}{}{}", n(actual), p.bold, n(dec.alfa), p.reset)
    } else {
        format!("{} (sin cambio)", n(actual))
    };
    let etiqueta = if persistido {
        format!("{}persistido{}", p.green, p.reset)
    } else if seco {
        format!("{}dry-run{}", p.yellow, p.reset)
    } else {
        "sin cambio".to_owned()
    };
    let _ = writeln!(
        out,
        "  α dial: {flecha}  ·  {}  ·  {etiqueta}",
        dec.motivo.nombre()
    );
    if dec.motivo == MotivoRegulador::MuestraInsuficiente {
        let _ = writeln!(
            out,
            "  {}Señal insuficiente: el lazo espera a ≥{} pata-negra evaluados (mark_useful es escaso, #395).{}",
            p.gray,
            n(par.muestra_minima),
            p.reset
        );
    }
    let _ = writeln!(out);
    0
}
