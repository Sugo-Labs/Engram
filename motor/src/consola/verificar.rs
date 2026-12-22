//! `engram verificar`: autodiagnóstico de coherencia de la instalación desde la terminal (porte de
//! `bin/verify.js`). Cáscara fina sobre [`crate::salud`]: es el MISMO diagnóstico que la
//! herramienta MCP `health` y que el instalador, con una superficie de terminal (veredicto verde o
//! rojo, y código de salida distinto de 0 si hay un fallo duro, para CI y guiones). Solo ella añade
//! la línea de la medición de los turnos, que exige preguntar al demonio en marcha.
//!
//! Los hechos del corpus se leen de la base en UNA lectura y el diagnóstico se hace DESPUÉS, fuera
//! de ella: lee ficheros de los clientes y puede interrogar al ejecutable instalado (con tope de
//! 10 s). La base se abre en solo lectura: la orden no escribe (Node abría con migración, aquí una
//! base sin migrar sale en el informe, no se migra por verificarla).
//!
//! Códigos de salida: 0 todo en verde o con avisos, 1 fallo duro (o base ilegible), 2 error de
//! uso, 3 la base no existe.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::almacen::consola::{con_entorno_de_proceso, resolver_ruta, Entorno};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Opcion};
use crate::rutas::Rutas;
use crate::salud::{diagnosticar, medicion, Estado, HechosCorpus, Mundo};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "verificar",
    "autodiagnóstico de coherencia de la instalación (veredicto verde/rojo)",
)
.con_opciones(&[Opcion::DB])
.con_pie(
    "Códigos de salida:
  0  Todo en verde (o solo avisos)
  1  Algún fallo duro
  2  Error de argumentos
  3  La base no existe",
);

/// Ejecuta la orden. `mundo_de` arma el mundo de fuera del almacén (hogar, raíz, carpeta de
/// trabajo, ejecutable) sobre la base resuelta: la producción lo hace del proceso y las pruebas con
/// carpetas temporales, sin tocar el `~/.claude` real.
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    mundo_de: &dyn Fn(&Path) -> Mundo,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    let ruta = match resolver_ruta(a.valor("db").map(Path::new), entorno, err) {
        Ok(r) => r,
        // La base ausente es un fallo de entorno, no de uso: el 3 de las órdenes de consola.
        Err(_) => return 3,
    };
    // Una base que no se deja ni abrir no aborta: el informe lo dice (cada comprobación guarda su
    // error), igual que `health`.
    let hechos = HechosCorpus::abrir(
        &ruta,
        ModoAlmacen::SoloLectura,
        entorno.reloj,
        entorno.config,
    )
    .unwrap_or_else(|e| HechosCorpus::ilegible(&e));
    let informe = diagnosticar(&hechos, &mundo_de(&ruta), (entorno.reloj)());
    let mut t = format!(
        "\n{}  SUGO Engram — verify (coherencia de instalación){}\n\n",
        p.bold, p.reset
    );
    for c in &informe.comprobaciones {
        let icono = match c.estado {
            Estado::Ok => format!("{}✅{}", p.green, p.reset),
            Estado::Aviso => format!("{}⚠️{}", p.yellow, p.reset),
            Estado::Fallo => format!("{}❌{}", p.red, p.reset),
        };
        t.push_str(&format!(
            "  {icono} {}\n     {}{}{}\n",
            c.etiqueta, p.dim, c.detalle, p.reset
        ));
    }
    let color = if informe.ok() { p.green } else { p.red };
    t.push_str(&format!("\n  {color}{}{}\n\n", informe.resumen(), p.reset));
    let _ = write!(out, "{t}");
    i32::from(!informe.ok())
}

/// El mundo del proceso en marcha: la raíz es la de la instalación que contiene este ejecutable
/// (la carpeta actual si no se localiza, y el informe lo dirá).
fn mundo_del_proceso(entorno: &Entorno<'_>, ruta_bd: &Path) -> Mundo {
    let raiz = Rutas::detectar()
        .map(|r| r.raiz().to_path_buf())
        .unwrap_or_else(|_| PathBuf::from("."));
    let mut mundo = Mundo::del_proceso(entorno.config.clone(), raiz, ruta_bd);
    mundo.medicion = {
        let (raiz, base) = (mundo.raiz.clone(), ruta_bd.to_path_buf());
        let config = entorno.config.clone();
        Arc::new(move || medicion::del_demonio(&raiz, &base, &config))
    };
    mundo
}

/// Punto de entrada del ejecutable: el entorno real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| {
        ejecutar(
            args,
            entorno,
            &|ruta| mundo_del_proceso(entorno, ruta),
            out,
            err,
        )
    })
}
