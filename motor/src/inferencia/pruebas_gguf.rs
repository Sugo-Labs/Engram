//! Constructor de GGUF sintéticos para las pruebas de los cargadores: solo metadatos, sin
//! tensores. Sirve para fabricar ficheros corruptos u hostiles (piezas gigantes, tokens vacíos,
//! `block_count` descomunal) que ningún modelo real trae.

use super::gguf::Gguf;

/// Va acumulando metadatos y escribe un GGUF v3 sin tensores.
#[derive(Default)]
pub(crate) struct ConstructorGguf {
    entradas: Vec<(String, u32, Vec<u8>)>,
}

fn cadena(b: &mut Vec<u8>, s: &str) {
    b.extend((s.len() as u64).to_le_bytes());
    b.extend(s.as_bytes());
}

impl ConstructorGguf {
    fn poner(mut self, clave: &str, tipo: u32, valor: Vec<u8>) -> Self {
        self.entradas.push((clave.to_owned(), tipo, valor));
        self
    }

    /// Metadato de texto.
    pub(crate) fn texto(self, clave: &str, v: &str) -> Self {
        let mut b = Vec::new();
        cadena(&mut b, v);
        self.poner(clave, 8, b)
    }

    /// Metadato entero sin signo de 64 bits.
    pub(crate) fn natural(self, clave: &str, v: u64) -> Self {
        self.poner(clave, 10, v.to_le_bytes().to_vec())
    }

    /// Metadato lógico.
    pub(crate) fn logico(self, clave: &str, v: bool) -> Self {
        self.poner(clave, 7, vec![u8::from(v)])
    }

    /// Metadato real de 32 bits.
    pub(crate) fn real(self, clave: &str, v: f32) -> Self {
        self.poner(clave, 6, v.to_le_bytes().to_vec())
    }

    /// Lista de textos.
    pub(crate) fn textos(self, clave: &str, v: &[String]) -> Self {
        let mut b = 8u32.to_le_bytes().to_vec();
        b.extend((v.len() as u64).to_le_bytes());
        for s in v {
            cadena(&mut b, s);
        }
        self.poner(clave, 9, b)
    }

    /// Lista de enteros de 32 bits con signo.
    pub(crate) fn enteros(self, clave: &str, v: &[i32]) -> Self {
        let mut b = 5u32.to_le_bytes().to_vec();
        b.extend((v.len() as u64).to_le_bytes());
        for n in v {
            b.extend(n.to_le_bytes());
        }
        self.poner(clave, 9, b)
    }

    /// Lista de reales de 32 bits.
    pub(crate) fn reales(self, clave: &str, v: &[f32]) -> Self {
        let mut b = 6u32.to_le_bytes().to_vec();
        b.extend((v.len() as u64).to_le_bytes());
        for n in v {
            b.extend(n.to_le_bytes());
        }
        self.poner(clave, 9, b)
    }

    /// Escribe el fichero y lo lee con el lector real.
    pub(crate) fn construir(self) -> Gguf {
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend((self.entradas.len() as u64).to_le_bytes());
        for (clave, tipo, valor) in &self.entradas {
            cadena(&mut b, clave);
            b.extend(tipo.to_le_bytes());
            b.extend(valor);
        }
        Gguf::desde_bytes(b).expect("el constructor escribe un GGUF válido")
    }
}
