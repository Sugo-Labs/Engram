//! Simulación de un plan: función PURA (sin base de datos) que valida el plan contra un conjunto y
//! devuelve el conjunto resultante, las cuentas y las entradas tocadas con su «antes» y su
//! «después» completos. Es la ÚNICA implementación de las reglas del plan: la propuesta la usa para
//! enseñar el cambio y la aplicación la usa para validar y luego escribe exactamente lo que ella
//! dio por bueno (ver [`super::aplicacion`]).
//!
//! Recorre las operaciones en orden sobre un estado de trabajo, de modo que «la capa existe en ese
//! punto del plan» y «la capa queda vacía en ese punto» se miden donde toca. `ordenar` se aplica
//! al final, sea cual sea su posición. Después se comprueban las reglas del resultado: duplicados
//! exactos, tope por capa (solo si el plan la hizo crecer), que el plan cambie algo y que ninguna
//! entrada desaparezca sin cuenta.
//!
//! Las entradas nuevas llevan un [`IdEntrada::Provisional`]; las cuentas citan a esos
//! provisionales como destino y la aplicación los resuelve a sus ids reales.
//!
//! Puerta pública: [`simular`], [`Simulacion`] y [`Tocada`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use super::cuentas::{comprobar_cuentas, Cuenta, Destino};
use super::plan::{NuevaEntrada, Operacion, Plan};
use super::{
    comparar_entradas, error, incoherencia, medida_de_capa, nombre_visible, Conjunto, Entrada,
    FormaDeCapa, IdEntrada, Instantanea, Revision, TOPE_DE_CAPA,
};
use crate::almacen::capas::NombreDeCapa;
use crate::almacen::id::IdMemoria;
use crate::error::{ErrorAlmacen, MotivoCapas, MotivoPreferencias};

/// Una entrada que el plan crea, retoca, mueve, ordena o hace desaparecer: su estado antes y
/// después, con el texto entero y la capa (lo que la propuesta enseña al usuario).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tocada {
    /// Identificador (provisional si es nueva).
    pub id: IdEntrada,
    /// Cómo estaba; `None` si es nueva.
    pub antes: Option<Entrada<IdEntrada>>,
    /// Cómo queda; `None` si desaparece.
    pub despues: Option<Entrada<IdEntrada>>,
    /// Motivo de la operación que la tocó, si la operación lo lleva.
    pub motivo: Option<String>,
}

/// Resultado de simular un plan válido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Simulacion {
    /// Capas resultantes, por nombre.
    pub capas: Vec<FormaDeCapa>,
    /// Entradas resultantes, en orden canónico.
    pub entradas: Vec<Entrada<IdEntrada>>,
    /// Una por cada entrada que deja de existir.
    pub cuentas: Vec<Cuenta<IdEntrada>>,
    /// Las entradas que cambian, aparecen o desaparecen, por id.
    pub tocadas: Vec<Tocada>,
    /// Posición (desde 1) de la última operación que fijó el texto de cada entrada resultante:
    /// la que se cita si la base rechaza ese texto al aplicar.
    pub(super) autores: HashMap<IdEntrada, usize>,
}

impl Simulacion {
    /// Posición (desde 1) de la operación que dio su texto a la entrada `id`, si el plan lo tocó.
    pub fn autor(&self, id: &IdEntrada) -> Option<usize> {
        self.autores.get(id).copied()
    }
}

/// Simula `plan` sobre `conjunto` sin tocar nada.
///
/// `restaurable` es la instantánea de la revisión que pide un plan `restaurar` (la lee quien
/// llama: esta función no lee la base); para cualquier otro plan se ignora.
///
/// # Errors
///
/// Cualquier [`MotivoPreferencias`] de validación, con la posición de la operación que falla y por
/// qué; [`MotivoPreferencias::Incoherencia`] si el propio motor dejara una entrada sin cuenta.
pub fn simular(
    conjunto: &Conjunto,
    plan: &Plan,
    restaurable: Option<(Revision, &Instantanea)>,
) -> Result<Simulacion, ErrorAlmacen> {
    let mut estado = Estado::inicial(conjunto);
    if let [Operacion::Restaurar { revision }] = plan.operaciones() {
        estado.restaurar(*revision, restaurable)?;
    } else {
        for (i, op) in plan.operaciones().iter().enumerate() {
            estado.aplicar(i + 1, op)?;
        }
        estado.ordenar()?;
    }
    estado.cerrar(conjunto)
}

