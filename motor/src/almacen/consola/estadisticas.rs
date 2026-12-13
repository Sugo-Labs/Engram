//! `engram almacen estadisticas [--json] [--db ruta]`: estadísticas del corpus y desglose de
//! sesiones por cliente y superficie (porte de `bin/stats.js`). Cáscara fina: los números son de
//! `almacen::estadisticas` (corpus) y `almacen::sesiones` (sesiones, otra tabla con su dueño; se
//! unen aquí, en el borde, porque el ojo humano las quiere en la misma pantalla).
//!
//! Solo lectura. Códigos de salida: 0 hecho, 1 falló la lectura, 2 error de uso.

use crate::saneado::para_terminal;
use std::io::Write;
use std::path::Path;

use super::presentar::linea_json_sangrada;
use super::{abrir_en, resolver_ruta, Entorno};
use crate::almacen::estadisticas::{estadisticas, Estadisticas, Reparto};
use crate::almacen::sesiones::{desglose_por_cliente, DesgloseCliente};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos};
use crate::colores::Paleta;
use crate::compat_js::{
    a_fijo_js, fecha_media_local, rellenar_der_js, rellenar_izq_js, ZonaHoraria,
};
use crate::error::ErrorAlmacen;
use crate::json::{numero_a_texto, Valor};

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica = Gramatica::nueva(
    "almacen estadisticas",
    "Estadísticas del corpus y de las sesiones por cliente (solo lectura).",
);

/// Una fila de distribución: `    · <clave a 20> <n a 4> (<pct>%)`. El porcentaje sale de
/// `((n / total) * 100).toFixed(1)`, con el `toFixed` de JavaScript.
fn fila_de_reparto(p: &Paleta, clave: &str, n: i64, total: i64) -> String {
    let pct = a_fijo_js(n as f64 / total as f64 * 100.0, 1);
    format!(
        "    · {}{}{} {} ({pct}%)",
        p.cyan,
        rellenar_der_js(&para_terminal(clave), 20),
        p.reset,
        rellenar_izq_js(&n.to_string(), 4)
    )
}

fn distribucion(o: &mut Vec<String>, p: &Paleta, titulo: &str, filas: &[Reparto], total: i64) {
    o.push(format!("{}  {titulo}{}", p.bold, p.reset));
    for r in filas {
        o.push(fila_de_reparto(p, &r.clave, r.n, total));
    }
    o.push(String::new());
}

/// Desglose de sesiones por cliente (`printClientBreakdown`): nada si no hay sesiones. La
/// superficie va entre paréntesis y solo si hay dato; `sin declarar` aparece cuando el cliente
/// mezcla sesiones con y sin superficie (sin él los números no cuadrarían con el total).
fn desglose(o: &mut Vec<String>, p: &Paleta, clientes: &[DesgloseCliente]) {
    if clientes.is_empty() {
        return;
    }
    o.push(format!(
        "{}  Sesiones por cliente (y superficie):{}",
        p.bold, p.reset
    ));
    for c in clientes {
        let mut partes: Vec<String> = c
            .surfaces
            .iter()
            .map(|(s, n)| format!("{} {n}", para_terminal(s)))
            .collect();
        if !partes.is_empty() && c.undeclared > 0 {
            partes.push(format!("sin declarar {}", c.undeclared));
        }
        let detalle = if partes.is_empty() {
            String::new()
        } else {
            format!(" {}({}){}", p.gray, partes.join(" · "), p.reset)
        };
        o.push(format!(
            "    · {}{}{} {}{detalle}",
            p.cyan,
            rellenar_der_js(&para_terminal(&c.client_id), 20),
            p.reset,
            rellenar_izq_js(&c.sessions.to_string(), 4)
        ));
    }
    o.push(String::new());
}

/// Un valor opcional como lo pintaría una plantilla de JavaScript (`null` si falta).
fn opcional(v: Option<f64>) -> String {
    v.map_or_else(|| "null".to_owned(), numero_a_texto)
}

