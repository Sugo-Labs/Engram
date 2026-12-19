//! Colocación del mapa: una posición en el espacio (tres coordenadas) por nodo, determinista,
//! estable y acotada.
//!
//! Único dueño del algoritmo de colocación, de sus topes ([`TOPE_NODOS`], [`TOPE_PARES`]), de la
//! regla de recorte y del tipo de coordenadas ([`Punto`]). Es PURO: no lee la base de datos, no
//! mira el reloj, no crea hilos ni hace entrada o salida. Recibe nodos y pares ya pesados (las
//! clases y los pesos de relación son de otro dueño) y devuelve posiciones.
//!
//! Modelo: fuerzas al estilo ForceAtlas2. Atracción lineal por par, proporcional a su peso;
//! repulsión entre todos los nodos inversa a la distancia y proporcional a los grados, aproximada
//! con un árbol octal (Barnes-Hut); gravedad lineal hacia el origen; cohesión débil de cada nodo
//! hacia el centro de masas de su proyecto; enfriamiento lineal y número de pasos fijo. Cada paso
//! lleva inercia (una fracción del anterior), que acelera los movimientos lentos de grupos
//! enteros: sin ella, el frío terminaba lejos del equilibrio y cada tibio seguía relajándolo.
//!
//! Estabilidad en tibio: los nodos que ya estaban se atan a su posición previa con un muelle
//! ([`Ajustes::anclaje`]) y, al terminar, el mapa se devuelve al marco del previo quitando la
//! traslación y el giro de conjunto. Así una recolocación solo mueve lo que de verdad cambió y su
//! entorno, y cien recolocaciones seguidas no hacen derivar el mapa.
//!
//! Propiedades que no se negocian:
//! - Determinista: misma entrada, misma salida bit a bit en el mismo equipo. Un solo hilo, orden
//!   de recorrido fijo y, en el lazo, solo suma, resta, producto, división y raíz cuadrada (las
//!   funciones transcendentes cambian de bits entre bibliotecas del sistema).
//! - Arranque por nodo: la posición de partida de un nodo sale de [`Azar`](crate::azar::Azar)
//!   sembrado con su id, sin depender de qué otros nodos existan.
//! - Acotado: pasos fijos (como mucho [`TOPE_PASOS`]) y grafo recortado a los topes.
//! - Finito: un nodo cuya posición deja de ser finita vuelve a su posición de partida y se cuenta.
//!
//! Puerta pública: [`GrafoAcotado`] (validación y recorte), [`colocar_en_frio`],
//! [`colocar_en_tibio`], [`caja`] (caja de un conjunto de puntos), [`Ajustes`], [`Punto`] y los
//! tipos de datos que entran y salen.

mod alineado;
mod arbol;
mod arranque;
mod fuerzas;
mod punto;
mod recorte;

pub use fuerzas::caja;
pub use punto::Punto;

#[cfg(test)]
mod pruebas;

use std::fmt;

use crate::almacen::IdMemoria;

/// Máximo de nodos que se colocan. Por encima se quedan los de mayor importancia.
pub const TOPE_NODOS: usize = 20_000;

/// Máximo de pares que se colocan. Por encima se quedan los más pesados.
pub const TOPE_PARES: usize = 400_000;

/// Máximo de pasos admitido en [`Ajustes`]: el coste de una colocación queda acotado aunque los
/// ajustes vengan de fuera.
pub const TOPE_PASOS: u32 = 10_000;

/// Mayor valor absoluto admitido en una coordenada previa. Un mapa sano no pasa de unos miles; por
/// encima, los cuadrados de las distancias se acercarían al desbordamiento de `f64`.
pub const TOPE_COORDENADA: f64 = 1e9;

/// Un nodo del grafo que se coloca.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nodo {
    /// Id de la memoria (Spark) que representa.
    pub id: IdMemoria,
    /// Índice de su proyecto en la lista que lleve quien llama; `None` si no tiene. Solo se usa
    /// para agrupar: dos nodos con el mismo índice son del mismo proyecto.
    pub proyecto: Option<usize>,
    /// Importancia del Spark (finita). Decide qué nodos se quedan al recortar.
    pub importancia: f64,
}

/// Un par de nodos relacionados, como posiciones en la lista de nodos (`i < j`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Par {
    /// Posición del primer nodo.
    pub i: usize,
    /// Posición del segundo nodo; mayor que `i`.
    pub j: usize,
    /// Peso de la relación al colocar, en `[0, 1]`.
    pub peso: f64,
}