/// Estado de trabajo de la simulación.
struct Estado {
    capas: BTreeMap<NombreDeCapa, FormaDeCapa>,
    entradas: BTreeMap<IdEntrada, Entrada<IdEntrada>>,
    cuentas: Vec<Cuenta<IdEntrada>>,
    motivos: HashMap<IdEntrada, String>,
    autores: HashMap<IdEntrada, usize>,
    /// Última operación que metió o cambió algo en cada capa (`None` = base): la que se cita si
    /// la capa acaba por encima del tope.
    crecida: HashMap<Option<NombreDeCapa>, usize>,
    /// `ordenar` pendientes: se aplican al final.
    ordenes: Vec<(usize, Option<NombreDeCapa>, Vec<IdMemoria>)>,
    /// Número del próximo id provisional.
    siguiente: u32,
}

fn nombre(capa: Option<&NombreDeCapa>) -> String {
    nombre_visible(capa).to_owned()
}

impl Estado {
    fn inicial(c: &Conjunto) -> Estado {
        Estado {
            capas: c
                .capas
                .iter()
                .map(|capa| (capa.nombre.clone(), FormaDeCapa::from(capa)))
                .collect(),
            entradas: c
                .entradas
                .iter()
                .map(|e| {
                    (
                        IdEntrada::Real(e.id),
                        e.clone().con_id(IdEntrada::Real(e.id)),
                    )
                })
                .collect(),
            cuentas: Vec::new(),
            motivos: HashMap::new(),
            autores: HashMap::new(),
            crecida: HashMap::new(),
            ordenes: Vec::new(),
            siguiente: 1,
        }
    }

    fn exigir_capa(
        &self,
        operacion: usize,
        capa: Option<&NombreDeCapa>,
    ) -> Result<(), ErrorAlmacen> {
        match capa {
            Some(n) if !self.capas.contains_key(n) => Err(error(MotivoPreferencias::Capa {
                operacion,
                motivo: MotivoCapas::NoExiste {
                    nombre: n.como_texto().to_owned(),
                },
            })),
            _ => Ok(()),
        }
    }

    fn no_es_preferencia(operacion: usize, id: IdMemoria) -> ErrorAlmacen {
        error(MotivoPreferencias::NoEsPreferencia {
            operacion,
            id: id.valor(),
        })
    }

    /// Saca la entrada real `id` del estado y deja su cuenta.
    fn quitar(
        &mut self,
        operacion: usize,
        id: IdMemoria,
        destino: Destino<IdEntrada>,
        motivo: &str,
    ) -> Result<(), ErrorAlmacen> {
        let e = self
            .entradas
            .remove(&IdEntrada::Real(id))
            .ok_or_else(|| Estado::no_es_preferencia(operacion, id))?;
        self.cuentas.push(Cuenta::de(&e, id, destino, motivo));
        self.motivos.insert(IdEntrada::Real(id), motivo.to_owned());
        Ok(())
    }

    /// Anota que la operación `operacion` dio su texto a `id` y metió algo en `capa`.
    fn marcar(&mut self, operacion: usize, id: IdEntrada, capa: Option<NombreDeCapa>) {
        self.autores.insert(id, operacion);
        self.crecida.insert(capa, operacion);
    }

