//! Ejecutor: máquina de vuelta atrás con pila explícita y presupuesto de pasos.
//!
//! Por qué vuelta atrás y no autómata: JavaScript decide con ella qué coincidencia
//! devuelve (alternancia por la izquierda, codicioso/perezoso, capturas que se reinician)
//! y el resultado debe ser idéntico al de Node, no "equivalente".
//!
//! Por qué pila explícita: un `Vec<Marca>` crece en el montón; la recursión del lenguaje
//! reventaría la pila del hilo con un texto de cien mil caracteres. La única recursión
//! que queda es la de las anticipaciones/retrocesos anidados, acotada por la profundidad
//! del PATRÓN, no del texto.
//!
//! Por qué presupuesto de pasos: `(a+)+$` sobre cuarenta `a` y una `b` es exponencial
//! también en Node (que simplemente se cuelga). Aquí cada búsqueda trae un tope y al
//! agotarlo devuelve [`ErrorRegex::LimitePasos`]: un hook jamás debe quedar colgado por
//! un texto adverso.
//!
//! Puerta pública (interna al módulo `regex`): [`Plan`], [`buscar`].

use super::arbol::Primeros;
use super::clases::{es_caracter_de_palabra, es_terminador_de_linea};
use super::compilador::{Instr, Programa};
use super::plegado::canonicalizar;
use crate::error::ErrorRegex;

/// Ranura de captura sin valor (el grupo no participó).
pub const SIN_VALOR: usize = usize::MAX;

/// Atajos de búsqueda derivados del patrón (no cambian el resultado, solo evitan intentos).
#[derive(Debug, Clone)]
pub struct Plan {
    /// Texto con el que debe empezar toda coincidencia (vacío = sin atajo).
    pub prefijo: String,
    /// Caracteres que pueden iniciar una coincidencia (`None` = puede casar vacío).
    pub primeros: Option<Primeros>,
    /// `^` sin `m` al principio: solo la posición 0 puede iniciar una coincidencia.
    pub ancla_inicio: bool,
}

/// Entradas máximas de la pila de retroceso. El presupuesto de pasos acota el TIEMPO, no la
/// memoria: cada paso `Dividir`/`Guardar` apila una [`Marca`] (24 bytes), así que 20 millones de
/// pasos sobre un texto largo (`.*` sobre un transcript) llegaban a ~480 MB antes de cortar. Con
/// 4 Mi entradas (~96 MB) cabe de sobra cualquier patrón real y el corte sale por el mismo error
/// que el presupuesto agotado.
const LIMITE_PILA: usize = 1 << 22;

/// Entrada de la pila de retroceso.
#[derive(Debug, Clone, Copy)]
enum Marca {
    /// Alternativa pendiente: volver a `pc` con la posición `pos`.
    Rama { pc: usize, pos: usize },
    /// Restaurar una ranura de captura a su valor anterior.
    Ranura { indice: usize, valor: usize },
    /// Restaurar un registro de vuelta vacía.
    Registro { indice: usize, valor: usize },
}

/// Estado mutable de una búsqueda; se reutiliza entre posiciones de inicio.
struct Estado {
    ranuras: Vec<usize>,
    registros: Vec<usize>,
    pila: Vec<Marca>,
    pasos: u64,
    limite: u64,
}

impl Estado {
    /// Deshace (aplicando las restauraciones) todo lo apilado por encima de `base`.
    fn deshacer_hasta(&mut self, base: usize) {
        while self.pila.len() > base {
            match self.pila.pop() {
                Some(Marca::Ranura { indice, valor }) => self.ranuras[indice] = valor,
                Some(Marca::Registro { indice, valor }) => self.registros[indice] = valor,
                _ => {}
            }
        }
    }

    /// Descarta las alternativas pendientes por encima de `base` pero CONSERVA las
    /// restauraciones: una anticipación positiva es atómica (no se vuelve a ella), pero si
    /// luego se retrocede más allá, las capturas que fijó deben deshacerse.
    fn compactar_desde(&mut self, base: usize) {
        let mut escribir = base;
        for leer in base..self.pila.len() {
            let m = self.pila[leer];
            if !matches!(m, Marca::Rama { .. }) {
                self.pila[escribir] = m;
                escribir += 1;
            }
        }
        self.pila.truncate(escribir);
    }

    /// Siguiente alternativa viva por encima de `base`, restaurando capturas por el camino.
    fn retroceder(&mut self, base: usize) -> Option<(usize, usize)> {
        while self.pila.len() > base {
            match self.pila.pop() {
                Some(Marca::Rama { pc, pos }) => return Some((pc, pos)),
                Some(Marca::Ranura { indice, valor }) => self.ranuras[indice] = valor,
                Some(Marca::Registro { indice, valor }) => self.registros[indice] = valor,
                None => break,
            }
        }
        None
    }
}

