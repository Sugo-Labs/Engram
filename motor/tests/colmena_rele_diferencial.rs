#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL del relé cifrado de la Colmena contra su oráculo INDEPENDIENTE
//! (`tests/datos/gen_colmena_rele.mjs`, escrito a partir de la especificación con `node:crypto`).
//!
//! Patrón de la casa: el generador guarda los casos en `colmena_rele_node.json`, confirmado en git,
//! y aquí se reproducen byte a byte. Una prueba por sección: `noise` (el núcleo `cifra::noise`),
//! `sesion` (lo que fija la suite: prólogo, `ask_tag`, huella, firmas y el apretón de la Colmena con
//! sus cargas) y `escenarios` (una `SesionRele` real en cada rol contra las tramas del oráculo, con
//! la lista exacta de lo que debe producir en cada paso).

use engram_motor::almacen::id::IdMemoria;
use engram_motor::cifra::{
    base64url_codificar, hex_codificar, hex_decodificar, ApretonXX, ClavePrivadaEd25519,
    ClavePrivadaX25519, FirmaEd25519, Jwks, RolNoise,
};
use engram_motor::colmena::emparejar::SparkCompartido;
use engram_motor::colmena::inyeccion::InstanteFijo;
use engram_motor::colmena::pares::VerificadorDePares;
use engram_motor::colmena::rele::documento::escribir_documento;
use engram_motor::colmena::rele::registro::trocear;
use engram_motor::colmena::rele::sesion::{
    ClavesDeSesion, ContextoDeSesion, CredencialPropia, DatosDelIniciador, DatosDelRespondedor,
    EntradaDeSesion, Etapa, FalloDeSesion, FinDeSesion, Momento, SalidaDeSesion, SesionRele,
};
use engram_motor::colmena::rele::suite::{
    etiqueta_de_pregunta, huella_de_pregunta, mensaje_de_firma, prologo, EtiquetaDePregunta,
    ListaDeSuites, NombreDeSuite, SecretoDePregunta, Suite,
};
use engram_motor::colmena::rele::trama::{
    AskId, CodigoDeAborto, CuerpoRele, DatosRele, IdDePar, SesionId, TramaRele,
};
use engram_motor::colmena::rele::{ErrorRele, PasoDeAdmision};
use engram_motor::json::{leer, Objeto, Valor};
use std::path::Path;

fn referencia() -> Valor {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/colmena_rele_node.json");
    let texto = std::fs::read_to_string(&ruta)
        .unwrap_or_else(|e| panic!("falta {} (ver gen_colmena_rele.mjs): {e}", ruta.display()));
    leer(&texto).unwrap()
}

fn campo<'a>(v: &'a Valor, nombre: &str) -> &'a Valor {
    v.campo(nombre)
        .unwrap_or_else(|| panic!("falta el campo {nombre}"))
}

fn texto<'a>(v: &'a Valor, nombre: &str) -> &'a str {
    campo(v, nombre).como_texto().unwrap()
}

fn lista_de_textos<'a>(v: &'a Valor, nombre: &str) -> Vec<&'a str> {
    campo(v, nombre)
        .como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_texto().unwrap())
        .collect()
}

fn bytes(v: &Valor, nombre: &str) -> Vec<u8> {
    hex_decodificar(texto(v, nombre)).unwrap()
}

fn privada(v: &Valor, nombre: &str) -> ClavePrivadaX25519 {
    ClavePrivadaX25519::desde_bytes(bytes(v, nombre).try_into().unwrap())
}