    /// Crea una entrada nueva con id provisional.
    fn crear(
        &mut self,
        operacion: usize,
        e: &NuevaEntrada,
        orden: Option<i64>,
        motivo: Option<&str>,
    ) -> Result<IdEntrada, ErrorAlmacen> {
        self.exigir_capa(operacion, e.capa.as_ref())?;
        let id = IdEntrada::Provisional(self.siguiente);
        // 200 operaciones con pocos destinos cada una no se acercan a `u32::MAX`; el `checked`
        // es la red por si el tope de operaciones cambiara.
        self.siguiente = self
            .siguiente
            .checked_add(1)
            .ok_or_else(|| incoherencia("se agotaron los ids provisionales"))?;
        self.entradas.insert(
            id,
            Entrada {
                id,
                capa: e.capa.clone(),
                orden,
                trigger: e.trigger.como_texto().to_owned(),
                lesson: e.lesson.como_texto().to_owned(),
            },
        );
        if let Some(m) = motivo {
            self.motivos.insert(id, m.to_owned());
        }
        self.marcar(operacion, id, e.capa.clone());
        Ok(id)
    }

    /// Una operación del plan (todas menos `restaurar`, que va sola).
    fn aplicar(&mut self, operacion: usize, op: &Operacion) -> Result<(), ErrorAlmacen> {
        match op {
            Operacion::Crear {
                capa,
                trigger,
                lesson,
                orden,
            } => {
                let nueva = NuevaEntrada {
                    capa: capa.clone(),
                    trigger: trigger.clone(),
                    lesson: lesson.clone(),
                };
                self.crear(operacion, &nueva, *orden, None)?;
            }
            Operacion::Retocar {
                id,
                trigger,
                lesson,
                motivo,
            } => {
                let clave = IdEntrada::Real(*id);
                let e = self
                    .entradas
                    .get_mut(&clave)
                    .ok_or_else(|| Estado::no_es_preferencia(operacion, *id))?;
                let nuevo_t = trigger
                    .as_ref()
                    .map_or(e.trigger.as_str(), |t| t.como_texto());
                let nueva_l = lesson
                    .as_ref()
                    .map_or(e.lesson.as_str(), |l| l.como_texto());
                if nuevo_t == e.trigger && nueva_l == e.lesson {
                    return Err(error(MotivoPreferencias::SinCambios { operacion }));
                }
                let (nuevo_t, nueva_l) = (nuevo_t.to_owned(), nueva_l.to_owned());
                e.trigger = nuevo_t;
                e.lesson = nueva_l;
                let capa = e.capa.clone();
                self.motivos.insert(clave, motivo.como_texto().to_owned());
                self.marcar(operacion, clave, capa);
            }
            Operacion::Mover { id, capa } => {
                self.exigir_capa(operacion, capa.as_ref())?;
                let e = self
                    .entradas
                    .get_mut(&IdEntrada::Real(*id))
                    .ok_or_else(|| Estado::no_es_preferencia(operacion, *id))?;
                if e.capa == *capa {
                    return Err(error(MotivoPreferencias::SinCambios { operacion }));
                }
                // Su orden era relativo a la capa de origen: en la de destino va al final.
                e.capa = capa.clone();
                e.orden = None;
                self.crecida.insert(capa.clone(), operacion);
            }
            Operacion::Fundir { ids, en, motivo } => {
                let nueva = self.crear(operacion, en, None, Some(motivo.como_texto()))?;
                for id in ids {
                    self.quitar(
                        operacion,
                        *id,
                        Destino::Fundida { en: nueva },
                        motivo.como_texto(),
                    )?;
                }
            }
            Operacion::Partir { id, en, motivo } => {
                let nuevas = en
                    .iter()
                    .map(|e| self.crear(operacion, e, None, Some(motivo.como_texto())))
                    .collect::<Result<Vec<_>, _>>()?;
                self.quitar(
                    operacion,
                    *id,
                    Destino::Partida { en: nuevas },
                    motivo.como_texto(),
                )?;
            }
            Operacion::Retirar { id, motivo } => {
                self.quitar(operacion, *id, Destino::Retirada, motivo.como_texto())?;
            }
            Operacion::Ordenar { capa, ids } => {
                self.exigir_capa(operacion, capa.as_ref())?;
                if self.ordenes.iter().any(|(_, c, _)| c == capa) {
                    return Err(error(MotivoPreferencias::OrdenarRepetido {
                        operacion,
                        capa: nombre(capa.as_ref()),
                    }));
                }
                self.ordenes.push((operacion, capa.clone(), ids.clone()));
            }
            Operacion::CrearCapa {
                nombre: n,
                cuando,
                ficheros,
            } => {
                if self.capas.contains_key(n) {
                    return Err(error(MotivoPreferencias::Capa {
                        operacion,
                        motivo: MotivoCapas::Existe {
                            nombre: n.como_texto().to_owned(),
                        },
                    }));
                }
                self.capas.insert(
                    n.clone(),
                    FormaDeCapa {
                        nombre: n.clone(),
                        cuando: cuando.clone(),
                        ficheros: ficheros.clone(),
                    },
                );
            }
            Operacion::RetocarCapa {
                nombre: n,
                cuando,
                ficheros,
            } => {
                self.exigir_capa(operacion, Some(n))?;
                if let Some(forma) = self.capas.get_mut(n) {
                    if let Some(c) = cuando {
                        forma.cuando = c.clone();
                    }
                    if let Some(f) = ficheros {
                        forma.ficheros = f.clone();
                    }
                }
            }
            Operacion::RetirarCapa { nombre: n } => {
                self.exigir_capa(operacion, Some(n))?;
                let quedan = self
                    .entradas
                    .values()
                    .filter(|e| e.capa.as_ref() == Some(n))
                    .count();
                if quedan > 0 {
                    return Err(error(MotivoPreferencias::CapaNoVacia {
                        operacion,
                        capa: n.como_texto().to_owned(),
                        entradas: quedan,
                    }));
                }
                self.capas.remove(n);
            }
            // `Plan::nuevo` garantiza que `restaurar` va sola, y entonces no se llega aquí.
            Operacion::Restaurar { .. } => {
                return Err(error(MotivoPreferencias::RestaurarNoVaSola { operacion }))
            }
        }
        Ok(())
    }

