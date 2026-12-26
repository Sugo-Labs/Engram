//! Candidatos por palabras para el reranker. El reranker solo ordena lo que le llega: si el
//! parecido de significado no trae la memoria buena, no puede recuperarla. Aquí se AÑADEN al tramo
//! que va a leer las mejores por palabras (BM25) que no estaban.
//!
//! Se añaden, no se funden: ninguna del significado sale del tramo antes de que el reranker la lea,
//! y no hay pesos ni escalas que casar. Van ENTRE el tramo y la cola, porque el reranker lee un
//! prefijo de la lista.
//!
//! El sitio de una añadida solo lo justifica la nota del reranker. Por eso se retira la que no llega
//! a [`NOTA_MINIMA_DE_ANADIDA`] o no la recibe (reranker apagado, caído o sin presupuesto), y la
//! respuesta nunca es más larga que sin ellas: las que no pasaron el umbral de similitud entran
//! compitiendo, no de más. Sin primario no se añade nada, para que «no hay recuerdos» siga siendo una
//! respuesta posible.
//!
//! Puerta pública: [`PorPalabras`], [`ConsultaPorPalabras`] y [`NOTA_MINIMA_DE_ANADIDA`].

use super::blanqueo::producto_escalar;
use super::cadenas::cadena_si_participa;
use super::pool::{FACTOR_CON_FILTROS, POOL_MINIMO};
use super::respuesta::FilaRecall;
use crate::almacen::recuperacion::{filas_que_pasan, rango_lexico, FiltrosRecall};
use crate::almacen::{Espacio, IdMemoria, Lectura};
use crate::error::ErrorAlmacen;
use crate::reranker::ajustes::Ajustes;
use crate::reranker::reordenar::{tamano_tramo, Candidato};
use std::collections::HashSet;
use std::num::NonZeroUsize;

/// Nota del reranker desde la que una añadida se queda: la que la da por más pertinente que no. En las
/// preguntas figuradas todas las notas son bajas y una palabra suelta en común adelantaría a la buena.
pub const NOTA_MINIMA_DE_ANADIDA: f64 = 0.5;

/// La consulta de un recall, tal como la necesita el canal de palabras.
#[derive(Debug, Clone, Copy)]
pub struct ConsultaPorPalabras<'a> {
    /// Texto de la consulta.
    pub texto: &'a str,
    /// Su vector, para dar a las añadidas la misma similitud que llevan las demás.
    pub vector: &'a [f32],
    /// Filtros duros de la llamada: rigen igual para las añadidas.
    pub filtros: FiltrosRecall<'a>,
}

/// Lo que se añadió a un primario y lo que hace falta para deshacerlo tras el reranker.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PorPalabras {
    anadidas: HashSet<IdMemoria>,
    tramo: usize,
    /// Filas que se habrían servido sin las añadidas.
    servibles: usize,
}

impl PorPalabras {
    /// Añade a `primario`, detrás del tramo que lee el reranker, las `ajustes.palabras` mejores por
    /// palabras que pasan los filtros y no estaban.
    ///
    /// # Errors
    ///
    /// El error del almacén al leer.
    pub fn anadir(
        l: &Lectura<'_>,
        consulta: &ConsultaPorPalabras<'_>,
        primario: &mut Vec<FilaRecall>,
        ajustes: &Ajustes,
    ) -> Result<PorPalabras, ErrorAlmacen> {
        let tramo = tamano_tramo(primario.len(), ajustes);
        let mut hecho = PorPalabras {
            anadidas: HashSet::new(),
            tramo,
            servibles: primario.len(),
        };
        if ajustes.palabras == 0 || primario.is_empty() {
            return Ok(hecho);
        }
        let presentes: HashSet<IdMemoria> = primario.iter().map(|f| f.memoria.id).collect();
        // Los filtros caen después de buscar, como en el KNN: se piden de más.
        let pedidas = presentes
            .len()
            .saturating_add(ajustes.palabras)
            .saturating_mul(FACTOR_CON_FILTROS)
            .max(POOL_MINIMO);
        let rango = rango_lexico(l, consulta.texto, pedidas)?;
        let mut filas = filas_que_pasan(l, &rango, &consulta.filtros)?;
        let mut nuevas = Vec::new();
        for (i, id) in rango.iter().enumerate() {
            if nuevas.len() >= ajustes.palabras {
                break;
            }
            if presentes.contains(id) {
                continue;
            }
            let Some(memoria) = filas.remove(id) else {
                continue;
            };
            let similitud = l
                .vector(Espacio::Trigger, *id)
                .map(|v| producto_escalar(consulta.vector, &v));
            nuevas.push(FilaRecall {
                cadena: cadena_si_participa(l, &memoria)?,
                memoria,
                distancia: similitud.map(|s| 1.0 - s),
                similitud,
                sim_leccion: None,
                recencia: None,
                rrf: None,
                rango_lexico: NonZeroUsize::new(i + 1),
                puntuacion: None,
                reforzado: false,
                // El mismo canal que las demás del primario: compiten con ellas.
                alcance: primario.first().and_then(|f| f.alcance),
                puente: None,
                en_top_k_primario: None,
            });
        }
        hecho.anadidas = nuevas.iter().map(|f| f.memoria.id).collect();
        primario.splice(tramo..tramo, nuevas);
        Ok(hecho)
    }

