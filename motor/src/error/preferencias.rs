//! Errores del conjunto de preferencias (`almacen::preferencias`, Engram 5.1.0): lectura del
//! conjunto, plan (JSON y validación), simulación, aplicación, historial y restauración.
//!
//! Va en su propio fichero y no junto a [`super::MotivoCapas`] porque es una familia entera (un
//! plan puede fallar de muchas formas y cada una dice qué operación y por qué) y `almacen.rs` ya
//! roza el tamaño en que un fichero deja de leerse de una vez.
//!
//! Convención: `operacion` es la POSICIÓN de la operación en el plan contando desde 1 (como la ve
//! quien escribió el plan); los textos que vienen de fuera llegan ya recortados por su dueño.
//!
//! Puerta pública: [`MotivoPreferencias`] y [`CapaSinRepasar`].

use std::fmt;

use super::MotivoCapas;

/// Una capa que falta por leer, entera o en parte, en modo repaso.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapaSinRepasar {
    /// Nombre visible (`base` incluida).
    pub capa: String,
    /// Partes que faltan; vacío si no se ha leído nada de la capa.
    pub partes: Vec<usize>,
}

impl fmt::Display for CapaSinRepasar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "«{}»", self.capa)?;
        if self.partes.is_empty() {
            return Ok(());
        }
        let numeros: Vec<String> = self.partes.iter().map(ToString::to_string).collect();
        let nombre = if numeros.len() == 1 {
            "parte"
        } else {
            "partes"
        };
        write!(f, " ({nombre} {})", numeros.join(", "))
    }
}

