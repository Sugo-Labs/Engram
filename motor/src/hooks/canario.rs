//! Registro del canary: una línea JSON por evento (porte de los `appendFileSync` de los hooks).
//!
//! Por qué «mejor esfuerzo» y sin crear la carpeta: el registro es telemetría
//! observacional; si `data/` no existe se pierde la línea en silencio, igual que en
//! Node, en vez de crear carpetas por sorpresa en una instalación a medias.
//!
//! Dos formas de línea, las dos de Node: la de los hooks (`{ts, type, ...}`, [`registrar`]) y la
//! de los eventos de las herramientas (`{ts, source, pid, ...}`, `logCanaryEvent` de
//! `engram-app.js`, [`registrar_evento`]). Un solo escritor ([`anexar`]) para las dos.
//!
//! Los nombres de campo y de fuente son de ESTE módulo: quien lee el registro
//! (`crate::canario`) los importa de aquí y no los repite, así que renombrar uno cambia
//! escritor y lector a la vez.
//!
//! Lo escriben a la vez los hooks (un proceso por evento) y el demonio, y guarda meses de actividad:
//! pasado [`UMBRAL_ROTACION`] se estrena fichero y el lleno queda como generación anterior
//! ([`crate::rotacion`]), que el lector también lee.
//!
//! Puerta pública: [`registrar`], [`registrar_evento`], [`anexar`], [`huella_de_consulta`] y las constantes `CAMPO_*` y `FUENTE_*`.

use crate::cifra::{hex_codificar, sha256};
use crate::compat_js::{ahora_ms, iso_desde_ms, longitud_utf16};
use crate::json::{escribir, Objeto, Valor};
use crate::rotacion::rotar_si_pasa;
use std::io::Write;
use std::path::Path;

/// Tamaño del registro vigente a partir del cual se estrena otro. Las medidas que miran todo el
/// historial (`afinar`) necesitan semanas de uso intenso: con la generación anterior quedan siempre
/// entre 32 y 64 MiB, unos meses a mil líneas al día.
const UMBRAL_ROTACION: u64 = 32 * 1024 * 1024;

/// Campo del instante (ISO UTC) de toda línea.
pub const CAMPO_TS: &str = "ts";
/// Campo del tipo de una línea de hook.
pub const CAMPO_TIPO: &str = "type";
/// Campo de la fuente de una línea de herramienta (la ausencia de fuente es un turno del hook).
pub const CAMPO_FUENTE: &str = "source";
/// Campo del proceso que escribió la línea de una herramienta (aproxima la sesión).
pub const CAMPO_PID: &str = "pid";
/// Fuente de un recall hecho por el agente.
pub const FUENTE_RECALL_MANUAL: &str = "manual_recall";
/// Fuente de una marca de utilidad.
pub const FUENTE_MARCA_UTIL: &str = "mark_useful";

/// Huella de una consulta para el canario: los 12 primeros hex del SHA-256 (`query_hash`) y su
/// longitud en unidades UTF-16 (`query_len`, como `String.length` de Node).
///
/// Único dueño: el recall manual y el turno del hook escriben los mismos dos campos y el lector
/// del registro los cruza; si cada escritor los calculara por su cuenta, una diferencia
/// (prefijo, unidad de longitud) rompería la correlación entre ambos. La consulta en claro
/// nunca se guarda (regla de privacidad del registro).
pub fn huella_de_consulta(consulta: &str) -> (String, usize) {
    let mut hash = hex_codificar(&sha256(consulta.as_bytes()));
    hash.truncate(12);
    (hash, longitud_utf16(consulta))
}

/// Añade `{"ts": <ISO UTC>, "type": tipo, ...campos}` + `\n` al registro.
///
/// `ts` va siempre primero y `type` el segundo, como en los hooks de Node; `campos` conserva
/// el orden dado. No crea el directorio y traga cualquier fallo de escritura.
pub fn registrar(ruta: &Path, tipo: &str, campos: Vec<(&str, Valor)>) {
    let mut linea = Objeto::new();
    linea.insertar(CAMPO_TS, Valor::Texto(iso_desde_ms(ahora_ms())));
    linea.insertar(CAMPO_TIPO, Valor::Texto(tipo.to_string()));
    for (clave, valor) in campos {
        linea.insertar(clave, valor);
    }
    let _ = anexar(ruta, linea);
}