/// La posición que un nodo tenía en el mapa guardado.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PosicionPrevia {
    /// Id del nodo. Puede no existir ya en el grafo actual (se ignora).
    pub id: IdMemoria,
    /// Dónde estaba (tal como se guardó, redondeado).
    pub punto: Punto,
}

/// Por qué una entrada no es un grafo que se pueda colocar. `posicion` es el índice del elemento
/// culpable en la lista recibida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrafoInvalido {
    /// Los nodos no van en orden estrictamente creciente de id (o hay un id repetido).
    NodosDesordenados {
        /// Posición del primer nodo fuera de orden.
        posicion: usize,
    },
    /// Un nodo con importancia `NaN` o infinita.
    ImportanciaNoFinita {
        /// Posición del nodo.
        posicion: usize,
    },
    /// Un par con `i >= j` o con un extremo fuera de la lista de nodos.
    ParFueraDeRango {
        /// Posición del par.
        posicion: usize,
    },
    /// Un par con peso fuera de `[0, 1]` o no finito.
    PesoNoValido {
        /// Posición del par.
        posicion: usize,
    },
}

impl fmt::Display for GrafoInvalido {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GrafoInvalido::NodosDesordenados { posicion } => {
                write!(f, "el nodo {posicion} no sigue el orden creciente de id")
            }
            GrafoInvalido::ImportanciaNoFinita { posicion } => {
                write!(f, "el nodo {posicion} tiene una importancia no finita")
            }
            GrafoInvalido::ParFueraDeRango { posicion } => {
                write!(f, "el par {posicion} no cumple i < j < número de nodos")
            }
            GrafoInvalido::PesoNoValido { posicion } => {
                write!(f, "el par {posicion} tiene un peso fuera de [0, 1]")
            }
        }
    }
}

impl std::error::Error for GrafoInvalido {}

/// Lo que el recorte dejó fuera para respetar los topes (cero y cero si no recortó).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Recorte {
    /// Nodos descartados por baja importancia.
    pub nodos_descartados: usize,
    /// Pares descartados: los que perdieron un extremo y los más ligeros por encima del tope.
    pub pares_descartados: usize,
}

/// Grafo validado y dentro de los topes: lo único que aceptan las funciones de colocación.
///
/// Invariantes (por eso los campos son privados): nodos en orden estrictamente creciente de id,
/// importancias finitas, pares con `i < j < nodos.len()` y peso finito en `[0, 1]`, como mucho
/// [`TOPE_NODOS`] nodos y [`TOPE_PARES`] pares.
#[derive(Debug, Clone, PartialEq)]
pub struct GrafoAcotado {
    nodos: Vec<Nodo>,
    pares: Vec<Par>,
    recorte: Recorte,
}

impl GrafoAcotado {
    /// Valida la entrada y, si supera los topes, la recorta: se quedan los [`TOPE_NODOS`] nodos de
    /// mayor importancia (a igualdad, el de id menor) y, entre los pares cuyos dos extremos
    /// quedan, los [`TOPE_PARES`] más pesados (a igualdad, el de posiciones menores). Los pares se
    /// reindexan a la nueva lista de nodos, que sigue ordenada por id: los ids de
    /// [`nodos`](Self::nodos) son exactamente los que quedaron.
    ///
    /// # Errors
    /// [`GrafoInvalido`] si los nodos no van ordenados por id, si una importancia no es finita o
    /// si un par tiene índices o peso fuera de rango.
    pub fn nuevo(nodos: Vec<Nodo>, pares: Vec<Par>) -> Result<Self, GrafoInvalido> {
        validar(&nodos, &pares)?;
        let (nodos, pares, recorte) = recorte::recortar(nodos, pares, TOPE_NODOS, TOPE_PARES);
        Ok(GrafoAcotado {
            nodos,
            pares,
            recorte,
        })
    }

    /// Los nodos, ordenados por id. Las posiciones de una [`Colocacion`] siguen este orden.
    pub fn nodos(&self) -> &[Nodo] {
        &self.nodos
    }

    /// Los pares, con índices en [`nodos`](Self::nodos).
    pub fn pares(&self) -> &[Par] {
        &self.pares
    }

    /// Lo que el recorte dejó fuera.
    pub fn recorte(&self) -> Recorte {
        self.recorte
    }

    /// ¿Se dejó fuera algún nodo o par para respetar los topes?
    pub fn recortado(&self) -> bool {
        self.recorte != Recorte::default()
    }
}

