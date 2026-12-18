#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba de extremo a extremo del recall con el reranker REAL (necesita el modelo):
//! un recall sintetico de 36 candidatos pasa por `rerank_o_pasar` con el modelo cargado a
//! traves de `ProveedorReranker`, y el orden final se compara con el que da `src/reranker.js`
//! de Node (`rerankOrPassthrough`, GGUF en CPU) guardado en `tests/datos/reranker_recall.json`
//! (la generó `tests/datos/gen_reranker_recall.mjs`, retirado con Node, D-724; todo sintetico, sin datos personales).
//!
//! Varios escenarios de entorno (modo `replace`/`rrf`, tramo y recorte, valores basura) que
//! ejercitan el tramo, la cola intacta y el recorte de la lesson. Variable de entorno de
//! pruebas: `ENGRAM_PRUEBAS_GGUF_RERANKER` (ver `tests/reranker_comun/mod.rs`). Sin ella
//! fallan (saltarse en silencio dejaría la paridad sin verificar); las máquinas sin el modelo
//! (la integración continua) renuncian a propósito con `ENGRAM_PRUEBAS_SIN_MODELOS=1` y cada prueba
//! omitida deja un aviso `OMITIDA` por la salida de error (regla: `tests/comun/sin_modelos.rs`).
//!
//! Criterio de orden: las puntuaciones de Rust y de Node difieren por redondeo (f32 con otro
//! orden de sumas), asi que dos candidatos con puntuaciones casi iguales pueden intercambiarse
//! sin que sea un fallo. Se mide en logit. Se exige: (1) cada puntuacion a menos de
//! `TOLERANCIA` de la de Node; (2) en modo `replace`, todo par cuya puntuacion en Node
//! difiera en mas de `SEPARACION` queda en el mismo orden; (3) la cola y el reparto de ids
//! entre tramo y cola, identicos; (4) el orden EXACTO de Node cuando ningun par esta a menos
//! de `SEPARACION` (en `rrf`, cuando no hay empates entre rangos del reranker).
//!
//! La paridad con Node puntua el tramo ENTERO (Node no tiene presupuesto): fija
//! `PresupuestoProcesador::SinLimite`. La politica G-1 (solo los primeros documentos que caben
//! en el presupuesto del procesador) tiene su propia prueba con el modelo.

mod embeddings_comun;
mod reranker_comun;

use embeddings_comun::{leer_json, sin_modelos};
use engram_motor::inferencia::dispositivo::{PresupuestoProcesador, DOCUMENTOS_MAXIMOS_PROCESADOR};
use engram_motor::json::Valor;
use engram_motor::reranker::{
    rerank_o_pasar, texto_documento, Ajustes, CandidatoRerank, Opciones, ProveedorReranker,
};
use reranker_comun::{ruta_gguf_reranker, GGUF_RERANKER};
use std::path::PathBuf;

/// Escenario cuyo entorno lleva basura numérica (`12abc`, `-3`): Node leía `parseInt` y usaba el
/// tramo 12; el motor, por el lector único de números (D-731), descarta el valor que el catálogo no
/// admite y usa los de por defecto. La grabación de Node para ese escenario ya no es la referencia
/// (el motor está bien, la referencia es la que quedó desfasada): DIVERGENCIA DELIBERADA, y su
/// resultado debe ser el del escenario [`REFERENCIA_POR_DEFECTO`], que usa esos mismos valores.
/// El JSON grabado no se toca.
const ESCENARIO_BASURA: &str = "rrf_tramo12_basura";
/// Escenario con los valores por defecto del modo `rrf`: la referencia de [`ESCENARIO_BASURA`].
const REFERENCIA_POR_DEFECTO: &str = "rrf";

