//! Pruebas de la puerta de confianza del manifiesto ([`Manifiesto::verificar`]): firma, llavero,
//! rotación, forma canónica, orden de las comprobaciones y formato del fichero de firma. Cada una
//! dice el fallo que caza.

use super::firma::{ErrorFirmaPublicada, FirmaPublicada, LONGITUD_FICHERO_FIRMA};
use super::llavero::{ErrorLlavero, Hueco, IdClave, Llavero};
use super::manifiesto::*;
use super::pruebas_manifiesto::{arbol, base};
use crate::cifra::{hex_codificar, hex_decodificar, ClavePrivadaEd25519};
use crate::error::ErrorFirma;
use crate::json::{self, Valor};

/// Claves de prueba derivadas de constantes evidentes; ninguna es real.
fn clave(n: u8) -> ClavePrivadaEd25519 {
    ClavePrivadaEd25519::desde_semilla([n; 32])
}

fn llavero(vigente: Option<u8>, siguiente: Option<u8>) -> Llavero {
    Llavero::de_prueba(
        vigente.map(|n| *clave(n).publica()),
        siguiente.map(|n| *clave(n).publica()),
    )
    .unwrap()
}

fn firma(bytes: &[u8], n: u8) -> String {
    FirmaPublicada::firmar(bytes, &clave(n)).a_texto()
}

fn canonico() -> String {
    base().a_texto().unwrap()
}

/// Verifica `texto` firmado con la clave `n` frente al llavero con la vigente `1`.
fn verificar_firmado(texto: &str, n: u8) -> Result<ManifiestoVerificado, ErrorVerificacion> {
    Manifiesto::verificar(
        texto.as_bytes(),
        firma(texto.as_bytes(), n).as_bytes(),
        &llavero(Some(1), None),
    )
}

fn no_valida(e: ErrorFirma) -> ErrorVerificacion {
    ErrorVerificacion::Firma(ErrorFirmaPublicada::NoValida(e))
}

#[test]
fn firma_valida_da_el_manifiesto_verificado() {
    let v = verificar_firmado(&canonico(), 1).unwrap();
    assert_eq!(v.manifiesto(), &base());
    assert_eq!(v.clave(), IdClave::de(clave(1).publica()));
    assert_eq!(v.hueco(), Hueco::Vigente);
}

/// Caza: verificar después de leer, o devolver el manifiesto aunque la firma falle.
#[test]
fn un_bit_cambiado_en_el_manifiesto_se_rechaza() {
    let t = canonico();
    let f = firma(t.as_bytes(), 1);
    let l = llavero(Some(1), None);
    for i in (0..t.len()).step_by(7) {
        for bit in [0x01u8, 0x20, 0x80] {
            let mut b = t.clone().into_bytes();
            b[i] ^= bit;
            assert_eq!(
                Manifiesto::verificar(&b, f.as_bytes(), &l),
                Err(no_valida(ErrorFirma::NoCoincide)),
                "byte {i}, bit {bit:#x}"
            );
        }
    }
}

#[test]
fn un_bit_cambiado_en_la_firma_o_en_el_identificador_se_rechaza() {
    let t = canonico();
    let f = firma(t.as_bytes(), 1);
    let l = llavero(Some(1), None);
    let inicio_id = "engram-firma-v1 ".len();
    let inicio_firma = inicio_id + 17;
    for i in 0..f.len() {
        let mut b = f.clone().into_bytes();
        b[i] ^= 0x01;
        let r = Manifiesto::verificar(t.as_bytes(), &b, &l);
        assert!(
            matches!(r, Err(ErrorVerificacion::Firma(_))),
            "byte {i}: {r:?}"
        );
        // Cambiar un dígito por otro dígito válido: el identificador ya no está en el llavero;
        // la firma ya no corresponde (o su S se sale de rango).
        let mut d = f.clone().into_bytes();
        d[i] = if d[i] == b'0' { b'1' } else { b'0' };
        let r = Manifiesto::verificar(t.as_bytes(), &d, &l);
        if (inicio_id..inicio_id + 16).contains(&i) {
            assert!(
                matches!(
                    r,
                    Err(ErrorVerificacion::Firma(ErrorFirmaPublicada::Llavero(
                        ErrorLlavero::ClaveNoListada { .. }
                    )))
                ),
                "byte {i}: {r:?}"
            );
        } else if (inicio_firma..inicio_firma + 128).contains(&i) {
            assert!(
                matches!(
                    r,
                    Err(ErrorVerificacion::Firma(ErrorFirmaPublicada::NoValida(_)))
                ),
                "byte {i}: {r:?}"
            );
        } else {
            assert!(matches!(r, Err(ErrorVerificacion::Firma(_))), "byte {i}");
        }
    }
}

#[test]
fn clave_no_listada_se_rechaza() {
    let r = verificar_firmado(&canonico(), 9);
    assert_eq!(
        r,
        Err(ErrorVerificacion::Firma(ErrorFirmaPublicada::Llavero(
            ErrorLlavero::ClaveNoListada {
                id: IdClave::de(clave(9).publica())
            }
        )))
    );
}