/// Núcleo Noise: los tres mensajes, el `h` previo a cada carga (lo que se firma), el `h` tras cada
/// mensaje, el `h` final y el texto conocido cifrado con `k1` y `k2` con n = 0 y n = 1.
#[test]
fn noise_igual_que_el_oraculo() {
    let r = referencia();
    let noise = campo(&r, "noise");
    let entradas = campo(noise, "entradas");
    let prologo = bytes(entradas, "prologo");
    let cargas: Vec<Vec<u8>> = lista_de_textos(entradas, "cargas")
        .into_iter()
        .map(|c| hex_decodificar(c).unwrap())
        .collect();
    let mensajes = lista_de_textos(noise, "mensajes");
    let h_previo = lista_de_textos(noise, "h_previo");
    let h_tras = lista_de_textos(noise, "h_tras");
    assert_eq!((cargas.len(), mensajes.len()), (3, 3));
    assert!(
        cargas[0].is_empty(),
        "la carga 1 vacía prueba MezclarHash(b\"\")"
    );

    // Iniciador = nodo A, respondedor = nodo B.
    let mut ini = ApretonXX::nuevo(
        RolNoise::Iniciador,
        &prologo,
        privada(entradas, "s_A"),
        privada(entradas, "e_A"),
    );
    let mut resp = ApretonXX::nuevo(
        RolNoise::Respondedor,
        &prologo,
        privada(entradas, "s_B"),
        privada(entradas, "e_B"),
    );

    // El `h` tras los mensajes 1 y 2 no se ve por la puerta pública: queda cubierto porque el `h`
    // previo del mensaje siguiente se deriva de él, y el del mensaje 3 es el `h` final.
    for i in 0..3 {
        let (emisor, receptor) = if i % 2 == 0 {
            (&mut ini, &mut resp)
        } else {
            (&mut resp, &mut ini)
        };
        let mut previo_del_emisor = [0u8; 32];
        let mensaje = emisor
            .escribir(|h| {
                previo_del_emisor = *h;
                cargas[i].clone()
            })
            .unwrap();
        assert_eq!(hex_codificar(&mensaje), mensajes[i], "mensaje {}", i + 1);
        assert_eq!(
            hex_codificar(&previo_del_emisor),
            h_previo[i],
            "h previo del mensaje {}",
            i + 1
        );
        let leido = receptor.leer(&mensaje).unwrap();
        assert_eq!(leido.carga, cargas[i], "carga {}", i + 1);
        assert_eq!(hex_codificar(&leido.hash_previo), h_previo[i]);
    }

    let (mut canal_a, h_a) = ini.terminar().unwrap();
    let (mut canal_b, h_b) = resp.terminar().unwrap();
    assert_eq!(hex_codificar(&h_a), texto(noise, "h_final"));
    assert_eq!(hex_codificar(&h_b), texto(noise, "h_final"));
    assert_eq!(h_tras[2], texto(noise, "h_final"));

    let conocido = bytes(entradas, "texto_conocido");
    let transporte = campo(noise, "transporte");
    for (n, esperado) in lista_de_textos(transporte, "k1").into_iter().enumerate() {
        let cifrado = canal_a.cifrar(&conocido).unwrap();
        assert_eq!(hex_codificar(&cifrado), esperado, "k1, n = {n}");
        assert_eq!(canal_b.descifrar(&cifrado).unwrap(), conocido);
    }
    for (n, esperado) in lista_de_textos(transporte, "k2").into_iter().enumerate() {
        let cifrado = canal_b.cifrar(&conocido).unwrap();
        assert_eq!(hex_codificar(&cifrado), esperado, "k2, n = {n}");
        assert_eq!(canal_a.descifrar(&cifrado).unwrap(), conocido);
    }
    eprintln!("núcleo Noise igual que el oráculo: 3 mensajes, 3 h previos, el h final y 4 cifrados de transporte");
}

// ---------------------------------------------------------------------------------------------
// Secciones `sesion` y `escenarios`: la Colmena encima del núcleo
// ---------------------------------------------------------------------------------------------

fn bytes_32(v: &Valor, nombre: &str) -> [u8; 32] {
    bytes(v, nombre).try_into().unwrap()
}

fn numero(v: &Valor, nombre: &str) -> f64 {
    campo(v, nombre).como_numero().unwrap()
}

fn vector(entradas: &Valor) -> Vec<f32> {
    campo(entradas, "vector")
        .como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_numero().unwrap() as f32)
        .collect()
}

fn sparks(entradas: &Valor) -> Vec<SparkCompartido> {
    campo(entradas, "sparks")
        .como_lista()
        .unwrap()
        .iter()
        .map(|s| SparkCompartido {
            id: IdMemoria::nuevo(numero(s, "id") as i64).unwrap(),
            trigger: texto(s, "trigger").to_owned(),
            lesson: texto(s, "lesson").to_owned(),
            evidence: campo(s, "evidence").como_texto().map(str::to_owned),
            created_at: numero(s, "created_at") as i64,
            sim: numero(s, "sim"),
        })
        .collect()
}

