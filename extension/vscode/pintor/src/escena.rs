//! Dueño de la escena del lado de Rust: valida lo que llega de JS (entrada no fiable, regla B.9)
//! y lo prepara en los registros que leen los sombreadores.
//!
//! La escena NO se decide aquí: posiciones (colocación del motor), niveles de luz (`luces.js`),
//! índice de color de cada nodo (`estilo.js`) y qué hay bajo el cursor (`geometria.js`) llegan ya
//! calculados. Lo que sí es de este módulo: el formato de los búferes de GPU, la normalización del
//! peso dentro de cada clase (decide grosor y luz de la fibra: es aspecto) y la lista de líneas y
//! vecinos del punto señalado.
//!
//! Toda carga es atómica: si algo no valida, la escena anterior queda intacta y vuelve un error.

use bytemuck::{Pod, Zeroable};

use crate::error::{ErrorPintor, Resultado};

/// Máximo de nodos: el mismo tope que la colocación del motor (`mapa::colocacion::TOPE_NODOS`).
pub const TOPE_NODOS: usize = 20_000;
/// Máximo de pares, sumando las cuatro clases: el de la colocación (`TOPE_PARES`).
pub const TOPE_PARES: usize = 400_000;
/// Coordenada máxima en valor absoluto. El motor coloca en unos pocos miles de unidades; más
/// allá f32 pierde la precisión que necesitan las curvas al ampliar.
pub const COORD_MAX: f32 = 1.0e6;

/// Bit de `ParGpu::banderas` que marca una línea del punto señalado.
const META_RESALTADO: u32 = 4;

/// Clase de relación. El código numérico es contrato con JS: el orden de `estilo.CLASES`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clase {
    /// Parecido (código 0).
    Parecido,
    /// Hermanas (código 1).
    Hermanas,
    /// Recordados juntos (código 2).
    Juntas,
    /// Entidad compartida (código 3): la única que se pinta como bruma.
    Entidad,
}

impl Clase {
    /// Las cuatro, en orden de código.
    pub const TODAS: [Clase; 4] = [
        Clase::Parecido,
        Clase::Hermanas,
        Clase::Juntas,
        Clase::Entidad,
    ];

    /// Clase de un código de JS.
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si el código no es 0, 1, 2 o 3.
    pub fn desde_codigo(codigo: u32) -> Resultado<Self> {
        match codigo {
            0 => Ok(Self::Parecido),
            1 => Ok(Self::Hermanas),
            2 => Ok(Self::Juntas),
            3 => Ok(Self::Entidad),
            _ => Err(ErrorPintor::dato(
                "clase",
                format!("código {codigo} desconocido (0 a 3)"),
            )),
        }
    }

    /// Código (0 a 3), que es también la posición del color de la clase en la paleta.
    pub fn codigo(self) -> u32 {
        match self {
            Self::Parecido => 0,
            Self::Hermanas => 1,
            Self::Juntas => 2,
            Self::Entidad => 3,
        }
    }

    /// Si se pinta como bruma (pocos segmentos, ancha y muy tenue) en vez de como fibra.
    pub fn es_bruma(self) -> bool {
        self == Self::Entidad
    }

    fn posicion(self) -> usize {
        self.codigo() as usize
    }
}

/// Conjunto de clases que se pintan (lo decide la leyenda, en JS). Bit `1 << código`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mascara(u32);

impl Mascara {
    /// Las tres clases fuertes: lo que pinta la leyenda de entrada (`estilo.clasesPorDefecto`).
    pub const FUERTES: Mascara = Mascara(0b0111);

    /// Máscara desde los bits que manda JS.
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si trae bits por encima de las cuatro clases.
    pub fn desde_bits(bits: u32) -> Resultado<Self> {
        if bits & !0b1111 != 0 {
            return Err(ErrorPintor::dato(
                "mascara",
                format!("{bits:#b} trae bits fuera de las 4 clases"),
            ));
        }
        Ok(Self(bits))
    }

    /// Si la clase se pinta.
    pub fn contiene(self, c: Clase) -> bool {
        self.0 & (1 << c.codigo()) != 0
    }
}

/// Nodo tal cual lo lee el sombreador (`struct Nodo` de `comun.wgsl`). 20 bytes: el sombreador lo
/// declara con tres `f32` sueltos y no con un `vec3` (que se alinearía a 16 y costaría relleno).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct NodoGpu {
    /// Posición en coordenadas del mapa (x, y, z).
    pub pos: [f32; 3],
    /// Importancia 0..1 (tamaño del cuerpo).
    pub importancia: f32,
    /// Id real del Spark: semilla del azar determinista (comba, contorno, fase).
    pub id: u32,
}

