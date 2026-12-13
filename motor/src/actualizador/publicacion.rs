//! Lado del PUBLICADOR de una release: leer la semilla de la clave de firma sin dejarla en ningún
//! sitio, firmar el manifiesto y comprobar que lo firmado lo acepta [`Manifiesto::verificar`], y
//! dar la línea con la clave pública que se pega en el [`super::llavero`]. Lo usa la herramienta
//! interna `firmar_release` (ejemplo del motor: `motor/examples/firmar_release.rs`), que solo pone
//! la entrada y la salida; el producto no lo llama.
//!
//! La semilla (32 bytes, 64 dígitos hexadecimales en minúscula) llega por la variable de entorno
//! [`VARIABLE_SEMILLA`] o, si no está, por la entrada estándar; JAMÁS por argumento de la línea de
//! órdenes (lo vería cualquiera que liste procesos y queda en el historial de la consola). Se lee
//! con tope, se decodifica directamente a un contenedor que se borra al soltarse y ningún error ni
//! salida la repite.
//!
//! Puerta pública: [`VARIABLE_SEMILLA`], [`ErrorSemilla`], [`leer_clave`], [`firmar_manifiesto`],
//! [`linea_para_el_llavero`], [`semilla_nueva`].

use super::firma::FirmaPublicada;
use super::llavero::{IdClave, Llavero};
use super::manifiesto::{ErrorVerificacion, Manifiesto};
use crate::cifra::{
    hex_canonico_en, hex_codificar, ClavePrivadaEd25519, ClavePublicaEd25519, MaterialPrivado,
    Secreto,
};
use crate::error::ErrorCifra;
use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read};

/// Variable de entorno con la semilla de la clave de firma de releases.
pub const VARIABLE_SEMILLA: &str = "ENGRAM_SEMILLA_FIRMA";

/// Tope de lo que se lee de la entrada: la semilla mide 64 caracteres; con espacios y saltos de
/// línea alrededor no llega a esto. Más es un error, no algo que recortar.
const TOPE_ENTRADA: usize = 256;

/// Por qué no se ha podido leer la semilla. Ninguna variante lleva el texto recibido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorSemilla {
    /// No se pudo leer la entrada estándar.
    Lectura(io::ErrorKind),
    /// La entrada pasa de `TOPE_ENTRADA` bytes.
    DemasiadoLarga,
    /// No hay semilla: ni variable ni entrada.
    Ausente,
    /// No son 64 dígitos hexadecimales en minúscula (rodeados, como mucho, de espacios).
    Formato,
}

impl fmt::Display for ErrorSemilla {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lectura(k) => write!(f, "no se pudo leer la semilla de la entrada: {k}"),
            Self::DemasiadoLarga => write!(
                f,
                "la entrada pasa de {TOPE_ENTRADA} bytes: no es una semilla"
            ),
            Self::Ausente => write!(
                f,
                "no hay semilla: ponla en {VARIABLE_SEMILLA} o pásala por la entrada estándar"
            ),
            Self::Formato => write!(
                f,
                "la semilla debe ser de 64 dígitos hexadecimales en minúscula"
            ),
        }
    }
}

impl std::error::Error for ErrorSemilla {}

/// La clave de firma a partir de la semilla: de `variable` (el valor de [`VARIABLE_SEMILLA`], si
/// está puesta) o, si no, de `entrada`. Recibe el valor de la variable y no la lee él, para que
/// quien llama decida (y para probarlo sin tocar el entorno del proceso).
///
/// # Errors
/// [`ErrorSemilla`]; nunca con el texto recibido.
pub fn leer_clave(
    variable: Option<OsString>,
    entrada: &mut dyn Read,
) -> Result<ClavePrivadaEd25519, ErrorSemilla> {
    let texto = match variable {
        // Una variable que no es UTF-8 no es una semilla; su copia se suelta sin más, como la del
        // propio entorno del proceso, que tampoco se puede borrar desde aquí.
        Some(v) => MaterialPrivado::nuevo(
            v.into_string()
                .map_err(|_| ErrorSemilla::Formato)?
                .into_bytes(),
        ),
        None => leer_con_tope(entrada)?,
    };
    clave_de_texto(texto.bytes())
}

