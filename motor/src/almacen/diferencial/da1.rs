//! DA-1 aguas abajo: lo que escribe una operación a partir de una búsqueda de vecinos cuando el
//! corte de `k` cae DENTRO de un grupo de empate exacto de distancia.
//!
//! Qué pasa (caso real, guion `da1_corte_de_k`): `buildSemanticEdges` pide `k = max_per_node + 1`
//! vecinos de cada nodo y DESPUÉS descarta al propio nodo y a los no activos. Si el corte de `k`
//! deja fuera a parte de un grupo de vectores a distancia exactamente igual, Node (que los
//! devuelve por el hueco que ocuparon en `vec0`) y Rust (por id ascendente, DA-1) eligen
//! miembros distintos del grupo. Con `max_per_node = 1`, el nodo 19 ve a sí mismo y UNO de los
//! dos vectores idénticos 10 y 11: Node se queda con el 11 (activo: hay arista `(11, 19)`) y Rust
//! con el 10, que está supersedido y el filtrado posterior descarta. No es una arista de más en
//! Node por azar: es el MISMO empate de DA-1, y el filtro posterior convierte un vecino elegido
//! distinto en una fila que existe en un lado y no en el otro (24 aristas en Node, 23 en Rust).
//! Como las filas se insertan en orden de nodo, la fila que falta desplaza los `rowid` de las
//! siguientes.
//!
//! Regla ESTRICTA (lo demás es fallo): una diferencia de filas se ampara solo si
//! 1. toda fila común es idéntica (similitud al bit y `last_computed`) y todas las filas llevan el
//!    mismo `last_computed` (una sola marca por lote);
//! 2. CADA fila que sobra o falta es una pareja `(nodo, vecino)` donde el vecino pertenece al
//!    grupo de empate del corte de ese nodo (misma distancia, al bit, que el último vecino
//!    admitido, y el vecino que sigue al corte tiene esa misma distancia: el corte cae DENTRO del
//!    grupo), y su similitud es exactamente `1 - distancia` de ese grupo;
//! 3. la secuencia de las filas comunes, en orden de `rowid`, es la misma en los dos lados (los
//!    `rowid` y el orden de inserción solo cambian por las filas que faltan).
//!
//! Y el RESULTADO de la operación (`edges`, `nodes`, `sim_range`) debe ser consecuencia exacta de
//! las filas de cada lado: `edges` es su recuento y `sim_range` su mínimo y máximo.
//!
//! Los empates del corte los calcula este módulo con el mismo almacén de Rust (código de pruebas:
//! el producto no necesita saberlos). Las filas de Node vienen del fichero de referencia
//! (`filas` del paso, ver `comun_guion.mjs`).

use std::collections::{BTreeMap, HashSet};

use super::comparador::Contexto;
use super::operaciones::grafo::max_por_nodo;
use super::resultados::{comparar_valores, Comparacion};
use super::ErrorArnes;
use crate::almacen::esquema::Espacio;
use crate::almacen::grafo::NODOS_DE_ARISTAS;
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::CampoFila;
use crate::almacen::sqlite::Conexion;
use crate::almacen::Almacen;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// Operación a la que se aplica esta extensión de DA-1.
pub(super) const OP_ARISTAS: &str = "aristas_semanticas";

/// Tabla que escribe.
pub(super) const TABLA_ARISTAS: &str = "memory_semantic_edges";

const FILAS_DE_RUST: &str = "SELECT rowid, memory_id_a, memory_id_b, similarity, last_computed FROM memory_semantic_edges ORDER BY rowid";
const VECTORES_DE_TRIGGER: &str = "SELECT COUNT(*) FROM memory_vectors_trigger";

/// Una fila de `memory_semantic_edges`.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Arista {
    pub rowid: i64,
    pub a: IdMemoria,
    pub b: IdMemoria,
    pub similitud: f64,
    pub calculada: i64,
}

impl Arista {
    fn clave(&self) -> (IdMemoria, IdMemoria) {
        (self.a, self.b)
    }

    /// Igual en todo salvo el `rowid`; la similitud se compara por bits.
    fn mismo_contenido(&self, otra: &Arista) -> bool {
        self.clave() == otra.clave()
            && self.similitud.to_bits() == otra.similitud.to_bits()
            && self.calculada == otra.calculada
    }
}