/// Error maximo admitido de una puntuacion frente a Node, en logit (lo medido es 4,5e-2: el
/// error de redondeo del reranker de Node frente al de Rust, que no son el mismo orden de sumas).
const TOLERANCIA: f64 = 1e-1;
/// Diferencia de logit en Node a partir de la cual el orden relativo de dos candidatos es exigible
/// (mas del doble del error medido: dos puntuaciones separadas por menos podrian cruzarse).
const SEPARACION: f64 = 2.5e-1;

/// Logit de una puntuacion en (0, 1), acotado para que 0 y 1 exactos (saturacion en f32) no
/// den infinito.
fn logit(p: f64) -> f64 {
    let p = p.clamp(1e-30, 1.0 - 1e-7);
    (p / (1.0 - p)).ln()
}

struct Candidato {
    trigger: String,
    lesson: String,
}

impl CandidatoRerank for Candidato {
    fn trigger(&self) -> &str {
        &self.trigger
    }
    fn lesson(&self) -> &str {
        &self.lesson
    }
}

fn texto(v: &Valor, campo: &str) -> String {
    v.campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_else(|| panic!("falta el texto '{campo}'"))
        .to_string()
}

fn candidatos(ref_: &Valor) -> Vec<Candidato> {
    ref_.campo("candidatos")
        .and_then(Valor::como_lista)
        .unwrap()
        .iter()
        .map(|c| Candidato {
            trigger: texto(c, "trigger"),
            lesson: texto(c, "lesson"),
        })
        .collect()
}