/// Añade `{"ts": <ISO de ahora_ms>, "source": fuente, "pid": pid, ...carga}` + salto de línea al registro
/// (`logCanaryEvent`). El instante y el pid los da el llamador: la herramienta no lee el reloj.
/// PRIVACIDAD (regla de Node): la carga solo lleva ids, números y hashes, nunca contenido.
pub fn registrar_evento(ruta: &Path, ahora_ms_evento: i64, fuente: &str, pid: u32, carga: Objeto) {
    let mut linea = Objeto::new();
    linea.insertar(CAMPO_TS, Valor::Texto(iso_desde_ms(ahora_ms_evento)));
    linea.insertar(CAMPO_FUENTE, Valor::Texto(fuente.to_string()));
    linea.insertar(CAMPO_PID, Valor::Numero(f64::from(pid)));
    for (clave, valor) in carga.iter() {
        linea.insertar(clave, valor.clone());
    }
    let _ = anexar(ruta, linea);
}

/// Escribe una línea JSON al final del registro. Es telemetría observacional: quien la emite dentro
/// de una operación del usuario ignora el error (igual que en Node) para no romperla.
///
/// # Errors
///
/// El del sistema al abrir o escribir, o `InvalidData` si la línea no se puede poner en JSON.
pub fn anexar(ruta: &Path, linea: Objeto) -> std::io::Result<()> {
    anexar_con_umbral(ruta, linea, UMBRAL_ROTACION)
}

fn anexar_con_umbral(ruta: &Path, linea: Objeto, umbral: u64) -> std::io::Result<()> {
    let mut texto = escribir(&Valor::Objeto(linea))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    texto.push('\n');
    rotar_si_pasa(ruta, texto.len() as u64, umbral);
    crate::escritura_atomica::abrir_para_anadir(ruta)
        .and_then(|mut f| f.write_all(texto.as_bytes()))
}

/// Campo de la entrada de un hook como valor de registro: el texto si es una cadena y `null`
/// en cualquier otro caso o si falta (`typeof x === 'string' ? x : null`).
///
/// Por qué aquí: todos los hooks que dejan una línea de telemetría tratan igual los campos de
/// tipo raro (un número o una lista no se registran, quedan como `null`), y repetirlo por hook
/// acabaría con criterios distintos para el mismo dato.
pub fn texto_o_nulo(evento: &Valor, campo: &str) -> Valor {
    evento
        .campo(campo)
        .and_then(Valor::como_texto)
        .map_or(Valor::Nulo, |t| Valor::Texto(t.to_string()))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::canario::registro::{leer_archivo, numero};

    /// Al pasar del tope se estrena fichero y el lector sigue viendo las dos generaciones, en el
    /// orden en que se escribieron; la más antigua se retira.
    #[test]
    fn el_registro_rota_y_se_lee_entero_en_orden() {
        let c = Carpeta::nueva();
        let ruta = c.fichero("hook.log");
        let anotar = |i: i32| {
            let mut linea = Objeto::new();
            linea.insertar("i", Valor::Numero(f64::from(i)));
            anexar_con_umbral(&ruta, linea, 80).unwrap();
        };
        let leidos = || -> Vec<f64> {
            let r = leer_archivo(&ruta).unwrap();
            r.eventos.iter().filter_map(|e| numero(e, "i")).collect()
        };
        // Líneas de 9 bytes (`{"i":10}` y salto): ocho por fichero.
        (10..22).for_each(anotar);
        assert_eq!(leidos(), (10..22).map(f64::from).collect::<Vec<_>>());
        (22..28).for_each(anotar);
        assert_eq!(leidos(), (18..28).map(f64::from).collect::<Vec<_>>());
    }
}