    /// Los ajustes del reranker con el tramo ampliado a las añadidas.
    pub fn ajustes(&self, a: &Ajustes) -> Ajustes {
        if self.anadidas.is_empty() {
            return *a;
        }
        Ajustes {
            pool: self.tramo + self.anadidas.len(),
            ..*a
        }
    }

    /// Lo que se sirve tras el reranker: sin las añadidas que no alcanzan la nota mínima y sin pasar
    /// de las filas que habría sin ellas.
    pub fn recortar(&self, mut lista: Vec<Candidato<FilaRecall>>) -> Vec<Candidato<FilaRecall>> {
        if !self.anadidas.is_empty() {
            lista.retain(|c| {
                c.rerank_score.is_some_and(|n| n >= NOTA_MINIMA_DE_ANADIDA)
                    || !self.anadidas.contains(&c.elemento.memoria.id)
            });
            lista.truncate(self.servibles);
        }
        lista
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::ciclo::superseder;
    use crate::almacen::memorias::{alta, NuevaMemoria};
    use crate::almacen::pruebas_comunes::{almacen_vacio, vector_de_semilla, Carpeta};
    use crate::almacen::{Almacen, PERFIL_POR_DEFECTO};
    use crate::config::Config;
    use crate::recall::{recuperar, EntornoRecall, OpcionesRecall, VectorFijo};

    /// Semilla del vector de la consulta.
    const SEMILLA: i64 = 1;
    const TEXTO: &str = "error en facturas.php";

    /// Base donde las que llevan `true` nombran el fichero de la consulta pero quedan lejos de ella
    /// por significado; las demás, al revés.
    fn base(carpeta: &Carpeta, nombran: &[bool]) -> Almacen {
        let mut a = almacen_vacio(carpeta);
        for (i, nombra) in (1i64..).zip(nombran) {
            let nueva = NuevaMemoria {
                trigger: format!("memoria {i}"),
                lesson: if *nombra {
                    "revisa facturas.php"
                } else {
                    "nada"
                }
                .to_owned(),
                topic: Some(if i % 2 == 0 { "par" } else { "impar" }.to_owned()),
                vector: vector_de_semilla(
                    if *nombra { SEMILLA + i } else { SEMILLA },
                    PERFIL_POR_DEFECTO.dimension,
                ),
                ..NuevaMemoria::default()
            };
            a.escribir(|t| alta(t, &nueva)).unwrap();
        }
        a
    }

    /// El primario de `n` filas, con lo que se le añade.
    fn con_anadidas(
        a: &mut Almacen,
        n: usize,
        ajustes: &Ajustes,
        opciones: OpcionesRecall,
    ) -> (Vec<FilaRecall>, PorPalabras) {
        let vector = vector_de_semilla(SEMILLA, PERFIL_POR_DEFECTO.dimension);
        let opciones = OpcionesRecall {
            top_k: NonZeroUsize::new(n),
            umbral: Some(-1.0),
            ..opciones
        };
        let entorno =
            EntornoRecall::nuevo(Config::desde_pares(Vec::<(String, String)>::new()), None);
        let mut filas = recuperar(a, &VectorFijo(&vector), TEXTO, &opciones, &entorno, 0)
            .unwrap()
            .filas;
        assert_eq!(filas.len(), n);
        let consulta = ConsultaPorPalabras {
            texto: TEXTO,
            vector: &vector,
            filtros: opciones.filtros(),
        };
        let hecho = a
            .leer(|l| PorPalabras::anadir(l, &consulta, &mut filas, ajustes))
            .unwrap();
        (filas, hecho)
    }

    fn ajustes(pool: usize, palabras: usize) -> Ajustes {
        Ajustes {
            pool,
            palabras,
            ..Ajustes::default()
        }
    }

    fn nombra(f: &FilaRecall) -> bool {
        f.memoria.lesson.contains("facturas.php")
    }

    #[test]
    fn van_tras_el_tramo_y_no_repiten_ni_pisan_ninguna() {
        let carpeta = Carpeta::nueva();
        let mut a = base(
            &carpeta,
            &[false, false, false, false, true, true, true, true],
        );
        let (sin, nada) = con_anadidas(&mut a, 3, &ajustes(2, 0), OpcionesRecall::default());
        assert_eq!(nada.anadidas.len(), 0);
        let (con, hecho) = con_anadidas(&mut a, 3, &ajustes(2, 2), OpcionesRecall::default());
        assert_eq!(hecho.anadidas.len(), 2);
        assert_eq!(hecho.ajustes(&ajustes(2, 2)).pool, 4);
        assert_eq!((&con[..2], &con[4..]), (&sin[..2], &sin[2..]));
        assert!(con[2..4].iter().all(nombra));
        assert!(con[2..4].iter().all(|f| f.similitud.is_some()));
        let ids: HashSet<_> = con.iter().map(|f| f.memoria.id).collect();
        assert_eq!(ids.len(), con.len());
    }

    #[test]
    fn respetan_los_filtros_de_la_llamada() {
        let carpeta = Carpeta::nueva();
        let mut a = base(
            &carpeta,
            &[false, false, false, true, true, true, true, true],
        );
        let ids: Vec<IdMemoria> = {
            let (filas, _) = con_anadidas(&mut a, 8, &ajustes(30, 0), OpcionesRecall::default());
            let mut ids: Vec<_> = filas.iter().map(|f| f.memoria.id).collect();
            ids.sort_unstable();
            ids
        };
        let id = |i: usize| ids[i].valor() as f64;
        a.escribir(|t| superseder(t, id(3), id(7), None, "manual"))
            .unwrap();
        let pares = OpcionesRecall {
            topic: Some("par".to_owned()),
            ..OpcionesRecall::default()
        };
        let (filas, hecho) = con_anadidas(&mut a, 1, &ajustes(1, 5), pares);
        // Pares que nombran el fichero: 4 (sustituida), 6 y 8, y una puede ser ya la del primario.
        assert!(!hecho.anadidas.is_empty());
        for f in &filas[1..] {
            assert_eq!(f.memoria.topic.as_deref(), Some("par"));
            assert_ne!(f.memoria.id, ids[3]);
        }
    }

    #[test]
    fn sin_primario_no_se_anade_nada() {
        let carpeta = Carpeta::nueva();
        let mut a = base(&carpeta, &[true, true]);
        let vector = vector_de_semilla(SEMILLA, PERFIL_POR_DEFECTO.dimension);
        let consulta = ConsultaPorPalabras {
            texto: TEXTO,
            vector: &vector,
            filtros: FiltrosRecall::default(),
        };
        let mut filas = Vec::new();
        let hecho = a
            .leer(|l| PorPalabras::anadir(l, &consulta, &mut filas, &ajustes(30, 5)))
            .unwrap();
        assert!(filas.is_empty() && hecho.anadidas.is_empty());
    }

    /// Las notas que da el reranker a la lista (`None`, no la leyó) y lo que queda servido.
    fn servido(notas: &[Option<f64>]) -> Vec<bool> {
        let carpeta = Carpeta::nueva();
        let mut a = base(&carpeta, &[false, false, true, true, true]);
        let (filas, hecho) = con_anadidas(&mut a, 2, &ajustes(2, 3), OpcionesRecall::default());
        assert_eq!(filas.len(), notas.len());
        let lista = filas
            .into_iter()
            .zip(notas)
            .map(|(elemento, n)| Candidato {
                elemento,
                rerank_score: *n,
            })
            .collect();
        hecho
            .recortar(lista)
            .iter()
            .map(|c| hecho.anadidas.contains(&c.elemento.memoria.id))
            .collect()
    }

    #[test]
    fn solo_se_queda_la_que_convence_al_reranker_y_la_respuesta_no_crece() {
        let n = Some;
        assert_eq!(
            servido(&[n(0.9), n(0.1), n(0.49), n(0.2), None]),
            [false, false]
        );
        assert_eq!(servido(&[None; 5]), [false, false]);
        // La lista ya llega ordenada por nota: con una que convence, la peor del significado sale.
        let carpeta = Carpeta::nueva();
        let mut a = base(&carpeta, &[false, false, true]);
        let (mut filas, hecho) = con_anadidas(&mut a, 2, &ajustes(2, 1), OpcionesRecall::default());
        filas.rotate_right(1);
        let ids: Vec<_> = filas.iter().map(|f| f.memoria.id).collect();
        let lista = filas
            .into_iter()
            .zip([0.5, 0.3, 0.1])
            .map(|(elemento, n)| Candidato {
                elemento,
                rerank_score: Some(n),
            })
            .collect();
        let quedan: Vec<_> = hecho
            .recortar(lista)
            .iter()
            .map(|c| c.elemento.memoria.id)
            .collect();
        assert_eq!(quedan, ids[..2]);
    }
}