fn jwks(entradas: &Valor) -> Jwks {
    Jwks::desde_valor(&leer(texto(entradas, "jwks")).unwrap()).unwrap()
}

fn sesion_id(hex: &str) -> SesionId {
    SesionId::desde_bytes(hex_decodificar(hex).unwrap().try_into().unwrap())
}

fn clave_del_nodo(entradas: &Valor, nodo: &str) -> ClavePrivadaEd25519 {
    ClavePrivadaEd25519::desde_semilla(bytes_32(campo(campo(entradas, "nodos"), nodo), "semilla"))
}

/// Lo que fija la suite y el apretón de la Colmena con las cargas que leyó el oráculo: prólogo,
/// `ask_tag`, huella, mensajes, `h2`, `h3`, `h` final, las dos firmas (con la clave del carnet,
/// sobre lo que da `mensaje_de_firma`) y su lugar en la carga, el transporte y el troceo.
#[test]
fn sesion_igual_que_el_oraculo() {
    let r = referencia();
    let s = campo(&r, "sesion");
    let e = campo(s, "entradas");
    let carnets = campo(e, "carnets");
    let x = campo(e, "x25519");

    let t = SecretoDePregunta::desde_bytes(bytes_32(e, "t"));
    assert_eq!(etiqueta_de_pregunta(&t).a_texto(), texto(s, "ask_tag"));
    let huella = huella_de_pregunta(&vector(e));
    assert_eq!(hex_codificar(huella.bytes()), texto(s, "huella"));
    assert_eq!(Suite::ColmenaRele1.identificador(), texto(e, "suite"));
    let p = prologo(
        Suite::ColmenaRele1,
        &ListaDeSuites::admitidas(),
        &sesion_id(texto(e, "sesion")),
        &AskId::nuevo(texto(e, "ask_id")).unwrap(),
        &huella,
    )
    .unwrap();
    assert_eq!(hex_codificar(&p), texto(s, "prologo"));

    // Los carnets hechos a mano por el oráculo valen para el verificador de Rust en el reloj de 7.2.
    let reloj = numero(e, "reloj_ms") as i64;
    let mut verificador = VerificadorDePares::nuevo(Some(jwks(e)), None);
    for n in ["A", "B", "C"] {
        let par = verificador
            .verificar(texto(carnets, n), &mut InstanteFijo(reloj))
            .unwrap();
        let nodo = campo(campo(e, "nodos"), n);
        assert_eq!(
            (
                par.node_id.as_str(),
                par.owner.as_str(),
                par.tenant.as_str()
            ),
            (
                texto(nodo, "sub"),
                texto(nodo, "owner"),
                texto(nodo, "tenant")
            )
        );
    }

    let mensajes = lista_de_textos(s, "mensajes");
    let carga_r = texto(s, "carga_r").as_bytes().to_vec();
    let carga_i = texto(s, "carga_i").as_bytes().to_vec();
    let mut ini = ApretonXX::nuevo(
        RolNoise::Iniciador,
        &p,
        privada(x, "s_A"),
        privada(x, "e_A"),
    );
    let mut resp = ApretonXX::nuevo(
        RolNoise::Respondedor,
        &p,
        privada(x, "s_B"),
        privada(x, "e_B"),
    );
    let m1 = ini.escribir(|_| Vec::new()).unwrap();
    assert_eq!(hex_codificar(&m1), mensajes[0]);
    resp.leer(&m1).unwrap();
    let mut h2 = [0u8; 32];
    let m2 = resp
        .escribir(|h| {
            h2 = *h;
            carga_r.clone()
        })
        .unwrap();
    assert_eq!(hex_codificar(&m2), mensajes[1]);
    assert_eq!(hex_codificar(&h2), texto(s, "h2"));
    assert_eq!(ini.leer(&m2).unwrap().carga, carga_r);
    let mut h3 = [0u8; 32];
    let m3 = ini
        .escribir(|h| {
            h3 = *h;
            carga_i.clone()
        })
        .unwrap();
    assert_eq!(hex_codificar(&m3), mensajes[2]);
    assert_eq!(hex_codificar(&h3), texto(s, "h3"));
    assert_eq!(resp.leer(&m3).unwrap().carga, carga_i);
    let (mut canal_a, h_a) = ini.terminar().unwrap();
    let (mut canal_b, _) = resp.terminar().unwrap();
    assert_eq!(hex_codificar(&h_a), texto(s, "h_final"));
    let conocido = bytes(campo(campo(&r, "noise"), "entradas"), "texto_conocido");
    let transporte = campo(s, "transporte");
    assert_eq!(
        hex_codificar(&canal_a.cifrar(&conocido).unwrap()),
        texto(transporte, "k1")
    );
    assert_eq!(
        hex_codificar(&canal_b.cifrar(&conocido).unwrap()),
        texto(transporte, "k2")
    );

    // Firmas: lo que da `mensaje_de_firma`, firmado con la clave del carnet, es la firma del
    // oráculo, y la carga es exactamente `{"carnet","firma"[, "secreto_ask"]}`.
    let firmas = [
        (
            RolNoise::Respondedor,
            "B",
            h2,
            "firma_r",
            &carga_r,
            String::new(),
        ),
        (
            RolNoise::Iniciador,
            "A",
            h3,
            "firma_i",
            &carga_i,
            format!(
                r#","secreto_ask":"{}""#,
                base64url_codificar(&bytes_32(e, "t"))
            ),
        ),
    ];
    for (rol, nodo, h, nombre, carga, cola) in firmas {
        let firma =
            clave_del_nodo(e, nodo).firmar(&mensaje_de_firma(rol, &h, texto(carnets, nodo)));
        assert_eq!(hex_codificar(firma.bytes()), texto(s, nombre));
        let esperada = format!(
            r#"{{"carnet":"{}","firma":"{}"{cola}}}"#,
            texto(carnets, nodo),
            base64url_codificar(firma.bytes())
        );
        assert_eq!(carga.as_slice(), esperada.as_bytes(), "{nombre}");
    }

    let documento = escribir_documento(&sparks(e)).unwrap();
    assert_eq!(documento.len(), numero(s, "documento_bytes") as usize);
    assert_eq!(
        trocear(&documento).unwrap().len(),
        numero(s, "trozos") as usize
    );
    eprintln!("sesión igual que el oráculo: prólogo, ask_tag, huella, 3 mensajes, h2, h3, 2 firmas y sus cargas");
}

