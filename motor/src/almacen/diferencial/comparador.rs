//! El COMPARADOR: decide, para cada paso del guion, si lo de Rust cuadra EXACTAMENTE con lo de
//! Node, si cada diferencia está amparada por una divergencia concreta del catálogo (y entonces
//! dice cuál) o si es un fallo. No hay cuarta posibilidad: una diferencia que ninguna divergencia
//! explica es un fallo, y el catálogo no se amplía desde aquí (se amplía en `catalogo.rs`, con la
//! aprobación del dueño).
//!
//! Qué compara en cada paso: el RESULTADO que devolvió la operación y el ESTADO de la base
//! tras ella (huella por tabla, contadores y vector por id; ver `estado.rs`).
//!
//! Cómo reconoce cada divergencia (la regla de cada una vive en `catalogo.rs`):
//! - DA-1 (resultado): una lista de vecinos que solo difiere en el orden dentro de grupos de
//!   distancia exactamente igual, y solo en las operaciones de vecinos.
//! - DA-2 (resultado y estado, 29/11/2026): SIN cota. Solo en `hermanas_enlazar`: el resultado de
//!   Node debe ser el de Rust con su similitud sustituida por la que Node calcula con los vectores
//!   exactos de Rust redondeados como `vec_to_json` (igualdad de bits del `f64`), y la huella de
//!   `memory_sibling_edges` debe ser la de Rust con esas mismas similitudes sustituidas. Ver
//!   `da2.rs`: una similitud alterada en 1e-7 ya no pasa.
//! - DA-1 aguas abajo (resultado y estado, 29/11/2026): `aristas_semanticas`. La diferencia de
//!   filas de `memory_semantic_edges` se ampara solo si CADA fila que sobra o falta es un vecino del
//!   grupo de empate del corte de `k` de su nodo y todo lo demás coincide (ver `da1.rs`); el
//!   resultado, solo si es consecuencia exacta de las filas de cada lado.
//! - DA-8a (resultado y estado, 5.1.0): lo mismo en `aristas_semanticas`, pero para las filas que
//!   SOBRAN en Rust porque las supersedidas se descartan antes del corte de `k`: cada una debe ser
//!   una vecina viva del corte filtrado y con la similitud exacta (ver `da1.rs`). Lo que Node
//!   escribe y Rust no sigue siendo solo DA-1.
//! - DA-3 (resultado): `cobertura_leccion` cuenta en Node los vectores de lesson huérfanos;
//!   se ampara solo si la diferencia es EXACTAMENTE el número de huérfanos que Node tiene
//!   registrados en ese momento, en `has_lesson_vectors` (y su `coverage_percent` derivado).
//! - DA-3 (resultado, vecinos de lesson; ampliada el 29/11/2026): la lista de Node sin los ids que
//!   Node tiene registrados como huérfanos de lesson debe ser prefijo EXACTO de la de Rust (mismos
//!   bits, mismo orden); solo en `vecinos` y `vecinos_de` sobre el espacio lesson.
//! - DA-3 (estado): en Node el vector de lesson de una memoria borrada sigue ahí (huérfano); en
//!   Rust no. Se ampara solo el id que Node tiene registrado como huérfano.
//! - DA-4 (resultado y estado): la operación falló en los dos lados, Node dejó la base cambiada
//!   (a medias) y Rust la dejó EXACTAMENTE como estaba.
//! - DA-5 (resultado y estado): Rust rechazó un vector con error tipado y no tocó nada.
//! - DA-6 (estado): Rust creó el vector de trigger de la memoria que el `cambio` pedía y Node,
//!   que hace un `UPDATE` sobre una fila inexistente, no.
//! - DA-12 (resultado, aprobada el 29/11/2026): la reflexión solo considera memorias con vector.
//!   Solo si la operación es `reflexion`, Node falló con el error EXACTO de
//!   sqlite-vec por una consulta nula, Rust devolvió un resultado y la base tiene alguna memoria
//!   activa sin vector de trigger. En cualquier otra combinación la diferencia es un fallo.
//! - MIG-2 (esquema de la base inicial): `user_version` y las tablas de vectores.
//!
//! Qué pasa DESPUÉS de una divergencia que deja los estados distintos (DA-3 nunca los alinea; las
//! de atomicidad dejan una fila de más en Node): lo que difiere queda en ARRASTRE. Mientras siga
//! distinto, se cuenta como arrastrado (el informe lo dice) y no vuelve a exigir una divergencia
//! nueva; en cuanto vuelve a coincidir, sale del arrastre. Una diferencia en otra tabla o en otro
//! id SÍ exige amparo propio. Límite aceptado y declarado: una tabla en arrastre no detecta un
//! segundo error en ESA misma tabla; por eso los casos de divergencia van en guiones propios y
//! cortos («casos conocidos», §10), no mezclados con los de paridad.

