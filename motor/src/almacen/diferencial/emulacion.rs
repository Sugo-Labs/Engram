//! Lo que Node escribía en `memories` y Rust ya no, EMULADO para comparar con sus oráculos
//! congelados (que fijan la huella SHA de la tabla entera y ya no se pueden regrabar). Es el ÚNICO
//! sitio que acepta esas diferencias, una regla por divergencia, para todos los arneses que
//! comparan esa huella:
//!
//! - D-728, [`igualar_tipo_del_alta`]: el alta escribe `type = 'memory'` y Node lo dejaba NULL (lo
//!   normalizaba en la apertura siguiente). Se emula volviendo a NULL SOLO las filas `'memory'`
//!   dadas de alta durante la prueba (id mayor que el [`ultimo_id`] inicial): las de la base
//!   inicial ya llevan `'memory'` en los dos lados (Node las normalizó al abrirla y Rust al
//!   migrarla), y volverlas NULL rompería la igualdad.
//! - D-729, [`igualar_fechas_del_reindexado`]: el reindexado no toca la fila y Node, por su
//!   `updateMemory`, reescribía `updated_at` (con la hora de la orden) y `content_hash` de cada
//!   memoria reindexada. Se emula esa escritura sobre las memorias que la orden reindexó.
//! - D-730, [`aplicar_exposicion_de_node`]: Rust cuenta la exposición solo de lo SERVIDO y Node la
//!   contaba en cada llamada al motor, antes del recorte del reranker, en los dos brazos del juez y
//!   en el recall de sombra del canario. Esta regla es distinta de las otras: la diferencia se
//!   APLICA de verdad a la base de la prueba (no se recalcula y se deshace), porque la exposición
//!   mueve la recencia y el recuento que puntúan los pasos siguientes; sin aplicarla, el resto del
//!   guion dejaría de ser comparable. Lo aplicado es exactamente lo que el motor anotó que Node
//!   habría refrescado menos lo que Rust refrescó (`recall::refresco::como_node`).
//!
//! Precisión (D-728 y D-729): la diferencia se acepta solo si la huella de Rust, recalculada tras la emulación, es
//! EXACTAMENTE la de Node; cualquier otra diferencia en `memories` (otra columna, otro valor, otra
//! fila) cambia esa huella y sigue fallando. La emulación corre en un punto de guardado que se
//! deshace: la base no cambia.
//!
//! Puerta: [`ultimo_id`], [`igualar_tipo_del_alta`], [`igualar_fechas_del_reindexado`] y
//! [`aplicar_exposicion_de_node`].

use super::estado::Estado;
use crate::almacen::esquema::huella::huella_tabla;
use crate::almacen::memorias::hash_de_contenido;
use crate::almacen::sqlite::{Conexion, NumeroJs};
use crate::almacen::{Almacen, IdMemoria};
use crate::cifra::hex_codificar;
use crate::error::ErrorAlmacen;

/// Tabla cuya huella fijan los oráculos.
const TABLA: &str = "memories";
/// Lo que Node guardaba en el alta: el tipo sin escribir.
const ALTA_COMO_NODE: &str = "UPDATE memories SET type = NULL WHERE type = 'memory' AND id > ?1";
const ULTIMO_ID: &str = "SELECT COALESCE(MAX(id), 0) FROM memories";
const CONTENIDO: &str = "SELECT trigger, lesson FROM memories WHERE id = ?1";
/// Lo que escribía `updateMemory` de Node en el reindexado (las mismas columnas y ligaduras que
/// `memorias::cambiar`).
const REINDEXADO_COMO_NODE: &str =
    "UPDATE memories SET content_hash = ?1, updated_at = ?2 WHERE id = ?3";

/// El id más alto de `memories` al empezar la prueba: las filas por encima son las altas de la
/// prueba, las únicas que Node guardaba sin tipo.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura.
pub(crate) fn ultimo_id(almacen: &Almacen) -> Result<i64, ErrorAlmacen> {
    Ok(almacen
        .conexion
        .preparar(ULTIMO_ID)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0))
}

/// D-728: si la tabla `memories` de `rust` difiere de la de `node` SOLO por el `type = 'memory'`
/// de las altas con id mayor que `inicial` (el [`ultimo_id`] al empezar; ver la cabecera),
/// sustituye en `rust` su huella por la de Node y devuelve `true`; si no, deja `rust` como está y
/// devuelve `false` (la diferencia la juzga después el catálogo de cada arnés).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla el punto de guardado, la emulación o la vuelta atrás.
pub(crate) fn igualar_tipo_del_alta(
    node: &Estado,
    rust: &mut Estado,
    almacen: &Almacen,
    inicial: i64,
) -> Result<bool, ErrorAlmacen> {
    igualar(node, rust, &almacen.conexion, |c| {
        c.preparar(ALTA_COMO_NODE)?.ejecutar(&[&inicial])?;
        Ok(())
    })
}

/// D-729: si la tabla `memories` de `rust` difiere de la de `node` SOLO por lo que el reindexado
/// de Node escribía en las memorias `reindexadas` (`updated_at` = `reloj`, el de la orden, y el
/// `content_hash` recalculado), sustituye en `rust` su huella por la de Node y devuelve `true`; si
/// no, deja `rust` como está y devuelve `false`. `c` es una conexión a la base ya reindexada.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla el punto de guardado, la emulación o la vuelta atrás.
pub(crate) fn igualar_fechas_del_reindexado(
    node: &Estado,
    rust: &mut Estado,
    c: &Conexion,
    reindexadas: &[IdMemoria],
    reloj: i64,
) -> Result<bool, ErrorAlmacen> {
    let ahora = NumeroJs::from(reloj);
    igualar(node, rust, c, |c| {
        for id in reindexadas {
            let id_js = NumeroJs::from(*id);
            let Some((trigger, lesson)) = c.preparar(CONTENIDO)?.una(&[&id_js], |f| {
                Ok((f.texto(0)?.to_owned(), f.texto(1)?.to_owned()))
            })?
            else {
                continue;
            };
            let hash = hash_de_contenido(&trigger, &lesson);
            c.preparar(REINDEXADO_COMO_NODE)?
                .ejecutar(&[&hash, &ahora, &id_js])?;
        }
        Ok(())
    })
}