/// La credencial de un nodo del oráculo.
struct Credencial {
    node_id: String,
    tenant: String,
    carnet: String,
    clave: ClavePrivadaEd25519,
}

impl CredencialPropia for Credencial {
    fn node_id(&self) -> &str {
        &self.node_id
    }

    fn tenant(&self) -> &str {
        &self.tenant
    }

    fn carnet_para_firmar(&mut self, _momento: Momento) -> Result<String, String> {
        Ok(self.carnet.clone())
    }

    fn firmar(&self, mensaje: &[u8]) -> FirmaEd25519 {
        self.clave.firmar(mensaje)
    }
}

fn objeto<const N: usize>(pares: [(&str, Valor); N]) -> Valor {
    let mut o = Objeto::new();
    for (clave, valor) in pares {
        o.insertar(clave, valor);
    }
    Valor::Objeto(o)
}

fn txt(t: &str) -> Valor {
    Valor::Texto(t.to_owned())
}

fn suites_como_valor(l: Option<&ListaDeSuites>) -> Valor {
    l.map_or(Valor::Nulo, |l| {
        Valor::Lista(l.nombres().iter().map(|n| txt(n.como_texto())).collect())
    })
}

/// Nombres de los códigos de `CIERRE` por su byte (3.4).
const CIERRES: [&str; 7] = [
    "normal",
    "carnet_caducado",
    "demasiado_grande",
    "formato",
    "plazo",
    "agotado",
    "interno",
];

/// El motivo de un fallo propio en el vocabulario del oráculo (2.5 y 2.7).
fn motivo(e: &ErrorRele) -> String {
    match e {
        ErrorRele::Formato(_) => "formato".into(),
        ErrorRele::DemasiadoGrande(_) => "demasiado_grande".into(),
        ErrorRele::SuiteDesconocida => "suite_desconocida".into(),
        ErrorRele::Degradacion => "degradacion".into(),
        ErrorRele::CarnetCaducado => "carnet_caducado".into(),
        ErrorRele::Admision(p) => format!(
            "admision:{}",
            match p {
                PasoDeAdmision::Tenant => 4,
                PasoDeAdmision::Reflexion => 5,
                PasoDeAdmision::Firma => 6,
                PasoDeAdmision::SecretoAsk => 7,
                PasoDeAdmision::Owner => 8,
            }
        ),
        ErrorRele::Plazo => "plazo".into(),
        ErrorRele::CarnetDelParVencido => "carnet_del_par_vencido".into(),
        otro => format!("{otro:?}"),
    }
}

