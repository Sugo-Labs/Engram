//! La medida de 7.6: apretones completos con su entrega de 3 Sparks en el bucle local, para
//! decidir si basta un hilo (5.2: si un paso del hilo pasa de 50 ms, hace falta un segundo).
//!
//! Ignorada en la batería normal: tarda y su resultado es una cifra, no un veredicto. Se lanza a
//! mano con `cargo test --release --test colmena_rele_e2e -- --ignored --nocapture medida`.
//!
//! Qué se mide, con los instantes que el bróker anota en cada suceso (`t`, ms desde el arranque del bróker):
//! por sesión, el APRETÓN (del mensaje 1 al primer `datos` del respondedor, que solo sale tras
//! verificar el mensaje 3) y la ENTREGA (del mensaje 1 al acuse). Del hilo, el peor paso del núcleo
//! y el peor emparejado, que cuenta el propio enlace. La pregunta vista desde fuera incluye además
//! la espera de la orden en la cola, acotada por `tick` (20 ms): `red::espera` no despierta una
//! espera de socket desde la cola, y es el precio documentado en `enlace`.

use std::collections::HashMap;

use super::*;

/// Preguntas de la tanda. Cada una cuesta un `probe` al respondedor, que admite como mucho
/// `MAX_PROBES_POR_VENTANA` (64) por `VENTANA_DE_PROBES` (10 s, D-705) y contesta `tengo:false` al que
/// sobra: con más de 64 en la misma ventana la medida dejaría de recibir Sparks y fallaría.
const VUELTAS: usize = 60;

fn percentil(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    let i = ((v.len() as f64 * p).ceil() as usize).clamp(1, v.len()) - 1;
    v[i]
}

fn resumen(nombre: &str, v: &mut [f64]) {
    let p50 = percentil(v, 0.50);
    let p99 = percentil(v, 0.99);
    let max = percentil(v, 1.0);
    println!(
        "{nombre}: n={} p50={p50:.3} ms p99={p99:.3} ms peor={max:.3} ms",
        v.len()
    );
}

#[test]
#[ignore = "medida de 7.6: se lanza a mano"]
fn medida_de_apretones_y_entregas() {
    let broker = Broker::lanzar();
    let a = Nodo::conectado(&broker, "a@e2e.test", "7", false);
    let mut pared = Vec::with_capacity(VUELTAS);
    // Un solo respondedor para todas las preguntas: el lote se suelta al terminar su entrega (D-407),
    // así que el tope de preparados (256) ya no limita las preguntas por minuto.
    let b = Nodo::conectado(&broker, "b@e2e.test", "7", true);
    for _ in 0..VUELTAS {
        let t = Instant::now();
        let r = a.preguntar();
        pared.push(t.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(recibidos(&r), 3);
    }
    let c = b.estado().contadores;
    let peor_de_r = (c.paso_mas_lento_us, c.emparejado_mas_lento_us);
    assert!(broker.esperar_n(VUELTAS, "relay_cerrado", |c| texto(c, "motivo") == "acuse"));

    let pa = a.peer_id();
    let mut por_sesion: HashMap<String, (f64, Option<f64>, Option<f64>)> = HashMap::new();
    for r in broker.sucesos_de("relay") {
        let t = r.campo("t").and_then(Valor::como_numero).unwrap();
        let s = por_sesion
            .entry(texto(&r, "sesion"))
            .or_insert((t, None, None));
        let (de, fase) = (texto(&r, "de"), texto(&r, "fase"));
        if de != pa && fase == "datos" && s.1.is_none() {
            s.1 = Some(t);
        }
        if de == pa && fase == "datos" {
            s.2 = Some(t);
        }
    }
    let mut apreton: Vec<f64> = por_sesion
        .values()
        .filter_map(|s| s.1.map(|d| d - s.0))
        .collect();
    let mut entrega: Vec<f64> = por_sesion
        .values()
        .filter_map(|s| s.2.map(|d| d - s.0))
        .collect();
    println!("medida 7.6 ({VUELTAS} preguntas, 3 Sparks, bucle local)");
    resumen("apretón (mensaje 1 -> primer datos de R)", &mut apreton);
    resumen("entrega de 3 Sparks (mensaje 1 -> acuse)", &mut entrega);
    resumen("pregunta completa vista por quien pregunta", &mut pared);
    let c = a.estado().contadores;
    println!(
        "A (asker): peor paso del núcleo={:.3} ms",
        c.paso_mas_lento_us as f64 / 1000.0
    );
    println!(
        "B (respondedor): peor paso del núcleo={:.3} ms, peor emparejado={:.3} ms",
        peor_de_r.0 as f64 / 1000.0,
        peor_de_r.1 as f64 / 1000.0
    );
}
