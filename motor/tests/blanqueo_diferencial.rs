#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL del blanqueo (`motor::recall::blanqueo`) contra `src/whiten.js` REAL.
//!
//! `tests/datos/gen_blanqueo.mjs` crea con el almacén de Node tres bases (1, 7 y 45 vectores
//! activos, más dos supersedidas en cada una), pide a `getWhitening` la transformación con
//! `k` = 0, 1, 2, 3, 1,5 y -1 y aplica `applyWhiten` y `whitenDot` a tres consultas y a cada vector
//! del corpus. Rust abre esas bases, lee el corpus con `vectores_de_activas` y compara al bit el
//! orden de los ids, la media, las componentes, las consultas blanqueadas y las similitudes. Los
//! vectores tienen 6 decimales exactos, así que DA-2 no interviene. Compara además el arranque de
//! las componentes (`Math.sin` guardado en `f32`) con `sin_f32`.
//!
//! Oráculo CONGELADO: `tests/datos/blanqueo_node.json`, grabado el 2026-12-10 con `congelar_bases.mjs` a partir de
//! `gen_blanqueo.mjs` (Node 24): la referencia que escribía el generador y sus bases como volcados que
//! `comun::congelado::cargar_bases` reconstruye en la carpeta de la prueba. Ya no lanza `node`; tras
//! borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando
//! el diff. Plataforma: independiente.

mod comun;

use comun::congelado::cargar_bases;
use comun::{dir_temporal, Limpieza};
use engram_motor::almacen::recuperacion::vectores_de_activas;
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::config::Config;
use engram_motor::inferencia::matematicas::sin_f32;
use engram_motor::json::Valor;
use engram_motor::recall::{producto_escalar, resolver_componentes, Blanqueo};

fn numeros(v: &Valor) -> Vec<f64> {
    v.como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_numero().unwrap())
        .collect()
}

fn f32s(v: &Valor) -> Vec<f32> {
    numeros(v).into_iter().map(|x| x as f32).collect()
}

/// Igualdad al bit de dos listas de `f32` (las de Node llegan como `double` exactos del `f32`).
fn iguales_f32(rust: &[f32], node: &[f32], que: &str) {
    assert_eq!(rust.len(), node.len(), "longitud de {que}");
    for (i, (a, b)) in rust.iter().zip(node).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "{que}[{i}]: {a} frente a {b}");
    }
}

#[test]
fn blanqueo_como_whiten_js() {
    let dir = dir_temporal("blanqueo");
    let _limpieza = Limpieza(dir.clone());
    let referencia = cargar_bases("blanqueo_node.json", &dir);

    let senos = f32s(referencia.campo("senos").unwrap());
    let nuestros: Vec<f32> = (0..senos.len()).map(|i| sin_f32((i + 1) as f32)).collect();
    iguales_f32(&nuestros, &senos, "arranque Math.sin");

    let sin_entorno = Config::desde_pares([("X", "1")]);
    let mut comparadas = 0;
    for base in referencia
        .campo("bases")
        .and_then(Valor::como_lista)
        .unwrap()
    {
        let nombre = base.campo("nombre").and_then(Valor::como_texto).unwrap();
        let mut almacen = Almacen::abrir(Opciones::nuevas(dir.join(format!("{nombre}.db"))))
            .unwrap()
            .0;
        let (corpus, dimension) = almacen
            .leer(|l| Ok((vectores_de_activas(l)?, l.dimension())))
            .unwrap();
        let ids: Vec<f64> = corpus.iter().map(|(id, _)| id.valor() as f64).collect();
        let vectores: Vec<Vec<f32>> = corpus.into_iter().map(|(_, v)| v).collect();
        let consultas: Vec<Vec<f32>> = base
            .campo("consultas")
            .and_then(Valor::como_lista)
            .unwrap()
            .iter()
            .map(f32s)
            .collect();
        for t in base
            .campo("transformaciones")
            .and_then(Valor::como_lista)
            .unwrap()
        {
            let k = t.campo("k").and_then(Valor::como_numero).unwrap();
            let que = format!("{nombre}, k = {k}");
            assert_eq!(
                ids,
                numeros(t.campo("ids").unwrap()),
                "ids del corpus en {que}"
            );
            let b = Blanqueo::calcular(
                dimension,
                &vectores,
                resolver_componentes(Some(k), &sin_entorno, dimension),
            );
            iguales_f32(
                b.media(),
                &f32s(t.campo("media").unwrap()),
                &format!("media ({que})"),
            );
            let componentes = t.campo("componentes").and_then(Valor::como_lista).unwrap();
            assert_eq!(
                b.componentes().len(),
                componentes.len(),
                "componentes en {que}"
            );
            for (c, (r, n)) in b.componentes().iter().zip(componentes).enumerate() {
                iguales_f32(r, &f32s(n), &format!("componente {c} ({que})"));
            }
            let blancas = t
                .campo("consultas_blancas")
                .and_then(Valor::como_lista)
                .unwrap();
            let similitudes = t.campo("similitudes").and_then(Valor::como_lista).unwrap();
            for (q, consulta) in consultas.iter().enumerate() {
                let blanca = b.aplicar(consulta);
                iguales_f32(
                    &blanca,
                    &f32s(&blancas[q]),
                    &format!("consulta {q} ({que})"),
                );
                let esperadas = numeros(&similitudes[q]);
                for (v, (vector, n)) in vectores.iter().zip(&esperadas).enumerate() {
                    let s = producto_escalar(&blanca, &b.aplicar(vector));
                    assert_eq!(
                        s.to_bits(),
                        n.to_bits(),
                        "similitud {q}·{v} ({que}): {s} frente a {n}"
                    );
                    comparadas += 1;
                }
            }
        }
    }
    eprintln!("{comparadas} similitudes blanqueadas iguales al bit");
    assert!(comparadas >= 900);
}