/// Caza: un llavero vacío que acepta.
#[test]
fn llavero_vacio_es_cerrado() {
    let t = canonico();
    let f = firma(t.as_bytes(), 1);
    let vacio = Err(ErrorVerificacion::Firma(ErrorFirmaPublicada::Llavero(
        ErrorLlavero::Vacio,
    )));
    assert_eq!(
        Manifiesto::verificar(t.as_bytes(), f.as_bytes(), &llavero(None, None)),
        vacio
    );
    // El de producción, mientras esté vacío, igual.
    let produccion = Llavero::produccion().unwrap();
    if produccion.esta_vacio() {
        assert_eq!(
            Manifiesto::verificar(t.as_bytes(), f.as_bytes(), &produccion),
            vacio
        );
    }
}

#[test]
fn rotacion_acepta_la_vigente_y_la_siguiente() {
    let t = canonico();
    let l = llavero(Some(1), Some(2));
    let v = Manifiesto::verificar(t.as_bytes(), firma(t.as_bytes(), 2).as_bytes(), &l).unwrap();
    assert_eq!(
        (v.hueco(), v.clave()),
        (Hueco::Siguiente, IdClave::de(clave(2).publica()))
    );
    let v = Manifiesto::verificar(t.as_bytes(), firma(t.as_bytes(), 1).as_bytes(), &l).unwrap();
    assert_eq!(v.hueco(), Hueco::Vigente);
    assert!(Manifiesto::verificar(t.as_bytes(), firma(t.as_bytes(), 3).as_bytes(), &l).is_err());
}

/// Caza: saltarse la comprobación canónica. Cada variante la entiende el lector estricto (se
/// comprueba) y lleva una firma válida de una clave listada: solo la forma canónica la para.
#[test]
fn firma_valida_de_un_manifiesto_no_canonico_se_rechaza() {
    let t = canonico();
    let mut desordenado = Valor::Objeto(json::Objeto::new());
    if let (Valor::Objeto(destino), Some(origen)) = (&mut desordenado, arbol().como_objeto()) {
        let mut pares: Vec<_> = origen.iter().collect();
        pares.reverse();
        for (k, v) in pares {
            destino.insertar(k, v.clone());
        }
    }
    let variantes = [
        format!("{t}\n"),
        format!(" {t}"),
        t.replacen("\"esquema\": 2", "\"esquema\":  2", 1),
        t.replacen("\"esquema\": 2,", "\"esquema\": 7,\n  \"esquema\": 2,", 1),
        t.replacen("\"esquema\": 2", "\"esquema\": 2.0", 1),
        t.replacen("\"esquema\": 2", "\"esquema\": 2e0", 1),
        t.replacen("\"5.0.0\"", "\"\\u0035.0.0\"", 1),
        t.replace('\n', "\r\n"),
        json::escribir(&arbol()).unwrap(),
        json::escribir_sangrado(&desordenado).unwrap(),
    ];
    for v in &variantes {
        assert_ne!(v, &t);
        assert_eq!(Manifiesto::leer(v.as_bytes()).unwrap(), base(), "{v}");
        assert_eq!(
            verificar_firmado(v, 1),
            Err(ErrorVerificacion::Manifiesto(ErrorManifiesto::NoCanonico)),
            "{v}"
        );
    }
}

#[test]
fn firma_valida_de_un_manifiesto_que_el_lector_rechaza_da_el_error_del_lector() {
    let t = canonico();
    let variantes = [
        t.replacen("\"proto\": 1,", "\"proto\": 1,\n  \"extra\": 0,", 1),
        t.replacen("\"5.0.0\"", "\"v5.0.0\"", 1),
        "{}".to_string(),
        "no es json".to_string(),
        "[]".to_string(),
    ];
    for v in &variantes {
        let del_lector = Manifiesto::leer(v.as_bytes()).unwrap_err();
        assert_eq!(
            verificar_firmado(v, 1),
            Err(ErrorVerificacion::Manifiesto(del_lector)),
            "{v}"
        );
    }
    // Bytes que no son UTF-8, firmados: el lector dice por qué.
    let b = [0xffu8, 0xfe];
    assert_eq!(
        Manifiesto::verificar(&b, firma(&b, 1).as_bytes(), &llavero(Some(1), None)),
        Err(ErrorVerificacion::Manifiesto(ErrorManifiesto::NoEsTexto))
    );
}

/// Los activos de plataformas que este ejecutable no conoce no rompen la forma canónica.
#[test]
fn un_activo_de_objetivo_desconocido_sigue_valiendo() {
    let mut v = arbol();
    if let Valor::Objeto(raiz) = &mut v {
        if let Some(Valor::Lista(activos)) = raiz.obtener_mut("activos") {
            activos.insert(
                1,
                json::objeto([
                    (
                        "objetivo",
                        Valor::Texto("riscv64gc-unknown-linux-gnu".into()),
                    ),
                    (
                        "nombre",
                        Valor::Texto("engram-5.0.0-riscv64gc-unknown-linux-gnu".into()),
                    ),
                    ("bytes", Valor::Numero(5000.0)),
                    ("sha256", Valor::Texto("ab".repeat(32))),
                ]),
            );
        }
    }
    let t = json::escribir_sangrado(&v).unwrap();
    let m = verificar_firmado(&t, 1).unwrap();
    assert_eq!(m.manifiesto().ignorados(), 1);
    assert_eq!(m.manifiesto().activos(), base().activos());
}