/// Por qué falla una operación del conjunto de preferencias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotivoPreferencias {
    /// El plan no es una lista JSON.
    PlanNoEsLista,
    /// El plan no trae ninguna operación.
    PlanVacio,
    /// El plan pasa del máximo de operaciones.
    DemasiadasOperaciones {
        /// Tope.
        maximo: usize,
        /// Cuántas trae.
        recibidas: usize,
    },
    /// Una operación no es un objeto JSON.
    OperacionNoEsObjeto {
        /// Posición en el plan (desde 1).
        operacion: usize,
    },
    /// El discriminante `op` nombra una operación que no existe.
    OperacionDesconocida {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Lo que traía `op` (recortado).
        op: String,
    },
    /// Un campo que esa operación no admite.
    CampoDesconocido {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Nombre del campo (recortado).
        campo: String,
    },
    /// Falta un campo obligatorio.
    FaltaCampo {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Nombre del campo.
        campo: String,
    },
    /// Un campo trae un tipo JSON que no es el suyo.
    TipoEquivocado {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Nombre del campo.
        campo: String,
        /// Qué se esperaba.
        esperado: &'static str,
    },
    /// Un texto no cumple su cota (vacío tras recortar espacios o demasiado largo).
    TextoInvalido {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Nombre del campo.
        campo: String,
        /// Qué regla incumple.
        detalle: String,
    },
    /// El resumen de una revisión no cumple su cota (vacío tras recortar o demasiado largo).
    ResumenInvalido {
        /// Qué regla incumple.
        detalle: String,
    },
    /// Un nombre, «cuándo» o patrón de capa inválido, o una regla del registro incumplida en ese
    /// punto del plan (la capa no existe, ya existe...).
    Capa {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Qué dijo el registro de capas.
        motivo: MotivoCapas,
    },
    /// El id no es de ninguna preferencia del conjunto.
    NoEsPreferencia {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Id pedido.
        id: i64,
    },
    /// El mismo id aparece en dos operaciones de contenido (o dos veces en la misma).
    IdRepetido {
        /// Posición en el plan (desde 1) donde reaparece.
        operacion: usize,
        /// Id repetido.
        id: i64,
        /// Posición donde apareció primero.
        primera: usize,
    },
    /// `fundir` sin al menos dos ids distintos.
    FundirExigeDos {
        /// Posición en el plan (desde 1).
        operacion: usize,
    },
    /// `partir` sin al menos dos destinos.
    PartirExigeDos {
        /// Posición en el plan (desde 1).
        operacion: usize,
    },
    /// La operación no cambia nada (`retocar` sin cambios, `mover` a la misma capa).
    SinCambios {
        /// Posición en el plan (desde 1).
        operacion: usize,
    },
    /// Dos `ordenar` sobre la misma capa.
    OrdenarRepetido {
        /// Posición en el plan (desde 1) del segundo.
        operacion: usize,
        /// Capa (`base` incluida).
        capa: String,
    },
    /// Los ids de `ordenar` no son una permutación exacta de las entradas que quedan en la capa.
    OrdenarNoEsPermutacion {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Capa (`base` incluida).
        capa: String,
        /// Qué sobra o qué falta.
        detalle: String,
    },
    /// `retirar_capa` sobre una capa que aún tiene entradas en ese punto del plan.
    CapaNoVacia {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Capa.
        capa: String,
        /// Entradas que quedan en ella.
        entradas: usize,
    },
    /// `restaurar` acompañada de otras operaciones.
    RestaurarNoVaSola {
        /// Posición en el plan (desde 1) de `restaurar`.
        operacion: usize,
    },
    /// La revisión pedida no existe en el historial.
    RevisionNoExiste {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Revisión pedida.
        revision: i64,
    },
    /// Un número de revisión fuera de rango (negativo o no entero).
    RevisionInvalida {
        /// Valor recibido, como texto.
        valor: String,
    },
    /// Dos entradas del conjunto resultante tendrían el mismo texto exacto.
    Duplicado {
        /// Posición en el plan (desde 1) de la operación que produce el duplicado.
        operacion: usize,
        /// Las dos entradas (`#12`, `nueva 1`...).
        entradas: (String, String),
    },
    /// Una capa queda por encima del tope y el plan la ha hecho crecer.
    TopeDeCapa {
        /// Posición en el plan (desde 1) de la última operación que la hizo crecer.
        operacion: usize,
        /// Capa (`base` incluida).
        capa: String,
        /// Medida resultante.
        medida: usize,
        /// Tope.
        tope: usize,
    },
    /// El plan no cambiaría nada del conjunto (restaurar la vigente, por ejemplo).
    SinEfecto,
    /// El texto resultante coincide con el de otra memoria del corpus que no es una preferencia
    /// (`content_hash` es único en toda la tabla).
    ColisionConMemoria {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Id de la memoria con ese texto.
        id: i64,
    },
    /// Restaurar reinsertaría una entrada con un id que hoy ocupa otra memoria.
    IdOcupado {
        /// Posición en el plan (desde 1).
        operacion: usize,
        /// Id ocupado.
        id: i64,
    },
    /// El plan se preparó sobre una revisión que ya no es la vigente: hay que volver a leer.
    RevisionAntigua {
        /// Revisión sobre la que se preparó.
        esperada: i64,
        /// Revisión vigente.
        vigente: i64,
    },
    /// Una fila de preferencia de la base no se puede interpretar (capa inválida o fuera del
    /// registro).
    FilaCorrupta {
        /// Id de la fila.
        id: i64,
        /// Qué falla.
        detalle: String,
    },
    /// Una revisión guardada (origen, instantánea o cuentas) no se puede interpretar.
    RevisionCorrupta {
        /// Revisión.
        revision: i64,
        /// Qué falla.
        detalle: String,
    },
    /// Fallo del MOTOR, nunca del plan: lo aplicado no coincide con lo simulado o una entrada
    /// desaparecería sin cuenta. Se deshace todo.
    Incoherencia {
        /// Qué no cuadra.
        detalle: String,
    },
    /// Proponer un plan sin haber leído en modo repaso todas las capas en la revisión vigente.
    CapasSinRepasar {
        /// Revisión vigente sobre la que había que repasar.
        revision: i64,
        /// Capas que faltan (`base` incluida), en el orden del conjunto.
        faltan: Vec<CapaSinRepasar>,
    },
    /// El token de confirmación no corresponde a ninguna propuesta viva: nunca existió, ya se
    /// confirmó o otra propuesta de la misma sesión la sustituyó.
    PropuestaNoExiste,
    /// La propuesta existe pero pasó su vigencia.
    PropuestaCaducada {
        /// Horas de vigencia de una propuesta.
        horas: i64,
    },
    /// La propuesta guardada no se puede interpretar (plan o resumen ilegibles).
    PropuestaCorrupta {
        /// Qué falla.
        detalle: String,
    },
    /// El «antes y después» del plan no cabe entero bajo el tope de una respuesta: el usuario no
    /// podría leerlo completo antes de confirmar, así que no se acepta.
    PropuestaDemasiadoGrande {
        /// Caracteres del texto que había que enseñar.
        medida: usize,
        /// Tope.
        tope: usize,
    },
}