/// La pantalla humana, igual que `printHumanStats`. `Err` si una fecha cae fuera del rango de JS
/// (donde `toLocaleString` lanza `RangeError`).
fn texto(
    s: &Estadisticas,
    clientes: &[DesgloseCliente],
    p: &Paleta,
    zona: ZonaHoraria,
) -> Result<String, String> {
    let cabeza = "═".repeat(75);
    let mut o: Vec<String> = vec![
        String::new(),
        format!("{}{cabeza}{}", p.bold, p.reset),
        format!(
            "{}  SUGO Engram — estadísticas del corpus{}",
            p.bold, p.reset
        ),
        format!("{}{cabeza}{}", p.bold, p.reset),
        format!(
            "{}  Total de memorias:{}   {}{}{}",
            p.dim, p.reset, p.bold, s.total, p.reset
        ),
    ];
    if s.pending > 0 {
        o.push(format!(
            "{}  Pendientes:{}          {}{}{} {}(memoria prospectiva){}",
            p.dim, p.reset, p.bold, s.pending, p.reset, p.dim, p.reset
        ));
    }
    if s.total == 0 {
        o.push(format!("\n{}El corpus está vacío.{}", p.yellow, p.reset));
        o.push(
            "Es lo normal en un install nuevo: el corpus se llena con tu uso (remember + captura al cierre); el ADN ya da el conocimiento operativo.\n"
                .to_owned(),
        );
        desglose(&mut o, p, clientes);
        // Cada `console.log` termina en salto de línea: el texto acaba en uno.
        return Ok(o.join("\n") + "\n");
    }
    let fecha = |ms: Option<i64>| -> Result<String, String> {
        match ms.filter(|m| *m != 0) {
            None => Ok("N/A".to_owned()),
            Some(m) => fecha_media_local(m, zona).ok_or_else(|| "Invalid time value".to_owned()),
        }
    };
    o.push(format!(
        "{}  Más antigua:{}         {}",
        p.dim,
        p.reset,
        fecha(s.oldest)?
    ));
    o.push(format!(
        "{}  Más reciente:{}        {}",
        p.dim,
        p.reset,
        fecha(s.newest)?
    ));
    o.push(String::new());
    distribucion(&mut o, p, "Distribución por Sector:", &s.sectors, s.total);
    distribucion(
        &mut o,
        p,
        "Distribución por Tema (Topic):",
        &s.topics,
        s.total,
    );
    distribucion(
        &mut o,
        p,
        "Distribución por Ámbito de Proyecto (Scope):",
        &s.projects,
        s.total,
    );
    let t = &s.telemetry;
    let nunca = if t.never_recalled > 0 {
        p.yellow
    } else {
        p.green
    };
    o.push(format!(
        "{}  Telemetría de uso (refresh-on-use):{}",
        p.bold, p.reset
    ));
    o.push(format!(
        "    · {} {}{}{}/{}  {nunca}(nunca: {}){}",
        rellenar_der_js("recuperadas alguna vez", 26),
        p.bold,
        t.ever_recalled
            .map_or_else(|| "null".to_owned(), |n| n.to_string()),
        p.reset,
        s.total_active,
        t.never_recalled,
        p.reset
    ));
    o.push(format!(
        "    · {} {}  {}(last_recalled_at poblado){}",
        rellenar_der_js("usadas en contexto", 26),
        t.ever_used_in_context
            .map_or_else(|| "null".to_owned(), |n| n.to_string()),
        p.gray,
        p.reset
    ));
    o.push(format!(
        "    · {} {} / {}",
        rellenar_der_js("recall_count medio / máx", 26),
        opcional(t.avg_recall_count),
        opcional(t.max_recall_count)
    ));
    o.push(format!(
        "    · {} {} / {}",
        rellenar_der_js("importance / volatility med.", 26),
        opcional(t.avg_importance),
        opcional(t.avg_volatility)
    ));
    o.push(String::new());
    desglose(&mut o, p, clientes);
    // `${dim}─${reset}` repetido 75 veces: la regla lleva los códigos de color en cada unidad.
    o.push(format!("{}─{}", p.dim, p.reset).repeat(75));
    o.push("\n".to_owned());
    Ok(o.join("\n") + "\n")
}

/// JSON: las estadísticas del corpus con `clients` como clave hermana (el contrato de `getStats`
/// lo consumen otros scripts: no se le mete dentro una clave de otra tabla).
fn json(s: &Estadisticas, clientes: &[DesgloseCliente]) -> Valor {
    let mut v = s.a_json();
    if let Valor::Objeto(o) = &mut v {
        o.insertar(
            "clients",
            Valor::Lista(clientes.iter().map(DesgloseCliente::a_json).collect()),
        );
    }
    v
}

/// Ejecuta la orden.
pub(super) fn ejecutar(
    l: &Leidos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let ruta = match resolver_ruta(l.valor("db").map(Path::new), entorno, err) {
        Ok(r) => r,
        Err(codigo) => return codigo,
    };
    match leer_todo(&ruta, entorno) {
        Ok((s, clientes)) => {
            if l.hay("json") {
                let _ = writeln!(out, "{}", linea_json_sangrada(&json(&s, &clientes)));
                return 0;
            }
            match texto(&s, &clientes, p, entorno.zona) {
                Ok(t) => {
                    let _ = write!(out, "{t}");
                    0
                }
                Err(m) => fallo(l, &m, out, err, p),
            }
        }
        Err(e) => fallo(l, &e.to_string(), out, err, p),
    }
}

/// Un fallo de lectura: en JSON, `{"error": ...}` por stdout (como Node); en texto, a stderr.
fn fallo(l: &Leidos, m: &str, out: &mut dyn Write, err: &mut dyn Write, p: &Paleta) -> i32 {
    if l.hay("json") {
        let v = crate::json::objeto([("error", Valor::Texto(m.to_owned()))]);
        let _ = writeln!(
            out,
            "{}",
            crate::json::escribir(&v).unwrap_or_else(|_| "{\"error\":\"?\"}".to_owned())
        );
    } else {
        let _ = writeln!(err, "{}ERROR:{} {m}", p.red, p.reset);
    }
    1
}

fn leer_todo(
    ruta: &std::path::Path,
    entorno: &Entorno<'_>,
) -> Result<(Estadisticas, Vec<DesgloseCliente>), ErrorAlmacen> {
    let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)?;
    // Una instantánea coherente: corpus y sesiones salen del mismo momento.
    almacen.leer_coherente(|l| Ok((estadisticas(l, false)?, desglose_por_cliente(l)?)))
}