/// Lee como mucho [`TOPE_ENTRADA`] + 1 bytes a un búfer que se borra al soltarse. La capacidad
/// reservada de antemano cubre el tope entero, así que el `Vec` no se realoja y no deja copias
/// sueltas de lo leído (el búfer interno de la entrada estándar sí puede guardar una: «lo mejor
/// posible sin `unsafe`», como en [`crate::cifra`]).
fn leer_con_tope(entrada: &mut dyn Read) -> Result<MaterialPrivado, ErrorSemilla> {
    let mut leido = MaterialPrivado::nuevo(Vec::with_capacity(TOPE_ENTRADA + 1));
    let limite = (TOPE_ENTRADA + 1) as u64;
    entrada
        .take(limite)
        .read_to_end(leido.vec_mut())
        .map_err(|e| ErrorSemilla::Lectura(e.kind()))?;
    if leido.bytes().len() > TOPE_ENTRADA {
        return Err(ErrorSemilla::DemasiadoLarga);
    }
    Ok(leido)
}

/// 64 dígitos hexadecimales en minúscula, con espacios o saltos de línea alrededor (los de un
/// fichero o de la consola), a la clave. La semilla se decodifica dentro de un [`Secreto`].
fn clave_de_texto(texto: &[u8]) -> Result<ClavePrivadaEd25519, ErrorSemilla> {
    let recortado = texto.trim_ascii();
    if recortado.is_empty() {
        return Err(ErrorSemilla::Ausente);
    }
    let mut semilla = Secreto::<32>::nuevo([0; 32]);
    hex_canonico_en(recortado, semilla.exponer_mut()).map_err(|_| ErrorSemilla::Formato)?;
    Ok(ClavePrivadaEd25519::desde_semilla(*semilla.exponer()))
}

/// Firma los bytes EXACTOS de `manifiesto` con `clave` y devuelve el contenido del fichero de
/// firma, SOLO si [`Manifiesto::verificar`] lo acepta con `llavero`: así lo que se publica es lo
/// que aceptarán los clientes con ese llavero (manifiesto válido y canónico, clave listada).
///
/// # Errors
/// El [`ErrorVerificacion`] con que se rechazaría lo publicado.
pub fn firmar_manifiesto(
    manifiesto: &[u8],
    clave: &ClavePrivadaEd25519,
    llavero: &Llavero,
) -> Result<String, ErrorVerificacion> {
    let texto = FirmaPublicada::firmar(manifiesto, clave).a_texto();
    Manifiesto::verificar(manifiesto, texto.as_bytes(), llavero)?;
    Ok(texto)
}

/// La línea de Rust que se pega en el llavero para aceptar `publica`, con su identificador en un
/// comentario: `Some([0x.., ...]); // id <16 hex>`. Solo lleva la clave PÚBLICA.
pub fn linea_para_el_llavero(publica: &ClavePublicaEd25519) -> String {
    let bytes: Vec<String> = publica
        .bytes()
        .iter()
        .map(|b| format!("0x{b:02x}"))
        .collect();
    format!(
        "Some([{}]); // id {}",
        bytes.join(", "),
        IdClave::de(publica)
    )
}

