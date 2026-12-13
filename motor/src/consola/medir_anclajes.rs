//! `engram medir-anclajes [--muestra N] [--forzar] [--db ruta]`: mide los anclajes de escala del coseno del
//! embebedor activo y los escribe en `data/anchors-<backend>.json` (porte de
//! `bin/measure-anchors.js`). De ellos cuelgan los umbrales orgánicos; la orden NO cambia el
//! recall: solo deja el dato medido (el modo orgánico sigue siendo opt-in).
//!
//! Cáscara fina: la medición es de [`crate::recall::medir_anclajes`], el fichero de
//! [`crate::recall::anclajes`], la instalación de [`super::instalacion`] y el embebedor llega por el
//! [`Entorno`]. Como el script de Node, el informe sale por stderr (es un registro de diagnóstico,
//! no una salida para canalizar) y respeta el backend que fije el `.env` de la instalación.
//!
//! La base se abre en SOLO LECTURA: medir no escribe en el corpus (Node abría con migración).
//!
//! Se NIEGA a guardar una medición con menos de [`MUESTRA_MINIMA`] memorias (pedidas o realmente
//! medidas) salvo `--forzar`: unos percentiles de 3 memorias son ruido y pisaban en silencio un
//! calibrado de 400 (D-581, divergencia con Node, que no tiene mínimo).
//!
//! Códigos de salida: 0 hecho (también con el corpus vacío, que no escribe nada), 1 falló la
//! medición o la escritura (o la muestra medida es menor que el mínimo), 2 error de uso (incluida
//! una `--muestra` menor que el mínimo sin `--forzar`), 3 la base no existe.
//!
//! Puerta pública: [`ejecutar`], [`ejecutar_proceso`] y `medir_y_escribir` (el paso común que
//! reutiliza `cambiar-embebedor`).

use std::io::Write;
use std::path::{Path, PathBuf};

use super::instalacion::Instalacion;
use crate::almacen::consola::{abrir_en, con_entorno_de_proceso, resolver_ruta, Entorno};
use crate::almacen::{Almacen, ModoAlmacen};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::a_cadena_js;
use crate::json::{escribir, Valor};
use crate::recall::anclajes::{backend_activo, escribir_anclajes, resumen_a_valor, Anclajes};
use crate::recall::medir_anclajes::{
    azar_del_sistema, medir_anclajes, ErrorMedicion, MUESTRA_MINIMA, MUESTRA_POR_DEFECTO,
};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "medir-anclajes",
    "mide los anclajes de escala del coseno del embebedor y escribe data/anchors-<backend>.json",
)
.con_opciones(&[
    Opcion::valor(
        "muestra",
        "n",
        "Memorias activas de la muestra (por defecto 400; anclajes estables).",
    ),
    Opcion::bandera(
        "forzar",
        "Guarda aunque la muestra sea menor de 30 memorias (unos percentiles de tan pocas memorias son ruido y pisan un calibrado bueno: solo para pruebas).",
    ),
    Opcion::DB,
])
.con_pie(
    "Códigos de salida:\n  0  OK (también con el corpus vacío: no hay nada que medir)\n  1  Falló la medición o la escritura del fichero, o la muestra medida es menor de 30\n     (sin --forzar)\n  2  Error de argumentos (también --muestra menor de 30 sin --forzar)\n  3  La base no existe",
);

/// Argumentos ya analizados.
struct Argumentos {
    db: Option<PathBuf>,
    muestra: usize,
    forzar: bool,
}

/// Valida los valores que la gramática no puede juzgar (entero positivo, mínimo de muestra).
fn argumentos(l: &Leidos) -> Result<Argumentos, String> {
    let muestra = match l.valor("muestra") {
        None => MUESTRA_POR_DEFECTO,
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("`--muestra` necesita un entero positivo, no «{v}»"))?,
    };
    let a = Argumentos {
        db: l.valor("db").map(PathBuf::from),
        muestra,
        forzar: l.hay("forzar"),
    };
    if a.muestra < MUESTRA_MINIMA && !a.forzar {
        return Err(format!(
            "`--muestra {}` es menor que el mínimo de {MUESTRA_MINIMA} memorias: los percentiles no serían fiables y pisarían unos anclajes buenos. Usa `--forzar` si es a propósito",
            a.muestra
        ));
    }
    Ok(a)
}

/// `${x}` de JavaScript para un número (con `NaN` como «NaN»).
fn js(x: f64) -> String {
    a_cadena_js(&Valor::Numero(x))
}

