//! Andamiaje de las pruebas diferenciales del motor de expresiones regulares.
//!
//! Oráculo CONGELADO (ver `comun/congelado.rs`): ya no se lanza `node`, cada prueba lee su
//! `tests/datos/regex_*_diferencial_node.json`, que `congelar_llamadas.mjs` grabó con un proceso de
//! Node por LOTE entero de casos (patrón + banderas + textos):
//! lanzar uno por caso costaría minutos. Lo comparado es independiente de la unidad de
//! índice (Node cuenta unidades UTF-16, el motor bytes): para cada coincidencia, el texto
//! casado, lo que hay ANTES de ella y los grupos. Los textos son siempre del plano básico,
//! donde ambos modelos coinciden (la divergencia con emojis se fija aparte).
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

use crate::comun::congelado::{huella, huellas_de_lote, salida, Arg};
use engram_motor::error::ErrorRegex;
use engram_motor::json::{escribir, leer, Objeto, Valor};
use engram_motor::regex::{Coincidencia, Regex};

/// Un caso: un patrón con sus banderas (sin `g`; el lote prueba ambas variantes) y los
/// textos y plantillas de `replace` sobre los que compararlo.
pub struct Caso {
    pub origen: String,
    pub patron: String,
    pub banderas: String,
    pub textos: Vec<String>,
    pub plantillas: Vec<String>,
}

/// Resumen de un lote.
#[derive(Default)]
pub struct Informe {
    /// Casos enviados.
    pub casos: usize,
    /// Comparaciones individuales hechas (exec, todas, replace x2 por plantilla, split).
    pub comparaciones: usize,
    /// Diferencias con Node (debe quedar vacío).
    pub diferencias: Vec<String>,
    /// Patrones que Node acepta y el motor rechaza como "no soportado".
    pub no_soportados: Vec<String>,
    /// Patrones que Node rechaza (y el motor también).
    pub rechazados_por_ambos: usize,
    /// Textos en que el patrón encontró al menos una coincidencia (cobertura de la prueba).
    pub textos_con_coincidencia: usize,
    /// Textos probados en total.
    pub textos: usize,
}

impl Informe {
    pub fn sumar(&mut self, otro: Informe) {
        self.casos += otro.casos;
        self.comparaciones += otro.comparaciones;
        self.diferencias.extend(otro.diferencias);
        self.no_soportados.extend(otro.no_soportados);
        self.rechazados_por_ambos += otro.rechazados_por_ambos;
        self.textos_con_coincidencia += otro.textos_con_coincidencia;
        self.textos += otro.textos;
    }
}

/// Guion de Node: para cada caso devuelve `{err:true}` o `{r:[por texto...]}`.
const GUION: &str = r#"
const fs = require('fs');
const casos = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));
const grupos = (m) => m.slice(1).map((x) => (x === undefined ? null : x));
const coinc = (t, m) => ({ m: m[0], pre: t.slice(0, m.index), g: grupos(m) });
const salida = casos.map((c) => {
  let r, rg;
  try { r = new RegExp(c.p, c.f); rg = new RegExp(c.p, c.f + 'g'); }
  catch (e) { return { err: true }; }
  return { r: c.t.map((t) => {
    const o = {};
    r.lastIndex = 0;
    const m = r.exec(t);
    o.x = m ? coinc(t, m) : null;
    o.all = [];
    rg.lastIndex = 0;
    let n;
    while ((n = rg.exec(t)) !== null) {
      o.all.push(coinc(t, n));
      if (n[0] === '') rg.lastIndex++;
    }
    o.rep = c.tpl.map((p) => t.replace(r, p));
    o.repg = c.tpl.map((p) => t.replace(rg, p));
    o.sp = t.split(r).map((x) => (x === undefined ? null : x));
    return o;
  }) };
});
process.stdout.write(JSON.stringify(salida));
"#;