fn caracter_en(texto: &str, pos: usize) -> Option<char> {
    texto.get(pos..).and_then(|s| s.chars().next())
}

fn caracter_antes(texto: &str, pos: usize) -> Option<char> {
    texto.get(..pos).and_then(|s| s.chars().next_back())
}

/// Retrocede `n` caracteres desde `pos`; `None` si no hay tantos.
fn retroceder_caracteres(texto: &str, pos: usize, n: usize) -> Option<usize> {
    let mut p = pos;
    for _ in 0..n {
        p -= caracter_antes(texto, p)?.len_utf8();
    }
    Some(p)
}

/// Ejecuta el programa desde `pc`/`pos` hasta un `Acierto`/`FinMirada` (devuelve la
/// posición final) o hasta agotar las alternativas por encima de `base` (`None`).
///
/// `objetivo`: para el cuerpo de un retroceso, la posición exacta en que debe terminar.
fn correr(
    prog: &Programa,
    texto: &str,
    est: &mut Estado,
    mut pc: usize,
    mut pos: usize,
    base: usize,
    objetivo: Option<usize>,
) -> Result<Option<usize>, ErrorRegex> {
    loop {
        est.pasos += 1;
        if est.pasos > est.limite || est.pila.len() > LIMITE_PILA {
            return Err(ErrorRegex::LimitePasos { limite: est.limite });
        }
        let casa = match &prog.instrucciones[pc] {
            Instr::Caracter(c) => match caracter_en(texto, pos) {
                Some(x) if x == *c => {
                    pos += x.len_utf8();
                    pc += 1;
                    true
                }
                _ => false,
            },
            Instr::CaracterI(c) => match caracter_en(texto, pos) {
                Some(x) if canonicalizar(x) == *c => {
                    pos += x.len_utf8();
                    pc += 1;
                    true
                }
                _ => false,
            },
            Instr::Cualquiera => match caracter_en(texto, pos) {
                Some(x) if !es_terminador_de_linea(x) => {
                    pos += x.len_utf8();
                    pc += 1;
                    true
                }
                _ => false,
            },
            Instr::Clase(i) => match caracter_en(texto, pos) {
                Some(x) if prog.clases[*i].coincide(x) => {
                    pos += x.len_utf8();
                    pc += 1;
                    true
                }
                _ => false,
            },
            Instr::Dividir(preferido, alterno) => {
                est.pila.push(Marca::Rama { pc: *alterno, pos });
                pc = *preferido;
                true
            }
            Instr::Salto(a) => {
                pc = *a;
                true
            }
            Instr::Guardar(r) => {
                est.pila.push(Marca::Ranura {
                    indice: *r,
                    valor: est.ranuras[*r],
                });
                est.ranuras[*r] = pos;
                pc += 1;
                true
            }
            Instr::Limpiar(desde, hasta) => {
                for r in *desde..*hasta {
                    if est.ranuras[r] != SIN_VALOR {
                        est.pila.push(Marca::Ranura {
                            indice: r,
                            valor: est.ranuras[r],
                        });
                        est.ranuras[r] = SIN_VALOR;
                    }
                }
                pc += 1;
                true
            }
            Instr::Inicio => {
                pc += 1;
                pos == 0
            }
            Instr::Fin => {
                pc += 1;
                pos == texto.len()
            }
            Instr::InicioLinea => {
                pc += 1;
                pos == 0 || caracter_antes(texto, pos).is_some_and(es_terminador_de_linea)
            }
            Instr::FinLinea => {
                pc += 1;
                pos == texto.len() || caracter_en(texto, pos).is_some_and(es_terminador_de_linea)
            }
            Instr::Limite | Instr::NoLimite => {
                let antes = caracter_antes(texto, pos).is_some_and(es_caracter_de_palabra);
                let despues = caracter_en(texto, pos).is_some_and(es_caracter_de_palabra);
                let es_limite = antes != despues;
                let esperado = matches!(prog.instrucciones[pc], Instr::Limite);
                pc += 1;
                es_limite == esperado
            }
            Instr::MarcaVacio(r) => {
                est.pila.push(Marca::Registro {
                    indice: *r,
                    valor: est.registros[*r],
                });
                est.registros[*r] = pos;
                pc += 1;
                true
            }
            Instr::ComprobarVacio(r) => {
                pc += 1;
                est.registros[*r] != pos
            }
            Instr::Anticipacion {
                positiva,
                siguiente,
            } => {
                let base_interna = est.pila.len();
                let dentro = correr(prog, texto, est, pc + 1, pos, base_interna, None)?;
                let acierta = mirada(est, base_interna, dentro.is_some(), *positiva);
                pc = *siguiente;
                acierta
            }
            Instr::Retroceso {
                positiva,
                siguiente,
                minimo,
                maximo,
            } => {
                let base_interna = est.pila.len();
                let mut encontrado = false;
                // Solo se prueban los inicios a una distancia posible del cuerpo. Sin
                // capturas dentro, que el cuerpo case [j, pos) no depende de la dirección
                // en que JavaScript lo recorre, así que basta intentarlo hacia delante.
                if let Some(mut j) = retroceder_caracteres(texto, pos, *minimo) {
                    let mut distancia = *minimo;
                    loop {
                        if correr(prog, texto, est, pc + 1, j, base_interna, Some(pos))?.is_some() {
                            encontrado = true;
                            break;
                        }
                        if maximo.is_some_and(|m| distancia >= m) {
                            break;
                        }
                        match caracter_antes(texto, j) {
                            Some(x) => {
                                j -= x.len_utf8();
                                distancia += 1;
                            }
                            None => break,
                        }
                    }
                }
                let acierta = mirada(est, base_interna, encontrado, *positiva);
                pc = *siguiente;
                acierta
            }
            Instr::FinMirada => match objetivo {
                Some(t) if pos != t => false,
                _ => return Ok(Some(pos)),
            },
            Instr::Acierto => return Ok(Some(pos)),
        };
        if !casa {
            match est.retroceder(base) {
                Some((p, q)) => {
                    pc = p;
                    pos = q;
                }
                None => return Ok(None),
            }
        }
    }
}

