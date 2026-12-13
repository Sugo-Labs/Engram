#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de la verificación del carnet del par (`motor::colmena::pares`) contra el
//! `PeerAuth` REAL de Node. Puente temporal (etapa 5).
//!
//! `tests/datos/gen_colmena_pares.mjs` instancia `PeerAuth` con un JWKS, un reloj y un refetch
//! simulados, le pasa carnets sintéticos firmados con claves de semilla fija y guarda, por paso, la
//! identidad extraída o la clase del rechazo y cuántas veces fue al refetch. Aquí se repiten los
//! mismos escenarios sobre `VerificadorDePares`, con el mismo reloj y un origen de JWKS equivalente.
//!
//! Se compara la CLASE del rechazo (caducado u otro) y no su texto: el de Node cita a `jose`. Los
//! casos en los que Rust endurece a propósito llevan `diverge` en la referencia (id de
//! MIGRACION.md): ahí Node acepta y Rust debe dar el resultado declarado, y la prueba falla si
//! Node dejara de aceptarlo (la divergencia ya no existiría y habría que retirar el id).

use engram_motor::cifra::{hex_codificar, Jwks};
use engram_motor::colmena::inyeccion::Reloj;
use engram_motor::colmena::pares::{OrigenDeJwks, RechazoDePar, VerificadorDePares};
use engram_motor::json::{leer, Valor};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

fn referencia() -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/colmena_pares_node.json");
    let texto = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("falta {} (ver gen_colmena_pares.mjs): {e}", ruta.display()));
    leer(&texto).unwrap()
}

fn campo<'a>(v: &'a Valor, nombre: &str) -> &'a Valor {
    v.campo(nombre)
        .unwrap_or_else(|| panic!("falta el campo {nombre}"))
}

fn texto<'a>(v: &'a Valor, nombre: &str) -> &'a str {
    campo(v, nombre).como_texto().unwrap()
}

fn lista<'a>(v: &'a Valor, nombre: &str) -> &'a [Valor] {
    campo(v, nombre).como_lista().unwrap()
}

/// El reloj fijo de un paso.
struct RelojFijo(i64);

impl Reloj for RelojFijo {
    fn ahora_ms(&mut self) -> i64 {
        self.0
    }
}

/// El refetch simulado: qué JWKS devolver (o fallo) y cuántas veces se le llamó.
struct OrigenSimulado {
    jwks: Vec<(String, Jwks)>,
    respuesta: Rc<RefCell<Option<String>>>,
    llamadas: Rc<Cell<u32>>,
}

impl OrigenDeJwks for OrigenSimulado {
    fn traer(&mut self) -> Result<Jwks, String> {
        self.llamadas.set(self.llamadas.get() + 1);
        let respuesta = self.respuesta.borrow().clone();
        match respuesta.as_deref() {
            None | Some("fallo") => Err("panel inalcanzable".to_string()),
            Some(nombre) => self
                .jwks
                .iter()
                .find(|(n, _)| n == nombre)
                .map(|(_, j)| j.clone())
                .ok_or_else(|| format!("JWKS desconocido en la referencia: {nombre}")),
        }
    }
}

/// Lo que se compara de un paso.
#[derive(Debug, PartialEq)]
enum Resultado {
    Ok {
        node_id: String,
        owner: String,
        tenant: String,
        grupos: Vec<i64>,
        clave_hex: String,
    },
    Caducado,
    Otro,
}

fn resultado_de_node(esperado: &Valor) -> Resultado {
    match texto(esperado, "res") {
        "ok" => Resultado::Ok {
            node_id: texto(esperado, "node_id").to_string(),
            // Node acepta un carnet sin `owner` (D-316) y lo guarda como `null`.
            owner: campo(esperado, "owner")
                .como_texto()
                .unwrap_or("")
                .to_string(),
            tenant: texto(esperado, "tenant").to_string(),
            grupos: lista(esperado, "grupos")
                .iter()
                // Node deja pasar grupos que no son números (D-317): un centinela que no iguala a ninguno.
                .map(|g| g.como_numero().map_or(i64::MIN, |n| n as i64))
                .collect(),
            clave_hex: texto(esperado, "pubkey").to_string(),
        },
        "err" => match texto(esperado, "clase") {
            "caducado" => Resultado::Caducado,
            "otro" => Resultado::Otro,
            otra => panic!("clase desconocida en la referencia: {otra}"),
        },
        otra => panic!("res desconocido en la referencia: {otra}"),
    }
}

