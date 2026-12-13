//! El cuerpo GF(2^255 - 19), común a Ed25519 y X25519.
//!
//! Representación: cinco miembros de 51 bits sin signo (radix 2^51), producto con `u128`. Todas
//! las operaciones son de tiempo constante: sin ramas ni índices que dependan del valor, sin
//! división; la inversión es una cadena fija de cuadrados y productos.
//!
//! Invariante de cotas (la sostiene cada operación, nadie más): todo [`Elemento`] guardado tiene
//! sus miembros por debajo de 2^52. Con eso el producto de dos elementos cabe en `u128` sin
//! desbordar (cada término < 2^104 y la suma de cinco, con el factor 19, < 2^111) y la resta puede
//! sumar 16p sin pasar a negativo.
//!
//! Puerta (interna a `cifra`): [`Elemento`] y sus operaciones.

use crate::cifra::tiempo_constante::mascara;

const MASCARA_51: u64 = (1 << 51) - 1;

/// Elemento del cuerpo, no necesariamente reducido a su forma canónica (ver [`Elemento::a_bytes`]).
#[derive(Clone, Copy)]
pub(crate) struct Elemento(pub(super) [u64; 5]);

impl Elemento {
    /// El 0.
    pub(crate) const CERO: Elemento = Elemento([0; 5]);
    /// El 1.
    pub(crate) const UNO: Elemento = Elemento([1, 0, 0, 0, 0]);

    /// Un entero pequeño (las constantes de las fórmulas, como el 121665 de X25519).
    pub(crate) const fn pequeno(v: u32) -> Elemento {
        Elemento([v as u64, 0, 0, 0, 0])
    }

    /// Lee 32 bytes little endian IGNORANDO el bit 255, como mandan RFC 7748 (§5) y RFC 8032
    /// (§5.1.3). Un valor entre p y 2^255 - 1 no se rechaza: queda reducido módulo p en la
    /// aritmética. Quien necesite rechazar la codificación no canónica lo decide fuera.
    pub(crate) fn desde_bytes(b: &[u8; 32]) -> Elemento {
        let carga = |i: usize| {
            let mut ocho = [0u8; 8];
            ocho.copy_from_slice(&b[i..i + 8]);
            u64::from_le_bytes(ocho)
        };
        Elemento([
            carga(0) & MASCARA_51,
            (carga(6) >> 3) & MASCARA_51,
            (carga(12) >> 6) & MASCARA_51,
            (carga(19) >> 1) & MASCARA_51,
            (carga(24) >> 12) & MASCARA_51,
        ])
    }

    /// Forma canónica (el único representante en [0, p)) en 32 bytes little endian.
    pub(crate) fn a_bytes(&self) -> [u8; 32] {
        let mut l = acarrear(self.0);
        // Tras acarrear, el valor es menor que 2p: basta restar p una vez si hace falta. `q` vale 1
        // si y solo si valor + 19 >= 2^255, es decir, si valor >= p (se calcula sin ramas).
        let mut q = (l[0] + 19) >> 51;
        q = (l[1] + q) >> 51;
        q = (l[2] + q) >> 51;
        q = (l[3] + q) >> 51;
        q = (l[4] + q) >> 51;
        l[0] += 19 * q;
        l[1] += l[0] >> 51;
        l[0] &= MASCARA_51;
        l[2] += l[1] >> 51;
        l[1] &= MASCARA_51;
        l[3] += l[2] >> 51;
        l[2] &= MASCARA_51;
        l[4] += l[3] >> 51;
        l[3] &= MASCARA_51;
        // El acarreo de l[4] es el 2^255 que se resta junto con el 19 de arriba (p = 2^255 - 19).
        l[4] &= MASCARA_51;

        let mut salida = [0u8; 32];
        let mut acumulado: u128 = 0;
        let mut bits = 0u32;
        let mut i = 0usize;
        for miembro in l {
            acumulado |= u128::from(miembro) << bits;
            bits += 51;
            while bits >= 8 {
                salida[i] = acumulado as u8;
                acumulado >>= 8;
                bits -= 8;
                i += 1;
            }
        }
        // 255 bits: queda el último byte con 7 bits.
        salida[i] = acumulado as u8;
        salida
    }

    /// Suma.
    pub(crate) fn sumar(&self, otro: &Elemento) -> Elemento {
        let mut r = [0u64; 5];
        for ((d, a), b) in r.iter_mut().zip(self.0).zip(otro.0) {
            *d = a + b;
        }
        Elemento(acarrear(r))
    }

    /// Resta: suma 16p antes de restar para que ningún miembro pase a negativo (los miembros de
    /// `otro` son < 2^52 y los de 16p >= 2^55 - 304).
    pub(crate) fn restar(&self, otro: &Elemento) -> Elemento {
        const P16: [u64; 5] = [
            16 * ((1 << 51) - 19),
            16 * MASCARA_51,
            16 * MASCARA_51,
            16 * MASCARA_51,
            16 * MASCARA_51,
        ];
        let mut r = [0u64; 5];
        for (((d, a), b), p) in r.iter_mut().zip(self.0).zip(otro.0).zip(P16) {
            *d = (a + p) - b;
        }
        Elemento(acarrear(r))
    }

