//! Pruebas internas de la verificación de carnets de par. El contraste con el `PeerAuth` real de
//! Node (casos de tolerancia, `kid` desconocido, enfriamiento, tenant y `cnf.pem`) está en
//! `motor/tests/colmena_pares_diferencial.rs`; aquí solo lo que Node no puede dar: el reloj leído
//! una sola vez, la entrada hostil y las reglas que Rust endurece.

use super::*;
use crate::cifra::{base64url_codificar, ClavePrivadaEd25519};
use crate::json::{escribir, leer};
use std::cell::Cell;
use std::rc::Rc;

const T_MS: i64 = 1_780_000_000_000;

fn panel() -> ClavePrivadaEd25519 {
    ClavePrivadaEd25519::desde_semilla([1; 32])
}

fn jwks_del_panel() -> Jwks {
    let x = base64url_codificar(panel().publica().bytes());
    let texto = format!(
        r#"{{"keys":[{{"kty":"OKP","crv":"Ed25519","x":"{x}","kid":"k1","use":"sig","alg":"EdDSA"}}]}}"#
    );
    Jwks::desde_valor(&leer(&texto).unwrap()).unwrap()
}

fn pem_del_par() -> String {
    ClavePrivadaEd25519::desde_semilla([16; 32])
        .publica()
        .a_pem()
}