/// Par tal cual lo lee el sombreador (`struct Par` de `fibra.wgsl`). 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct ParGpu {
    /// Índice del extremo A.
    pub a: u32,
    /// Índice del extremo B.
    pub b: u32,
    /// Bits 0-1 código de clase; bit 2 resaltado.
    pub banderas: u32,
    /// Peso normalizado 0..1 dentro de su clase.
    pub peso: f32,
}

/// Estado de GPU de un nodo: bits 0-1 nivel de luz; bits 8-15 índice de color.
pub fn estado_gpu(luz: u8, color: u8) -> u32 {
    u32::from(luz) | (u32::from(color) << 8)
}

/// Líneas y vecinos del punto señalado, listos para subir.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Senalado {
    /// Todas sus líneas, de todas las clases cargadas (también las que la leyenda no pinta), con
    /// el bit de resaltado.
    pub pares: Vec<ParGpu>,
    /// El punto señalado primero y después sus vecinos, sin repetir.
    pub nodos: Vec<u32>,
}

/// Escena validada: nodos, estado de luz y color por nodo, y pares por clase.
#[derive(Debug, Default)]
pub struct Escena {
    nodos: Vec<NodoGpu>,
    estado: Vec<u32>,
    /// Índice de color más alto en uso: una paleta nueva tiene que llegar a él.
    max_color: Option<u8>,
    pares: [Vec<ParGpu>; 4],
}

/// Geometría de los nodos tal cual llega de JS: un elemento por nodo en cada arreglo.
#[derive(Clone, Copy, Debug)]
pub struct NodosJs<'a> {
    /// Id del Spark (semilla del aspecto).
    pub ids: &'a [u32],
    /// Posición x en el mapa.
    pub xs: &'a [f32],
    /// Posición y en el mapa.
    pub ys: &'a [f32],
    /// Posición z en el mapa.
    pub zs: &'a [f32],
    /// Importancia 0..1.
    pub importancias: &'a [f32],
}

/// Luz y color de los nodos tal cual llegan de JS: un elemento por nodo en cada arreglo.
#[derive(Clone, Copy, Debug)]
pub struct LucesJs<'a> {
    /// Nivel de luz 1, 2 o 3 (de `luces.js`).
    pub niveles: &'a [u8],
    /// Índice en los colores de nodo de la paleta (de `estilo.js`).
    pub colores: &'a [u8],
}

impl Escena {
    /// Sustituye los nodos. Los pares se vacían: sus índices apuntaban a la lista anterior, así
    /// que JS tiene que volver a cargarlos. Los índices de color tienen que ser menores que
    /// `num_colores` (los colores de nodo de la paleta vigente).
    ///
    /// # Errors
    /// [`ErrorPintor::TopeSuperado`] con más de [`TOPE_NODOS`]; [`ErrorPintor::DatoInvalido`] si
    /// las longitudes no coinciden, una coordenada no es finita o pasa de [`COORD_MAX`], una
    /// importancia no está en 0..1, o una luz o un color no valen.
    pub fn cargar_nodos(
        &mut self,
        g: NodosJs<'_>,
        luces: LucesJs<'_>,
        num_colores: usize,
    ) -> Resultado<()> {
        let n = g.ids.len();
        if n > TOPE_NODOS {
            return Err(ErrorPintor::TopeSuperado {
                que: "nodos",
                tope: TOPE_NODOS,
                recibido: n,
            });
        }
        misma_longitud(
            n,
            &[
                ("xs", g.xs.len()),
                ("ys", g.ys.len()),
                ("zs", g.zs.len()),
                ("importancias", g.importancias.len()),
            ],
        )?;
        let (estado, max_color) = preparar_estado(n, luces, num_colores)?;
        let mut nodos = Vec::with_capacity(n);
        for (i, ((&id, (&x, (&y, &z))), &imp)) in g
            .ids
            .iter()
            .zip(g.xs.iter().zip(g.ys.iter().zip(g.zs)))
            .zip(g.importancias)
            .enumerate()
        {
            for (campo, v) in [("xs", x), ("ys", y), ("zs", z)] {
                if !(v.is_finite() && v.abs() <= COORD_MAX) {
                    return Err(ErrorPintor::dato(
                        campo,
                        format!("nodo {i}: {v} no es finito o pasa de {COORD_MAX}"),
                    ));
                }
            }
            if !(imp.is_finite() && (0.0..=1.0).contains(&imp)) {
                return Err(ErrorPintor::dato(
                    "importancias",
                    format!("nodo {i}: {imp} fuera de 0..1"),
                ));
            }
            nodos.push(NodoGpu {
                pos: [x, y, z],
                importancia: imp,
                id,
            });
        }
        self.nodos = nodos;
        self.estado = estado;
        self.max_color = max_color;
        self.pares = Default::default();
        Ok(())
    }