#[test]
fn el_orden_final_del_recall_coincide_con_node() {
    if sin_modelos::omitir_si_falta(
        "el_orden_final_del_recall_coincide_con_node",
        &[GGUF_RERANKER],
    ) {
        return;
    }
    let referencia = leer_json(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/datos/reranker_recall.json"),
    );
    let consulta = texto(&referencia, "consulta");
    let proveedor = ProveedorReranker::nuevo(ruta_gguf_reranker(), Opciones::default());
    let escenarios = referencia
        .campo("escenarios")
        .and_then(Valor::como_lista)
        .unwrap();
    assert!(escenarios.len() >= 4);
    for esc in escenarios {
        let nombre = texto(esc, "nombre");
        let env = esc.campo("env").unwrap();
        // El entorno es el del escenario (con su basura, que es lo que se prueba); lo que se
        // espera, en el caso divergente, es lo que Node dio con los valores por defecto.
        let esperado = if nombre == ESCENARIO_BASURA {
            escenarios
                .iter()
                .find(|e| texto(e, "nombre") == REFERENCIA_POR_DEFECTO)
                .unwrap()
        } else {
            esc
        };
        let valor = |k: &str| env.campo(k).and_then(Valor::como_texto);
        let ajustes = Ajustes {
            presupuesto_cpu: PresupuestoProcesador::SinLimite,
            ..Ajustes::desde_valores(
                valor("ENGRAM_RERANK_POOL"),
                valor("ENGRAM_RERANK_TRUNC"),
                valor("ENGRAM_RERANK_MODE"),
            )
        };
        let r = rerank_o_pasar(&proveedor, &consulta, candidatos(&referencia), &ajustes);
        assert!(r.aplicado, "{nombre}: no se reordeno ({:?})", r.aviso);
        assert!(r.aviso.is_none());

        let ids_node: Vec<usize> = esperado
            .campo("orden")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .map(|x| x.como_numero().unwrap() as usize)
            .collect();
        let puntos_node: Vec<Option<f64>> = esperado
            .campo("puntuaciones")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .map(Valor::como_numero)
            .collect();
        // El id de cada candidato es su posicion densa original; Rust no lo guarda, asi
        // que se reconstruye por el texto (los triggers son unicos).
        let originales = candidatos(&referencia);
        let ids_rust: Vec<usize> = r
            .lista
            .iter()
            .map(|c| {
                originales
                    .iter()
                    .position(|o| o.trigger == c.elemento.trigger && o.lesson == c.elemento.lesson)
                    .unwrap()
            })
            .collect();
        assert_eq!(ids_rust.len(), ids_node.len(), "{nombre}");

        // (3) El tramo y la cola: los mismos ids, y la cola intacta y sin puntuacion.
        let tramo = puntos_node.iter().filter(|p| p.is_some()).count();
        let mut a: Vec<usize> = ids_rust[..tramo].to_vec();
        let mut b: Vec<usize> = ids_node[..tramo].to_vec();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b, "{nombre}: distinto reparto del tramo");
        assert_eq!(
            ids_rust[tramo..],
            ids_node[tramo..],
            "{nombre}: la cola cambio"
        );
        assert!(r.lista[tramo..].iter().all(|c| c.rerank_score.is_none()));

        // (1) Puntuaciones por id, medidas en LOGIT (la sigmoide aplasta las diferencias de
        // los candidatos irrelevantes, que puntuan 1e-5 con diferencias de 1e-7 que el
        // ruido de redondeo ya mueve; en logit el ruido es uniforme).
        let mut node_por_id = vec![f64::NAN; ids_node.len()];
        for (pos, id) in ids_node.iter().enumerate() {
            if let Some(p) = puntos_node[pos] {
                node_por_id[*id] = logit(p);
            }
        }
        let mut maximo = 0.0f64;
        for (pos, id) in ids_rust.iter().enumerate().take(tramo) {
            let propio = logit(r.lista[pos].rerank_score.unwrap());
            maximo = maximo.max((propio - node_por_id[*id]).abs());
        }
        assert!(
            maximo < TOLERANCIA,
            "{nombre}: error de puntuacion {maximo} (logit)"
        );

        // (2) y (4): el orden. Por puntuacion de Node, de mayor a menor, los ids del tramo; si
        // entre dos consecutivos hay menos de SEPARACION, un intercambio no seria un fallo.
        let mut por_puntuacion: Vec<usize> = ids_node[..tramo].to_vec();
        por_puntuacion.sort_by(|a, b| node_por_id[*b].total_cmp(&node_por_id[*a]));
        let separados = por_puntuacion
            .windows(2)
            .all(|w| (node_por_id[w[0]] - node_por_id[w[1]]).abs() > SEPARACION);
        let con_fusion = env.campo("ENGRAM_RERANK_MODE").is_some();
        if !con_fusion {
            // replace: todo par separado en Node conserva su orden relativo en Rust.
            for i in 0..tramo {
                for j in (i + 1)..tramo {
                    let (pi, pj) = (node_por_id[ids_node[i]], node_por_id[ids_node[j]]);
                    if (pi - pj).abs() > SEPARACION {
                        let qi = ids_rust.iter().position(|x| *x == ids_node[i]).unwrap();
                        let qj = ids_rust.iter().position(|x| *x == ids_node[j]).unwrap();
                        assert!(
                            qi < qj,
                            "{nombre}: orden invertido entre {} y {} (Node {pi:.3} y {pj:.3})",
                            ids_node[i],
                            ids_node[j]
                        );
                    }
                }
            }
        }
        let exacto = ids_rust == ids_node;
        eprintln!(
            "{nombre}: tramo={tramo} error maximo de puntuacion (logit)={maximo:.2e} orden exacto={exacto} (exigible={separados})"
        );
        // Con TODAS las puntuaciones separadas (en rrf lo que cuenta es el rango del
        // reranker, que no cambia mientras ninguna pareja se acerque al empate) el orden
        // final debe ser EXACTAMENTE el de Node.
        if separados {
            assert_eq!(
                ids_rust, ids_node,
                "{nombre}: el orden final difiere de Node"
            );
        }
    }
}

