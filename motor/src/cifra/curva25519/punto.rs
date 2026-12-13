//! Puntos de la curva de Edwards torcida de Ed25519 (-x^2 + y^2 = 1 + d x^2 y^2), en coordenadas
//! extendidas (X:Y:Z:T) con x = X/Z, y = Y/Z, xy = T/Z (RFC 8032 §5.1.4).
//!
//! La suma es la unificada de RFC 8032 §5.1.4 (completa para a = -1 y d no cuadrado: vale también
//! para doblar y para el neutro, sin casos especiales que ramifiquen). La multiplicación por
//! escalar es «doblar y sumar siempre» con elección sin ramas: el mismo número de operaciones sea
//! cual sea el escalar y sin tabla indexada por él.
//!
//! Puerta (interna a `cifra`): [`Punto`], [`DefectoPunto`].

use super::campo::Elemento;
use super::escalar::orden_en_bytes;

/// Por qué 32 bytes no son un punto aceptable para la decodificación ESTRICTA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefectoPunto {
    /// La ordenada no corresponde a ningún punto de la curva.
    NoEsPunto,
    /// Es un punto, pero no en su codificación canónica (y >= p, o x = 0 con el bit de signo a 1).
    NoCanonico,
}

/// d = -121665/121666.
const D: Elemento = Elemento([
    0x34dca135978a3,
    0x1a8283b156ebd,
    0x5e7a26001c029,
    0x739c663a03cbb,
    0x52036cee2b6ff,
]);
/// 2d.
const D2: Elemento = Elemento([
    0x69b9426b2f159,
    0x35050762add7a,
    0x3cf44c0038052,
    0x6738cc7407977,
    0x2406d9dc56dff,
]);
/// Raíz cuadrada de -1: 2^((p-1)/4).
const RAIZ_DE_MENOS_1: Elemento = Elemento([
    0x61b274a0ea0b0,
    0xd5a5fc8f189d,
    0x7ef5e9cbd0c60,
    0x78595a6804c9e,
    0x2b8324804fc1d,
]);

/// Punto de la curva en coordenadas extendidas.
#[derive(Clone, Copy)]
pub(crate) struct Punto {
    x: Elemento,
    y: Elemento,
    z: Elemento,
    t: Elemento,
}

impl Punto {
    /// El neutro (0, 1).
    pub(crate) const NEUTRO: Punto = Punto {
        x: Elemento::CERO,
        y: Elemento::UNO,
        z: Elemento::UNO,
        t: Elemento::CERO,
    };

    /// El punto base B de RFC 8032 §5.1 (y = 4/5, x positivo).
    pub(crate) const BASE: Punto = Punto {
        x: Elemento([
            0x62d608f25d51a,
            0x412a4b4f6592a,
            0x75b7171a4b31d,
            0x1ff60527118fe,
            0x216936d3cd6e5,
        ]),
        y: Elemento([
            0x6666666666658,
            0x4cccccccccccc,
            0x1999999999999,
            0x3333333333333,
            0x6666666666666,
        ]),
        z: Elemento::UNO,
        t: Elemento([
            0x68ab3a5b7dda3,
            0xeea2a5eadbb,
            0x2af8df483c27e,
            0x332b375274732,
            0x67875f0fd78b7,
        ]),
    };

    /// Suma unificada (RFC 8032 §5.1.4, «add-2008-hwcd-3»).
    pub(crate) fn sumar(&self, q: &Punto) -> Punto {
        let a = self.y.restar(&self.x).multiplicar(&q.y.restar(&q.x));
        let b = self.y.sumar(&self.x).multiplicar(&q.y.sumar(&q.x));
        let c = self.t.multiplicar(&D2).multiplicar(&q.t);
        let d = self.z.sumar(&self.z).multiplicar(&q.z);
        let e = b.restar(&a);
        let f = d.restar(&c);
        let g = d.sumar(&c);
        let h = b.sumar(&a);
        Punto {
            x: e.multiplicar(&f),
            y: g.multiplicar(&h),
            z: f.multiplicar(&g),
            t: e.multiplicar(&h),
        }
    }