    /// Cambia solo luces y colores, sin tocar posiciones ni pares (encender un proyecto).
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si las longitudes no son las del número de nodos o algún
    /// valor no vale (ver [`Escena::cargar_nodos`]).
    pub fn actualizar_luces(&mut self, luces: LucesJs<'_>, num_colores: usize) -> Resultado<()> {
        let (estado, max_color) = preparar_estado(self.nodos.len(), luces, num_colores)?;
        self.estado = estado;
        self.max_color = max_color;
        Ok(())
    }

    /// Sustituye los pares de una clase. `a` y `b` son índices de nodo; `pesos`, el peso de cada
    /// par en su clase (cualquier escala: se normaliza a 0..1 dentro de la clase).
    ///
    /// # Errors
    /// [`ErrorPintor::TopeSuperado`] si con esta clase se pasa de [`TOPE_PARES`];
    /// [`ErrorPintor::DatoInvalido`] si las longitudes no coinciden, un índice está fuera de rango,
    /// un par une un nodo consigo mismo o un peso no es finito.
    pub fn cargar_pares(
        &mut self,
        clase: Clase,
        a: &[u32],
        b: &[u32],
        pesos: &[f32],
    ) -> Resultado<()> {
        let n = a.len();
        let otras: usize = Clase::TODAS
            .iter()
            .filter(|c| **c != clase)
            .map(|c| self.pares(*c).len())
            .sum();
        let total = otras.saturating_add(n);
        if total > TOPE_PARES {
            return Err(ErrorPintor::TopeSuperado {
                que: "pares (las cuatro clases)",
                tope: TOPE_PARES,
                recibido: total,
            });
        }
        misma_longitud(n, &[("b", b.len()), ("pesos", pesos.len())])?;
        let num_nodos = self.nodos.len();
        if let Some((i, p)) = pesos.iter().enumerate().find(|(_, p)| !p.is_finite()) {
            return Err(ErrorPintor::dato(
                "pesos",
                format!("par {i}: {p} no es finito"),
            ));
        }
        let (min, max) = pesos
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &p| {
                (lo.min(p), hi.max(p))
            });
        // Con todos los pesos iguales (o un solo par) no hay escala: todos quedan en 0, como en
        // el prototipo aprobado.
        let rango = if max > min { max - min } else { 1.0 };
        let mut pares = Vec::with_capacity(n);
        for (i, ((&ia, &ib), &p)) in a.iter().zip(b).zip(pesos).enumerate() {
            for (campo, v) in [("a", ia), ("b", ib)] {
                if v as usize >= num_nodos {
                    return Err(ErrorPintor::dato(
                        campo,
                        format!("par {i}: índice {v} con {num_nodos} nodos"),
                    ));
                }
            }
            if ia == ib {
                return Err(ErrorPintor::dato(
                    "a",
                    format!("par {i}: une el nodo {ia} consigo mismo"),
                ));
            }
            pares.push(ParGpu {
                a: ia,
                b: ib,
                banderas: clase.codigo(),
                peso: (p - min) / rango,
            });
        }
        if let Some(destino) = self.pares.get_mut(clase.posicion()) {
            *destino = pares;
        }
        Ok(())
    }

    /// Comprueba que una paleta de `num_colores` cubre todos los índices de color en uso.
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si algún nodo usa un índice igual o mayor.
    pub fn admite_paleta(&self, num_colores: usize) -> Resultado<()> {
        match self.max_color {
            Some(m) if usize::from(m) >= num_colores => Err(ErrorPintor::dato(
                "colores",
                format!("hay nodos con el color {m} y la paleta nueva trae {num_colores}"),
            )),
            _ => Ok(()),
        }
    }

    /// Líneas y vecinos de un nodo, de todas las clases cargadas.
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si el índice no es de un nodo cargado.
    pub fn senalado(&self, nodo: u32) -> Resultado<Senalado> {
        if nodo as usize >= self.nodos.len() {
            return Err(ErrorPintor::dato(
                "nodo",
                format!("{nodo} con {} nodos", self.nodos.len()),
            ));
        }
        let mut pares = Vec::new();
        let mut vecinos = Vec::new();
        for par in self.pares.iter().flatten() {
            let otro = if par.a == nodo {
                par.b
            } else if par.b == nodo {
                par.a
            } else {
                continue;
            };
            pares.push(ParGpu {
                banderas: par.banderas | META_RESALTADO,
                ..*par
            });
            vecinos.push(otro);
        }
        vecinos.sort_unstable();
        vecinos.dedup();
        let mut nodos = Vec::with_capacity(vecinos.len() + 1);
        nodos.push(nodo);
        nodos.extend(vecinos);
        Ok(Senalado { pares, nodos })
    }

    /// Nodos cargados.
    pub fn nodos(&self) -> &[NodoGpu] {
        &self.nodos
    }

    /// Estado (luz y color) por nodo.
    pub fn estado(&self) -> &[u32] {
        &self.estado
    }

    /// Pares de una clase (vacío si no se ha cargado).
    pub fn pares(&self, clase: Clase) -> &[ParGpu] {
        self.pares.get(clase.posicion()).map_or(&[], Vec::as_slice)
    }
}