use std::collections::{BTreeMap, BTreeSet};

use super::catalogo::{
    Divergencia, OPS_ATOMICAS, OPS_CON_VECTOR, OPS_CUENTAN_LESSON, OPS_VECINOS, OP_CONTRADICCIONES,
    OP_REFLEXION, TIPO_VECTOR_INVALIDO,
};
use super::da1::{filas_amparadas, resultado_amparado, EvidenciaDa1, TABLA_ARISTAS};
use super::da2::{EmulacionDa2, OP_HERMANAS, TABLA_HERMANAS};
use super::estado::{diferencias, indice, Clave, Diferencia, Estado};
use super::resultados::{
    cobertura_sin_huerfanos, comparar_valores, contradicciones_con_pares_de_mas, es_error,
    mensaje_de_error, similitud_emulada_coincide, tipo_de_error, vecinos_equivalentes,
    vecinos_sin_huerfanos, Comparacion,
};
use crate::almacen::ciclo::MENSAJE_SIN_VECTOR;
use crate::almacen::esquema::{capas, trafico_colmena, vida_pendientes, Espacio};
use crate::json::Valor as Json;

/// Una diferencia amparada por una divergencia del catálogo.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Amparo {
    /// La divergencia que la explica.
    pub divergencia: Divergencia,
    /// Dónde apareció (`resultado`, `estado`, `esquema`).
    pub donde: &'static str,
    /// Qué se vio exactamente.
    pub detalle: String,
}

/// Una diferencia que ninguna divergencia explica.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Fallo {
    /// Dónde apareció (`resultado`, `estado`, `esquema`).
    pub donde: &'static str,
    /// Qué se vio exactamente.
    pub detalle: String,
}

/// Veredicto de un paso (o de la base inicial, que es el paso 0).
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct InformePaso {
    /// Número de paso desde 1; 0 es la comparación de la base inicial.
    pub numero: usize,
    /// Operación del paso (`""` en la base inicial).
    pub op: String,
    /// Diferencias amparadas, con su divergencia.
    pub amparos: Vec<Amparo>,
    /// Diferencias sin explicación.
    pub fallos: Vec<Fallo>,
    /// Cuántas diferencias de pasos anteriores siguen vivas (en arrastre).
    pub arrastradas: usize,
}

impl InformePaso {
    /// ¿Sin ningún fallo? (Puede haber amparos.)
    pub(super) fn cuadra(&self) -> bool {
        self.fallos.is_empty()
    }

    /// ¿Idéntico en todo, sin amparos ni arrastre?
    pub(super) fn es_exacto(&self) -> bool {
        self.fallos.is_empty() && self.amparos.is_empty() && self.arrastradas == 0
    }

    fn fallo(&mut self, donde: &'static str, detalle: String) {
        self.fallos.push(Fallo { donde, detalle });
    }

    fn amparo(&mut self, divergencia: Divergencia, donde: &'static str, detalle: String) {
        self.amparos.push(Amparo {
            divergencia,
            donde,
            detalle,
        });
    }
}

/// Qué se está comparando: el paso, su operación y sus argumentos.
#[derive(Debug, Clone, Copy)]
pub(super) struct Contexto<'a> {
    /// Número de paso desde 1.
    pub numero: usize,
    /// Operación.
    pub op: &'a str,
    /// Argumentos del guion (los necesita DA-6 para saber qué id tocaba el `cambio`).
    pub args: &'a Json,
    /// ¿Hay alguna memoria activa sin vector de trigger? Lo necesita DA-12 (reflexión); el jugador solo lo calcula para esa operación (en las demás vale `false`).
    pub activas_sin_vector: bool,
    /// Lo que DA-2 necesita demostrar este paso (similitud emulada y huella de la tabla de hermanas
    /// con las similitudes de Node); `None` si el jugador no tiene nada que aportar.
    pub da2: Option<&'a EmulacionDa2>,
    /// Filas de Node y de Rust de la tabla que escribe una búsqueda de vecinos y empates de su
    /// corte de `k`, para DA-1 aguas abajo; `None` si el paso no es de esa clase.
    pub da1: Option<&'a EvidenciaDa1>,
}