/// D-730: aplica a la base de la prueba la exposición que Node habría contado y Rust no (ver la
/// cabecera), llamada a llamada y con el reloj y el desacople de cada una. Devuelve cuántas
/// exposiciones de más aplicó (0 si Rust contó lo mismo que Node).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura.
pub(crate) fn aplicar_exposicion_de_node(almacen: &mut Almacen) -> Result<usize, ErrorAlmacen> {
    let (de_node, servidas) = crate::recall::refresco::como_node::tomar();
    let mut por_consumir = servidas;
    let mut aplicadas = 0;
    for e in de_node {
        // Cada servida de Rust cubre UNA exposición de Node del mismo id; el resto es de más.
        let de_mas: Vec<IdMemoria> = e
            .ids
            .iter()
            .copied()
            .filter(|id| match por_consumir.iter().position(|s| s == id) {
                Some(i) => {
                    por_consumir.swap_remove(i);
                    false
                }
                None => true,
            })
            .collect();
        if de_mas.is_empty() {
            continue;
        }
        aplicadas += de_mas.len();
        almacen.escribir(|t| {
            crate::almacen::uso::refrescar_por_exposicion(t, &de_mas, e.ahora, e.desacople)
        })?;
    }
    Ok(aplicadas)
}

/// El esqueleto común: si `memories` difiere, aplica `emular` en un punto de guardado, toma la
/// huella, deshace y, si la huella emulada es la de Node, la pone en `rust`.
fn igualar(
    node: &Estado,
    rust: &mut Estado,
    c: &Conexion,
    emular: impl FnOnce(&Conexion) -> Result<(), ErrorAlmacen>,
) -> Result<bool, ErrorAlmacen> {
    let (Some(esperada), Some(propia)) = (node.tablas.get(TABLA), rust.tablas.get(TABLA)) else {
        return Ok(false);
    };
    if esperada == propia {
        return Ok(false);
    }
    let punto = c.punto()?;
    let recalculada = emular(c).and_then(|()| huella_tabla(c, TABLA));
    c.volver_al_punto(punto)?;
    let h = recalculada?;
    let como_node = (h.filas, hex_codificar(&h.huella));
    if &como_node != esperada {
        return Ok(false);
    }
    rust.tablas.insert(TABLA.to_owned(), como_node);
    Ok(true)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::almacen::{ModoAlmacen, Opciones};

    const ALTA: &str = "INSERT INTO memories(id, trigger, lesson, content_hash, created_at, updated_at, type) VALUES (?1, 'disparador', ?2, ?3, 0, 0, 'memory')";

    fn base(carpeta: &Carpeta) -> Almacen {
        let mut o = Opciones::nuevas(carpeta.fichero("t.db"));
        o.modo = ModoAlmacen::Mantenimiento;
        Almacen::abrir(o).unwrap().0
    }

    /// El estado que guardaría Node: el de Rust con `sql` aplicado y deshecho después.
    fn como_node(a: &Almacen, sql: &'static str) -> Estado {
        let punto = a.conexion.punto().unwrap();
        a.conexion.preparar(sql).unwrap().ejecutar(&[]).unwrap();
        let e = Estado::capturar(&a.conexion).unwrap();
        a.conexion.volver_al_punto(punto).unwrap();
        e
    }

    #[test]
    fn solo_acepta_el_tipo_de_las_altas_de_la_prueba() {
        let carpeta = Carpeta::nueva();
        let a = base(&carpeta);
        a.conexion
            .preparar(ALTA)
            .unwrap()
            .ejecutar(&[&1_i64, &"previa", &"h1"])
            .unwrap();
        let inicial = ultimo_id(&a).unwrap();
        assert_eq!(inicial, 1);
        a.conexion
            .preparar(ALTA)
            .unwrap()
            .ejecutar(&[&2_i64, &"nueva", &"h2"])
            .unwrap();
        let rust = Estado::capturar(&a.conexion).unwrap();

        // Node: el alta de la prueba sin tipo y la fila previa normalizada.
        let node = como_node(&a, "UPDATE memories SET type = NULL WHERE id = 2");
        let mut igualado = rust.clone();
        assert!(igualar_tipo_del_alta(&node, &mut igualado, &a, inicial).unwrap());
        assert_eq!(igualado.tablas.get(TABLA), node.tablas.get(TABLA));
        // La base no cambia: el recálculo se deshace.
        assert_eq!(Estado::capturar(&a.conexion).unwrap(), rust);

        // Si Node también guardaba NULL en la fila previa, no es la diferencia del alta.
        let node = como_node(&a, "UPDATE memories SET type = NULL");
        let mut igual = rust.clone();
        assert!(!igualar_tipo_del_alta(&node, &mut igual, &a, inicial).unwrap());
        assert_eq!(igual, rust);

        // Cualquier otra diferencia en la fila del alta sigue siendo diferencia.
        let node = como_node(
            &a,
            "UPDATE memories SET type = NULL, lesson = 'otra' WHERE id = 2",
        );
        let mut igual = rust.clone();
        assert!(!igualar_tipo_del_alta(&node, &mut igual, &a, inicial).unwrap());
        assert_eq!(igual, rust);
    }
}
