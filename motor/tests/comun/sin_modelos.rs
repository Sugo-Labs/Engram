//! DUEÑO ÚNICO de la renuncia explícita a las pruebas que necesitan ficheros que el repositorio no
//! lleva (modelos GGUF, vectores de referencia personales, datos de Unicode de llama.cpp).
//!
//! Esas pruebas FALLAN a propósito cuando les falta su fichero: saltarse en silencio dejaría la
//! paridad sin verificar. La única forma de omitirlas es declararlo a propósito con
//! `ENGRAM_PRUEBAS_SIN_MODELOS=1` (valor exacto `1`), pensado para máquinas que no pueden tener
//! esos ficheros, como la integración continua. Con la renuncia puesta cada omisión deja un aviso
//! por la salida de error; sin ella, [`omitir_si_falta`] y [`omitir_si_no_existe`] devuelven `false`
//! y la prueba sigue su camino normal hasta el pánico de siempre, con su mensaje de siempre.
//!
//! El fichero es autocontenido (solo `std`) para poder montarlo con `#[path]` desde cualquier binario
//! de pruebas de `motor` y de `engram` sin arrastrar el resto del andamiaje común.
#![allow(
    dead_code,
    reason = "andamiaje de pruebas: cada binario usa solo parte de sus ayudantes"
)]

use std::path::Path;

/// Variable de entorno con la que se renuncia, a propósito, a las pruebas que necesitan ficheros ausentes.
pub const RENUNCIA: &str = "ENGRAM_PRUEBAS_SIN_MODELOS";

/// Renuncia, también explícita, a las pruebas cruzadas con el bróker de Node real (necesitan su
/// repositorio y `node`, que la integración continua no tiene). Es una variable PROPIA y no
/// [`RENUNCIA`]: quien renuncia a los modelos (CI) no renuncia por ello a que una prueba cruzada
/// con el bróker, en la máquina de desarrollo, falle si falta su carpeta; y al revés.
pub const RENUNCIA_BROKER_NODE: &str = "ENGRAM_PRUEBAS_SIN_BROKER_NODE";

/// `true` si el valor de una renuncia es exactamente `1`. Cualquier otro (`true`, `0`, vacío) no
/// cuenta: una renuncia es una decisión deliberada, no un valor «parecido a verdadero».
pub fn renuncia_en(valor: Option<&str>) -> bool {
    valor == Some("1")
}

/// `true` si esta ejecución declara con `renuncia` (nombre de variable) que no dispone de los ficheros.
pub fn renuncia_declarada_de(renuncia: &str) -> bool {
    renuncia_en(std::env::var(renuncia).ok().as_deref())
}

/// `true` si esta ejecución declara a propósito que no dispone de los modelos ni de las referencias.
pub fn renuncia_declarada() -> bool {
    renuncia_declarada_de(RENUNCIA)
}

/// Texto del aviso de una omisión bajo la variable de renuncia `renuncia`; un solo formato para
/// todas las suites.
pub fn aviso_de(renuncia: &str, prueba: &str, que_falta: &str) -> String {
    format!("AVISO: {prueba} OMITIDA: falta {que_falta} y {renuncia}=1")
}

/// Texto del aviso de una omisión por falta de modelos o referencias.
pub fn aviso(prueba: &str, que_falta: &str) -> String {
    aviso_de(RENUNCIA, prueba, que_falta)
}

/// Decide si `prueba` debe omitirse porque falta alguna de las `variables` de fichero y se ha
/// declarado la renuncia `renuncia`. Con ella puesta y alguna variable sin definir, avisa por la
/// salida de error y devuelve `true`. En cualquier otro caso devuelve `false`: con todas definidas
/// la prueba corre normal aunque la renuncia esté puesta, y sin renuncia sigue el camino de siempre
/// (el pánico explicativo).
pub fn omitir_si_falta_con(renuncia: &str, prueba: &str, variables: &[&str]) -> bool {
    if !renuncia_declarada_de(renuncia) {
        return false;
    }
    match variables.iter().find(|v| std::env::var_os(v).is_none()) {
        Some(falta) => {
            eprintln!("{}", aviso_de(renuncia, prueba, falta));
            true
        }
        None => false,
    }
}

/// [`omitir_si_falta_con`] bajo la renuncia de los modelos ([`RENUNCIA`]).
pub fn omitir_si_falta(prueba: &str, variables: &[&str]) -> bool {
    omitir_si_falta_con(RENUNCIA, prueba, variables)
}

/// Como [`omitir_si_falta`], para una prueba cuyo fichero no lo da una variable sino una ruta fija
/// (el modelo que el demonio de prueba lee del repositorio). `que_es` nombra el fichero en el aviso.
pub fn omitir_si_no_existe(prueba: &str, que_es: &str, ruta: &Path) -> bool {
    if !renuncia_declarada() || ruta.is_file() {
        return false;
    }
    eprintln!(
        "{}",
        aviso(prueba, &format!("{que_es} en {}", ruta.display()))
    );
    true
}