/// Comparador con memoria: recuerda el estado anterior (lo necesitan DA-4 y DA-5, que dicen «Rust
/// no tocó nada») y las diferencias en arrastre.
#[derive(Debug, Default)]
pub(super) struct Comparador {
    node_previo: Estado,
    rust_previo: Estado,
    /// Diferencia viva -> (divergencia que la amparó, paso en que apareció).
    arrastre: BTreeMap<Clave, (Divergencia, usize)>,
}

impl Comparador {
    /// Comparador vacío; la primera llamada debe ser [`Comparador::inicial`].
    pub(super) fn nuevo() -> Comparador {
        Comparador::default()
    }

    /// Compara la base recién montada (paso 0): el estado de Node frente al de Rust tras migrar.
    /// Aquí solo cabe DA-3 (los huérfanos que la migración descarta); lo demás es fallo. El
    /// esquema y `user_version` los compara [`comparar_esquema`], que es puro.
    pub(super) fn inicial(&mut self, node: &Estado, rust: &Estado) -> InformePaso {
        let ctx = Contexto {
            numero: 0,
            op: "",
            args: &Json::Nulo,
            activas_sin_vector: false,
            da2: None,
            da1: None,
        };
        let mut inf = InformePaso::default();
        self.comparar_estado(&ctx, node, rust, None, &mut inf);
        self.node_previo = node.clone();
        self.rust_previo = rust.clone();
        inf
    }

    /// Compara un paso: lo que devolvió la operación en cada lado y el estado en que dejó la base.
    pub(super) fn paso(
        &mut self,
        ctx: &Contexto<'_>,
        res_node: &Json,
        res_rust: &Json,
        node: &Estado,
        rust: &Estado,
    ) -> InformePaso {
        let mut inf = InformePaso {
            numero: ctx.numero,
            op: ctx.op.to_owned(),
            ..InformePaso::default()
        };
        let ambito = self.ambito_de(ctx, res_node, res_rust, node, rust);
        comparar_resultado(ctx, res_node, res_rust, node, ambito, &mut inf);
        self.comparar_estado(ctx, node, rust, ambito, &mut inf);
        self.node_previo = node.clone();
        self.rust_previo = rust.clone();
        inf
    }

    /// ¿Está todo el paso bajo DA-4 o DA-5? Son las dos divergencias que cambian a la vez el
    /// resultado y el estado, y ambas se reconocen por lo mismo: Rust no dejó huella.
    fn ambito_de(
        &self,
        ctx: &Contexto<'_>,
        res_node: &Json,
        res_rust: &Json,
        node: &Estado,
        rust: &Estado,
    ) -> Option<Divergencia> {
        let rust_intacto = rust.mismos_datos(&self.rust_previo);
        if OPS_CON_VECTOR.contains(&ctx.op)
            && tipo_de_error(res_rust) == Some(TIPO_VECTOR_INVALIDO)
            && rust_intacto
        {
            return Some(Divergencia::Da5);
        }
        if OPS_ATOMICAS.contains(&ctx.op)
            && es_error(res_node)
            && es_error(res_rust)
            && rust_intacto
            && !node.mismos_datos(&self.node_previo)
        {
            return Some(Divergencia::Da4);
        }
        None
    }