/// Escribe el informe de una medición, línea a línea y con el texto de Node.
fn informar(a: &Anclajes, err: &mut dyn Write) {
    let json = |r| escribir(&resumen_a_valor(r)).unwrap_or_default();
    let (sep, sep_e) = (&a.separabilidad, &a.separabilidad_escritura);
    let veredicto = |ok: bool| if ok { "OK ✓" } else { "⚠️ NO SEPARABLE" };
    let _ = write!(
        err,
        "[anchors] n={}\n\
         [anchors] A1 RUIDO (pares aleatorios):   {}\n\
         [anchors] A2 RELEVANTE (lesson↔trigger): {}\n\
         [anchors] A3 RELACIONADO (trigger↔trigger nn): {}\n\
         [anchors] A1c RUIDO CORTO (consulta corta↔otra memoria): {}\n\
         [anchors] A2c RELEVANTE CORTO (prefijo de lección↔trigger): {}\n\
         [anchors] frontera read  ≈ entre A1.p95 {} y A2.p50 {}\n\
         [anchors] separabilidad read:  {} (margen {})\n\
         [anchors] separabilidad write: {} (A3.p50 {} vs A1.p95 {}, margen {})\n\
         [anchors] separabilidad corta: {} (A2c.p50 {} vs A1c.p95 {}, margen {})\n",
        a.n,
        json(&a.a1),
        json(&a.a2),
        json(&a.a3),
        json(&a.cortos.a1c),
        json(&a.cortos.a2c),
        js(a.a1.p95),
        js(a.a2.p50),
        veredicto(sep.separable),
        js(sep.margen),
        veredicto(sep_e.separable),
        js(a.a3.p50),
        js(a.a1.p95),
        js(sep_e.margen),
        veredicto(a.separabilidad_corta.separable),
        js(a.cortos.a2c.p50),
        js(a.cortos.a1c.p95),
        js(a.separabilidad_corta.margen),
    );
}

/// Mide con el embebedor del entorno y, si hay corpus, escribe el fichero de anclajes en `datos`.
/// Devuelve la ruta escrita, o `None` con el corpus vacío (nada que medir, nada escrito). Con
/// `minima > 0`, una muestra realmente medida menor que ella NO se guarda (ver [`MUESTRA_MINIMA`]);
/// `0` desactiva el mínimo (`--forzar` y el cambio de embebedor, donde no hay calibrado que pisar:
/// el fichero es de un backend recién estrenado). Es el
/// paso que comparten esta orden y el cambio de embebedor: un solo dueño de «medir y dejar el
/// fichero», sin que cada una repita la secuencia.
///
/// # Errors
/// El texto del fallo de la medición o de la escritura (en la escritura, con la ruta), o el de la
/// muestra menor que el mínimo.
pub(crate) fn medir_y_escribir(
    almacen: &mut Almacen,
    entorno: &Entorno<'_>,
    backend: &str,
    muestra: usize,
    minima: usize,
    datos: &Path,
) -> Result<Option<(PathBuf, Anclajes)>, String> {
    let medido = medir_anclajes(
        almacen,
        entorno.documentos,
        entorno.consultas,
        backend,
        muestra,
        &mut azar_del_sistema(),
    )
    .map_err(|e: ErrorMedicion| e.to_string())?;
    let Some(anclajes) = medido else {
        return Ok(None);
    };
    // Se mira lo REALMENTE medido: un corpus de 10 memorias con `--muestra 400` también es una
    // muestra de 10.
    if anclajes.n < minima {
        return Err(format!(
            "la muestra medida es de {} memorias, menos del mínimo de {minima}: no se guarda nada (pasa `--forzar` para guardarla igualmente)",
            anclajes.n
        ));
    }
    let ruta = escribir_anclajes(datos, &anclajes).map_err(|e| {
        format!(
            "no se pudo escribir el fichero de anclajes en {}: {e}",
            datos.display()
        )
    })?;
    Ok(Some((ruta, anclajes)))
}

/// Ejecuta la orden.
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => match argumentos(&l) {
            Ok(a) => a,
            Err(m) => return GRAMATICA.rechazar(err, &m),
        },
        Err(codigo) => return codigo,
    };
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        Err(_) => return 3,
    };
    let Some(instalacion) = Instalacion::del_entorno(entorno) else {
        let _ = writeln!(
            err,
            "[anchors] no se localiza la carpeta de datos de la instalación: sin ella no hay dónde escribir los anclajes"
        );
        return 1;
    };
    // El backend puede venir del `.env` de la instalación (como en Node); si no se lee, se sigue
    // con el entorno del proceso y se avisa: el backend decide el NOMBRE del fichero.
    let config = instalacion
        .config_con_env(entorno.config)
        .unwrap_or_else(|e| {
            let _ = writeln!(err, "[anchors] aviso: {e}");
            entorno.config.clone()
        });
    let backend = backend_activo(&config);
    let _ = writeln!(
        err,
        "[anchors] backend={backend} · muestra={} · embebiendo…",
        a.muestra
    );
    let (mut almacen, _) = match abrir_en(&ruta, ModoAlmacen::SoloLectura, entorno) {
        Ok(x) => x,
        Err(e) => {
            let _ = writeln!(err, "[anchors] error: {e}");
            return 1;
        }
    };
    match medir_y_escribir(
        &mut almacen,
        entorno,
        &backend,
        a.muestra,
        if a.forzar { 0 } else { MUESTRA_MINIMA },
        &instalacion.datos(),
    ) {
        Ok(None) => {
            let _ = writeln!(err, "[anchors] corpus vacío: nada que medir.");
            0
        }
        Ok(Some((destino, anclajes))) => {
            informar(&anclajes, err);
            let _ = writeln!(err, "[anchors] → {}", destino.display());
            0
        }
        Err(m) => {
            let _ = writeln!(err, "[anchors] error: {m}");
            1
        }
    }
}

/// Punto de entrada del ejecutable: el entorno real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| ejecutar(args, entorno, out, err))
}
