//! SHA-256 (FIPS 180-4), con interfaz incremental y de una sola llamada.
//!
//! Incremental ([`Sha256`]) porque el HMAC reutiliza el estado y los ficheros
//! grandes no deben cargarse enteros en memoria para firmarse.
//!
//! Puerta pública: [`Sha256`], [`sha256`].

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const INICIAL: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

/// Estado de un cálculo SHA-256 en curso.
#[derive(Clone)]
pub struct Sha256 {
    estado: [u32; 8],
    bloque: [u8; 64],
    en_bloque: usize,
    total: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    /// Cálculo nuevo, sin datos.
    pub fn new() -> Self {
        Self {
            estado: INICIAL,
            bloque: [0; 64],
            en_bloque: 0,
            total: 0,
        }
    }

    /// Añade datos al cálculo.
    pub fn actualizar(&mut self, mut datos: &[u8]) {
        // Contador en bytes módulo 2^64: el relleno final lo guarda en bits (x8) y
        // la norma limita los mensajes a 2^64 bits, así que el wrap es el contrato.
        self.total = self.total.wrapping_add(datos.len() as u64);
        if self.en_bloque > 0 {
            let falta = 64 - self.en_bloque;
            let toma = falta.min(datos.len());
            self.bloque[self.en_bloque..self.en_bloque + toma].copy_from_slice(&datos[..toma]);
            self.en_bloque += toma;
            datos = &datos[toma..];
            if self.en_bloque < 64 {
                return;
            }
            let completo = self.bloque;
            comprimir(&mut self.estado, &completo);
            self.en_bloque = 0;
        }
        let (trozos, resto) = datos.as_chunks::<64>();
        for trozo in trozos {
            comprimir(&mut self.estado, trozo);
        }
        self.bloque[..resto.len()].copy_from_slice(resto);
        self.en_bloque = resto.len();
    }

    /// Cierra el cálculo y devuelve el resumen de 32 bytes.
    pub fn finalizar(mut self) -> [u8; 32] {
        let bits = self.total.wrapping_mul(8);
        // Relleno: un 1, ceros hasta dejar 8 bytes libres y la longitud en bits (big endian).
        let mut relleno = [0u8; 72];
        relleno[0] = 0x80;
        let ceros = (119 - self.en_bloque) % 64; // bytes de relleno antes de la longitud
        self.actualizar(&relleno[..1 + ceros]);
        self.actualizar(&bits.to_be_bytes());
        let mut salida = [0u8; 32];
        for (i, palabra) in self.estado.iter().enumerate() {
            salida[i * 4..i * 4 + 4].copy_from_slice(&palabra.to_be_bytes());
        }
        salida
    }
}

fn comprimir(estado: &mut [u32; 8], bloque: &[u8]) {
    let mut w = [0u32; 64];
    for (i, palabra) in bloque.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_be_bytes(*palabra);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *estado;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = (e & f) ^ (!e & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let mayoria = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(mayoria);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }
    for (s, v) in estado.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *s = s.wrapping_add(v);
    }
}

/// SHA-256 de un mensaje completo.
pub fn sha256(datos: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.actualizar(datos);
    h.finalizar()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::hex_codificar;

    fn h(datos: &[u8]) -> String {
        hex_codificar(&sha256(datos))
    }

    // Vectores oficiales de NIST (FIPS 180-4 / ejemplos CAVP).
    #[test]
    fn vectores_nist() {
        assert_eq!(
            h(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            h(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            h(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            h(b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
    }

    #[test]
    fn millon_de_aes() {
        let mut calculo = Sha256::new();
        let trozo = [b'a'; 1000];
        for _ in 0..1000 {
            calculo.actualizar(&trozo);
        }
        assert_eq!(
            hex_codificar(&calculo.finalizar()),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn incremental_igual_a_de_golpe() {
        let datos: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
        for corte in [0, 1, 55, 56, 63, 64, 65, 127, 128, 999, 1000] {
            let mut c = Sha256::new();
            c.actualizar(&datos[..corte]);
            c.actualizar(&datos[corte..]);
            assert_eq!(c.finalizar(), sha256(&datos), "corte en {corte}");
        }
    }

    #[test]
    fn longitudes_de_frontera_del_relleno() {
        // 55, 56 y 64 bytes son los casos donde el relleno cambia de número de bloques.
        for n in [55usize, 56, 57, 63, 64, 65, 119, 120] {
            let datos = vec![0x61u8; n];
            assert_eq!(sha256(&datos).len(), 32);
        }
        assert_eq!(
            h(&[0x61u8; 55]),
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"
        );
        assert_eq!(
            h(&[0x61u8; 56]),
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"
        );
        assert_eq!(
            h(&[0x61u8; 64]),
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
        );
    }
}