    /// Los `ordenar` pendientes: cada uno, permutación exacta de las entradas YA EXISTENTES que
    /// quedan en su capa; fija su orden 1..n.
    fn ordenar(&mut self) -> Result<(), ErrorAlmacen> {
        for (operacion, capa, ids) in std::mem::take(&mut self.ordenes) {
            self.exigir_capa(operacion, capa.as_ref())?;
            let no_permutacion = |detalle: String| {
                error(MotivoPreferencias::OrdenarNoEsPermutacion {
                    operacion,
                    capa: nombre(capa.as_ref()),
                    detalle,
                })
            };
            let existentes: BTreeSet<IdMemoria> = self
                .entradas
                .values()
                .filter(|e| e.capa == capa)
                .filter_map(|e| match e.id {
                    IdEntrada::Real(id) => Some(id),
                    IdEntrada::Provisional(_) => None,
                })
                .collect();
            let mut pedidos = BTreeSet::new();
            for id in &ids {
                if !pedidos.insert(*id) {
                    return Err(no_permutacion(format!("#{id} aparece dos veces")));
                }
            }
            let lista = |ids: Vec<&IdMemoria>| {
                ids.iter()
                    .map(|id| format!("#{id}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let faltan: Vec<_> = existentes.difference(&pedidos).collect();
            let sobran: Vec<_> = pedidos.difference(&existentes).collect();
            if !faltan.is_empty() || !sobran.is_empty() {
                let mut partes = Vec::new();
                if !faltan.is_empty() {
                    partes.push(format!("faltan {}", lista(faltan)));
                }
                if !sobran.is_empty() {
                    partes.push(format!("sobran {}", lista(sobran)));
                }
                return Err(no_permutacion(partes.join("; ")));
            }
            for (posicion, id) in (1i64..).zip(&ids) {
                if let Some(e) = self.entradas.get_mut(&IdEntrada::Real(*id)) {
                    e.orden = Some(posicion);
                }
            }
        }
        Ok(())
    }

    /// `restaurar`: el estado pasa a ser la instantánea de `revision`; lo que hoy existe y en ella
    /// no, consta como retirado por restauración.
    fn restaurar(
        &mut self,
        revision: Revision,
        restaurable: Option<(Revision, &Instantanea)>,
    ) -> Result<(), ErrorAlmacen> {
        const OPERACION: usize = 1;
        let Some((_, inst)) = restaurable.filter(|(r, _)| *r == revision) else {
            return Err(error(MotivoPreferencias::RevisionNoExiste {
                operacion: OPERACION,
                revision: revision.valor(),
            }));
        };
        let motivo = format!("restauración a la revisión {revision}");
        let previas = std::mem::take(&mut self.entradas);
        self.capas = inst
            .capas()
            .iter()
            .map(|c| (c.nombre.clone(), c.clone()))
            .collect();
        for e in inst.entradas() {
            let id = IdEntrada::Real(e.id);
            self.entradas.insert(id, e.clone().con_id(id));
            self.marcar(OPERACION, id, e.capa.clone());
        }
        for (id, e) in &previas {
            if let IdEntrada::Real(real) = id {
                if !self.entradas.contains_key(id) {
                    self.cuentas.push(Cuenta::de(
                        e,
                        *real,
                        Destino::RetiradaPorRestauracion { revision },
                        &motivo,
                    ));
                    self.motivos.insert(*id, motivo.clone());
                }
            }
        }
        Ok(())
    }

    /// Reglas del resultado y composición de la [`Simulacion`].
    fn cerrar(self, conjunto: &Conjunto) -> Result<Simulacion, ErrorAlmacen> {
        let mut entradas: Vec<Entrada<IdEntrada>> = self.entradas.values().cloned().collect();
        entradas.sort_by(comparar_entradas);
        let autor = |id: &IdEntrada| self.autores.get(id).copied().unwrap_or(1);

        // Duplicados exactos (la base tampoco los admitiría: `content_hash` es único).
        let mut textos: HashMap<(&str, &str), &IdEntrada> = HashMap::new();
        for e in &entradas {
            if let Some(otra) = textos.insert((&e.trigger, &e.lesson), &e.id) {
                return Err(error(MotivoPreferencias::Duplicado {
                    operacion: autor(&e.id).max(autor(otra)),
                    entradas: (otra.to_string(), e.id.to_string()),
                }));
            }
        }

        // Tope: solo si la capa queda por encima Y el plan la hizo crecer (quien ya está pasado
        // tiene que poder arreglarlo sin crecer).
        let capas_resultantes = std::iter::once(None).chain(self.capas.keys().cloned().map(Some));
        for capa in capas_resultantes {
            let medida = medida_de_capa(&entradas, capa.as_ref());
            if medida > TOPE_DE_CAPA && medida > medida_de_capa(&conjunto.entradas, capa.as_ref()) {
                return Err(error(MotivoPreferencias::TopeDeCapa {
                    operacion: self.crecida.get(&capa).copied().unwrap_or(1),
                    capa: nombre(capa.as_ref()),
                    medida,
                    tope: TOPE_DE_CAPA,
                }));
            }
        }

        let capas: Vec<FormaDeCapa> = self.capas.values().cloned().collect();
        let antes: BTreeMap<IdEntrada, Entrada<IdEntrada>> = conjunto
            .entradas
            .iter()
            .map(|e| {
                (
                    IdEntrada::Real(e.id),
                    e.clone().con_id(IdEntrada::Real(e.id)),
                )
            })
            .collect();
        let capas_antes: Vec<FormaDeCapa> = conjunto.capas.iter().map(FormaDeCapa::from).collect();
        if capas == capas_antes && self.entradas == antes {
            return Err(error(MotivoPreferencias::SinEfecto));
        }

        comprobar_cuentas(&conjunto.entradas, &entradas, &self.cuentas).map_err(incoherencia)?;

        let ids: BTreeSet<&IdEntrada> = antes.keys().chain(self.entradas.keys()).collect();
        let tocadas = ids
            .into_iter()
            .filter_map(|id| {
                let a = antes.get(id);
                let d = self.entradas.get(id);
                (a != d).then(|| Tocada {
                    id: *id,
                    antes: a.cloned(),
                    despues: d.cloned(),
                    motivo: self.motivos.get(id).cloned(),
                })
            })
            .collect();

        Ok(Simulacion {
            capas,
            entradas,
            cuentas: self.cuentas,
            tocadas,
            autores: self.autores,
        })
    }
}