/// Una salida de la sesión en el vocabulario de `escenarios`.
fn como_valor(salida: &SalidaDeSesion) -> Valor {
    let numero = |n: u32| Valor::Numero(f64::from(n));
    match salida {
        SalidaDeSesion::Enviar(t) => objeto([(
            "enviar",
            match &t.cuerpo {
                CuerpoRele::Apreton { suites, datos } => objeto([
                    ("fase", txt("apreton")),
                    ("suites", suites_como_valor(suites.as_ref())),
                    ("datos", txt(&hex_codificar(datos.bytes()))),
                ]),
                CuerpoRele::Datos { datos } => objeto([
                    ("fase", txt("datos")),
                    ("suites", Valor::Nulo),
                    ("datos", txt(&hex_codificar(datos.bytes()))),
                ]),
                CuerpoRele::Aborto { codigo, suites, .. } => objeto([
                    ("fase", txt("aborto")),
                    ("suites", suites_como_valor(suites.as_ref())),
                    ("code", txt(codigo.como_texto())),
                ]),
            },
        )]),
        SalidaDeSesion::TramaDuplicada => objeto([("duplicada", Valor::Booleano(true))]),
        SalidaDeSesion::Servida { dueno, spark_ids } => objeto([(
            "servida",
            objeto([
                ("dueno", txt(dueno)),
                (
                    "ids",
                    Valor::Lista(
                        spark_ids
                            .iter()
                            .map(|id| Valor::Numero(id.valor() as f64))
                            .collect(),
                    ),
                ),
            ]),
        )]),
        SalidaDeSesion::Fin(FinDeSesion::Entregada(e)) => objeto([
            ("fin", txt("entregada")),
            ("dueno", txt(&e.dueno)),
            ("validos", numero(e.sparks_validos)),
        ]),
        SalidaDeSesion::Fin(FinDeSesion::Acusada { sparks_validos }) => objeto([
            ("fin", txt("acusada")),
            ("validos", numero(*sparks_validos)),
        ]),
        SalidaDeSesion::Fin(FinDeSesion::Fallida(FalloDeSesion::Local(e))) => {
            objeto([("fin", txt("fallida")), ("motivo", txt(&motivo(e)))])
        }
        SalidaDeSesion::Fin(FinDeSesion::Fallida(FalloDeSesion::AbortoDelPar {
            codigo,
            suites,
            etapa,
        })) => objeto([
            ("fin", txt("aborto_del_par")),
            ("code", txt(codigo.como_texto())),
            ("suites", suites_como_valor(suites.as_ref())),
            (
                "etapa",
                txt(match etapa {
                    Etapa::Apreton => "apreton",
                    Etapa::Transporte => "transporte",
                }),
            ),
        ]),
        SalidaDeSesion::Fin(FinDeSesion::Fallida(FalloDeSesion::CierreDelPar(c))) => objeto([
            ("fin", txt("cierre_del_par")),
            ("code", txt(CIERRES[usize::from(c.como_byte())])),
        ]),
        SalidaDeSesion::Fin(FinDeSesion::Fallida(FalloDeSesion::Broker(c))) => {
            objeto([("fin", txt("broker")), ("code", txt(c.como_texto()))])
        }
    }
}

/// Una salida esperada con el nombre del blob de `datos` sustituido por sus bytes.
fn resolver(esperada: &Valor, blobs: &Valor) -> Valor {
    let Some(enviar) = esperada.campo("enviar") else {
        return esperada.clone();
    };
    let Valor::Objeto(o) = enviar else {
        panic!("enviar no es un objeto")
    };
    let mut nuevo = Objeto::new();
    for (clave, valor) in o.iter() {
        let valor = match (clave, valor) {
            ("datos", Valor::Texto(nombre)) => txt(texto(blobs, nombre)),
            _ => valor.clone(),
        };
        nuevo.insertar(clave, valor);
    }
    objeto([("enviar", Valor::Objeto(nuevo))])
}

