//! Trie de bytes compacto para el vocabulario del tokenizador Unigram.
//!
//! Por qué no un trie con un mapa por nodo (lo que hace llama.cpp con `std::map`): con
//! 250 002 piezas el vocabulario da del orden de un millón de nodos, y un `HashMap` por
//! nodo costaría cientos de megabytes y miles de asignaciones. Aquí los nodos y las
//! aristas viven en dos `Vec` planos (12 y 8 bytes por elemento) y los hijos de cada
//! nodo están contiguos y ordenados por byte, de modo que `hijo` es una búsqueda
//! binaria en un tramo de como mucho 256 aristas. El recorrido que necesita el
//! algoritmo de Viterbi (avanzar byte a byte hasta que no haya hijo) no cambia.

/// Marca de «este nodo no cierra ninguna pieza».
const SIN_VALOR: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Nodo {
    /// Id de la pieza que termina aquí, o [`SIN_VALOR`].
    valor: u32,
    /// Posición de su primera arista en `aristas`.
    ini: u32,
    /// Número de aristas (hijos); como mucho 256.
    n: u16,
}

/// Trie inmutable de claves de bytes con un id por clave.
pub struct Trie {
    nodos: Vec<Nodo>,
    aristas: Vec<(u8, u32)>,
}

/// Posición de un nodo dentro del trie: el nodo raíz es el que devuelve [`Trie::raiz`].
#[derive(Clone, Copy)]
pub struct Posicion(u32);

impl Trie {
    /// Construye el trie. Las claves se ordenan aquí; si una clave se repite gana el id
    /// MÁS ALTO (en llama.cpp `insert` sobrescribe, y los ids se insertan en orden).
    pub fn nuevo(mut claves: Vec<(Vec<u8>, u32)>) -> Trie {
        claves.sort();
        let vista: Vec<(&[u8], u32)> = claves.iter().map(|(k, v)| (k.as_slice(), *v)).collect();
        let mut t = Trie {
            nodos: Vec::with_capacity(vista.len() * 3),
            aristas: Vec::with_capacity(vista.len() * 3),
        };
        // Un trie sin claves sigue teniendo raíz (vacía): `hijo` simplemente nunca acierta.
        t.construir(&vista, 0);
        t
    }

    /// Construye el subárbol de `claves` (que comparten sus primeros `prof` bytes y
    /// llegan ordenadas) y devuelve la posición de su nodo.
    ///
    /// La recursión baja como mucho tantos niveles como bytes tiene la clave más larga. El
    /// tokenizador acota esa longitud al cargar (`MAX_BYTES_PIEZA`): sin ese tope, una pieza
    /// hostil de decenas de miles de bytes desbordaría la pila.
    fn construir(&mut self, claves: &[(&[u8], u32)], prof: usize) -> u32 {
        let idx = self.nodos.len() as u32;
        self.nodos.push(Nodo {
            valor: SIN_VALOR,
            ini: 0,
            n: 0,
        });
        let mut i = 0;
        let mut valor = SIN_VALOR;
        // Las claves que terminan justo aquí van primero (son las más cortas).
        while i < claves.len() && claves[i].0.len() == prof {
            valor = claves[i].1;
            i += 1;
        }
        let mut hijos: Vec<(u8, u32)> = Vec::new();
        while i < claves.len() {
            let b = claves[i].0[prof];
            let mut j = i;
            while j < claves.len() && claves[j].0[prof] == b {
                j += 1;
            }
            let hijo = self.construir(&claves[i..j], prof + 1);
            hijos.push((b, hijo));
            i = j;
        }
        let ini = self.aristas.len() as u32;
        let n = hijos.len() as u16;
        self.aristas.extend(hijos);
        self.nodos[idx as usize] = Nodo { valor, ini, n };
        idx
    }

    /// Nodo raíz (la cadena vacía).
    pub fn raiz(&self) -> Posicion {
        Posicion(0)
    }

    /// Hijo de `p` por el byte `b`, si existe.
    pub fn hijo(&self, p: Posicion, b: u8) -> Option<Posicion> {
        let nodo = self.nodos.get(p.0 as usize)?;
        let ini = nodo.ini as usize;
        let tramo = self.aristas.get(ini..ini + nodo.n as usize)?;
        let k = tramo.binary_search_by_key(&b, |a| a.0).ok()?;
        tramo.get(k).map(|a| Posicion(a.1))
    }

    /// Id de la pieza que termina en `p`, si alguna.
    pub fn valor(&self, p: Posicion) -> Option<u32> {
        self.nodos
            .get(p.0 as usize)
            .map(|n| n.valor)
            .filter(|v| *v != SIN_VALOR)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn buscar(t: &Trie, clave: &[u8]) -> Option<u32> {
        let mut p = t.raiz();
        for b in clave {
            p = t.hijo(p, *b)?;
        }
        t.valor(p)
    }

    #[test]
    fn encuentra_claves_y_prefijos() {
        let t = Trie::nuevo(vec![
            (b"a".to_vec(), 1),
            (b"ab".to_vec(), 2),
            (b"abc".to_vec(), 3),
            (b"b".to_vec(), 4),
            (vec![0xe2, 0x96, 0x81], 5),
        ]);
        assert_eq!(buscar(&t, b"a"), Some(1));
        assert_eq!(buscar(&t, b"ab"), Some(2));
        assert_eq!(buscar(&t, b"abc"), Some(3));
        assert_eq!(buscar(&t, b"b"), Some(4));
        assert_eq!(buscar(&t, &[0xe2, 0x96, 0x81]), Some(5));
        // Prefijo sin valor propio: el nodo existe pero no cierra ninguna pieza.
        assert_eq!(buscar(&t, &[0xe2, 0x96]), None);
        assert_eq!(buscar(&t, b"abcd"), None);
        assert_eq!(buscar(&t, b"c"), None);
        assert_eq!(buscar(&t, b""), None);
    }

    #[test]
    fn clave_repetida_gana_el_id_mas_alto() {
        let t = Trie::nuevo(vec![(b"x".to_vec(), 7), (b"x".to_vec(), 9)]);
        assert_eq!(buscar(&t, b"x"), Some(9));
    }

    #[test]
    fn trie_vacio_no_acierta() {
        let t = Trie::nuevo(Vec::new());
        assert_eq!(buscar(&t, b"a"), None);
    }

    #[test]
    fn muchos_hijos_en_un_nodo() {
        let claves: Vec<(Vec<u8>, u32)> = (0..=255u8).map(|b| (vec![b], b as u32)).collect();
        let t = Trie::nuevo(claves);
        for b in 0..=255u8 {
            assert_eq!(buscar(&t, &[b]), Some(b as u32));
        }
    }
}
