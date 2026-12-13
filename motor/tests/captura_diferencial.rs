//! Prueba DIFERENCIAL de `captura` contra `src/validators.js` y `src/sanitize.js` de Node
//! (importados en solo lectura): mismo resultado y mismo mensaje de error para los validadores;
//! mismo payload, bandera y campos recuperados para el saneador, con casos fijos de cada rama
//! y miles al azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/captura_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "captura_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::Azar;
use engram_motor::captura::{
    afirmar_entero_positivo, afirmar_texto_no_vacio, sanear_carga_de_memoria, tiene_fuga,
};
use engram_motor::json::{Objeto, Valor};

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

/// Valores JSON de todos los tipos y esquinas numéricas.
fn valores_variados(az: &mut Azar) -> Vec<Valor> {
    let mut v = vec![
        Valor::Nulo,
        Valor::Booleano(true),
        Valor::Booleano(false),
        Valor::Numero(0.0),
        Valor::Numero(-0.0),
        Valor::Numero(1.0),
        Valor::Numero(1.5),
        Valor::Numero(-3.0),
        Valor::Numero(1e300),
        Valor::Numero(9007199254740993.0),
        Valor::Numero(0.9999999999999999),
        t(""),
        t("  "),
        t("\u{FEFF}\u{A0}"),
        t("\u{85}"),
        t("7"),
        t(" x "),
        Valor::Lista(vec![]),
        Valor::Objeto(Objeto::new()),
    ];
    for _ in 0..500 {
        v.push(match az.hasta(4) {
            0 => Valor::Numero((az.hasta(2000) as f64 - 1000.0) / [1.0, 2.0, 10.0][az.hasta(3)]),
            1 => t(&" \t\u{A0}\u{FEFF}\u{85}ab"
                .chars()
                .skip(az.hasta(8))
                .take(az.hasta(4))
                .collect::<String>()),
            2 => Valor::Numero(az.hasta(5) as f64),
            _ => Valor::Nulo,
        });
    }
    v
}

#[test]
fn validadores_como_node() {
    let mut az = Azar::new(0x5EED_0501);
    let valores = valores_variados(&mut az);
    let entrada = Valor::Lista(valores.clone());
    let enteros = evaluar_modulo(
        ORACULO,
        "src/validators.js",
        "try { return { ok: m.assertPositiveInt(caso, 'id') }; } catch (e) { return { error: e.message }; }",
        &entrada,
    );
    let textos = evaluar_modulo(
        ORACULO,
        "src/validators.js",
        "try { return { ok: m.assertNonEmptyString(caso, 'lesson') }; } catch (e) { return { error: e.message }; }",
        &entrada,
    );
    let mut aceptados = 0;
    for ((v, e), x) in valores
        .iter()
        .zip(enteros.como_lista().unwrap())
        .zip(textos.como_lista().unwrap())
    {
        match (
            afirmar_entero_positivo(v, "id"),
            e.campo("ok"),
            e.campo("error"),
        ) {
            (Ok(n), Some(ok), _) => {
                aceptados += 1;
                assert_eq!(n, ok.como_numero().unwrap(), "{v:?}");
            }
            (Err(err), _, Some(msg)) => assert_eq!(err.to_string(), msg.como_texto().unwrap()),
            otro => panic!("divergencia en entero positivo para {v:?}: {otro:?}"),
        }
        match (
            afirmar_texto_no_vacio(v, "lesson"),
            x.campo("ok"),
            x.campo("error"),
        ) {
            (Ok(s), Some(ok), _) => assert_eq!(s, ok.como_texto().unwrap()),
            (Err(err), _, Some(msg)) => assert_eq!(err.to_string(), msg.como_texto().unwrap()),
            otro => panic!("divergencia en texto no vacío para {v:?}: {otro:?}"),
        }
    }
    assert!(aceptados > 100, "se aceptaron {aceptados} enteros");
}

const FRAGMENTOS: &[&str] = &[
    "texto real. ",
    "otra frase",
    " ",
    "\n",
    "</lesson>",
    "</evidence>",
    "</parameter>",
    "</sector>",
    "</table>",
    "<table>",
    "<parameter name=\"evidence\">",
    "<parameter name=\"topic\">",
    "<parameter name=\"project_scope\">",
    "<parameter name=\"sector\">",
    "<parameter name=\"trigger\">",
    "<parameter name=\"lesson\">",
    "<parameter  name=\"evidence\" >",
    "<PARAMETER NAME=\"Lesson\">",
    "<Parameter Name=\"EVIDENCE\">",
    "<parameter name=\"foo\">",
    "<parameter name=\"...\">",
    "<parameter name=",
    "valor con ñ y 😀",
    "\u{FEFF}",
    "\t",
];

