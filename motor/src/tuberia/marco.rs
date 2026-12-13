//! Marco de líneas de la tubería (contrato `docs/daemon-ipc.md` §2): un mensaje
//! JSON por línea terminada en `\n`, UTF-8, con un máximo de 32 MiB por línea.
//!
//! Es la pieza que comparten cliente y servidor (el demonio de Rust la usa tal cual): no sabe de
//! cliente ni de servidor, solo de bytes que llegan troceados de cualquier manera
//! (una línea en varios trozos o varias líneas en uno) y de valores JSON que salen
//! como una línea.
//!
//! Por qué se trocea en bytes y no en texto: un carácter UTF-8 puede quedar partido
//! entre dos lecturas, y `\n` (0x0A) nunca aparece dentro de una secuencia
//! multibyte, así que cortar por bytes es siempre seguro y se decodifica la línea ya
//! entera (con sustitución de bytes inválidos, como el `setEncoding('utf8')` de Node).
//!
//! Puerta pública: [`LectorLineas`], [`LIMITE_LINEA`], [`codificar_linea`], [`decodificar_linea`].

use crate::compat_js::recortar_js;
use crate::error::ErrorTuberia;
use crate::json::{self, Valor};

/// Máximo de bytes de una línea (sin contar el `\n`): 32 MiB, defensivo (un `recall`
/// grande son decenas de KB). Una línea mayor viola el contrato: el demonio corta la
/// conexión y el cliente aborta igual.
pub const LIMITE_LINEA: usize = 32 * 1024 * 1024;

/// Acumulador que parte un flujo de bytes en líneas.
#[derive(Debug)]
pub struct LectorLineas {
    bytes: Vec<u8>,
    /// Inicio de la línea en curso dentro de `bytes` (lo anterior ya se entregó).
    inicio: usize,
    /// Hasta dónde se ha buscado `\n` sin éxito: evita reexplorar un búfer enorme
    /// cada vez que llega un trozo (coste lineal, no cuadrático, en líneas largas).
    explorado: usize,
    limite: usize,
}

impl Default for LectorLineas {
    fn default() -> Self {
        Self::con_limite(LIMITE_LINEA)
    }
}

impl LectorLineas {
    /// Lector con el límite del contrato.
    pub fn new() -> Self {
        Self::default()
    }

    /// Lector con un límite propio (pruebas: comprobar el corte sin reservar 32 MiB).
    pub fn con_limite(limite: usize) -> Self {
        Self {
            bytes: Vec::new(),
            inicio: 0,
            explorado: 0,
            limite,
        }
    }

    /// Cambia el límite de una línea sobre la marcha. Lo usa el servidor: antes de autenticar solo
    /// admite 64 KiB (el saludo cabe en unos cientos de bytes y más solo puede ser una inundación)
    /// y tras autenticar sube a los 32 MiB del contrato.
    pub fn fijar_limite(&mut self, limite: usize) {
        self.limite = limite;
    }

    /// Añade bytes recién leídos. No valida nada: el límite se comprueba al pedir
    /// líneas, que es donde se sabe si el `\n` ha llegado.
    pub fn empujar(&mut self, datos: &[u8]) {
        self.bytes.extend_from_slice(datos);
    }

    /// Siguiente línea completa (sin el `\n`), o `None` si aún falta el final.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::Internal`] si la línea supera el límite, tanto si ya está completa como si,
    /// sin `\n` todavía, el parcial ya lo excede. Tras el error el lector no es reutilizable: la
    /// conexión se aborta.
    pub fn siguiente(&mut self) -> Result<Option<Vec<u8>>, ErrorTuberia> {
        let desde = self.explorado.max(self.inicio);
        let hallado = self.bytes[desde..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| p + desde);
        match hallado {
            Some(fin) => {
                if fin - self.inicio > self.limite {
                    return Err(demasiado_larga());
                }
                let linea = self.bytes[self.inicio..fin].to_vec();
                self.inicio = fin + 1;
                self.explorado = self.inicio;
                self.compactar();
                Ok(Some(linea))
            }
            None => {
                self.explorado = self.bytes.len();
                if self.bytes.len() - self.inicio > self.limite {
                    return Err(demasiado_larga());
                }
                Ok(None)
            }
        }
    }

    /// Libera lo ya entregado cuando es la mayor parte del búfer, para que una
    /// conexión de meses no acumule memoria.
    fn compactar(&mut self) {
        if self.inicio > 0 && self.inicio >= self.bytes.len() / 2 {
            self.bytes.drain(..self.inicio);
            self.explorado -= self.inicio;
            self.inicio = 0;
        }
    }
}