/// Filas de Node de un paso (`[[rowid, a, b, similitud, last_computed], ...]`).
pub(super) fn aristas_de_json(j: &Json) -> Result<Vec<Arista>, ErrorArnes> {
    let malformada =
        || ErrorArnes::Formato("fila de aristas sin forma [rowid, a, b, sim, ts]".into());
    j.como_lista()
        .ok_or_else(malformada)?
        .iter()
        .map(|f| match f.como_lista() {
            Some([r, a, b, s, t]) => match (
                r.como_numero(),
                a.como_numero(),
                b.como_numero(),
                s.como_numero(),
                t.como_numero(),
            ) {
                (Some(r), Some(a), Some(b), Some(s), Some(t)) => Ok(Arista {
                    rowid: r as i64,
                    a: IdMemoria::desde_js(a).map_err(|_| malformada())?,
                    b: IdMemoria::desde_js(b).map_err(|_| malformada())?,
                    similitud: s,
                    calculada: t as i64,
                }),
                _ => Err(malformada()),
            },
            _ => Err(malformada()),
        })
        .collect()
}

/// Filas de Rust, nodos de la operación y número de vectores de trigger (para pedir TODOS los
/// vecinos y ver el grupo de empate completo).
fn leer_tabla_y_nodos(c: &Conexion) -> Result<(Vec<Arista>, Vec<IdMemoria>, usize), ErrorAlmacen> {
    let rust = c.preparar(FILAS_DE_RUST)?.filas(&[], |f| {
        Ok(Arista {
            rowid: f.entero(0)?,
            a: IdMemoria::leer(f, 1)?,
            b: IdMemoria::leer(f, 2)?,
            similitud: f.numero(3)?,
            calculada: f.entero(4)?,
        })
    })?;
    let nodos = c
        .preparar(NODOS_DE_ARISTAS)?
        .filas(&[], |f| IdMemoria::leer(f, 0))?;
    let total = c
        .preparar(VECTORES_DE_TRIGGER)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0)
        .max(0) as usize;
    Ok((rust, nodos, total))
}

/// Todo lo que el comparador necesita para decidir DA-1 en un paso de `aristas_semanticas`.
#[derive(Debug, Clone, Default)]
pub(super) struct EvidenciaDa1 {
    /// Filas de la tabla según Node, en orden de `rowid`.
    pub node: Vec<Arista>,
    /// Filas de la tabla según Rust, en orden de `rowid`.
    pub rust: Vec<Arista>,
    /// Parejas `(a, b)` que pueden diferir por un empate en el corte -> bits de su similitud.
    pub permitidas: BTreeMap<(IdMemoria, IdMemoria), u64>,
}

impl EvidenciaDa1 {
    /// Reúne la evidencia de un paso ya ejecutado en Rust: sus filas y los grupos de empate del
    /// corte de `k` de cada nodo.
    pub(super) fn reunir(
        almacen: &mut Almacen,
        args: &Json,
        node: Vec<Arista>,
    ) -> Result<EvidenciaDa1, ErrorArnes> {
        let (rust, nodos, total) = leer_tabla_y_nodos(&almacen.conexion)?;
        // El mismo `k` que la operación (`max_per_node + 1`: la búsqueda incluye al propio nodo).
        let k = max_por_nodo(args.campo("opciones").unwrap_or(&Json::Nulo)) + 1;
        let activos: HashSet<IdMemoria> = nodos.iter().copied().collect();
        let permitidas = almacen.leer(|l| {
            let mut permitidas = BTreeMap::new();
            for id in &nodos {
                let vecinos = l.vecinos_de(Espacio::Trigger, *id, total.max(k) + 1, None)?;
                // El corte cae DENTRO de un empate solo si el último admitido y el siguiente están a
                // la misma distancia exacta; si no, los dos lados admiten el mismo conjunto.
                let (Some(ultimo), Some(siguiente)) = (vecinos.get(k - 1), vecinos.get(k)) else {
                    continue;
                };
                if ultimo.distancia.to_bits() != siguiente.distancia.to_bits() {
                    continue;
                }
                let grupo = ultimo.distancia.to_bits();
                for n in vecinos.iter().filter(|n| n.distancia.to_bits() == grupo) {
                    if n.id == *id || !activos.contains(&n.id) {
                        continue;
                    }
                    // Misma expresión que `reconstruir_aristas_semanticas`: 1 - distancia en f64.
                    let sim = 1.0 - f64::from(n.distancia);
                    permitidas.insert(((*id).min(n.id), (*id).max(n.id)), sim.to_bits());
                }
            }
            Ok::<_, ErrorAlmacen>(permitidas)
        })?;
        Ok(EvidenciaDa1 {
            node,
            rust,
            permitidas,
        })
    }