/// Comprueba las invariantes de [`GrafoAcotado`] salvo los topes.
fn validar(nodos: &[Nodo], pares: &[Par]) -> Result<(), GrafoInvalido> {
    for (posicion, nodo) in nodos.iter().enumerate() {
        if !nodo.importancia.is_finite() {
            return Err(GrafoInvalido::ImportanciaNoFinita { posicion });
        }
    }
    for (posicion, par) in nodos.windows(2).enumerate() {
        if let [a, b] = par {
            if a.id >= b.id {
                return Err(GrafoInvalido::NodosDesordenados {
                    posicion: posicion + 1,
                });
            }
        }
    }
    for (posicion, par) in pares.iter().enumerate() {
        if par.i >= par.j || par.j >= nodos.len() {
            return Err(GrafoInvalido::ParFueraDeRango { posicion });
        }
        if !(0.0..=1.0).contains(&par.peso) {
            return Err(GrafoInvalido::PesoNoValido { posicion });
        }
    }
    Ok(())
}

/// Ajustes de la colocación. [`Default`] da los valores de partida, pensados para afinarse con el
/// corpus real.
///
/// Las fuerzas se expresan por unidad de masa (la masa de un nodo es su grado más uno), así que
/// cambiar una no altera el equilibrio de las demás.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ajustes {
    /// Pasos de una colocación en frío.
    pub pasos_frio: u32,
    /// Pasos de una colocación en tibio.
    pub pasos_tibio: u32,
    /// Constante de repulsión entre nodos (> 0). Fija la escala del mapa junto con la gravedad.
    pub repulsion: f64,
    /// Constante de la gravedad lineal hacia el origen (> 0): mantiene juntos los nodos sueltos.
    pub gravedad: f64,
    /// Constante de la atracción de cada nodo hacia el centro de su proyecto (>= 0). Con 0 se
    /// desactiva.
    pub cohesion: f64,
    /// Apertura del árbol de Barnes-Hut (> 0): una celda se toma como un solo cuerpo cuando su
    /// lado entre la distancia es menor que este valor. Más alta, más rápida y menos exacta.
    pub apertura: f64,
    /// Desplazamiento máximo de un nodo en el primer paso en frío, como fracción del radio del
    /// mapa (> 0). Decrece linealmente hasta el último paso.
    pub temperatura_frio: f64,
    /// Lo mismo para los nodos que ya tenían posición en una colocación en tibio (> 0): mucho
    /// menor, para que el mapa conocido apenas se mueva. Los nodos nuevos usan la de frío.
    pub temperatura_tibio: f64,
    /// Constante del muelle que, en tibio, ata cada nodo que ya estaba a su posición previa
    /// (>= 0; con 0 se desactiva). Las formas de mover el mapa que casi no cambian su energía
    /// (grupos enteros que se deslizan) quedan quietas; los ajustes locales de verdad, los de
    /// alrededor de lo que cambió, vencen al muelle.
    pub anclaje: f64,
    /// Fracción del paso anterior que se suma al siguiente (en `[0, 1)`; con 0 no hay inercia).
    /// Acelera la convergencia de los modos lentos del mapa, los de grupos enteros que se
    /// recolocan poco a poco: con el corpus real, sin inercia, 300 pasos dejaban el frío lejos del
    /// equilibrio y cada tibio sin cambios seguía moviendo el mapa.
    pub inercia: f64,
    /// Semilado del cubo del que salen las posiciones de partida (> 0).
    pub radio_inicial: f64,
}

/// Valores medidos en 3D (grafo sintético de 2.300 nodos y 31.000 pares, compilado para publicar):
/// - `apertura` 1,4: el árbol octal abre más celdas que el cuaternario y con 1,0 el frío rondaba
///   1 s (el tope del criterio 10); con 1,4 baja a unos 650 ms sin peor estabilidad ni separación.
/// - `cohesion` 0,08: en volumen los proyectos se separan mejor que con el 0,05 del plano (cociente
///   «distancia al centro del proyecto / distancia entre centros» 0,20 frente a 0,23) y la deriva
///   de veinte tibios seguidos se queda en menos de la mitad.
/// - `inercia` 0,85: con la dimensión de más el frío de 500 pasos acaba algo más lejos del
///   equilibrio y cada tibio lo seguía relajando casi en línea recta (deriva a las veinte, 1,9
///   veces la de a las diez con el perfil del corpus); con 0,85 el frío llega más cerca y la deriva
///   se frena (1,6 veces) sin coste de tiempo.
impl Default for Ajustes {
    fn default() -> Self {
        Ajustes {
            pasos_frio: 500,
            pasos_tibio: 40,
            repulsion: 1.0,
            gravedad: 0.05,
            cohesion: 0.08,
            apertura: 1.4,
            temperatura_frio: 0.1,
            temperatura_tibio: 0.005,
            anclaje: 0.2,
            inercia: 0.85,
            radio_inicial: 100.0,
        }
    }
}