fn demasiado_larga() -> ErrorTuberia {
    ErrorTuberia::Internal("línea IPC supera el límite de 32 MiB".to_string())
}

/// Serializa un mensaje como una línea lista para enviar (JSON + `\n`).
///
/// `json::escribir` es idéntico a `JSON.stringify`, que no emite saltos de línea
/// literales (los escapa), condición que el contrato exige.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si el valor no es serializable.
pub fn codificar_linea(mensaje: &Valor) -> Result<Vec<u8>, ErrorTuberia> {
    let mut texto = json::escribir(mensaje)
        .map_err(|e| ErrorTuberia::Internal(format!("mensaje no serializable: {e}")))?;
    texto.push('\n');
    Ok(texto.into_bytes())
}

/// Interpreta una línea recibida. `None` para las vacías o de solo espacios (el
/// demonio nunca las emite, pero Node las toleraba y se conserva).
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si no es JSON válido: el demonio jamás emite líneas que no lo sean,
/// así que el canal está roto.
pub fn decodificar_linea(linea: &[u8]) -> Result<Option<Valor>, ErrorTuberia> {
    let texto = String::from_utf8_lossy(linea);
    if recortar_js(&texto).is_empty() {
        return Ok(None);
    }
    json::leer(&texto)
        .map(Some)
        .map_err(|_| ErrorTuberia::Internal("respuesta IPC no es JSON válido".to_string()))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn todas(l: &mut LectorLineas) -> Vec<String> {
        let mut v = Vec::new();
        while let Some(x) = l.siguiente().unwrap() {
            v.push(String::from_utf8(x).unwrap());
        }
        v
    }

    #[test]
    fn linea_partida_en_varios_trozos() {
        let mut l = LectorLineas::new();
        l.empujar(b"{\"id\":");
        assert_eq!(l.siguiente().unwrap(), None);
        l.empujar(b"1,\"res");
        assert_eq!(l.siguiente().unwrap(), None);
        l.empujar(b"ult\":2}\n");
        assert_eq!(todas(&mut l), vec!["{\"id\":1,\"result\":2}"]);
        assert_eq!(l.siguiente().unwrap(), None);
    }

    #[test]
    fn varias_lineas_en_un_trozo_y_resto_parcial() {
        let mut l = LectorLineas::new();
        l.empujar(b"a\nb\n\nc");
        assert_eq!(todas(&mut l), vec!["a", "b", ""]);
        l.empujar(b"d\n");
        assert_eq!(todas(&mut l), vec!["cd"]);
    }

    #[test]
    fn caracter_multibyte_partido_entre_trozos() {
        let mut l = LectorLineas::new();
        let bytes = "ñ€😀\n".as_bytes();
        for b in bytes {
            l.empujar(std::slice::from_ref(b));
        }
        let linea = l.siguiente().unwrap().unwrap();
        assert_eq!(String::from_utf8(linea).unwrap(), "ñ€😀");
    }

    #[test]
    fn linea_que_supera_el_maximo_sin_final() {
        let mut l = LectorLineas::con_limite(8);
        l.empujar(b"123456789");
        assert!(l.siguiente().is_err());
    }

    #[test]
    fn linea_completa_que_supera_el_maximo() {
        let mut l = LectorLineas::con_limite(8);
        l.empujar(b"123456789\nok\n");
        let e = l.siguiente().unwrap_err();
        assert_eq!(e.codigo(), "internal");
    }

    #[test]
    fn linea_justo_en_el_maximo_es_valida() {
        let mut l = LectorLineas::con_limite(8);
        l.empujar(b"12345678\n");
        assert_eq!(todas(&mut l), vec!["12345678"]);
    }

    #[test]
    fn compactacion_no_pierde_datos() {
        let mut l = LectorLineas::new();
        let mut esperado = Vec::new();
        for i in 0..2000 {
            let s = format!("linea-{i}");
            l.empujar(s.as_bytes());
            l.empujar(b"\n");
            esperado.push(s);
        }
        assert_eq!(todas(&mut l), esperado);
    }

    #[test]
    fn codificar_y_decodificar() {
        let v = json::leer(r#"{"id":1,"method":"x","params":{"a":"b\nc"}}"#).unwrap();
        let linea = codificar_linea(&v).unwrap();
        assert_eq!(linea.iter().filter(|&&b| b == b'\n').count(), 1);
        assert_eq!(linea.last(), Some(&b'\n'));
        let vuelta = decodificar_linea(&linea[..linea.len() - 1])
            .unwrap()
            .unwrap();
        assert_eq!(vuelta, v);
        assert_eq!(decodificar_linea(b"  \t ").unwrap(), None);
        assert!(decodificar_linea(b"no json").is_err());
    }
}