/// Error si alguna longitud no es `n`.
fn misma_longitud(n: usize, otras: &[(&'static str, usize)]) -> Resultado<()> {
    match otras.iter().find(|(_, l)| *l != n) {
        Some((campo, l)) => Err(ErrorPintor::dato(
            campo,
            format!("longitud {l}, se esperaban {n}"),
        )),
        None => Ok(()),
    }
}

/// Valida luces y colores de `n` nodos y los empaqueta; devuelve también el color más alto en uso.
fn preparar_estado(
    n: usize,
    l: LucesJs<'_>,
    num_colores: usize,
) -> Resultado<(Vec<u32>, Option<u8>)> {
    let LucesJs {
        niveles: luces,
        colores,
    } = l;
    misma_longitud(n, &[("luces", luces.len()), ("colores", colores.len())])?;
    if let Some((i, l)) = luces
        .iter()
        .enumerate()
        .find(|(_, l)| !(1..=3).contains(*l))
    {
        return Err(ErrorPintor::dato(
            "luces",
            format!("nodo {i}: nivel {l} (se espera 1, 2 o 3)"),
        ));
    }
    if let Some((i, c)) = colores
        .iter()
        .enumerate()
        .find(|(_, c)| usize::from(**c) >= num_colores)
    {
        return Err(ErrorPintor::dato(
            "colores",
            format!("nodo {i}: color {c} con una paleta de {num_colores}"),
        ));
    }
    let estado = luces
        .iter()
        .zip(colores)
        .map(|(&l, &c)| estado_gpu(l, c))
        .collect();
    Ok((estado, colores.iter().copied().max()))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Carga nodos desde arreglos sueltos, como llegan por la puerta.
    #[expect(
        clippy::too_many_arguments,
        reason = "refleja uno a uno los arreglos de la puerta"
    )]
    fn cargar(
        e: &mut Escena,
        ids: &[u32],
        xs: &[f32],
        ys: &[f32],
        zs: &[f32],
        imp: &[f32],
        niveles: &[u8],
        colores: &[u8],
        num: usize,
    ) -> Resultado<()> {
        e.cargar_nodos(
            NodosJs {
                ids,
                xs,
                ys,
                zs,
                importancias: imp,
            },
            LucesJs { niveles, colores },
            num,
        )
    }

    /// Escena pequeña: 4 nodos, luces 3,2,1,1 y colores 1,0,0,0.
    fn escena() -> Escena {
        let mut e = Escena::default();
        cargar(
            &mut e,
            &[10, 11, 12, 13],
            &[0.0, 1.0, 2.0, 3.0],
            &[0.0, -1.0, 5.5, 2.0],
            &[0.5, 0.0, -3.0, 4.0],
            &[0.9, 0.5, 0.0, 1.0],
            &[3, 2, 1, 1],
            &[1, 0, 0, 0],
            2,
        )
        .unwrap();
        e
    }

    #[test]
    fn prepara_nodos_y_estado() {
        let e = escena();
        assert_eq!(
            e.nodos()[2],
            NodoGpu {
                pos: [2.0, 5.5, -3.0],
                importancia: 0.0,
                id: 12
            }
        );
        assert_eq!(e.estado(), &[3 | (1 << 8), 2, 1, 1]);
        assert_eq!(bytemuck::cast_slice::<NodoGpu, u8>(e.nodos()).len(), 4 * 20);
    }

    #[test]
    fn normaliza_el_peso_dentro_de_cada_clase() {
        let mut e = escena();
        e.cargar_pares(Clase::Hermanas, &[0, 1, 2], &[1, 2, 3], &[0.5, 1.0, 0.75])
            .unwrap();
        let p = e.pares(Clase::Hermanas);
        assert_eq!(
            p.iter().map(|x| x.peso).collect::<Vec<_>>(),
            vec![0.0, 1.0, 0.5]
        );
        assert!(p.iter().all(|x| x.banderas == 1));
        // Pesos iguales: todos a 0, sin dividir entre cero.
        e.cargar_pares(Clase::Entidad, &[0, 1], &[3, 3], &[2.0, 2.0])
            .unwrap();
        assert!(e
            .pares(Clase::Entidad)
            .iter()
            .all(|x| x.peso == 0.0 && x.banderas == 3));
    }

    #[test]
    fn misma_entrada_mismos_bufferes() {
        let construir = || {
            let mut e = escena();
            e.cargar_pares(Clase::Parecido, &[0, 3], &[1, 2], &[0.81, 0.92])
                .unwrap();
            e.cargar_pares(Clase::Entidad, &[0], &[2], &[0.14]).unwrap();
            let mut bytes = bytemuck::cast_slice::<NodoGpu, u8>(e.nodos()).to_vec();
            bytes.extend_from_slice(bytemuck::cast_slice(e.estado()));
            for c in Clase::TODAS {
                bytes.extend_from_slice(bytemuck::cast_slice(e.pares(c)));
            }
            bytes.extend_from_slice(bytemuck::cast_slice(&e.senalado(0).unwrap().pares));
            bytes
        };
        assert_eq!(construir(), construir());
    }

    #[test]
    fn rechaza_nodos_malos_sin_tocar_la_escena() {
        let mut e = escena();
        let ids = [1u32, 2];
        let bien = [0.5f32, 0.5];
        type Caso<'a> = (&'a [f32], &'a [f32], &'a [f32], &'a [u8], &'a [u8]);
        // (x, z, importancias, luces, colores) con y siempre buena: cada caso rompe una sola cosa.
        let casos: [Caso<'_>; 8] = [
            (&[0.0], &bien, &bien, &[1, 1], &[0, 0]),
            (&[f32::NAN, 0.0], &bien, &bien, &[1, 1], &[0, 0]),
            (&[2.0e6, 0.0], &bien, &bien, &[1, 1], &[0, 0]),
            (&bien, &[0.0, f32::INFINITY], &bien, &[1, 1], &[0, 0]),
            (&bien, &bien, &[0.5, 1.5], &[1, 1], &[0, 0]),
            (&bien, &bien, &bien, &[1, 4], &[0, 0]),
            (&bien, &bien, &bien, &[0, 1], &[0, 0]),
            (&bien, &bien, &bien, &[1, 1], &[0, 2]),
        ];
        for (xs, zs, imp, luces, colores) in casos {
            assert!(matches!(
                cargar(&mut e, &ids, xs, &bien, zs, imp, luces, colores, 2),
                Err(ErrorPintor::DatoInvalido { .. })
            ));
            assert_eq!(e.nodos().len(), 4, "la escena anterior sigue");
        }
    }

    #[test]
    fn rechaza_pares_malos() {
        let mut e = escena();
        e.cargar_pares(Clase::Juntas, &[0], &[1], &[1.0]).unwrap();
        let casos: [(&[u32], &[u32], &[f32]); 4] = [
            (&[0, 1], &[1], &[1.0, 1.0]),
            (&[0], &[4], &[1.0]),
            (&[2], &[2], &[1.0]),
            (&[0], &[1], &[f32::INFINITY]),
        ];
        for (a, b, p) in casos {
            assert!(matches!(
                e.cargar_pares(Clase::Juntas, a, b, p),
                Err(ErrorPintor::DatoInvalido { .. })
            ));
            assert_eq!(e.pares(Clase::Juntas).len(), 1, "la clase anterior sigue");
        }
    }

    #[test]
    fn topes_de_nodos_y_de_pares() {
        let mut e = Escena::default();
        let n = TOPE_NODOS + 1;
        let r = cargar(
            &mut e,
            &vec![0; n],
            &vec![0.0; n],
            &vec![0.0; n],
            &vec![0.0; n],
            &vec![0.0; n],
            &vec![1; n],
            &vec![0; n],
            1,
        );
        assert!(matches!(r, Err(ErrorPintor::TopeSuperado { recibido, .. }) if recibido == n));

        let n = TOPE_NODOS;
        let ids: Vec<u32> = (0..n as u32).collect();
        cargar(
            &mut e,
            &ids,
            &vec![0.0; n],
            &vec![0.0; n],
            &vec![0.0; n],
            &vec![0.0; n],
            &vec![1; n],
            &vec![0; n],
            1,
        )
        .unwrap();
        // Tres cuartos del tope en una clase y el resto en otra: cabe justo.
        let pares = |k: usize| -> (Vec<u32>, Vec<u32>, Vec<f32>) {
            (
                (0..k).map(|i| (i % n) as u32).collect(),
                (0..k).map(|i| ((i + 1) % n) as u32).collect(),
                vec![1.0; k],
            )
        };
        let (a, b, p) = pares(TOPE_PARES / 4 * 3);
        e.cargar_pares(Clase::Entidad, &a, &b, &p).unwrap();
        let (a, b, p) = pares(TOPE_PARES / 4);
        e.cargar_pares(Clase::Parecido, &a, &b, &p).unwrap();
        let (a, b, p) = pares(1);
        assert!(matches!(
            e.cargar_pares(Clase::Hermanas, &a, &b, &p),
            Err(ErrorPintor::TopeSuperado { .. })
        ));
        // Sustituir una clase no cuenta su versión anterior.
        let (a, b, p) = pares(TOPE_PARES / 4);
        e.cargar_pares(Clase::Parecido, &a, &b, &p).unwrap();
    }

    #[test]
    fn luces_sin_tocar_geometria() {
        let mut e = escena();
        e.cargar_pares(Clase::Parecido, &[0], &[1], &[1.0]).unwrap();
        e.actualizar_luces(
            LucesJs {
                niveles: &[1, 1, 3, 3],
                colores: &[0, 0, 1, 1],
            },
            2,
        )
        .unwrap();
        assert_eq!(e.estado(), &[1, 1, 3 | (1 << 8), 3 | (1 << 8)]);
        assert_eq!(e.pares(Clase::Parecido).len(), 1);
        assert!(e
            .actualizar_luces(
                LucesJs {
                    niveles: &[1, 1, 3],
                    colores: &[0, 0, 1]
                },
                2
            )
            .is_err());
    }

    #[test]
    fn la_paleta_tiene_que_cubrir_los_colores_en_uso() {
        let e = escena();
        assert!(e.admite_paleta(2).is_ok());
        assert!(e.admite_paleta(1).is_err());
        assert!(Escena::default().admite_paleta(1).is_ok());
    }

    #[test]
    fn senalado_con_todas_sus_lineas_y_vecinos() {
        let mut e = escena();
        e.cargar_pares(Clase::Parecido, &[0, 1], &[1, 2], &[1.0, 1.0])
            .unwrap();
        e.cargar_pares(Clase::Entidad, &[3, 1], &[1, 0], &[1.0, 1.0])
            .unwrap();
        let s = e.senalado(1).unwrap();
        assert_eq!(s.nodos, vec![1, 0, 2, 3]);
        assert_eq!(s.pares.len(), 4);
        assert!(s.pares.iter().all(|p| p.banderas & META_RESALTADO != 0));
        assert_eq!(
            s.pares.iter().filter(|p| p.banderas & 3 == 3).count(),
            2,
            "también las de entidad"
        );
        assert!(e.senalado(4).is_err());
    }

    #[test]
    fn cargar_nodos_vacia_los_pares() {
        let mut e = escena();
        e.cargar_pares(Clase::Parecido, &[0], &[1], &[1.0]).unwrap();
        cargar(
            &mut e,
            &[1, 2],
            &[0.0; 2],
            &[0.0; 2],
            &[0.0; 2],
            &[0.0; 2],
            &[2, 2],
            &[0, 0],
            1,
        )
        .unwrap();
        assert!(e.pares(Clase::Parecido).is_empty());
    }

    #[test]
    fn mascara_y_clases() {
        assert!(Mascara::desde_bits(16).is_err());
        let m = Mascara::desde_bits(0b1001).unwrap();
        assert!(
            m.contiene(Clase::Parecido) && m.contiene(Clase::Entidad) && !m.contiene(Clase::Juntas)
        );
        assert!(Clase::desde_codigo(4).is_err());
        for c in Clase::TODAS {
            assert_eq!(Clase::desde_codigo(c.codigo()).unwrap(), c);
        }
    }
}