impl fmt::Display for MotivoPreferencias {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MotivoPreferencias::PlanNoEsLista => write!(f, "el plan debe ser una lista de operaciones"),
            MotivoPreferencias::PlanVacio => write!(f, "el plan no trae ninguna operación"),
            MotivoPreferencias::DemasiadasOperaciones { maximo, recibidas } => write!(
                f,
                "un plan admite como mucho {maximo} operaciones y trae {recibidas}"
            ),
            MotivoPreferencias::OperacionNoEsObjeto { operacion } => {
                write!(f, "operación {operacion}: debe ser un objeto JSON")
            }
            MotivoPreferencias::OperacionDesconocida { operacion, op } => {
                write!(f, "operación {operacion}: «{op}» no es una operación conocida")
            }
            MotivoPreferencias::CampoDesconocido { operacion, campo } => {
                write!(f, "operación {operacion}: el campo «{campo}» no se admite")
            }
            MotivoPreferencias::FaltaCampo { operacion, campo } => {
                write!(f, "operación {operacion}: falta el campo «{campo}»")
            }
            MotivoPreferencias::TipoEquivocado {
                operacion,
                campo,
                esperado,
            } => write!(
                f,
                "operación {operacion}: el campo «{campo}» debe ser {esperado}"
            ),
            MotivoPreferencias::TextoInvalido {
                operacion,
                campo,
                detalle,
            } => write!(f, "operación {operacion}: «{campo}» {detalle}"),
            MotivoPreferencias::ResumenInvalido { detalle } => {
                write!(f, "el resumen de la revisión {detalle}")
            }
            MotivoPreferencias::Capa { operacion, motivo } => {
                write!(f, "operación {operacion}: {motivo}")
            }
            MotivoPreferencias::NoEsPreferencia { operacion, id } => write!(
                f,
                "operación {operacion}: #{id} no es ninguna preferencia del conjunto"
            ),
            MotivoPreferencias::IdRepetido {
                operacion,
                id,
                primera,
            } => write!(
                f,
                "operación {operacion}: #{id} ya se usa en la operación {primera} (cada \
                 preferencia va en una sola operación de contenido)"
            ),
            MotivoPreferencias::FundirExigeDos { operacion } => write!(
                f,
                "operación {operacion}: fundir exige al menos dos preferencias distintas"
            ),
            MotivoPreferencias::PartirExigeDos { operacion } => {
                write!(f, "operación {operacion}: partir exige al menos dos destinos")
            }
            MotivoPreferencias::SinCambios { operacion } => {
                write!(f, "operación {operacion}: no cambia nada")
            }
            MotivoPreferencias::OrdenarRepetido { operacion, capa } => write!(
                f,
                "operación {operacion}: la capa «{capa}» ya se ordena en otra operación"
            ),
            MotivoPreferencias::OrdenarNoEsPermutacion {
                operacion,
                capa,
                detalle,
            } => write!(
                f,
                "operación {operacion}: los ids no son exactamente las entradas que quedan en la \
                 capa «{capa}»: {detalle}"
            ),
            MotivoPreferencias::CapaNoVacia {
                operacion,
                capa,
                entradas,
            } => write!(
                f,
                "operación {operacion}: la capa «{capa}» no se puede retirar, quedan {entradas} \
                 entradas en ella"
            ),
            MotivoPreferencias::RestaurarNoVaSola { operacion } => write!(
                f,
                "operación {operacion}: restaurar va sola en el plan, sin otras operaciones"
            ),
            MotivoPreferencias::RevisionNoExiste {
                operacion,
                revision,
            } => write!(
                f,
                "operación {operacion}: la revisión {revision} no existe"
            ),
            MotivoPreferencias::RevisionInvalida { valor } => write!(
                f,
                "«{valor}» no es un número de revisión (entero no negativo)"
            ),
            MotivoPreferencias::Duplicado {
                operacion,
                entradas: (a, b),
            } => write!(
                f,
                "operación {operacion}: {a} y {b} quedarían con el mismo texto exacto"
            ),
            MotivoPreferencias::TopeDeCapa {
                operacion,
                capa,
                medida,
                tope,
            } => write!(
                f,
                "operación {operacion}: la capa «{capa}» quedaría con {medida} caracteres y el \
                 tope es {tope}"
            ),
            MotivoPreferencias::SinEfecto => {
                write!(f, "el plan no cambiaría nada del conjunto de preferencias")
            }
            MotivoPreferencias::ColisionConMemoria { operacion, id } => write!(
                f,
                "operación {operacion}: el texto coincide con el de la memoria #{id}, que no es una \
                 preferencia"
            ),
            MotivoPreferencias::IdOcupado { operacion, id } => write!(
                f,
                "operación {operacion}: el id #{id} lo ocupa hoy otra memoria"
            ),
            MotivoPreferencias::RevisionAntigua { esperada, vigente } => write!(
                f,
                "el plan se preparó sobre la revisión {esperada} y la vigente es la {vigente}: \
                 vuelve a leer las preferencias"
            ),
            MotivoPreferencias::FilaCorrupta { id, detalle } => {
                write!(f, "la preferencia #{id} guardada es ilegible: {detalle}")
            }
            MotivoPreferencias::RevisionCorrupta { revision, detalle } => write!(
                f,
                "la revisión {revision} de las preferencias guardada es ilegible: {detalle}"
            ),
            MotivoPreferencias::Incoherencia { detalle } => write!(
                f,
                "fallo interno del motor al aplicar el plan (no se ha cambiado nada): {detalle}"
            ),
            MotivoPreferencias::CapasSinRepasar { revision, faltan } => {
                let lista = faltan
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let a_medias = if faltan.iter().any(|c| !c.partes.is_empty()) {
                    " (una parte concreta, añadiendo parte: <número>)"
                } else {
                    ""
                };
                write!(
                    f,
                    "antes de proponer hay que repasar TODAS las capas en la revisión vigente \
                     ({revision}); faltan por leer en modo repaso: {lista}. Léelas con \
                     get_preferences(capa: \"<nombre>\", repaso: true){a_medias} y vuelve a proponer"
                )
            }
            MotivoPreferencias::PropuestaNoExiste => write!(
                f,
                "no hay ninguna propuesta viva con ese token (no existe, ya se confirmó o otra \
                 propuesta de esta sesión la sustituyó): vuelve a proponer el plan"
            ),
            MotivoPreferencias::PropuestaCaducada { horas } => write!(
                f,
                "la propuesta caducó (vigencia de {horas} h): vuelve a proponer el plan"
            ),
            MotivoPreferencias::PropuestaCorrupta { detalle } => {
                write!(f, "la propuesta guardada es ilegible: {detalle}")
            }
            MotivoPreferencias::PropuestaDemasiadoGrande { medida, tope } => write!(
                f,
                "el «antes y después» de este plan mide {medida} caracteres y no cabe entero en una \
                 respuesta (tope {tope}): el usuario no podría leerlo completo antes de confirmar. \
                 Divídelo en varios planes más pequeños"
            ),
        }
    }
}