    /// Compara el estado tras el paso y clasifica cada diferencia.
    fn comparar_estado(
        &mut self,
        ctx: &Contexto<'_>,
        node: &Estado,
        rust: &Estado,
        ambito: Option<Divergencia>,
        inf: &mut InformePaso,
    ) {
        let difs = diferencias(node, rust);
        let vivas: BTreeSet<Clave> = difs.iter().map(Diferencia::clave).collect();
        // Lo que dejó de diferir sale del arrastre: si vuelve a diferir necesitará amparo nuevo.
        self.arrastre.retain(|k, _| vivas.contains(k));
        for d in difs {
            // DA-2 en la tabla de hermanas se vuelve a demostrar en CADA paso, también en arrastre:
            // el arrastre solo dice «sigue distinta», y una segunda diferencia en esa misma tabla
            // (un error real) quedaría escondida tras el redondeo ya amparado.
            match self.comparar_hermanas(&d, ctx) {
                VeredictoHermanas::Ajena => {}
                VeredictoHermanas::Nuevo => {
                    inf.amparo(Divergencia::Da2, "estado", d.describir());
                    continue;
                }
                VeredictoHermanas::Sigue => {
                    inf.arrastradas += 1;
                    continue;
                }
                VeredictoHermanas::Fallo => {
                    inf.fallo("estado", d.describir());
                    continue;
                }
            }
            if self.arrastre.contains_key(&d.clave()) {
                inf.arrastradas += 1;
                continue;
            }
            match reconocer(&d, ctx, node, ambito) {
                Some(da) => {
                    inf.amparo(da, "estado", d.describir());
                    self.arrastre.insert(d.clave(), (da, ctx.numero));
                }
                None => inf.fallo("estado", d.describir()),
            }
        }
    }
}

/// Qué dice DA-2 de una diferencia de estado.
enum VeredictoHermanas {
    /// No es de la tabla de hermanas (o la tiene otra divergencia en arrastre): camino normal.
    Ajena,
    /// Demostrada ahora por primera vez: amparo nuevo.
    Nuevo,
    /// Demostrada otra vez; ya estaba amparada por DA-2.
    Sigue,
    /// No demostrada: fallo.
    Fallo,
}

impl Comparador {
    /// DA-2 sobre la huella de `memory_sibling_edges`: se ampara solo si la huella de Node es la de
    /// Rust con las similitudes emuladas (ver [`EmulacionDa2::hermanas`]).
    fn comparar_hermanas(&mut self, d: &Diferencia, ctx: &Contexto<'_>) -> VeredictoHermanas {
        let Diferencia::Tabla {
            tabla,
            node: Some(esperada),
            rust: Some(_),
        } = d
        else {
            return VeredictoHermanas::Ajena;
        };
        if tabla != TABLA_HERMANAS {
            return VeredictoHermanas::Ajena;
        }
        let previa = self.arrastre.get(&d.clave()).map(|(da, _)| *da);
        // Un arrastre de OTRA divergencia (p. ej. DA-4) conserva su tratamiento de siempre.
        if previa.is_some_and(|da| da != Divergencia::Da2) {
            return VeredictoHermanas::Ajena;
        }
        let demostrada = ctx
            .da2
            .and_then(|e| e.hermanas.as_ref())
            .is_some_and(|h| h == esperada);
        if !demostrada {
            // Sin demostración no hay amparo, y el que hubiera en arrastre deja de valer.
            self.arrastre.remove(&d.clave());
            return VeredictoHermanas::Fallo;
        }
        if previa.is_some() {
            return VeredictoHermanas::Sigue;
        }
        self.arrastre
            .insert(d.clave(), (Divergencia::Da2, ctx.numero));
        VeredictoHermanas::Nuevo
    }
}

