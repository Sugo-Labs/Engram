//! Prueba DIFERENCIAL del saludo de la tuberia contra `src/daemon/handshake.js`
//! (que usa `node:crypto`): `proof_c`, `proof_s` y la comparacion de pruebas con
//! tokens y nonces de azar con semilla fija (y tokens no ASCII), y la verificacion del
//! resultado del `auth` con una `proof_s` fabricada por Node.
//!
//! Oraculo CONGELADO: `tests/datos/tuberia_saludo_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de los casos de esta misma prueba. Ya no lanza `node`;
//! tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a proposito
//! revisando el diff. Los nonces salen del azar con semilla (antes, de `nuevo_nonce`): un caso al azar
//! de verdad no se puede congelar. La forma de un nonce real (64 hex) se sigue comprobando aparte.

mod comun;

use comun::congelado::evaluar_modulo;
use comun::Azar;
use engram_motor::cifra::hex_codificar;
use engram_motor::json::{leer, Objeto, Valor};
use engram_motor::tuberia::saludo::{
    nuevo_nonce, prueba_cliente, prueba_servidor, pruebas_iguales, verificar_resultado_auth,
};

/// Cuerpo que Node aplica a cada caso (parte de la CLAVE de lo congelado: si cambia, hay que regrabar).
const CUERPO: &str = "return { pc: m.pruebaCliente(caso.token, caso.ns, caso.nc), \
ps: m.pruebaServidor(caso.token, caso.ns, caso.nc), iguales: m.pruebaIgual(caso.a, caso.b) };";

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

#[test]
fn pruebas_y_comparacion_contra_handshake_js() {
    let mut azar = Azar::new(0x5A_1D_0B);
    let hex = |a: &mut Azar, n: usize| hex_codificar(&a.bytes(n));
    let raros = [
        "",
        "token con espacios",
        "ñandú-日本語-😀",
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    ];

    // (token, nonce_s, nonce_c, a, b)
    let mut casos: Vec<(String, String, String, String, String)> = Vec::new();
    for i in 0..400 {
        let token = if i < raros.len() {
            raros[i].to_string()
        } else if i % 5 == 0 {
            let n = 1 + azar.hasta(200);
            hex(&mut azar, n)
        } else {
            hex(&mut azar, 32)
        };
        // Misma forma que `nuevo_nonce` (32 bytes en hex), pero reproducible.
        let ns = hex(&mut azar, 32);
        let nc = hex(&mut azar, 32);
        // Para la comparacion: iguales, de igual longitud pero distintas, y de longitud distinta.
        let a = hex(&mut azar, 32);
        let b = match i % 3 {
            0 => a.clone(),
            1 => hex(&mut azar, 32),
            _ => hex(&mut azar, 31),
        };
        casos.push((token, ns, nc, a, b));
    }

    let valores = Valor::Lista(
        casos
            .iter()
            .map(|(tk, ns, nc, a, b)| {
                Valor::Objeto(Objeto::desde_pares(vec![
                    ("token".into(), t(tk)),
                    ("ns".into(), t(ns)),
                    ("nc".into(), t(nc)),
                    ("a".into(), t(a)),
                    ("b".into(), t(b)),
                ]))
            })
            .collect(),
    );
    let node = evaluar_modulo(
        "tuberia_saludo_node.json",
        "src/daemon/handshake.js",
        CUERPO,
        &valores,
    );
    let resultados = node.como_lista().unwrap();
    assert_eq!(resultados.len(), casos.len());

    let mut distintos = 0;
    for ((tk, ns, nc, a, b), r) in casos.iter().zip(resultados) {
        let pc = r.campo("pc").unwrap().como_texto().unwrap();
        let ps = r.campo("ps").unwrap().como_texto().unwrap();
        let iguales = r.campo("iguales").unwrap().como_booleano().unwrap();
        if prueba_cliente(tk, ns, nc) != pc
            || prueba_servidor(tk, ns, nc) != ps
            || pruebas_iguales(a, b) != iguales
        {
            distintos += 1;
        }
    }
    assert_eq!(distintos, 0, "casos distintos de {}", casos.len());

    // La verificacion del resultado acepta la `proof_s` hecha por Node y rechaza la `proof_c`.
    let (tk, ns, nc, _, _) = &casos[3];
    let ps = resultados[3].campo("ps").unwrap().como_texto().unwrap();
    let pc = resultados[3].campo("pc").unwrap().como_texto().unwrap();
    let respuesta = |prueba: &str| {
        leer(&format!(
            r#"{{"id":0,"result":{{"ok":true,"proof_s":"{prueba}"}}}}"#
        ))
        .unwrap()
    };
    assert!(verificar_resultado_auth(&respuesta(ps), tk, ns, nc).is_ok());
    assert!(verificar_resultado_auth(&respuesta(pc), tk, ns, nc).is_err());
}

/// El nonce real tiene la forma que imitan los casos congelados: 32 bytes en hex, distinto cada vez.
#[test]
fn el_nonce_real_tiene_la_forma_de_los_casos() {
    let (a, b) = (nuevo_nonce().unwrap(), nuevo_nonce().unwrap());
    assert_eq!(a.len(), 64);
    assert!(a
        .bytes()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert_ne!(a, b);
}
