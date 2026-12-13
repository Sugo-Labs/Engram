//! Compilación del árbol a un programa lineal para el ejecutor de vuelta atrás.
//!
//! Decisiones que conviene conocer:
//! - Los cuantificadores acotados se EXPANDEN (`a{2,4}` = `a a (a (a)?)?`) en lugar de
//!   llevar contadores: el estado de un contador compartido tendría que deshacerse al
//!   retroceder y no se ganaría nada con contadores máximos de 8. El tamaño del programa
//!   se acota ([`LIMITE_INSTRUCCIONES`]).
//! - Cada vuelta de un cuantificador reinicia las capturas de su cuerpo ([`Instr::Limpiar`]):
//!   es la regla de JavaScript (`/(a|(b))+/` sobre `ba` deja el grupo 2 sin valor).
//! - Una vuelta OPCIONAL que no consume nada se rechaza ([`Instr::ComprobarVacio`]): la
//!   regla de JavaScript contra bucles infinitos. Las vueltas obligatorias (las `min`
//!   primeras) sí pueden ser vacías. Si el cuerpo no puede casar vacío se omite la
//!   comprobación, que solo costaría tiempo.
//!
//! Puerta pública (interna al módulo `regex`): [`Instr`], [`Programa`], [`compilar`].

use super::arbol::{longitud, rango_grupos, Nodo};
use super::clases::Clase;
use super::plegado::{canonicalizar, equivalentes};
use super::sintaxis::Banderas;
use crate::error::ErrorRegex;

/// Tope de instrucciones de un programa. Con contadores de hasta 8 los patrones reales
/// compilan a menos de 400; el tope solo frena un `(a{1000}){1000}` hostil.
pub const LIMITE_INSTRUCCIONES: usize = 200_000;

/// Instrucción del ejecutor.
#[derive(Debug, Clone)]
pub enum Instr {
    /// Carácter exacto.
    Caracter(char),
    /// Carácter con pliegue `i`: se compara su forma canónica (guardada aquí ya calculada).
    CaracterI(char),
    /// `.`.
    Cualquiera,
    /// Pertenencia a la clase de índice dado.
    Clase(usize),
    /// Bifurcación: sigue por el primero y deja el segundo como alternativa pendiente.
    Dividir(usize, usize),
    /// Salto incondicional.
    Salto(usize),
    /// Guarda la posición en la ranura de captura.
    Guardar(usize),
    /// Borra las ranuras `[desde, hasta)` (capturas del cuerpo de una vuelta).
    Limpiar(usize, usize),
    /// `^` sin `m`.
    Inicio,
    /// `$` sin `m`.
    Fin,
    /// `^` con `m`.
    InicioLinea,
    /// `$` con `m`.
    FinLinea,
    /// `\b`.
    Limite,
    /// `\B`.
    NoLimite,
    /// Anota en el registro la posición de inicio de una vuelta.
    MarcaVacio(usize),
    /// Falla si la vuelta no avanzó respecto al registro.
    ComprobarVacio(usize),
    /// `(?=` / `(?!`: el cuerpo ocupa hasta la `FinMirada` y la ejecución sigue en `siguiente`.
    Anticipacion { positiva: bool, siguiente: usize },
    /// `(?<=` / `(?<!`: igual, con la longitud (en caracteres) que puede tener el cuerpo.
    Retroceso {
        positiva: bool,
        siguiente: usize,
        minimo: usize,
        maximo: Option<usize>,
    },
    /// Fin del cuerpo de una anticipación o retroceso.
    FinMirada,
    /// Coincidencia completa.
    Acierto,
}

/// Programa compilado.
#[derive(Debug, Clone)]
pub struct Programa {
    /// Instrucciones; la ejecución empieza en 0.
    pub instrucciones: Vec<Instr>,
    /// Clases referenciadas por [`Instr::Clase`].
    pub clases: Vec<Clase>,
    /// Ranuras de captura: dos por grupo, contando el 0.
    pub num_ranuras: usize,
    /// Registros de las comprobaciones de vuelta vacía.
    pub num_registros: usize,
}

struct Compilador {
    codigo: Vec<Instr>,
    clases: Vec<Clase>,
    registros: usize,
    banderas: Banderas,
}

/// Compila el árbol. `num_grupos` no cuenta el grupo 0.
pub fn compilar(
    nodo: &Nodo,
    num_grupos: usize,
    banderas: Banderas,
) -> Result<Programa, ErrorRegex> {
    let mut c = Compilador {
        codigo: Vec::new(),
        clases: Vec::new(),
        registros: 0,
        banderas,
    };
    c.emitir_nodo(nodo)?;
    c.emitir(Instr::Acierto)?;
    Ok(Programa {
        instrucciones: c.codigo,
        clases: c.clases,
        num_ranuras: 2 * (num_grupos + 1),
        num_registros: c.registros,
    })
}