#[test]
fn la_firma_de_otra_release_o_sin_contexto_no_vale() {
    let t = canonico();
    let otro = t.replacen("\"proto\": 1", "\"proto\": 2", 1);
    let l = llavero(Some(1), None);
    assert_eq!(
        Manifiesto::verificar(t.as_bytes(), firma(otro.as_bytes(), 1).as_bytes(), &l),
        Err(no_valida(ErrorFirma::NoCoincide))
    );
    // Una firma de la misma clave sobre los bytes SIN el contexto no vale como firma de
    // manifiesto (separación de dominio).
    let cruda = clave(1).firmar(t.as_bytes());
    let texto = format!(
        "engram-firma-v1 {} {}\n",
        IdClave::de(clave(1).publica()),
        hex_codificar(cruda.bytes())
    );
    assert_eq!(
        Manifiesto::verificar(t.as_bytes(), texto.as_bytes(), &l),
        Err(no_valida(ErrorFirma::NoCoincide))
    );
}

/// Caza: aceptar S no reducido (la misma firma con S + L).
#[test]
fn la_firma_con_s_mas_l_se_rechaza() {
    let t = canonico();
    let f = firma(t.as_bytes(), 1);
    let (cabeza, firma_hex) = f.trim_end().rsplit_once(' ').unwrap();
    let mut b = hex_decodificar(firma_hex).unwrap();
    let l = hex_decodificar("edd3f55c1a631258d69cf7a2def9de1400000000000000000000000000000010")
        .unwrap();
    let mut acarreo = 0u16;
    for (x, y) in b[32..].iter_mut().zip(&l) {
        let s = u16::from(*x) + u16::from(*y) + acarreo;
        *x = s as u8;
        acarreo = s >> 8;
    }
    assert_eq!(acarreo, 0, "S + L cabe en 256 bits");
    let maleable = format!("{cabeza} {}\n", hex_codificar(&b));
    assert_eq!(
        Manifiesto::verificar(t.as_bytes(), maleable.as_bytes(), &llavero(Some(1), None)),
        Err(no_valida(ErrorFirma::EscalarNoCanonico))
    );
}

#[test]
fn el_tope_se_mira_antes_que_la_firma() {
    let grande = vec![b' '; TOPE_MANIFIESTO + 1];
    assert_eq!(
        Manifiesto::verificar(&grande, b"", &llavero(Some(1), None)),
        Err(ErrorVerificacion::Manifiesto(
            ErrorManifiesto::DemasiadoGrande {
                bytes: TOPE_MANIFIESTO + 1
            }
        ))
    );
}

#[test]
fn el_fichero_de_firma_tiene_una_sola_forma() {
    let t = canonico();
    let f = firma(t.as_bytes(), 1);
    assert_eq!(f.len(), LONGITUD_FICHERO_FIRMA);
    assert_eq!(LONGITUD_FICHERO_FIRMA, 162);
    let leida = FirmaPublicada::leer(f.as_bytes()).unwrap();
    assert_eq!(leida.a_texto(), f);
    assert_eq!(leida.id(), IdClave::de(clave(1).publica()));
    let sin_salto = f.trim_end();
    let casos: Vec<(String, ErrorFirmaPublicada)> = vec![
        (
            sin_salto.to_string(),
            ErrorFirmaPublicada::Longitud { encontrada: 161 },
        ),
        (
            format!("{sin_salto}\r\n"),
            ErrorFirmaPublicada::Longitud { encontrada: 163 },
        ),
        (
            format!("{f} "),
            ErrorFirmaPublicada::Longitud { encontrada: 163 },
        ),
        (
            format!("{sin_salto} "),
            ErrorFirmaPublicada::Formato { posicion: 161 },
        ),
        (
            f.replacen("v1", "v2", 1),
            ErrorFirmaPublicada::Formato { posicion: 14 },
        ),
        (
            f.replacen(' ', "\t", 1),
            ErrorFirmaPublicada::Formato { posicion: 15 },
        ),
        (
            format!("{}{}", &f[..20], f[20..].to_uppercase()),
            ErrorFirmaPublicada::Formato {
                posicion: f[20..].find(|c: char| c.is_ascii_lowercase()).unwrap() + 20,
            },
        ),
    ];
    for (texto, esperado) in casos {
        assert_eq!(
            FirmaPublicada::leer(texto.as_bytes()),
            Err(esperado),
            "{texto:?}"
        );
        assert_eq!(
            Manifiesto::verificar(t.as_bytes(), texto.as_bytes(), &llavero(Some(1), None)),
            Err(ErrorVerificacion::Firma(esperado))
        );
    }
}