/// Una trama del oráculo tal como la entrega el bróker (emisor = `par`).
fn trama_del_oraculo(
    t: &Valor,
    blobs: &Valor,
    par: &IdDePar,
    ask_id: &AskId,
    sesion: SesionId,
) -> TramaRele {
    let suites = campo(t, "suites").como_lista().map(|l| {
        ListaDeSuites::nueva(
            l.iter()
                .map(|n| NombreDeSuite::nuevo(n.como_texto().unwrap()).unwrap())
                .collect(),
        )
        .unwrap()
    });
    let datos = || DatosRele::nuevo(bytes(blobs, texto(t, "datos"))).unwrap();
    let cuerpo = match texto(t, "fase") {
        "apreton" => CuerpoRele::Apreton {
            suites,
            datos: datos(),
        },
        "datos" => CuerpoRele::Datos { datos: datos() },
        "aborto" => CuerpoRele::Aborto {
            codigo: CodigoDeAborto::desde_texto(texto(t, "code")).unwrap(),
            suites,
            mensaje: None,
        },
        otra => panic!("fase desconocida {otra}"),
    };
    TramaRele {
        par: par.clone(),
        ask_id: ask_id.clone(),
        sesion,
        suite: NombreDeSuite::nuevo(texto(t, "suite")).unwrap(),
        cuerpo,
    }
}

/// Un texto corto de un valor para los mensajes de fallo (los trozos miden decenas de KiB).
fn resumen(v: &Valor) -> String {
    let t = engram_motor::json::escribir(v).unwrap();
    let mut corte = t.len().min(240);
    while !t.is_char_boundary(corte) {
        corte -= 1;
    }
    if corte < t.len() {
        format!("{}…({} bytes)", &t[..corte], t.len())
    } else {
        t
    }
}