/// Cierra una anticipación/retroceso: decide si la instrucción casa y deja la pila coherente.
///
/// - Positiva y el cuerpo casó: atómica, se descartan sus alternativas y se conservan las
///   restauraciones de capturas.
/// - Negativa y el cuerpo casó: la instrucción FALLA y las capturas del cuerpo se deshacen
///   (en una negativa nunca quedan capturas visibles).
/// - El cuerpo no casó: ya volvió a `base` por sí solo; casa solo la negativa.
fn mirada(est: &mut Estado, base: usize, cuerpo_caso: bool, positiva: bool) -> bool {
    match (cuerpo_caso, positiva) {
        (true, true) => {
            est.compactar_desde(base);
            true
        }
        (true, false) => {
            est.deshacer_hasta(base);
            false
        }
        (false, positiva) => !positiva,
    }
}

/// Resultado de una búsqueda: las ranuras de la coincidencia (si la hay) y los pasos gastados.
pub struct Resultado {
    /// Ranuras de captura (`SIN_VALOR` = el grupo no participó). La 0 y la 1 son la coincidencia entera.
    pub ranuras: Option<Vec<usize>>,
    /// Pasos consumidos del presupuesto.
    pub pasos: u64,
}

/// Busca la primera coincidencia que empiece en `desde` o después.
///
/// `desde` debe ser un límite de carácter (lo comprueba el llamador). El contexto previo
/// (para `\b`, `^` con `m` y retrocesos) es el texto entero, igual que `lastIndex` en JS.
pub fn buscar(
    prog: &Programa,
    plan: &Plan,
    texto: &str,
    desde: usize,
    limite: u64,
) -> Result<Resultado, ErrorRegex> {
    let mut est = Estado {
        ranuras: vec![SIN_VALOR; prog.num_ranuras],
        registros: vec![0; prog.num_registros],
        pila: Vec::new(),
        pasos: 0,
        limite,
    };
    let mut inicio = desde;
    let ninguna = |est: &Estado| Resultado {
        ranuras: None,
        pasos: est.pasos,
    };
    loop {
        if plan.ancla_inicio {
            if inicio != 0 {
                return Ok(ninguna(&est));
            }
        } else if !plan.prefijo.is_empty() {
            // Salto con búsqueda de texto: ninguna posición anterior puede iniciar el patrón.
            match texto
                .get(inicio..)
                .and_then(|s| s.find(plan.prefijo.as_str()))
            {
                Some(desplazamiento) => inicio += desplazamiento,
                None => return Ok(ninguna(&est)),
            }
        } else if let Some(primeros) = &plan.primeros {
            loop {
                match caracter_en(texto, inicio) {
                    Some(c) if primeros.admite(c) => break,
                    Some(c) => inicio += c.len_utf8(),
                    None => return Ok(ninguna(&est)),
                }
            }
        }
        est.ranuras[0] = inicio;
        if let Some(fin) = correr(prog, texto, &mut est, 0, inicio, 0, None)? {
            est.ranuras[1] = fin;
            return Ok(Resultado {
                pasos: est.pasos,
                ranuras: Some(est.ranuras),
            });
        }
        // Tras un fallo la pila quedó vacía y todas las capturas restauradas.
        match caracter_en(texto, inicio) {
            Some(c) => inicio += c.len_utf8(),
            None => return Ok(ninguna(&est)),
        }
    }
}