/// Politica G-1 con el modelo real calculando en el procesador (hoy la unica via; cuando el
/// reranker elija dispositivo, esta prueba debe fijar el procesador). Solo se reordenan los
/// PRIMEROS candidatos densos que caben en el presupuesto y el resto queda en su orden; la
/// medida del coste se toma una vez y sobrevive a soltar el modelo, asi que el tramo no cambia
/// de un recall a otro.
///
/// Los presupuestos NO son milisegundos fijos: la causa de que la prueba fallase con la maquina
/// cargada es que el coste por token es de la maquina y un tope a pelo (600 ms) caia a veces por
/// debajo de lo que cuestan dos documentos. Se mide el coste con el propio producto (un primer
/// recall con presupuesto holgado) y cada presupuesto se deduce de el y de los tokens reales de
/// cada pareja, de modo que el numero esperado de documentos no depende de la velocidad.
#[test]
fn en_el_procesador_solo_se_reordenan_los_primeros_que_caben_en_el_presupuesto() {
    if sin_modelos::omitir_si_falta(
        "en_el_procesador_solo_se_reordenan_los_primeros_que_caben_en_el_presupuesto",
        &[GGUF_RERANKER],
    ) {
        return;
    }
    let referencia = leer_json(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/datos/reranker_recall.json"),
    );
    let consulta = texto(&referencia, "consulta");
    let originales = candidatos(&referencia);
    let densos: Vec<String> = originales.iter().map(|c| c.trigger.clone()).collect();
    let proveedor = ProveedorReranker::nuevo(ruta_gguf_reranker(), Opciones::default());
    let ajustes = Ajustes::default();
    assert_eq!(ajustes.presupuesto_cpu, PresupuestoProcesador::Ms(600));
    let con_presupuesto = |ms: u64| Ajustes {
        presupuesto_cpu: PresupuestoProcesador::Ms(ms),
        ..Ajustes::default()
    };
    let reordenados = |r: &engram_motor::reranker::ResultadoRerank<Candidato>| {
        let n = r.lista.iter().filter(|c| c.rerank_score.is_some()).count();
        let triggers: Vec<&str> = r
            .lista
            .iter()
            .map(|c| c.elemento.trigger.as_str())
            .collect();
        // El tramo son los n primeros densos (en otro orden) y la cola, el resto en su orden.
        let mut tramo = triggers[..n].to_vec();
        tramo.sort_unstable();
        let mut primeros: Vec<&str> = densos[..n].iter().map(String::as_str).collect();
        primeros.sort_unstable();
        assert_eq!(tramo, primeros, "el tramo no son los primeros densos");
        assert_eq!(
            triggers[n..],
            densos[n..].iter().map(String::as_str).collect::<Vec<_>>()[..],
            "la cola cambio"
        );
        n
    };

    // Presupuesto holgado: caben todos los que el tope de documentos permite, y de paso el
    // producto toma la medida del coste.
    let holgado = con_presupuesto(600_000);
    let r = rerank_o_pasar(&proveedor, &consulta, candidatos(&referencia), &holgado);
    assert!(r.aplicado, "no se reordeno ({:?})", r.aviso);
    assert_eq!(reordenados(&r), DOCUMENTOS_MAXIMOS_PROCESADOR);
    let coste = proveedor
        .coste_procesador()
        .expect("el coste se mide en el primer recall con presupuesto");

    // Coste estimado acumulado de los k primeros documentos, con los tokens reales de cada
    // pareja (la misma cuenta que hace G-1, sobre el mismo coste ya medido).
    let reranker = proveedor.obtener().unwrap();
    let tokens: Vec<usize> = originales
        .iter()
        .map(|c| {
            let doc = texto_documento(&c.trigger, &c.lesson, ajustes.trunc);
            reranker.tokenizar_pareja(&consulta, &doc).unwrap().len()
        })
        .collect();
    let acumulado = |k: usize| coste.ms(tokens[..k].iter().sum());
    // Un presupuesto entero en el que caben exactamente `k` documentos y no `k + 1`.
    let presupuesto_para = |k: usize| {
        let (cabe, no_cabe) = (acumulado(k), acumulado(k + 1));
        let ms = ((cabe + no_cabe) / 2.0).floor() as u64;
        assert!(
            ms >= 1 && cabe <= ms as f64 && (ms as f64) < no_cabe,
            "no hay un presupuesto entero entre {cabe} y {no_cabe} ms"
        );
        ms
    };

    let tres = con_presupuesto(presupuesto_para(3));
    let r = rerank_o_pasar(&proveedor, &consulta, candidatos(&referencia), &tres);
    assert!(r.aplicado, "no se reordeno ({:?})", r.aviso);
    let n = reordenados(&r);
    assert_eq!(n, 3, "caben exactamente 3 documentos en el presupuesto");
    eprintln!(
        "G-1: {:.3} ms por token, {n} documentos reordenados en {} ms (presupuesto {} ms)",
        coste.ms(1),
        r.ms,
        presupuesto_para(3)
    );

    // Una medida por proceso: soltar el modelo y recargarlo no la repite ni cambia el tramo.
    proveedor.liberar();
    let r2 = rerank_o_pasar(&proveedor, &consulta, candidatos(&referencia), &tres);
    assert_eq!(proveedor.coste_procesador(), Some(coste));
    assert_eq!(reordenados(&r2), n);

    // Un presupuesto en el que no caben 2 documentos (solo 1): orden denso y el recall lo dice.
    let estrecho = con_presupuesto(presupuesto_para(1));
    let r3 = rerank_o_pasar(&proveedor, &consulta, candidatos(&referencia), &estrecho);
    assert!(!r3.aplicado);
    let aviso = r3.aviso.as_deref().expect("debe decir por que no reordena");
    assert!(aviso.contains("orden por similitud"), "{aviso}");
    assert_eq!(reordenados(&r3), 0);
    proveedor.liberar();
}