/// Lleva una sesión real por los pasos de un escenario y compara cada salida con la exigida.
fn ejecutar_escenario(r: &Valor, caso: &Valor, blobs: &Valor) {
    let e = campo(campo(r, "sesion"), "entradas");
    let ask_tag = texto(campo(r, "sesion"), "ask_tag");
    let nombre = texto(caso, "nombre");
    let rol = texto(caso, "rol");
    let config = |clave: &str| {
        caso.campo("config")
            .and_then(|c| c.campo(clave))
            .and_then(Valor::como_texto)
    };
    let nodos = campo(e, "nodos");
    let x = campo(e, "x25519");
    let (yo, otro, efimera, estatica) = match rol {
        "iniciador" => ("A", "B", "e_A", "s_A"),
        "respondedor" => ("B", "A", "e_B", "s_B"),
        otro => panic!("rol desconocido {otro}"),
    };
    let nodo = campo(nodos, yo);
    let mut credencial = Credencial {
        node_id: texto(nodo, "sub").into(),
        tenant: texto(nodo, "tenant").into(),
        carnet: texto(campo(e, "carnets"), yo).into(),
        clave: clave_del_nodo(e, yo),
    };
    let mut verificador = VerificadorDePares::nuevo(Some(jwks(e)), None);
    let par = IdDePar::nuevo(config("par").unwrap_or(texto(campo(nodos, otro), "peer"))).unwrap();
    let sesion = sesion_id(config("sesion").unwrap_or(texto(e, "sesion")));
    let ask_id = AskId::nuevo(texto(e, "ask_id")).unwrap();
    let mut claves = Some(ClavesDeSesion {
        estatica: privada(x, estatica),
        efimera: config("efimera").map_or_else(
            || privada(x, efimera),
            |h| ClavePrivadaX25519::desde_bytes(hex_decodificar(h).unwrap().try_into().unwrap()),
        ),
    });
    let reloj = numero(e, "reloj_ms") as i64;
    let momento = |ms: u64| Momento {
        monotono_ms: 7_000 + ms,
        pared_ms: reloj + ms as i64,
    };
    let esperados: Vec<Valor> = sparks(e).iter().map(SparkCompartido::a_json).collect();

    let mut sesion_rele: Option<SesionRele> = None;
    for (i, paso) in campo(caso, "pasos")
        .como_lista()
        .unwrap()
        .iter()
        .enumerate()
    {
        let m = momento(numero(paso, "ms") as u64);
        let entrada = campo(paso, "entrada");
        let mut ctx = ContextoDeSesion {
            momento: m,
            verificador: &mut verificador,
            credencial: &mut credencial,
        };
        let salidas = if let Some(s) = sesion_rele.as_mut() {
            match entrada.como_texto() {
                Some("vencimiento") => s.entrada(EntradaDeSesion::Vencimiento, &mut ctx),
                Some(otra) => panic!("{nombre}: entrada {otra} con la sesión ya abierta"),
                None => s.entrada(
                    EntradaDeSesion::Trama(trama_del_oraculo(
                        campo(entrada, "trama"),
                        blobs,
                        &par,
                        &ask_id,
                        sesion,
                    )),
                    &mut ctx,
                ),
            }
        } else {
            let (s, salidas) = match entrada.como_texto() {
                Some("iniciar") => SesionRele::iniciar(
                    DatosDelIniciador {
                        par: par.clone(),
                        ask_id: ask_id.clone(),
                        sesion,
                        suite: Suite::ColmenaRele1,
                        huella: huella_de_pregunta(&vector(e)),
                        secreto: SecretoDePregunta::desde_bytes(bytes_32(e, "t")),
                        owner_anunciado: config("owner_anunciado")
                            .unwrap_or(texto(campo(nodos, "B"), "owner"))
                            .into(),
                        plazo_de_la_oferta_ms: u64::MAX,
                    },
                    claves.take().unwrap(),
                    m,
                ),
                Some(otra) => panic!("{nombre}: entrada {otra} sin sesión"),
                None => SesionRele::responder(
                    trama_del_oraculo(campo(entrada, "trama"), blobs, &par, &ask_id, sesion),
                    DatosDelRespondedor {
                        huella: huella_de_pregunta(&vector(e)),
                        etiqueta: EtiquetaDePregunta::desde_texto(ask_tag).unwrap(),
                        sparks: sparks(e),
                    },
                    claves.take().unwrap(),
                    &mut ctx,
                ),
            };
            sesion_rele = Some(s);
            salidas
        };

        // Todo lo que sale va a este par, de esta sesión y de esta pregunta.
        for s in &salidas {
            if let SalidaDeSesion::Enviar(t) = s {
                assert_eq!(
                    (&t.par, t.sesion, &t.ask_id),
                    (&par, sesion, &ask_id),
                    "{nombre}, paso {i}"
                );
            }
            if let SalidaDeSesion::Fin(FinDeSesion::Entregada(entrega)) = s {
                assert_eq!(entrega.sparks, esperados, "{nombre}: Sparks entregados");
                assert_eq!(&entrega.par, &par);
            }
        }
        let obtenidas: Vec<Valor> = salidas.iter().map(como_valor).collect();
        let exigidas: Vec<Valor> = campo(paso, "salidas")
            .como_lista()
            .unwrap()
            .iter()
            .map(|v| resolver(v, blobs))
            .collect();
        if obtenidas != exigidas {
            panic!(
                "{nombre}, paso {i}:\n  obtenidas: {:?}\n  exigidas:  {:?}",
                obtenidas.iter().map(resumen).collect::<Vec<_>>(),
                exigidas.iter().map(resumen).collect::<Vec<_>>()
            );
        }
        let termino = salidas.iter().any(|s| matches!(s, SalidaDeSesion::Fin(_)));
        let s = sesion_rele.as_ref().unwrap();
        assert_eq!(
            s.terminada(),
            termino,
            "{nombre}, paso {i}: estado terminado"
        );
    }
}

/// Una `SesionRele` real en cada rol contra las tramas del oráculo: el flujo honrado byte a byte
/// y cada caso adverso de 7.4 expresable como bytes, con su veredicto exacto.
#[test]
fn escenarios_igual_que_el_oraculo() {
    let r = referencia();
    let escenarios = campo(&r, "escenarios");
    let blobs = campo(escenarios, "blobs");
    let lista = campo(escenarios, "escenarios").como_lista().unwrap();
    for caso in lista {
        ejecutar_escenario(&r, caso, blobs);
    }
    assert!(lista.len() >= 30, "faltan escenarios: {}", lista.len());
    eprintln!(
        "escenarios iguales que el oráculo: {} (honrados y adversos, los dos roles)",
        lista.len()
    );
}