impl Compilador {
    fn emitir(&mut self, i: Instr) -> Result<usize, ErrorRegex> {
        if self.codigo.len() >= LIMITE_INSTRUCCIONES {
            return Err(ErrorRegex::NoSoportado {
                posicion: 0,
                detalle: format!(
                    "el patrón se expande a más de {LIMITE_INSTRUCCIONES} instrucciones"
                ),
            });
        }
        self.codigo.push(i);
        Ok(self.codigo.len() - 1)
    }

    fn pc(&self) -> usize {
        self.codigo.len()
    }

    /// Un carácter sin variantes de caja se compara exacto aunque haya `i`: es más rápido.
    fn emitir_caracter(&mut self, c: char) -> Result<(), ErrorRegex> {
        let i = if self.banderas.ignorar_mayusculas && equivalentes(c).len() > 1 {
            Instr::CaracterI(canonicalizar(c))
        } else {
            Instr::Caracter(c)
        };
        self.emitir(i).map(|_| ())
    }

    fn emitir_nodo(&mut self, nodo: &Nodo) -> Result<(), ErrorRegex> {
        match nodo {
            Nodo::Vacio => {}
            Nodo::Caracter(c) => self.emitir_caracter(*c)?,
            Nodo::Cualquiera => {
                self.emitir(Instr::Cualquiera)?;
            }
            Nodo::Clase(clase) => {
                self.clases.push(clase.clone());
                let indice = self.clases.len() - 1;
                self.emitir(Instr::Clase(indice))?;
            }
            Nodo::Inicio => {
                let i = if self.banderas.multilinea {
                    Instr::InicioLinea
                } else {
                    Instr::Inicio
                };
                self.emitir(i)?;
            }
            Nodo::Fin => {
                let i = if self.banderas.multilinea {
                    Instr::FinLinea
                } else {
                    Instr::Fin
                };
                self.emitir(i)?;
            }
            Nodo::Limite(es_b) => {
                self.emitir(if *es_b {
                    Instr::Limite
                } else {
                    Instr::NoLimite
                })?;
            }
            Nodo::Secuencia(items) => {
                for n in items {
                    self.emitir_nodo(n)?;
                }
            }
            Nodo::Alternativa(ramas) => self.emitir_alternativa(ramas)?,
            Nodo::Captura { indice, nodo } => {
                self.emitir(Instr::Guardar(2 * indice))?;
                self.emitir_nodo(nodo)?;
                self.emitir(Instr::Guardar(2 * indice + 1))?;
            }
            Nodo::Repeticion {
                nodo,
                min,
                max,
                codicioso,
            } => self.emitir_repeticion(nodo, *min, *max, *codicioso)?,
            Nodo::Anticipacion { nodo, positiva } => {
                let inicio = self.emitir(Instr::Anticipacion {
                    positiva: *positiva,
                    siguiente: 0,
                })?;
                self.emitir_nodo(nodo)?;
                self.emitir(Instr::FinMirada)?;
                let siguiente = self.pc();
                self.codigo[inicio] = Instr::Anticipacion {
                    positiva: *positiva,
                    siguiente,
                };
            }
            Nodo::Retroceso { nodo, positiva } => {
                let (minimo, maximo) = longitud(nodo);
                let inicio = self.emitir(Instr::Retroceso {
                    positiva: *positiva,
                    siguiente: 0,
                    minimo,
                    maximo,
                })?;
                self.emitir_nodo(nodo)?;
                self.emitir(Instr::FinMirada)?;
                let siguiente = self.pc();
                self.codigo[inicio] = Instr::Retroceso {
                    positiva: *positiva,
                    siguiente,
                    minimo,
                    maximo,
                };
            }
        }
        Ok(())
    }

    /// `a|b|c`: la primera rama que lleve a un acierto gana (no la más larga).
    fn emitir_alternativa(&mut self, ramas: &[Nodo]) -> Result<(), ErrorRegex> {
        let mut saltos = Vec::new();
        for (k, rama) in ramas.iter().enumerate() {
            if k + 1 < ramas.len() {
                let division = self.emitir(Instr::Dividir(0, 0))?;
                let inicio = self.pc();
                self.emitir_nodo(rama)?;
                saltos.push(self.emitir(Instr::Salto(0))?);
                let siguiente = self.pc();
                self.codigo[division] = Instr::Dividir(inicio, siguiente);
            } else {
                self.emitir_nodo(rama)?;
            }
        }
        let fin = self.pc();
        for s in saltos {
            self.codigo[s] = Instr::Salto(fin);
        }
        Ok(())
    }

