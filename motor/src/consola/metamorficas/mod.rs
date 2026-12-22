//! `engram metamorficas`: evaluación del recall por PROPIEDADES METAMÓRFICAS (porte de
//! `bin/test-metamorphic.js`).
//!
//! Idea (del testing metamórfico, inventado para el «problema del oráculo»): cuando no hay forma
//! honesta de saber «la respuesta correcta» porque el corpus lo escribió el propio modelo, no se
//! comprueba `f(consulta) == esperado` (circular) sino una RELACIÓN invariante entre dos
//! ejecuciones, `f(consulta)` y `f(T(consulta))`. El juicio es cero-LLM: el embebedor solo embebe
//! consultas y distractores, jamás decide relevancia.
//!
//! Propiedades, cada una en su módulo y en el orden en que Node las ejecuta: `supersede`,
//! `parafrasis`, `expansion` (antes de ruido y duplicados, para no medir sobre distractores),
//! `ruido` y `duplicados`. Todas usan las puertas del producto (recall, alta, aviso de
//! casi-duplicado); aquí no hay reglas de captura ni de ranking.
//!
//! Corre sobre una COPIA de la base (muta: inserta distractores, teje aristas, refresca
//! exposiciones) que se borra al acabar. Una tasa baja es un BUG real del recall o una falsa
//! invariante que hay que relajar: NUNCA se borra una propiedad por fallar.
//!
//! Códigos de salida: 0 hecho, 1 falló una propiedad al ejecutarse (no que no se cumpla: eso es
//! información), 2 error de uso, 3 la base no existe.
//!
//! Puerta pública: [`ejecutar`] y [`ejecutar_proceso`].

mod duplicados;
mod expansion;
mod informe;
mod parafrasis;
#[cfg(test)]
mod pruebas_diferenciales;
mod ruido;
mod sesion;
mod supersede;

use std::io::Write;
use std::path::PathBuf;

use crate::almacen::consola::{
    abrir_en_sin_anuncio, con_entorno_de_proceso, resolver_ruta, Entorno,
};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Opcion};
use crate::consola::base_temporal::{carpeta_de_copias, BaseTemporal};
use crate::herramientas::EntornoHerramientas;
use crate::recall::EntornoRecall;
use informe::Veredicto;
use sesion::Sesion;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "metamorficas",
    "propiedades metamórficas del recall (supersede, paráfrasis, expansión, ruido, duplicados)",
)
.con_detalle("Comprueba propiedades invariantes del recall sobre una copia de la base; no la muta.")
.con_opciones(&[Opcion::DB]);

/// Ejecuta las cinco propiedades en el orden de Node.
fn propiedades(s: &mut Sesion<'_>, out: &mut dyn Write) -> Result<(), String> {
    type Prueba = fn(&mut Sesion<'_>) -> Result<Veredicto, String>;
    let pruebas: [Prueba; 5] = [
        supersede::comprobar,
        parafrasis::comprobar,
        expansion::comprobar,
        ruido::comprobar,
        duplicados::comprobar,
    ];
    for prueba in pruebas {
        let v = prueba(s)?;
        let _ = write!(out, "{}", v.texto());
    }
    Ok(())
}

/// Ejecuta la orden con `args` (lo que sigue a `metamorficas`).
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let db = match GRAMATICA.leer(args, out, err) {
        Ok(l) => l.valor("db").map(PathBuf::from),
        Err(codigo) => return codigo,
    };
    let ruta = match resolver_ruta(db.as_deref(), entorno, err) {
        Ok(r) => r,
        Err(_) => return 3,
    };
    let fallo = |err: &mut dyn Write, m: &str| {
        let _ = writeln!(err, "{}ERROR:{} {m}", p.red, p.reset);
        1
    };
    // `_copia` se declara antes que la sesión: al salir se cierra el almacén y luego se borra.
    let copias = carpeta_de_copias((entorno.dir_datos)().as_deref(), &ruta);
    let copia = match BaseTemporal::copiar(&copias, &ruta, "metamorficas") {
        Ok(c) => c,
        Err(m) => return fallo(err, &m),
    };
    // Sin anuncio de migración: lo migrado es la copia temporal, que se borra al acabar.
    let almacen = match abrir_en_sin_anuncio(copia.ruta(), ModoAlmacen::Mantenimiento, entorno) {
        Ok((a, _)) => a,
        Err(e) => return fallo(err, &e.mensaje_cliente()),
    };
    let organicos = (entorno.umbrales_organicos)();
    let mut sesion = Sesion {
        almacen,
        consultas: entorno.consultas,
        documentos: entorno.documentos,
        recall: EntornoRecall::nuevo(entorno.config.clone(), organicos),
        captura: EntornoHerramientas::nuevo(entorno.config, organicos.as_ref(), None),
        ahora: (entorno.reloj)(),
    };
    let _ = writeln!(
        out,
        "── Propiedades metamórficas (evaluación sin oráculo, no-circular) ──"
    );
    // Calienta el modelo antes de medir y saca a la luz un modelo ausente con un mensaje claro.
    if let Err(e) = entorno.consultas.vector_de_consulta("warmup del modelo") {
        return fallo(err, &e.to_string());
    }
    if let Err(m) = propiedades(&mut sesion, out) {
        return fallo(err, &m);
    }
    let _ = writeln!(
        out,
        "\n— Lectura: una propiedad con tasa baja es o un BUG real del retrieval, o una\n  FALSA invariante que hay que relajar. NUNCA se borra un test por fallar. —"
    );
    drop(sesion);
    drop(copia);
    0
}

/// Punto de entrada del ejecutable: el entorno real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| ejecutar(args, entorno, out, err))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::argumentos::Lectura;

    #[test]
    fn argumentos() {
        let a =
            |x: &[&str]| GRAMATICA.analizar(&x.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert!(matches!(a(&[]), Lectura::Leidos(_)));
        match a(&["--db", "x"]) {
            Lectura::Leidos(l) => assert_eq!(l.valor("db"), Some("x")),
            otra => panic!("{otra:?}"),
        }
        assert!(matches!(a(&["--db"]), Lectura::Uso { .. }));
        assert!(matches!(a(&["--nada"]), Lectura::Uso { .. }));
        assert!(matches!(a(&["-h"]), Lectura::Ayuda(_)));
    }
}