/// Compara el resultado de una operación en los dos lados.
fn comparar_resultado(
    ctx: &Contexto<'_>,
    node: &Json,
    rust: &Json,
    estado_node: &Estado,
    ambito: Option<Divergencia>,
    inf: &mut InformePaso,
) {
    let Comparacion::Distinta(ruta) = comparar_valores(node, rust) else {
        return; // idénticos
    };
    if let Some(da) = ambito {
        inf.amparo(da, "resultado", format!("resultado distinto en {ruta}"));
    } else if OPS_CUENTAN_LESSON.contains(&ctx.op)
        && cobertura_sin_huerfanos(
            node,
            rust,
            estado_node.huerfanos[indice(Espacio::Lesson)].len(),
        )
    {
        // DA-3: el recuento de Node incluye los huérfanos que tiene registrados en este instante.
        inf.amparo(
            Divergencia::Da3,
            "resultado",
            "el recuento de lesson de Node incluye sus vectores huérfanos".to_owned(),
        );
    } else if OPS_VECINOS.contains(&ctx.op)
        && ctx.args.campo("espacio").and_then(Json::como_texto) == Some(Espacio::Lesson.etiqueta())
        && vecinos_sin_huerfanos(node, rust, &estado_node.huerfanos[indice(Espacio::Lesson)])
    {
        // DA-3: un huérfano de lesson de Node ocupa un sitio entre sus `k` y Rust no lo tiene.
        inf.amparo(
            Divergencia::Da3,
            "resultado",
            "los vecinos de lesson de Node incluyen sus vectores huérfanos".to_owned(),
        );
    } else if let Some(da) = resultado_amparado(ctx, node, rust) {
        let motivo = match da {
            Divergencia::Da8a => {
                "las supersedidas se descartan antes del corte de k: la memoria conserva sus vecinas vivas, más aristas"
            }
            _ => "el corte de k cae dentro de un empate de distancia: otro vecino del grupo, otras aristas",
        };
        inf.amparo(da, "resultado", motivo.to_owned());
    } else if OPS_VECINOS.contains(&ctx.op) && vecinos_equivalentes(node, rust) {
        inf.amparo(
            Divergencia::Da1,
            "resultado",
            "empates exactos de distancia en otro orden".to_owned(),
        );
    } else if ctx.op == OP_CONTRADICCIONES && contradicciones_con_pares_de_mas(node, rust) {
        inf.amparo(
            Divergencia::Da8a,
            "resultado",
            "las supersedidas se excluyen antes del corte de k: Rust detecta pares vivos que Node perdía"
                .to_owned(),
        );
    } else if ctx.op == OP_REFLEXION
        && ctx.activas_sin_vector
        && mensaje_de_error(node) == Some(MENSAJE_SIN_VECTOR)
        && !es_error(rust)
    {
        // DA-12: Node falla por la memoria
        // sin vector y Rust la deja fuera de las candidatas. El estado no cambia en ningún lado.
        inf.amparo(
            Divergencia::Da12,
            "resultado",
            "Node falla por una candidata sin vector; Rust solo toma las que tienen vector"
                .to_owned(),
        );
    } else if ctx.op == OP_HERMANAS
        && ctx
            .da2
            .and_then(|e| e.similitud)
            .is_some_and(|e| similitud_emulada_coincide(node, rust, e))
    {
        // DA-2 demostrada: la diferencia es EXACTAMENTE el redondeo de `vec_to_json` (da2.rs).
        inf.amparo(
            Divergencia::Da2,
            "resultado",
            "la similitud de Node es la de los vectores redondeados como vec_to_json, bit a bit"
                .to_owned(),
        );
    } else {
        inf.fallo("resultado", format!("distinto en {ruta}"));
    }
}

/// Qué divergencia explica una diferencia de estado, si alguna. El orden va de lo más específico
/// (DA-3, DA-6, DA-2: miran el id o la tabla concretos) a lo más general (el ámbito del paso).
fn reconocer(
    d: &Diferencia,
    ctx: &Contexto<'_>,
    node: &Estado,
    ambito: Option<Divergencia>,
) -> Option<Divergencia> {
    match d {
        Diferencia::Vector {
            espacio,
            id,
            node: Some(_),
            rust: None,
        } if node.huerfanos[indice(*espacio)].contains(id) => return Some(Divergencia::Da3),
        Diferencia::Vector {
            espacio: Espacio::Trigger,
            id,
            node: None,
            rust: Some(_),
        } if ctx.op == "cambio" && id_de_args(ctx.args) == Some(*id) => {
            return Some(Divergencia::Da6)
        }
        Diferencia::Tabla { tabla, .. } if tabla == TABLA_ARISTAS => {
            // DA-1 o DA-8a, según lo que explique las filas (ver `da1.rs`); sin evidencia, nada.
            if let Some(da) = filas_amparadas(ctx) {
                return Some(da);
            }
        }
        _ => {}
    }
    ambito
}

/// `args.id` de un paso, si lo trae.
fn id_de_args(args: &Json) -> Option<i64> {
    args.campo("id")?.como_numero().map(|n| n as i64)
}