/// Un par nuevo: la semilla en hexadecimal (para que el dueño la guarde fuera de línea; se borra
/// al soltarse) y la clave pública.
///
/// # Errors
/// [`ErrorCifra::Aleatorio`] si el sistema no da bytes aleatorios.
pub fn semilla_nueva() -> Result<(MaterialPrivado, ClavePublicaEd25519), ErrorCifra> {
    let clave = ClavePrivadaEd25519::generar()?;
    let texto = MaterialPrivado::nuevo(hex_codificar(clave.semilla()).into_bytes());
    Ok((texto, *clave.publica()))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::actualizador::firma::ErrorFirmaPublicada;
    use crate::actualizador::llavero::ErrorLlavero;
    use crate::actualizador::manifiesto::ErrorManifiesto;
    use crate::actualizador::pruebas_manifiesto::base;

    /// Semilla y clave pública del TEST 1 de RFC 8032 §7.1: una clave de pruebas pública.
    const SEMILLA: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    const PUBLICA: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";

    fn clave_de_prueba() -> ClavePrivadaEd25519 {
        leer_clave(None, &mut SEMILLA.as_bytes()).unwrap()
    }

    fn llavero_con(publica: &ClavePublicaEd25519) -> Llavero {
        Llavero::de_prueba(Some(*publica), None).unwrap()
    }

    /// Ninguna salida puede llevar la semilla, ni en minúscula ni en mayúscula, ni sus bytes en la
    /// forma de `Debug` de un array.
    fn sin_semilla(salida: &str) {
        assert!(!salida.contains(SEMILLA), "{salida}");
        assert!(!salida.contains(&SEMILLA.to_uppercase()), "{salida}");
        assert!(!salida.contains("157, 97, 177"), "{salida}");
    }

    #[test]
    fn la_semilla_entra_por_la_entrada_o_por_la_variable() {
        for entrada in [
            SEMILLA.to_string(),
            format!("{SEMILLA}\n"),
            format!("  {SEMILLA}\r\n"),
        ] {
            let c = leer_clave(None, &mut entrada.as_bytes()).unwrap();
            assert_eq!(hex_codificar(c.publica().bytes()), PUBLICA);
        }
        // La variable manda sobre la entrada (que aquí ni se lee).
        let c = leer_clave(Some(OsString::from(SEMILLA)), &mut &b"basura"[..]).unwrap();
        assert_eq!(hex_codificar(c.publica().bytes()), PUBLICA);
    }

    #[test]
    fn la_semilla_mal_formada_se_rechaza_sin_repetirla() {
        let largo = "0".repeat(TOPE_ENTRADA + 1);
        let mayusculas = SEMILLA.to_uppercase();
        let casos: [(&[u8], ErrorSemilla); 6] = [
            (b"", ErrorSemilla::Ausente),
            (b" \n", ErrorSemilla::Ausente),
            (largo.as_bytes(), ErrorSemilla::DemasiadoLarga),
            (&SEMILLA.as_bytes()[..63], ErrorSemilla::Formato),
            (mayusculas.as_bytes(), ErrorSemilla::Formato),
            (b"9d61 b19d", ErrorSemilla::Formato),
        ];
        for (entrada, esperado) in casos {
            let e = leer_clave(None, &mut &entrada[..]).unwrap_err();
            assert_eq!(e, esperado);
            sin_semilla(&format!("{e} {e:?}"));
        }
        let e = leer_clave(Some(OsString::from(&SEMILLA[1..])), &mut &b""[..]).unwrap_err();
        assert_eq!(e, ErrorSemilla::Formato);
    }

    #[test]
    fn lo_que_firma_lo_acepta_verificar() {
        let clave = clave_de_prueba();
        let llavero = llavero_con(clave.publica());
        let manifiesto = base().a_texto().unwrap();
        let firma = firmar_manifiesto(manifiesto.as_bytes(), &clave, &llavero).unwrap();
        let v = Manifiesto::verificar(manifiesto.as_bytes(), firma.as_bytes(), &llavero).unwrap();
        assert_eq!(v.manifiesto(), &base());
        assert_eq!(v.clave(), IdClave::de(clave.publica()));
        sin_semilla(&firma);
        sin_semilla(&format!("{clave:?}"));
    }

    #[test]
    fn no_firma_lo_que_ningun_cliente_aceptaria() {
        let clave = clave_de_prueba();
        let manifiesto = base().a_texto().unwrap();
        let otra = ClavePrivadaEd25519::desde_semilla([7; 32]);
        let errores = [
            firmar_manifiesto(
                manifiesto.as_bytes(),
                &clave,
                &Llavero::de_prueba(None, None).unwrap(),
            ),
            firmar_manifiesto(manifiesto.as_bytes(), &clave, &llavero_con(otra.publica())),
            firmar_manifiesto(
                format!("{manifiesto}\n").as_bytes(),
                &clave,
                &llavero_con(clave.publica()),
            ),
        ]
        .map(|r| r.unwrap_err());
        assert_eq!(
            errores,
            [
                ErrorVerificacion::Firma(ErrorFirmaPublicada::Llavero(ErrorLlavero::Vacio)),
                ErrorVerificacion::Firma(ErrorFirmaPublicada::Llavero(
                    ErrorLlavero::ClaveNoListada {
                        id: IdClave::de(clave.publica())
                    }
                )),
                ErrorVerificacion::Manifiesto(ErrorManifiesto::NoCanonico),
            ]
        );
        for e in &errores {
            sin_semilla(&format!("{e} {e:?}"));
        }
    }

    #[test]
    fn la_linea_del_llavero_es_la_clave_publica() {
        let clave = clave_de_prueba();
        let linea = linea_para_el_llavero(clave.publica());
        sin_semilla(&linea);
        assert!(linea.starts_with("Some([0xd7, 0x5a, "), "{linea}");
        assert!(linea.ends_with(&format!("]); // id {}", IdClave::de(clave.publica()))));
        let dentro = &linea[6..linea.find(']').unwrap()];
        let bytes: Vec<u8> = dentro
            .split(", ")
            .map(|b| u8::from_str_radix(b.trim_start_matches("0x"), 16).unwrap())
            .collect();
        assert_eq!(bytes, clave.publica().bytes());
    }

    #[test]
    fn la_semilla_nueva_da_la_clave_que_dice() {
        let (semilla, publica) = semilla_nueva().unwrap();
        assert_eq!(semilla.bytes().len(), 64);
        let c = leer_clave(None, &mut semilla.bytes()).unwrap();
        assert_eq!(c.publica(), &publica);
        assert_eq!(publica.comprobar_estricta(), Ok(()));
    }
}