    /// Doble (RFC 8032 §5.1.4, «dbl-2008-hwcd»).
    pub(crate) fn doblar(&self) -> Punto {
        let a = self.x.cuadrado();
        let b = self.y.cuadrado();
        let zz = self.z.cuadrado();
        let c = zz.sumar(&zz);
        let h = a.sumar(&b);
        let e = h.restar(&self.x.sumar(&self.y).cuadrado());
        let g = a.restar(&b);
        let f = c.sumar(&g);
        Punto {
            x: e.multiplicar(&f),
            y: g.multiplicar(&h),
            z: f.multiplicar(&g),
            t: e.multiplicar(&h),
        }
    }

    /// Opuesto: (-x, y).
    pub(crate) fn negar(&self) -> Punto {
        Punto {
            x: self.x.negar(),
            y: self.y,
            z: self.z,
            t: self.t.negar(),
        }
    }

    /// `a` si `bit` es 0 y `b` si es 1, sin ramas.
    fn elegir(a: &Punto, b: &Punto, bit: u64) -> Punto {
        Punto {
            x: Elemento::elegir(&a.x, &b.x, bit),
            y: Elemento::elegir(&a.y, &b.y, bit),
            z: Elemento::elegir(&a.z, &b.z, bit),
            t: Elemento::elegir(&a.t, &b.t, bit),
        }
    }

    /// [k]P con `k` de 256 bits little endian, en TIEMPO CONSTANTE respecto a `k`: 256 dobles y
    /// 256 sumas siempre, y la suma se adopta o no con una elección sin ramas.
    pub(crate) fn multiplicar(&self, k: &[u8; 32]) -> Punto {
        let mut r = Punto::NEUTRO;
        for i in (0..256).rev() {
            r = r.doblar();
            let bit = u64::from((k[i / 8] >> (i % 8)) & 1);
            let con_suma = r.sumar(self);
            r = Punto::elegir(&r, &con_suma, bit);
        }
        r
    }

    /// Codificación de RFC 8032 §5.1.2: y canónico en little endian con la paridad de x en el bit
    /// 255. De tiempo constante (la inversión es una cadena fija).
    pub(crate) fn codificar(&self) -> [u8; 32] {
        let zinv = self.z.invertir();
        let x = self.x.multiplicar(&zinv);
        let y = self.y.multiplicar(&zinv);
        let mut b = y.a_bytes();
        b[31] |= x.paridad() << 7;
        b
    }

    /// Decodificación con la MISMA aceptación que OpenSSL (`ge_frombytes_vartime`), que es quien
    /// verifica en el bróker y en los nodos 4.x: una y >= p se reduce módulo p sin rechazarla, y
    /// x = 0 con el bit de signo a 1 se acepta como x = 0 (RFC 8032 §5.1.3 manda rechazar ambas).
    /// Si aquí se rechazara lo que OpenSSL acepta, un mismo carnet valdría en un nodo y no en otro.
    /// Devuelve `None` si y no corresponde a ningún punto. De tiempo variable: solo para datos
    /// públicos (claves públicas y firmas recibidas).
    pub(crate) fn decodificar(b: &[u8; 32]) -> Option<Punto> {
        let y = Elemento::desde_bytes(b);
        let signo = b[31] >> 7;
        let yy = y.cuadrado();
        let u = yy.restar(&Elemento::UNO);
        let v = yy.multiplicar(&D).sumar(&Elemento::UNO);
        // x = u v^3 (u v^7)^((p-5)/8) (RFC 8032 §5.1.3, paso 2).
        let v3 = v.cuadrado().multiplicar(&v);
        let v7 = v3.cuadrado().multiplicar(&v);
        let mut x = u
            .multiplicar(&v3)
            .multiplicar(&u.multiplicar(&v7).potencia_p58());
        let vxx = x.cuadrado().multiplicar(&v);
        if !vxx.restar(&u).es_cero() {
            if !vxx.sumar(&u).es_cero() {
                return None;
            }
            x = x.multiplicar(&RAIZ_DE_MENOS_1);
        }
        if x.paridad() != signo {
            x = x.negar();
        }
        Some(Punto {
            x,
            y,
            z: Elemento::UNO,
            t: x.multiplicar(&y),
        })
    }