    /// Aplica la regla de la cabecera a las filas. `Ok` si la diferencia de la tabla es
    /// exactamente consecuencia de empates en el corte de `k`; `Err` con el motivo si no.
    pub(super) fn filas_equivalentes(&self) -> Result<(), String> {
        let marcas: HashSet<i64> = self
            .node
            .iter()
            .chain(&self.rust)
            .map(|f| f.calculada)
            .collect();
        if marcas.len() > 1 {
            return Err("las filas no comparten un único last_computed".to_owned());
        }
        let en_node: BTreeMap<(IdMemoria, IdMemoria), &Arista> =
            self.node.iter().map(|f| (f.clave(), f)).collect();
        let en_rust: BTreeMap<(IdMemoria, IdMemoria), &Arista> =
            self.rust.iter().map(|f| (f.clave(), f)).collect();
        for (clave, fila) in &en_node {
            match en_rust.get(clave) {
                Some(otra) if !fila.mismo_contenido(otra) => {
                    return Err(format!("la fila común {clave:?} difiere en su contenido"));
                }
                Some(_) => {}
                None => self.comprobar_del_empate(clave, fila, "Node")?,
            }
        }
        for (clave, fila) in &en_rust {
            if !en_node.contains_key(clave) {
                self.comprobar_del_empate(clave, fila, "Rust")?;
            }
        }
        // Orden de las filas comunes: el mismo en los dos lados (si no, no es solo «faltan filas»).
        let comunes = |filas: &[Arista],
                       otro: &BTreeMap<(IdMemoria, IdMemoria), &Arista>|
         -> Vec<(IdMemoria, IdMemoria)> {
            filas
                .iter()
                .filter(|f| otro.contains_key(&f.clave()))
                .map(Arista::clave)
                .collect()
        };
        if comunes(&self.node, &en_rust) != comunes(&self.rust, &en_node) {
            return Err("las filas comunes están en otro orden de inserción".to_owned());
        }
        Ok(())
    }

    /// Una fila que solo está en un lado debe ser un vecino del grupo de empate del corte.
    fn comprobar_del_empate(
        &self,
        clave: &(IdMemoria, IdMemoria),
        fila: &Arista,
        lado: &str,
    ) -> Result<(), String> {
        match self.permitidas.get(clave) {
            Some(bits) if *bits == fila.similitud.to_bits() => Ok(()),
            Some(_) => Err(format!(
                "la fila {clave:?} solo de {lado} está en un empate pero su similitud no es 1 - distancia"
            )),
            None => Err(format!(
                "la fila {clave:?} solo de {lado} no pertenece a ningún empate del corte de k"
            )),
        }
    }

    /// ¿Es cada resultado la consecuencia exacta de sus filas, y coinciden en `nodes`? Es lo que
    /// permite amparar `edges` y `sim_range` distintos sin tolerar nada más.
    pub(super) fn resultado_coincide(&self, node: &Json, rust: &Json) -> bool {
        let nodos = node.campo("nodes").and_then(Json::como_numero);
        nodos.is_some()
            && nodos == rust.campo("nodes").and_then(Json::como_numero)
            && resultado_de_filas(&self.node, nodos.unwrap_or(0.0)) == *node
            && resultado_de_filas(&self.rust, nodos.unwrap_or(0.0)) == *rust
    }
}

/// El resultado que debe dar `buildSemanticEdges` con esas filas (`Graph.js:414-415`): `edges` es
/// el recuento y `sim_range` el mínimo y el máximo, o `null` sin filas.
fn resultado_de_filas(filas: &[Arista], nodos: f64) -> Json {
    let rango = filas.iter().map(|f| f.similitud).fold(None, |r, s| {
        Some(r.map_or((s, s), |(min, max): (f64, f64)| (min.min(s), max.max(s))))
    });
    objeto([
        ("edges", Json::Numero(filas.len() as f64)),
        ("nodes", Json::Numero(nodos)),
        (
            "sim_range",
            rango.map_or(Json::Nulo, |(min, max)| {
                objeto([("min", Json::Numero(min)), ("max", Json::Numero(max))])
            }),
        ),
    ])
}

/// ¿Tiene este paso evidencia de DA-1 y las filas la cumplen?
pub(super) fn filas_amparadas(ctx: &Contexto<'_>) -> bool {
    ctx.da1.is_some_and(|e| e.filas_equivalentes().is_ok())
}

/// ¿Difieren los dos valores solo en lo que DA-1 explica (`edges` y `sim_range`, derivados de las
/// filas)? Se apoya en [`EvidenciaDa1::resultado_coincide`]; con un resultado idéntico no hay nada
/// que amparar y devuelve `false`.
pub(super) fn resultado_amparado(ctx: &Contexto<'_>, node: &Json, rust: &Json) -> bool {
    comparar_valores(node, rust) != Comparacion::Igual
        && ctx
            .da1
            .is_some_and(|e| e.filas_equivalentes().is_ok() && e.resultado_coincide(node, rust))
}