    /// Una vuelta del cuerpo, con las capturas reiniciadas.
    fn emitir_vuelta(
        &mut self,
        nodo: &Nodo,
        grupos: Option<(usize, usize)>,
    ) -> Result<(), ErrorRegex> {
        if let Some((a, b)) = grupos {
            self.emitir(Instr::Limpiar(2 * a, 2 * b + 2))?;
        }
        self.emitir_nodo(nodo)
    }

    fn emitir_repeticion(
        &mut self,
        nodo: &Nodo,
        min: u32,
        max: Option<u32>,
        codicioso: bool,
    ) -> Result<(), ErrorRegex> {
        let grupos = rango_grupos(nodo);
        // Si el cuerpo siempre consume algo, una vuelta vacía es imposible.
        let puede_vacio = longitud(nodo).0 == 0;
        for _ in 0..min {
            let antes = self.codigo.len();
            self.emitir_vuelta(nodo, grupos)?;
            // Un cuerpo vacío no emite nada, así que `LIMITE_INSTRUCCIONES` no lo frena y
            // `(?:(?:){100000}){100000}` eran 10^10 vueltas en blanco (cuelgue al compilar). Si
            // una vuelta no emitió, las siguientes tampoco.
            if self.codigo.len() == antes {
                break;
            }
        }
        // Vuelta opcional: [MarcaVacio] cuerpo [ComprobarVacio].
        let vuelta_opcional = |c: &mut Compilador| -> Result<(), ErrorRegex> {
            let registro = if puede_vacio {
                c.registros += 1;
                let r = c.registros - 1;
                c.emitir(Instr::MarcaVacio(r))?;
                Some(r)
            } else {
                None
            };
            c.emitir_vuelta(nodo, grupos)?;
            if let Some(r) = registro {
                c.emitir(Instr::ComprobarVacio(r))?;
            }
            Ok(())
        };
        let dividir = |cuerpo: usize, fin: usize| {
            if codicioso {
                Instr::Dividir(cuerpo, fin)
            } else {
                Instr::Dividir(fin, cuerpo)
            }
        };
        match max {
            None => {
                let cabeza = self.pc();
                let division = self.emitir(Instr::Dividir(0, 0))?;
                let cuerpo = self.pc();
                vuelta_opcional(self)?;
                self.emitir(Instr::Salto(cabeza))?;
                let fin = self.pc();
                self.codigo[division] = dividir(cuerpo, fin);
            }
            Some(maximo) => {
                // `(x(x(x)?)?)?`: todas las bifurcaciones saltan al mismo final.
                let mut pendientes = Vec::new();
                for _ in min..maximo {
                    let division = self.emitir(Instr::Dividir(0, 0))?;
                    let cuerpo = self.pc();
                    vuelta_opcional(self)?;
                    pendientes.push((division, cuerpo));
                }
                let fin = self.pc();
                for (division, cuerpo) in pendientes {
                    self.codigo[division] = dividir(cuerpo, fin);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::regex::sintaxis::{analizar, Banderas};

    fn programa(p: &str) -> Programa {
        let b = Banderas::default();
        let a = analizar(p, b).unwrap();
        compilar(&a.nodo, a.num_grupos, b).unwrap()
    }

    #[test]
    fn un_contador_sobre_un_cuerpo_vacio_no_cuelga_la_compilacion() {
        let b = Banderas::default();
        let a = analizar("(?:(?:(?:){100000}){100000}){100000}", b).unwrap();
        assert!(compilar(&a.nodo, a.num_grupos, b).is_ok());
    }

    #[test]
    fn contador_se_expande() {
        // a{2,4}: 2 obligatorias + 2 opcionales (Dividir + a cada una) + Acierto.
        let p = programa("a{2,4}");
        assert_eq!(p.instrucciones.len(), 2 + 2 * 2 + 1);
    }

    #[test]
    fn expansion_desmedida_se_rechaza() {
        let b = Banderas::default();
        let a = analizar("(?:a{1000}){1000}", b).unwrap();
        assert!(matches!(
            compilar(&a.nodo, a.num_grupos, b),
            Err(ErrorRegex::NoSoportado { .. })
        ));
    }

    #[test]
    fn sin_registro_si_el_cuerpo_consume() {
        assert_eq!(programa("a*").num_registros, 0);
        assert_eq!(programa("(?:a*)*").num_registros, 1);
    }
}