/// Un ajuste fuera de su rango (no finito, negativo o cero donde no vale, o pasos por encima de
/// [`TOPE_PASOS`]). `nombre` es el del campo de [`Ajustes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AjusteInvalido {
    /// Campo de [`Ajustes`] culpable.
    pub nombre: &'static str,
}

impl fmt::Display for AjusteInvalido {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "el ajuste de colocación «{}» está fuera de rango",
            self.nombre
        )
    }
}

impl std::error::Error for AjusteInvalido {}

impl Ajustes {
    /// Comprueba que cada valor está en su rango.
    fn validar(&self) -> Result<(), AjusteInvalido> {
        let positivos = [
            ("repulsion", self.repulsion),
            ("gravedad", self.gravedad),
            ("apertura", self.apertura),
            ("temperatura_frio", self.temperatura_frio),
            ("temperatura_tibio", self.temperatura_tibio),
            ("radio_inicial", self.radio_inicial),
        ];
        for (nombre, valor) in positivos {
            if !(valor.is_finite() && valor > 0.0) {
                return Err(AjusteInvalido { nombre });
            }
        }
        for (nombre, valor) in [("cohesion", self.cohesion), ("anclaje", self.anclaje)] {
            if !(valor.is_finite() && valor >= 0.0) {
                return Err(AjusteInvalido { nombre });
            }
        }
        if !(0.0..1.0).contains(&self.inercia) {
            return Err(AjusteInvalido { nombre: "inercia" });
        }
        for (nombre, pasos) in [
            ("pasos_frio", self.pasos_frio),
            ("pasos_tibio", self.pasos_tibio),
        ] {
            if pasos > TOPE_PASOS {
                return Err(AjusteInvalido { nombre });
            }
        }
        Ok(())
    }
}

/// Contadores visibles de una colocación: lo que se corrigió o descartó por el camino.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Contadores {
    /// Veces que un nodo volvió a su posición de partida porque la suya dejó de ser finita.
    pub reiniciados: usize,
    /// Posiciones previas descartadas por no ser finitas o pasar de [`TOPE_COORDENADA`] (solo en
    /// tibio). Las de ids que ya no existen no cuentan: son lo normal tras borrar un Spark.
    pub previas_descartadas: usize,
    /// Nodos sin posición previa válida que entraron como nuevos (solo en tibio).
    pub nuevos: usize,
}

/// Resultado de una colocación.
#[derive(Debug, Clone, PartialEq)]
pub struct Colocacion {
    /// Una posición por nodo, en el orden de [`GrafoAcotado::nodos`]. Todas finitas.
    pub posiciones: Vec<Punto>,
    /// Caja que contiene todas las posiciones: `[minX, minY, minZ, maxX, maxY, maxZ]` (ceros sin
    /// nodos).
    pub caja: [f64; 6],
    /// Lo que se corrigió o descartó.
    pub contadores: Contadores,
}

/// Coloca el grafo desde cero: cada nodo parte de su posición sembrada por id y se relaja durante
/// [`Ajustes::pasos_frio`] pasos.
///
/// # Errors
/// [`AjusteInvalido`] si algún ajuste está fuera de rango.
pub fn colocar_en_frio(
    grafo: &GrafoAcotado,
    ajustes: &Ajustes,
) -> Result<Colocacion, AjusteInvalido> {
    ajustes.validar()?;
    let partida = arranque::en_frio(grafo, ajustes);
    Ok(fuerzas::relajar(
        grafo,
        partida,
        ajustes,
        ajustes.pasos_frio,
    ))
}

/// Coloca el grafo partiendo del mapa guardado: los nodos con posición previa salen de ella y
/// apenas se mueven; uno nuevo entra en el centro ponderado de sus vecinos ya colocados (con un
/// pequeño desvío sembrado por su id), o en el centro de su proyecto, o en su posición de partida.
/// Luego todo se relaja durante [`Ajustes::pasos_tibio`] pasos.
///
/// `previas` puede traer ids que ya no existen (se ignoran) y faltarle los nuevos. Si un id se
/// repite, vale la primera aparición.
///
/// # Errors
/// [`AjusteInvalido`] si algún ajuste está fuera de rango.
pub fn colocar_en_tibio(
    grafo: &GrafoAcotado,
    previas: &[PosicionPrevia],
    ajustes: &Ajustes,
) -> Result<Colocacion, AjusteInvalido> {
    ajustes.validar()?;
    let partida = arranque::en_tibio(grafo, previas, ajustes);
    Ok(fuerzas::relajar(
        grafo,
        partida,
        ajustes,
        ajustes.pasos_tibio,
    ))
}