    /// Decodificación ESTRICTA de RFC 8032 §5.1.3: además de ser un punto, `b` tiene que ser su
    /// codificación canónica. Se comprueba recodificando: [`Punto::codificar`] da siempre la forma
    /// canónica (y reducido, signo de x = 0 cuando x = 0), así que solo coincide con `b` si `b` ya
    /// lo era. Es lo que cierra la puerta a que dos cadenas de bytes distintas sean la misma clave
    /// o el mismo R. De tiempo variable: solo para datos públicos.
    pub(crate) fn decodificar_estricto(b: &[u8; 32]) -> Result<Punto, DefectoPunto> {
        let p = Punto::decodificar(b).ok_or(DefectoPunto::NoEsPunto)?;
        if p.codificar() == *b {
            Ok(p)
        } else {
            Err(DefectoPunto::NoCanonico)
        }
    }

    /// ¿Es de orden pequeño, [8]P = neutro? Son los ocho puntos de torsión, el neutro incluido:
    /// una clave pública o un R así deja firmas que valen para muchos mensajes o claves.
    pub(crate) fn es_de_orden_pequeno(&self) -> bool {
        self.doblar().doblar().doblar().codificar() == Punto::NEUTRO.codificar()
    }

    /// ¿Está en el subgrupo primo, [L]P = neutro? Una clave honesta ([s]B) siempre lo está; una
    /// con componente de torsión haría que la verificación con y sin cofactor discreparan.
    pub(crate) fn en_subgrupo_primo(&self) -> bool {
        self.multiplicar(&orden_en_bytes()).codificar() == Punto::NEUTRO.codificar()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::hex_codificar;

    #[test]
    fn constantes() {
        // d * 121666 = -121665.
        let mut b = [0u8; 32];
        b[..4].copy_from_slice(&121666u32.to_le_bytes());
        let k = Elemento::desde_bytes(&b);
        b[..4].copy_from_slice(&121665u32.to_le_bytes());
        let menos = Elemento::desde_bytes(&b).negar();
        assert_eq!(D.multiplicar(&k).a_bytes(), menos.a_bytes());
        assert_eq!(D.sumar(&D).a_bytes(), D2.a_bytes());
        assert_eq!(
            RAIZ_DE_MENOS_1.cuadrado().a_bytes(),
            Elemento::UNO.negar().a_bytes()
        );
        // B codifica como 0x58 seguido de 0x66... (RFC 8032 §5.1) y T = x y.
        assert_eq!(
            hex_codificar(&Punto::BASE.codificar()),
            "5866666666666666666666666666666666666666666666666666666666666666"
        );
        let base = Punto::BASE;
        assert_eq!(base.x.multiplicar(&base.y).a_bytes(), base.t.a_bytes());
        let vuelta = Punto::decodificar(&Punto::BASE.codificar()).unwrap();
        assert_eq!(vuelta.x.a_bytes(), base.x.a_bytes());
    }

    #[test]
    fn el_orden_de_la_base_es_l() {
        assert_eq!(
            Punto::BASE.multiplicar(&orden_en_bytes()).codificar(),
            Punto::NEUTRO.codificar()
        );
        assert!(Punto::BASE.en_subgrupo_primo());
        assert!(!Punto::BASE.es_de_orden_pequeno());
        assert!(Punto::NEUTRO.es_de_orden_pequeno());
        // Doblar y sumar consigo mismo dan lo mismo; P + (-P) es el neutro.
        let p = Punto::BASE.multiplicar(&[7; 32]);
        assert_eq!(p.doblar().codificar(), p.sumar(&p).codificar());
        assert_eq!(p.sumar(&p.negar()).codificar(), Punto::NEUTRO.codificar());
    }
}