/// Compara `user_version` y el esquema normalizado de la base inicial.
///
/// `rust_esquema` son las líneas `tipo|nombre|tabla|sql` que devuelve `esquema_normalizado` de
/// Rust; las de las tablas de vectores (`memory_vectors_*`) se apartan porque son lo que la
/// migración 2 añade por diseño (MIG-2) y Node no tiene. Todo lo demás debe ser el MISMO
/// CONJUNTO de objetos con el mismo SQL.
///
/// El ORDEN de `sqlite_schema` no se exige: Rust compacta el fichero con `VACUUM` al cerrar la
/// migración (decisión 4 del dueño) y SQLite reescribe entonces el esquema (tablas primero, luego
/// índices y disparadores), así que el orden de creación de Node no sobrevive. No tiene efecto
/// observable (el esquema se identifica por nombre), y se anota como parte de MIG-2 en vez de
/// forzar un orden artificial.
pub(super) fn comparar_esquema(
    node_version: i64,
    node_esquema: &[String],
    rust_version: i64,
    rust_esquema: &[String],
    inf: &mut InformePaso,
) {
    let es_de_vectores = |l: &String| {
        Espacio::TODOS
            .iter()
            .any(|e| l.split('|').nth(2) == Some(e.tabla()))
    };
    let es_de_capas = |l: &String| {
        l.split('|')
            .nth(2)
            .is_some_and(|t| capas::TABLAS.contains(&t))
    };
    let es_de_pendientes = |l: &String| {
        l.split('|')
            .nth(2)
            .is_some_and(|t| vida_pendientes::TABLAS.contains(&t))
    };
    let es_de_trafico = |l: &String| {
        l.split('|')
            .nth(2)
            .is_some_and(|t| trafico_colmena::TABLAS.contains(&t))
    };
    let nuevos_trafico = rust_esquema.iter().filter(|l| es_de_trafico(l)).count();
    let nuevos_pendientes = rust_esquema.iter().filter(|l| es_de_pendientes(l)).count();
    let nuevos = rust_esquema.iter().filter(|l| es_de_vectores(l)).count();
    let nuevos_capas = rust_esquema.iter().filter(|l| es_de_capas(l)).count();
    // MIG-3: las dos columnas nuevas de `memories` se añaden al final de su `CREATE TABLE`; se
    // quitan para compararlo con el de Node, y si faltaran el esquema saldría distinto (fallo).
    const COLUMNAS_DE_LA_3: &str = ",capa TEXT,orden INTEGER)";
    let sin_la_3 = |l: &String| -> String {
        if l.starts_with("table|memories|memories|") {
            l.replace(COLUMNAS_DE_LA_3, ")")
        } else {
            l.clone()
        }
    };
    let rust_propio: Vec<String> = rust_esquema
        .iter()
        .filter(|l| {
            !es_de_vectores(l) && !es_de_capas(l) && !es_de_pendientes(l) && !es_de_trafico(l)
        })
        .map(sin_la_3)
        .collect();
    let rust_comparable: Vec<&String> = rust_propio.iter().collect();

    if (node_version, rust_version) == (1, 5) {
        inf.amparo(
            Divergencia::Mig2,
            "esquema",
            format!("user_version 1 -> 5 y {nuevos} objetos de esquema nuevos de las tablas de vectores"),
        );
        inf.amparo(
            Divergencia::Mig3,
            "esquema",
            format!("{nuevos_capas} objetos de esquema nuevos de las capas y las columnas capa y orden de memories"),
        );
        inf.amparo(
            Divergencia::Mig4,
            "esquema",
            format!("{nuevos_pendientes} objetos de esquema nuevos de la vida de los pendientes"),
        );
        inf.amparo(
            Divergencia::Mig5,
            "esquema",
            format!("{nuevos_trafico} objetos de esquema nuevos del tráfico de la Colmena"),
        );
    } else {
        inf.fallo(
            "esquema",
            format!("user_version: Node {node_version}, Rust {rust_version} (se esperaba 1 -> 5)"),
        );
    }
    let node_refs: Vec<&String> = node_esquema.iter().collect();
    let mut node_orden = node_refs.clone();
    let mut rust_orden = rust_comparable.clone();
    node_orden.sort();
    rust_orden.sort();
    if node_orden != rust_orden {
        let solo_node: Vec<&&String> = node_refs
            .iter()
            .filter(|l| !rust_comparable.contains(l))
            .collect();
        let solo_rust: Vec<&&String> = rust_comparable
            .iter()
            .filter(|l| !node_refs.contains(l))
            .collect();
        inf.fallo(
            "esquema",
            format!(
                "esquema distinto: {} objetos solo en Node {solo_node:?}, {} solo en Rust {solo_rust:?}",
                solo_node.len(),
                solo_rust.len(),
            ),
        );
    } else if node_refs != rust_comparable {
        inf.amparo(
            Divergencia::Mig2,
            "esquema",
            "mismos objetos y mismo SQL en otro orden de sqlite_schema (lo reescribe el VACUUM de la migración)"
                .to_owned(),
        );
    }
}