    /// Opuesto.
    pub(crate) fn negar(&self) -> Elemento {
        Elemento::CERO.restar(self)
    }

    /// Producto (esquema escolar con la reducción 2^255 = 19 dentro de los términos).
    pub(crate) fn multiplicar(&self, otro: &Elemento) -> Elemento {
        let a = self.0.map(u128::from);
        let b = otro.0.map(u128::from);
        let b19 = b.map(|x| x * 19);
        let c0 = a[0] * b[0] + a[1] * b19[4] + a[2] * b19[3] + a[3] * b19[2] + a[4] * b19[1];
        let c1 = a[0] * b[1] + a[1] * b[0] + a[2] * b19[4] + a[3] * b19[3] + a[4] * b19[2];
        let c2 = a[0] * b[2] + a[1] * b[1] + a[2] * b[0] + a[3] * b19[4] + a[4] * b19[3];
        let c3 = a[0] * b[3] + a[1] * b[2] + a[2] * b[1] + a[3] * b[0] + a[4] * b19[4];
        let c4 = a[0] * b[4] + a[1] * b[3] + a[2] * b[2] + a[3] * b[1] + a[4] * b[0];
        reducir_producto([c0, c1, c2, c3, c4])
    }

    /// Cuadrado.
    pub(crate) fn cuadrado(&self) -> Elemento {
        self.multiplicar(self)
    }

    /// `k` cuadrados seguidos (`k` es una constante del llamador, nunca un secreto).
    fn cuadrados(&self, k: u32) -> Elemento {
        let mut r = *self;
        for _ in 0..k {
            r = r.cuadrado();
        }
        r
    }

    /// (x^(2^250 - 1), x^11): el tronco común de la inversión y de la raíz cuadrada.
    fn potencia_2_250_menos_1(&self) -> (Elemento, Elemento) {
        let x2 = self.cuadrado();
        let x9 = x2.cuadrados(2).multiplicar(self);
        let x11 = x9.multiplicar(&x2);
        let x_5 = x11.cuadrado().multiplicar(&x9); // 2^5 - 1
        let x_10 = x_5.cuadrados(5).multiplicar(&x_5); // 2^10 - 1
        let x_20 = x_10.cuadrados(10).multiplicar(&x_10);
        let x_40 = x_20.cuadrados(20).multiplicar(&x_20);
        let x_50 = x_40.cuadrados(10).multiplicar(&x_10);
        let x_100 = x_50.cuadrados(50).multiplicar(&x_50);
        let x_200 = x_100.cuadrados(100).multiplicar(&x_100);
        let x_250 = x_200.cuadrados(50).multiplicar(&x_50);
        (x_250, x11)
    }

    /// Inverso multiplicativo, x^(p - 2) = x^(2^255 - 21). El inverso de 0 sale 0.
    pub(crate) fn invertir(&self) -> Elemento {
        let (x_250, x11) = self.potencia_2_250_menos_1();
        x_250.cuadrados(5).multiplicar(&x11)
    }

    /// x^((p - 5) / 8) = x^(2^252 - 3), el exponente de la raíz cuadrada de RFC 8032 §5.1.3.
    pub(crate) fn potencia_p58(&self) -> Elemento {
        let (x_250, _) = self.potencia_2_250_menos_1();
        x_250.cuadrados(2).multiplicar(self)
    }

    /// ¿Es 0 (módulo p)? Sin ramas sobre el valor.
    pub(crate) fn es_cero(&self) -> bool {
        let b = self.a_bytes();
        let acumulado = b.iter().fold(0u8, |acc, x| acc | x);
        std::hint::black_box(acumulado) == 0
    }

    /// ¿Es «negativo» en el sentido de RFC 8032: bit bajo de la forma canónica? Devuelve 0 o 1.
    pub(crate) fn paridad(&self) -> u8 {
        self.a_bytes()[0] & 1
    }

    /// `a` si `bit` es 0 y `b` si es 1, sin ramas.
    pub(crate) fn elegir(a: &Elemento, b: &Elemento, bit: u64) -> Elemento {
        let m = mascara(bit);
        let mut r = [0u64; 5];
        for ((d, x), y) in r.iter_mut().zip(a.0).zip(b.0) {
            *d = (x & !m) | (y & m);
        }
        Elemento(r)
    }

    /// Intercambia `a` y `b` si `bit` es 1, sin ramas (escalera de Montgomery).
    pub(crate) fn intercambiar(a: &mut Elemento, b: &mut Elemento, bit: u64) {
        let m = mascara(bit);
        for (x, y) in a.0.iter_mut().zip(b.0.iter_mut()) {
            let t = m & (*x ^ *y);
            *x ^= t;
            *y ^= t;
        }
    }
}