fn texto(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

fn lista_de_textos(v: &[String]) -> Valor {
    Valor::Lista(v.iter().map(|s| texto(s)).collect())
}

fn objeto(pares: Vec<(&str, Valor)>) -> Valor {
    let mut o = Objeto::new();
    for (k, v) in pares {
        o.insertar(k, v);
    }
    Valor::Objeto(o)
}

fn valor_coincidencia(m: &Coincidencia<'_>) -> Valor {
    let grupos = (1..=m.num_grupos())
        .map(|i| m.grupo(i).map_or(Valor::Nulo, texto))
        .collect();
    objeto(vec![
        ("m", texto(m.texto())),
        ("pre", texto(m.antes())),
        ("g", Valor::Lista(grupos)),
    ])
}

/// Lo que el motor responde para un texto, con la misma forma que el guion de Node.
/// Un error del motor (límite de pasos...) se vuelca como texto `ERR:...` para que
/// aparezca en la diferencia en lugar de abortar el lote.
fn respuesta_del_motor(
    rx: &Regex,
    rg: &Regex,
    t: &str,
    plantillas: &[String],
) -> Result<Valor, ErrorRegex> {
    let x = match rx.buscar(t)? {
        Some(m) => valor_coincidencia(&m),
        None => Valor::Nulo,
    };
    let all = rg
        .todas(t)?
        .iter()
        .map(valor_coincidencia)
        .collect::<Vec<_>>();
    let rep = plantillas
        .iter()
        .map(|p| rx.reemplazar(t, p).map(Valor::Texto))
        .collect::<Result<Vec<_>, _>>()?;
    let repg = plantillas
        .iter()
        .map(|p| rg.reemplazar(t, p).map(Valor::Texto))
        .collect::<Result<Vec<_>, _>>()?;
    let sp = rx
        .dividir(t)?
        .into_iter()
        .map(|s| s.map_or(Valor::Nulo, Valor::Texto))
        .collect();
    Ok(objeto(vec![
        ("x", x),
        ("all", Valor::Lista(all)),
        ("rep", Valor::Lista(rep)),
        ("repg", Valor::Lista(repg)),
        ("sp", Valor::Lista(sp)),
    ]))
}

/// Escapa un texto para mostrarlo en un mensaje de diferencia.
fn mostrar(s: &str) -> String {
    format!("{s:?}")
}

/// Compara un lote contra lo que Node respondió (`oraculo`, fichero de `tests/datos/`) con el
/// presupuesto de pasos por defecto del motor.
pub fn diferencial(oraculo: &str, casos: &[Caso]) -> Informe {
    diferencial_con_limite(oraculo, casos, None)
}

/// Compara un lote contra lo que Node respondió en `oraculo`. `limite` cambia el presupuesto de pasos del motor
/// (`None` = el predeterminado).
pub fn diferencial_con_limite(oraculo: &str, casos: &[Caso], limite: Option<u64>) -> Informe {
    let mut informe = Informe {
        casos: casos.len(),
        ..Informe::default()
    };
    let entrada = Valor::Lista(
        casos
            .iter()
            .map(|c| {
                objeto(vec![
                    ("p", texto(&c.patron)),
                    ("f", texto(&c.banderas)),
                    ("t", lista_de_textos(&c.textos)),
                    ("tpl", lista_de_textos(&c.plantillas)),
                ])
            })
            .collect(),
    );
    let lista = huellas_de_lote(
        oraculo,
        GUION,
        &[Arg::Fichero(&escribir(&entrada).unwrap())],
    );
    assert_eq!(
        lista.len(),
        casos.len(),
        "Node devolvió otro número de casos"
    );

    for (caso, nodo) in casos.iter().zip(lista) {
        let id = format!("{} /{}/{}", caso.origen, caso.patron, caso.banderas);
        let con_g = format!("{}g", caso.banderas);
        let rx = Regex::nueva(&caso.patron, &caso.banderas);
        let rg = Regex::nueva(&caso.patron, &con_g);
        let node_rechaza = nodo.is_none();
        let (rx, rg) = match (rx, rg) {
            (Ok(a), Ok(b)) => match limite {
                Some(l) => (a.con_limite_pasos(l), b.con_limite_pasos(l)),
                None => (a, b),
            },
            (Err(ErrorRegex::NoSoportado { detalle, .. }), _)
            | (_, Err(ErrorRegex::NoSoportado { detalle, .. })) => {
                if node_rechaza {
                    informe.rechazados_por_ambos += 1;
                } else {
                    informe.no_soportados.push(format!("{id}: {detalle}"));
                }
                continue;
            }
            (Err(e), _) | (_, Err(e)) => {
                if node_rechaza {
                    informe.rechazados_por_ambos += 1;
                } else {
                    informe
                        .diferencias
                        .push(format!("{id}: el motor rechaza ({e}) y Node lo acepta"));
                }
                continue;
            }
        };
        if node_rechaza {
            informe
                .diferencias
                .push(format!("{id}: Node rechaza el patrón y el motor lo acepta"));
            continue;
        }
        let Some(resultados) = nodo else {
            continue;
        };
        for (t, esperado) in caso.textos.iter().zip(resultados) {
            informe.comparaciones += 5;
            informe.textos += 1;
            match respuesta_del_motor(&rx, &rg, t, &caso.plantillas) {
                Ok(obtenido) => {
                    let propio = escribir(&obtenido).unwrap_or_default();
                    // Cobertura: igual que la de Node cuando la huella coincide (y si no, la prueba falla).
                    if obtenido.campo("x").is_some_and(|x| !x.es_nulo()) {
                        informe.textos_con_coincidencia += 1;
                    }
                    if huella(&propio) != *esperado {
                        informe.diferencias.push(format!(
                            "{id} sobre {}\n   huella de Node: {esperado}\n   motor: {propio} (huella {})",
                            mostrar(t),
                            huella(&propio)
                        ));
                    }
                }
                Err(e) => informe.diferencias.push(format!(
                    "{id} sobre {}: el motor falla ({e}) donde Node responde",
                    mostrar(t)
                )),
            }
        }
    }
    informe
}

/// Corre los casos en lotes de `tamano` (el oráculo grabó un proceso de Node por lote).
pub fn diferencial_por_lotes(oraculo: &str, casos: &[Caso], tamano: usize) -> Informe {
    diferencial_por_lotes_con_limite(oraculo, casos, tamano, None)
}

/// Como [`diferencial_por_lotes`] con un presupuesto de pasos explicito.
pub fn diferencial_por_lotes_con_limite(
    oraculo: &str,
    casos: &[Caso],
    tamano: usize,
    limite: Option<u64>,
) -> Informe {
    let mut total = Informe::default();
    for lote in casos.chunks(tamano) {
        total.sumar(diferencial_con_limite(oraculo, lote, limite));
    }
    total
}

/// El JSON que Node dio a un guion sin entrada (lo grabado en `oraculo`). Para las tablas
/// exhaustivas, que no encajan en el formato de casos.
pub fn guion_libre(oraculo: &str, guion: &str) -> Valor {
    let bruto = salida(oraculo, guion, &[]);
    leer(&bruto).expect("la salida de Node no es JSON")
}