/// El resultado declarado para Rust en una divergencia (`rust: "otro"` o `"caducado"`).
fn resultado_declarado(rust: &str) -> Resultado {
    match rust {
        "otro" => Resultado::Otro,
        "caducado" => Resultado::Caducado,
        otra => panic!("resultado de divergencia desconocido: {otra}"),
    }
}

fn jwks_con_nombre(r: &Valor) -> Vec<(String, Jwks)> {
    let Valor::Objeto(todos) = campo(r, "jwks") else {
        panic!("jwks no es un objeto");
    };
    todos
        .iter()
        .map(|(nombre, v)| (nombre.to_string(), Jwks::desde_valor(v).unwrap()))
        .collect()
}

#[test]
fn pares_como_peer_auth() {
    let r = referencia();
    let jwks = jwks_con_nombre(&r);
    let escenarios = lista(&r, "escenarios");
    let mut pasos_totales = 0;
    let mut divergencias = 0;
    let mut refetches = 0;
    let mut caducados = 0;
    for e in escenarios {
        let nombre = texto(e, "nombre");
        let inicial = campo(e, "jwks")
            .como_texto()
            .map(|n| jwks.iter().find(|(x, _)| x == n).unwrap().1.clone());
        let respuesta = Rc::new(RefCell::new(None));
        let llamadas = Rc::new(Cell::new(0));
        let origen: Option<Box<dyn OrigenDeJwks>> =
            campo(e, "con_origen").como_booleano().unwrap().then(|| {
                Box::new(OrigenSimulado {
                    jwks: jwks.clone(),
                    respuesta: Rc::clone(&respuesta),
                    llamadas: Rc::clone(&llamadas),
                }) as Box<dyn OrigenDeJwks>
            });
        let mut verificador = VerificadorDePares::nuevo(inicial, origen);
        let diverge = e.campo("diverge").filter(|d| !d.es_nulo());
        for (i, paso) in lista(e, "pasos").iter().enumerate() {
            *respuesta.borrow_mut() = paso
                .campo("refresco")
                .and_then(Valor::como_texto)
                .map(str::to_string);
            llamadas.set(0);
            let ahora = campo(paso, "t").como_numero().unwrap() as i64;
            let obtenido = match verificador.verificar(texto(paso, "carnet"), &mut RelojFijo(ahora))
            {
                Ok(par) => Resultado::Ok {
                    node_id: par.node_id,
                    owner: par.owner,
                    tenant: par.tenant,
                    grupos: par.grupos,
                    clave_hex: hex_codificar(par.clave.bytes()),
                },
                Err(RechazoDePar::CarnetCaducado) => Resultado::Caducado,
                Err(RechazoDePar::Otro(_)) => Resultado::Otro,
            };
            let de_node = resultado_de_node(campo(paso, "esperado"));
            match diverge {
                None => assert_eq!(obtenido, de_node, "{nombre} paso {i}"),
                Some(d) => {
                    assert!(
                        matches!(de_node, Resultado::Ok { .. }),
                        "{nombre}: Node ya no acepta, la divergencia {} sobra",
                        texto(d, "id")
                    );
                    assert_eq!(
                        obtenido,
                        resultado_declarado(texto(d, "rust")),
                        "{nombre} ({})",
                        texto(d, "id")
                    );
                    divergencias += 1;
                }
            }
            assert_eq!(
                llamadas.get(),
                campo(paso, "refetches").como_numero().unwrap() as u32,
                "{nombre} paso {i}: refetches"
            );
            refetches += llamadas.get();
            caducados += u32::from(de_node_caducado(paso));
            pasos_totales += 1;
        }
    }
    // Contra una referencia vaciada o recortada: la prueba ha de haber visto de todo.
    assert!(escenarios.len() >= 75, "escenarios: {}", escenarios.len());
    assert!(pasos_totales >= 96, "pasos: {pasos_totales}");
    assert_eq!(divergencias, 5, "divergencias D-315 a D-319");
    assert!(refetches >= 17, "refetch: {refetches}");
    assert!(caducados >= 6, "caducados: {caducados}");
}

fn de_node_caducado(paso: &Valor) -> bool {
    resultado_de_node(campo(paso, "esperado")) == Resultado::Caducado
}