/// Reclamaciones válidas en `T_MS`, con `cambios` aplicados encima (`(clave, JSON)`; un `null`
/// literal quita la clave).
fn carnet(cambios: &[(&str, &str)]) -> String {
    let mut r = leer(&format!(
        r#"{{"iss":"colmena-panel","aud":"colmena-broker","sub":"nodo-b","owner":"b@ejemplo.es","tenant":"t1","grupos":[3,5],"cnf":{{"pem":{}}},"exp":{}}}"#,
        escribir(&Valor::Texto(pem_del_par())).unwrap(),
        T_MS / 1000 + 1800
    ))
    .unwrap();
    let Valor::Objeto(ref mut o) = r else {
        panic!("el literal es un objeto")
    };
    for (clave, json) in cambios {
        let valor = leer(json).unwrap();
        if valor.es_nulo() {
            o.eliminar(clave);
        } else {
            o.insertar(*clave, valor);
        }
    }
    let entrada = format!(
        "{}.{}",
        base64url_codificar(br#"{"alg":"EdDSA","kid":"k1"}"#),
        base64url_codificar(escribir(&r).unwrap().as_bytes())
    );
    let firma = panel().firmar(entrada.as_bytes());
    format!("{entrada}.{}", base64url_codificar(firma.bytes()))
}

/// Un reloj que cuenta cuántas veces se le lee.
struct RelojContado {
    ahora: i64,
    lecturas: Rc<Cell<u32>>,
}

impl Reloj for RelojContado {
    fn ahora_ms(&mut self) -> i64 {
        self.lecturas.set(self.lecturas.get() + 1);
        self.ahora
    }
}

fn reloj(ahora: i64) -> RelojContado {
    RelojContado {
        ahora,
        lecturas: Rc::new(Cell::new(0)),
    }
}

fn verificador() -> VerificadorDePares {
    VerificadorDePares::nuevo(Some(jwks_del_panel()), None)
}

#[test]
fn un_carnet_valido_da_la_identidad_del_par() {
    let par = verificador()
        .verificar(&carnet(&[]), &mut reloj(T_MS))
        .unwrap();
    assert_eq!(par.node_id, "nodo-b");
    assert_eq!(par.owner, "b@ejemplo.es");
    assert_eq!(par.tenant, "t1");
    assert_eq!(par.grupos, vec![3, 5]);
    assert_eq!(par.clave.a_pem(), pem_del_par());
}

#[test]
fn el_reloj_se_lee_una_sola_vez_por_verificacion() {
    // Caducidad y enfriamiento se juzgan en el MISMO instante: dos lecturas podrían partirlos.
    let mut r = reloj(T_MS);
    verificador().verificar(&carnet(&[]), &mut r).unwrap();
    assert_eq!(r.lecturas.get(), 1);
}

#[test]
fn un_carnet_vacio_no_lee_el_reloj() {
    let mut r = reloj(T_MS);
    assert!(verificador().verificar("", &mut r).is_err());
    assert_eq!(r.lecturas.get(), 0);
}

#[test]
fn la_gracia_de_60_s_es_exacta() {
    let exp = T_MS / 1000;
    let c = carnet(&[("exp", &(exp - 59).to_string())]);
    assert!(verificador().verificar(&c, &mut reloj(T_MS)).is_ok());
    let c = carnet(&[("exp", &(exp - 60).to_string())]);
    assert_eq!(
        verificador().verificar(&c, &mut reloj(T_MS)).unwrap_err(),
        RechazoDePar::CarnetCaducado
    );
}

#[test]
fn lo_que_rust_exige_de_mas_que_node_se_rechaza() {
    for (nombre, cambios) in [
        ("sin exp (D-315)", vec![("exp", "null")]),
        ("sin owner (D-316)", vec![("owner", "null")]),
        ("grupos no enteros (D-317)", vec![("grupos", r#"[3,"a"]"#)]),
        ("grupos fraccionarios (D-317)", vec![("grupos", "[1.5]")]),
        ("grupos fuera de i64 (D-317)", vec![("grupos", "[1e30]")]),
    ] {
        let rechazo = verificador()
            .verificar(&carnet(&cambios), &mut reloj(T_MS))
            .unwrap_err();
        assert!(matches!(rechazo, RechazoDePar::Otro(_)), "{nombre}");
    }
}

#[test]
fn los_grupos_que_no_son_lista_son_vacios() {
    let par = verificador()
        .verificar(&carnet(&[("grupos", r#""x""#)]), &mut reloj(T_MS))
        .unwrap();
    assert!(par.grupos.is_empty());
}

#[test]
fn el_pem_ha_de_ser_canonico() {
    let crlf = pem_del_par().replace('\n', "\r\n");
    let c = carnet(&[(
        "cnf",
        &format!(r#"{{"pem":{}}}"#, escribir(&Valor::Texto(crlf)).unwrap()),
    )]);
    assert!(matches!(
        verificador().verificar(&c, &mut reloj(T_MS)),
        Err(RechazoDePar::Otro(_))
    ));
}

#[test]
fn una_clave_de_par_debil_se_rechaza() {
    let honesta = *ClavePrivadaEd25519::desde_semilla([16; 32])
        .publica()
        .bytes();
    let mut neutra = [0u8; 32];
    neutra[0] = 1;
    // p - 1 = -1: el punto (0, -1), de orden 2.
    let mut orden_2 = [0xff_u8; 32];
    orden_2[0] = 0xec;
    orden_2[31] = 0x7f;
    let mut neutra_con_signo = neutra;
    neutra_con_signo[31] = 0x80;
    let mut fuera_de_la_curva = [0u8; 32];
    fuera_de_la_curva[0] = 2;
    for (nombre, bytes) in [
        ("neutra", neutra),
        ("de orden 2", orden_2),
        ("neutra con signo", neutra_con_signo),
        ("con torsión", mas_el_punto_de_orden_2(honesta)),
        ("fuera de la curva", fuera_de_la_curva),
    ] {
        let pem = ClavePublicaEd25519::desde_bytes(bytes).a_pem();
        let c = carnet(&[(
            "cnf",
            &format!(r#"{{"pem":{}}}"#, escribir(&Valor::Texto(pem)).unwrap()),
        )]);
        match verificador().verificar(&c, &mut reloj(T_MS)) {
            Err(RechazoDePar::Otro(motivo)) => {
                assert!(
                    motivo.contains("no identifica a nadie"),
                    "{nombre}: {motivo}"
                );
            }
            otro => panic!("{nombre}: {otro:?}"),
        }
    }
}

/// (x, y) + (0, -1) = (-x, -y): una clave honesta con un componente de torsión añadido.
fn mas_el_punto_de_orden_2(clave: [u8; 32]) -> [u8; 32] {
    let signo = clave[31] & 0x80;
    let mut y = clave;
    y[31] &= 0x7f;
    let mut p = [0xff_u8; 32];
    p[0] = 0xed;
    p[31] = 0x7f;
    let mut resta = [0u8; 32];
    let mut prestado = 0i16;
    for i in 0..32 {
        let d = i16::from(p[i]) - i16::from(y[i]) - prestado;
        prestado = i16::from(d < 0);
        resta[i] = u8::try_from(d.rem_euclid(256)).unwrap();
    }
    resta[31] |= signo ^ 0x80;
    resta
}

/// Un origen que cuenta las veces que se le llama y devuelve siempre lo mismo.
struct OrigenFijo {
    llamadas: Rc<Cell<u32>>,
    respuesta: Result<Jwks, String>,
}

impl OrigenDeJwks for OrigenFijo {
    fn traer(&mut self) -> Result<Jwks, String> {
        self.llamadas.set(self.llamadas.get() + 1);
        self.respuesta.clone()
    }
}

fn con_origen(
    jwks: Option<Jwks>,
    respuesta: Result<Jwks, String>,
) -> (VerificadorDePares, Rc<Cell<u32>>) {
    let llamadas = Rc::new(Cell::new(0));
    let origen = OrigenFijo {
        llamadas: Rc::clone(&llamadas),
        respuesta,
    };
    (
        VerificadorDePares::nuevo(jwks, Some(Box::new(origen))),
        llamadas,
    )
}

#[test]
fn sin_jwks_guardado_se_trae_antes_de_verificar() {
    let (mut v, llamadas) = con_origen(None, Ok(jwks_del_panel()));
    assert!(v.verificar(&carnet(&[]), &mut reloj(T_MS)).is_ok());
    assert_eq!(llamadas.get(), 1);
    // Ya lo tiene: no vuelve a la red.
    assert!(v.verificar(&carnet(&[]), &mut reloj(T_MS + 1)).is_ok());
    assert_eq!(llamadas.get(), 1);
}

#[test]
fn el_fallo_del_origen_se_cita_y_consume_la_ventana() {
    let (mut v, llamadas) = con_origen(None, Err("sin red".to_string()));
    let RechazoDePar::Otro(motivo) = v.verificar(&carnet(&[]), &mut reloj(T_MS)).unwrap_err()
    else {
        panic!("un fallo del origen no es caducidad")
    };
    assert!(motivo.contains("sin red"), "{motivo}");
    // Dentro de la ventana: rechazo inmediato y cero red.
    assert!(v.verificar(&carnet(&[]), &mut reloj(T_MS + 1)).is_err());
    assert_eq!(llamadas.get(), 1);
    // Al cumplirse el minuto exacto se vuelve a intentar.
    assert!(v
        .verificar(&carnet(&[]), &mut reloj(T_MS + ENFRIAMIENTO_DEL_REFETCH_MS))
        .is_err());
    assert_eq!(llamadas.get(), 2);
}

#[test]
fn un_kid_desconocido_sin_via_de_refresco_es_final() {
    let vacio = Jwks::desde_valor(&leer(r#"{"keys":[]}"#).unwrap()).unwrap();
    let mut v = VerificadorDePares::nuevo(Some(vacio), None);
    assert!(v.verificar(&carnet(&[]), &mut reloj(T_MS)).is_err());
}

#[test]
fn la_entrada_hostil_nunca_entra_en_panico() {
    let valido = carnet(&[]);
    let mut v = verificador();
    let mut casos = vec![
        String::new(),
        ".".to_string(),
        "..".to_string(),
        "a.b.c".to_string(),
        "x".repeat(100_000),
        "ñ.ñ.ñ".to_string(),
    ];
    // Truncados y con un byte cambiado de un carnet bueno, en cada posición.
    for i in 0..valido.len() {
        casos.push(valido[..i].to_string());
        let mut bytes = valido.clone().into_bytes();
        bytes[i] = b'!';
        casos.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    for caso in &casos {
        let _ = v.verificar(caso, &mut reloj(T_MS));
    }
}

#[test]
fn el_debug_no_enseña_las_claves() {
    let texto = format!("{:?}", verificador());
    assert!(texto.contains("con_jwks: true"), "{texto}");
    assert!(!texto.contains("kid"), "{texto}");
}

#[test]
fn la_caducidad_que_se_devuelve_es_la_misma_regla_que_acepta() {
    // `caduca_en_ms` es el primer milisegundo que la propia verificación ya rechazaría: un
    // milisegundo antes vale y en él caduca, con `exp` entero y fraccionario.
    let exp = T_MS / 1000;
    for (texto_exp, esperado) in [
        (exp.to_string(), (exp + 60) * 1000),
        (format!("{exp}.5"), (exp + 61) * 1000),
    ] {
        let c = carnet(&[("exp", &texto_exp)]);
        let par = verificador().verificar(&c, &mut reloj(T_MS)).unwrap();
        assert_eq!(par.caduca_en_ms, esperado, "{texto_exp}");
        assert!(verificador()
            .verificar(&c, &mut reloj(esperado - 1))
            .is_ok());
        assert_eq!(
            verificador()
                .verificar(&c, &mut reloj(esperado))
                .unwrap_err(),
            RechazoDePar::CarnetCaducado
        );
    }
}