fn fragmento_al_azar(az: &mut Azar) -> String {
    let n = az.hasta(7);
    (0..n).map(|_| *az.elegir(FRAGMENTOS)).collect()
}

/// Payload con campos de varios tipos; los de texto llevan fugas con frecuencia.
fn carga_al_azar(az: &mut Azar) -> Valor {
    let mut o = Objeto::new();
    for campo in [
        "trigger",
        "lesson",
        "evidence",
        "sector",
        "topic",
        "project_scope",
        "extra",
    ] {
        if az.chance(15) {
            continue;
        }
        let v = match az.hasta(10) {
            0 => Valor::Nulo,
            1 => t(""),
            2 => t("  "),
            3 => Valor::Numero(az.hasta(9) as f64),
            _ => t(&fragmento_al_azar(az)),
        };
        o.insertar(campo, v);
    }
    Valor::Objeto(o)
}

#[test]
fn saneador_como_node() {
    let mut az = Azar::new(0x5EED_0502);
    let mut casos: Vec<Valor> = (0..6000).map(|_| carga_al_azar(&mut az)).collect();
    // Casos fijos: un solo campo con fuga completa, meta-memoria, no objetos.
    for c in [
        r#"{"trigger":"t","lesson":"real.</lesson>\n<parameter name=\"evidence\">prueba</parameter>\n<parameter name=\"sector\">agnóstico"}"#,
        r#"{"lesson":"el bug mezcla </lesson> y <parameter name=\"...\"> en prosa"}"#,
        r#"{"lesson":"x <parameter name=\"topic\">a<parameter name=\"topic\">b","topic":"  "}"#,
        r#"{"lesson":"x <parameter name=\"evidence\">   </evidence>","evidence":null}"#,
        r#"{}"#,
        r#"null"#,
        r#"[1,2]"#,
        r#""texto""#,
        r#"5"#,
    ] {
        casos.push(engram_motor::json::leer(c).unwrap());
    }
    let r = evaluar_modulo(
        ORACULO,
        "src/sanitize.js",
        "const r = m.sanitizeMemoryPayload(caso); return { payload: r.payload, repaired: r.repaired, recovered: r.recovered };",
        &Valor::Lista(casos.clone()),
    );
    let mut reparadas = 0;
    let mut recuperaciones = 0;
    for (c, e) in casos.iter().zip(r.como_lista().unwrap()) {
        let propio = sanear_carga_de_memoria(c);
        assert_eq!(
            &propio.carga,
            e.campo("payload").unwrap(),
            "payload de {c:?}"
        );
        assert_eq!(
            propio.reparada,
            e.campo("repaired").unwrap().como_booleano().unwrap(),
            "repaired de {c:?}"
        );
        let esperados: Vec<&str> = e
            .campo("recovered")
            .unwrap()
            .como_lista()
            .unwrap()
            .iter()
            .map(|x| x.como_texto().unwrap())
            .collect();
        assert_eq!(propio.recuperados, esperados, "recovered de {c:?}");
        reparadas += usize::from(propio.reparada);
        recuperaciones += propio.recuperados.len();
    }
    assert!(reparadas > 800, "se repararon {reparadas} payloads");
    assert!(
        recuperaciones > 500,
        "se recuperaron {recuperaciones} campos"
    );
}

#[test]
fn deteccion_de_fuga_como_node() {
    let mut az = Azar::new(0x5EED_0503);
    let mut casos: Vec<Valor> = (0..4000).map(|_| t(&fragmento_al_azar(&mut az))).collect();
    casos.extend([
        Valor::Nulo,
        Valor::Numero(3.0),
        Valor::Lista(vec![]),
        Valor::Objeto(Objeto::new()),
    ]);
    let r = evaluar_modulo(
        ORACULO,
        "src/sanitize.js",
        "return m.hasLeak(caso);",
        &Valor::Lista(casos.clone()),
    );
    let mut con_fuga = 0;
    for (c, e) in casos.iter().zip(r.como_lista().unwrap()) {
        let esperado = e.como_booleano().unwrap();
        assert_eq!(tiene_fuga(c), esperado, "hasLeak({c:?})");
        con_fuga += usize::from(esperado);
    }
    assert!(con_fuga > 300, "{con_fuga} textos con fuga");
}