#[test]
fn modelo_ausente_el_recall_sigue_con_el_orden_denso() {
    let referencia = leer_json(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/datos/reranker_recall.json"),
    );
    let proveedor = ProveedorReranker::nuevo(
        PathBuf::from("modelo-que-no-existe.gguf"),
        Opciones::default(),
    );
    let r = rerank_o_pasar(
        &proveedor,
        &texto(&referencia, "consulta"),
        candidatos(&referencia),
        &Ajustes::default(),
    );
    assert!(!r.aplicado);
    let aviso = r.aviso.expect("debe dejar constancia del fallo");
    assert!(aviso.starts_with("[engram] reranker no disponible; recall sin re-rankear: "));
    let orden: Vec<&str> = r
        .lista
        .iter()
        .map(|c| c.elemento.trigger.as_str())
        .collect();
    let densos: Vec<String> = candidatos(&referencia)
        .into_iter()
        .map(|c| c.trigger)
        .collect();
    assert_eq!(orden, densos.iter().map(String::as_str).collect::<Vec<_>>());
}

#[test]
fn una_pareja_que_no_cabe_degrada_sin_romper_el_recall() {
    if sin_modelos::omitir_si_falta(
        "una_pareja_que_no_cabe_degrada_sin_romper_el_recall",
        &[GGUF_RERANKER],
    ) {
        return;
    }
    // Contexto minimo: cualquier pareja real lo excede y el lote se rechaza entero, como
    // `rankAll`; el recall debe seguir con el orden denso.
    let referencia = leer_json(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/datos/reranker_recall.json"),
    );
    let proveedor = ProveedorReranker::nuevo(
        ruta_gguf_reranker(),
        Opciones {
            contexto: 8,
            ..Opciones::default()
        },
    );
    let r = rerank_o_pasar(
        &proveedor,
        &texto(&referencia, "consulta"),
        candidatos(&referencia),
        &Ajustes::default(),
    );
    assert!(!r.aplicado && r.aviso.is_some());
    assert!(r.lista.iter().all(|c| c.rerank_score.is_none()));
    assert!(proveedor.esta_cargado());
    proveedor.liberar();
    assert!(!proveedor.esta_cargado());
}