/// Lleva los miembros por debajo de 2^52 propagando los acarreos una vez (entradas < 2^64: cada
/// acarreo < 2^13 y el que da la vuelta, por 19, < 2^18).
fn acarrear(l: [u64; 5]) -> [u64; 5] {
    let c = l.map(|x| x >> 51);
    [
        (l[0] & MASCARA_51) + c[4] * 19,
        (l[1] & MASCARA_51) + c[0],
        (l[2] & MASCARA_51) + c[1],
        (l[3] & MASCARA_51) + c[2],
        (l[4] & MASCARA_51) + c[3],
    ]
}

/// Reduce los cinco términos de 128 bits de un producto a miembros < 2^52. Cotas: términos
/// < 2^111, acarreo final < 2^60, por 19 < 2^65... por eso el último acarreo se hace en `u128`.
fn reducir_producto(c: [u128; 5]) -> Elemento {
    let m = u128::from(MASCARA_51);
    let mut r = [0u128; 5];
    let mut acarreo = 0u128;
    for (d, t) in r.iter_mut().zip(c) {
        let v = t + acarreo;
        *d = v & m;
        acarreo = v >> 51;
    }
    // 2^255 = 19 (mod p).
    let v0 = r[0] + acarreo * 19;
    let v1 = r[1] + (v0 >> 51);
    Elemento([
        (v0 & m) as u64,
        v1 as u64,
        r[2] as u64,
        r[3] as u64,
        r[4] as u64,
    ])
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn de_u64(x: u64) -> Elemento {
        let mut b = [0u8; 32];
        b[..8].copy_from_slice(&x.to_le_bytes());
        Elemento::desde_bytes(&b)
    }

    /// p - 1 = 2^255 - 20, en little endian.
    fn p_menos(k: u8) -> [u8; 32] {
        let mut b = [0xffu8; 32];
        b[0] = 0xed - k;
        b[31] = 0x7f;
        b
    }

    #[test]
    fn canonico_reduce_valores_entre_p_y_2_255() {
        // p se codifica como 0; p + 1 como 1; p - 1 se queda.
        assert_eq!(Elemento::desde_bytes(&p_menos(0)).a_bytes(), [0u8; 32]);
        let mut p_mas_1 = p_menos(0);
        p_mas_1[0] = 0xee;
        assert_eq!(
            Elemento::desde_bytes(&p_mas_1).a_bytes(),
            de_u64(1).a_bytes()
        );
        assert_eq!(Elemento::desde_bytes(&p_menos(1)).a_bytes(), p_menos(1));
        // El bit 255 se ignora.
        let mut alto = [0u8; 32];
        alto[31] = 0x80;
        assert_eq!(Elemento::desde_bytes(&alto).a_bytes(), [0u8; 32]);
    }

    #[test]
    fn aritmetica_basica() {
        let a = de_u64(1234567);
        let b = de_u64(7654321);
        assert_eq!(
            a.multiplicar(&b).a_bytes(),
            de_u64(1234567 * 7654321).a_bytes()
        );
        assert_eq!(a.sumar(&b).a_bytes(), de_u64(1234567 + 7654321).a_bytes());
        assert_eq!(b.restar(&a).a_bytes(), de_u64(7654321 - 1234567).a_bytes());
        // a - b = -(b - a) = p - 6419754.
        assert_eq!(
            a.restar(&b).a_bytes(),
            Elemento::desde_bytes(&p_menos(0))
                .restar(&de_u64(6419754))
                .a_bytes()
        );
        assert_eq!(
            a.multiplicar(&a.invertir()).a_bytes(),
            Elemento::UNO.a_bytes()
        );
        assert!(Elemento::CERO.invertir().es_cero());
        assert!(a.restar(&a).es_cero());
        assert!(!a.es_cero());
    }

    #[test]
    fn el_valor_maximo_no_desborda() {
        // Todos los miembros a 2^52 - 1 (la cota del invariante): productos y cuadrados encadenados
        // deben dar lo mismo que con la forma canónica.
        let grande = Elemento([(1 << 52) - 1; 5]);
        let canonico = Elemento::desde_bytes(&grande.a_bytes());
        let mut x = grande;
        let mut y = canonico;
        for _ in 0..100 {
            x = x.multiplicar(&grande).sumar(&grande).restar(&canonico);
            y = y.multiplicar(&canonico).sumar(&canonico).restar(&grande);
        }
        assert_eq!(x.a_bytes(), y.a_bytes());
    }

    #[test]
    fn elegir_e_intercambiar() {
        let a = de_u64(5);
        let b = de_u64(9);
        assert_eq!(Elemento::elegir(&a, &b, 0).a_bytes(), a.a_bytes());
        assert_eq!(Elemento::elegir(&a, &b, 1).a_bytes(), b.a_bytes());
        let (mut x, mut y) = (a, b);
        Elemento::intercambiar(&mut x, &mut y, 0);
        assert_eq!((x.a_bytes(), y.a_bytes()), (a.a_bytes(), b.a_bytes()));
        Elemento::intercambiar(&mut x, &mut y, 1);
        assert_eq!((x.a_bytes(), y.a_bytes()), (b.a_bytes(), a.a_bytes()));
    }
}
