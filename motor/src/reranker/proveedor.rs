//! El reranker visto desde el recall: carga perezosa del modelo y degradación suave
//! (porte de `warmupReranker`, `disposeReranker`, `rerankResults` y `rerankOrPassthrough`
//! de `src/reranker.js`).
//!
//! Regla de oro heredada de Node: el recall JAMÁS se rompe por el reranker. Si falta el
//! modelo, falla la carga, una pareja no cabe en el contexto o las puntuaciones no son
//! válidas, el recall sigue con el orden denso y deja constancia en el resultado.
//!
//! La descarga del modelo ausente NO está aquí (la hace `crate::modelos`: demonio y `engram
//! preparar`): un
//! modelo que falta es simplemente un fallo de carga y se degrada.
//!
//! Política G-1 (el reranker en el procesador): el proveedor guarda la medida del coste para
//! todo el proceso y solo se puntúan los primeros documentos que caben en el presupuesto de
//! [`Ajustes::presupuesto_cpu`]; si no caben los mínimos, el recall ordena por similitud y el
//! aviso lo dice, por el mismo camino que cualquier otra degradación.

use super::ajustes::Ajustes;
use super::reordenar::{orden_rerank, permutar, tamano_tramo, texto_documento, Candidato};
use super::{admitir, CalibracionProcesador, Opciones, Reranker};
use crate::error::ErrorReranker;
use crate::inferencia::carga_unica::{AvisoDeCarga, CargaUnica, ESPERA_DE_CARGA};
use crate::inferencia::dispositivo::{
    pide_sondeo, CosteProcesador, EstadoDispositivo, Plataforma, PresupuestoProcesador,
    DOCUMENTOS_MINIMOS_PROCESADOR,
};
use crate::inferencia::gpu::averiada;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Quien sabe puntuar documentos frente a una consulta. Existe para poder probar la
/// degradación y la reordenación sin cargar el modelo (la suite inyecta uno falso, como
/// Node inyecta `rerankFn`).
pub trait Puntuador {
    /// Puntuación de relevancia en [0, 1] de cada documento, en su orden.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si no se puede puntuar (pareja que no cabe en el contexto, fallo del
    /// cálculo o del dispositivo).
    fn puntuar(&self, consulta: &str, documentos: &[&str]) -> Result<Vec<f32>, ErrorReranker>;

    /// Puntuaciones de los primeros documentos que caben en `presupuesto` cuando se calcula en
    /// el procesador (G-1): un PREFIJO de `documentos`. Por defecto, todos: solo puede aplicar
    /// el presupuesto quien guarda la medida del coste ([`ProveedorReranker`]); un
    /// [`Reranker`] suelto y los puntuadores de prueba no la tienen.
    ///
    /// # Errors
    ///
    /// Los de [`puntuar`](Self::puntuar).
    fn puntuar_tramo(
        &self,
        consulta: &str,
        documentos: &[&str],
        _presupuesto: PresupuestoProcesador,
    ) -> Result<Vec<f32>, ErrorReranker> {
        self.puntuar(consulta, documentos)
    }
}

impl Puntuador for Reranker {
    fn puntuar(&self, consulta: &str, documentos: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
        Reranker::puntuar(self, consulta, documentos)
    }
}

/// Frontera sin modelo: toda puntuación falla con [`ErrorReranker::NoDisponible`] y el recall
/// degrada al orden denso con su aviso. Es lo que enchufa el demonio mientras no cargue el
/// reranker (el gemelo de `herramientas::SinEmbebedor`).
#[derive(Debug, Clone, Copy, Default)]
pub struct SinReranker;

impl Puntuador for SinReranker {
    fn puntuar(&self, _consulta: &str, _documentos: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
        Err(ErrorReranker::NoDisponible)
    }
}

/// Lo que el reranker lee de un candidato del recall: su trigger y su lesson.
pub trait CandidatoRerank {
    /// Trigger del recuerdo (vacío si no tiene).
    fn trigger(&self) -> &str;
    /// Lesson del recuerdo (vacía si no tiene).
    fn lesson(&self) -> &str;
}

/// Reranker de carga perezosa y liberable: el modelo (unos 650 MB) solo ocupa memoria
/// desde la primera puntuación y se puede soltar cuando el demonio se queda sin clientes.
pub struct ProveedorReranker {
    ruta: PathBuf,
    opciones: Opciones,
    /// N recalls simultáneos que llegan con el modelo frío comparten UNA sola carga en vez de
    /// cargar N copias del mismo GGUF (el incidente que en Node obligó a memoizar la promesa en
    /// vuelo: copias perdedoras filtradas en RAM); un fallo no queda memorizado y la siguiente
    /// llamada reintenta. El patrón es de [`CargaUnica`], el mismo que el del embebedor.
    carga: CargaUnica<Reranker, ErrorReranker>,
    /// Coste medido en el procesador (G-1): sobrevive a [`ProveedorReranker::liberar`], porque
    /// la medida es una por proceso.
    calibracion: CalibracionProcesador,
    /// Quien deja constancia de cada carga (el registro del demonio). Sin él, nadie.
    aviso: Option<AvisoDeCarga>,
}

impl ProveedorReranker {
    /// Proveedor del GGUF de `ruta`; no carga nada hasta la primera puntuación.
    pub fn nuevo(ruta: PathBuf, opciones: Opciones) -> ProveedorReranker {
        ProveedorReranker {
            ruta,
            opciones,
            carga: CargaUnica::nueva(ESPERA_DE_CARGA),
            calibracion: CalibracionProcesador::default(),
            aviso: None,
        }
    }

    /// El mismo proveedor, dejando constancia de cada carga en `aviso` (la línea que Node
    /// escribía por `stderr` al cargar el modelo).
    #[must_use]
    pub fn con_aviso(mut self, aviso: AvisoDeCarga) -> ProveedorReranker {
        self.aviso = Some(aviso);
        self
    }

    /// Ruta del GGUF.
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }

    /// El reranker cargado, cargándolo ahora si hace falta (`warmupReranker`).
    ///
    /// # Errors
    /// El de la carga ([`Reranker::cargar`]), o el de la carga ajena que se esperaba.
    pub fn obtener(&self) -> Result<Arc<Reranker>, ErrorReranker> {
        self.carga.obtener_con_aviso(
            || Reranker::cargar(&self.ruta, self.opciones.clone()),
            self.aviso.as_ref(),
            |modelo, tardo| {
                format!(
                    "[engram] reranker: bge-reranker-v2-m3 vía engram-motor ({}) · {} ms · {}",
                    self.ruta.display(),
                    tardo.as_millis(),
                    modelo.estado().activo
                )
            },
        )
    }

    /// Precalentamiento (`warmupReranker` del arranque del demonio): carga el modelo salvo que la
    /// política G-1 ya sepa, sin el modelo, que no se reordenará nunca (procesador sin GPU y
    /// presupuesto 0): serían 650 MB de memoria para nada. Devuelve si cargó (o ya estaba).
    ///
    /// # Errors
    /// El de la carga.
    pub fn precalentar(&self, presupuesto: PresupuestoProcesador) -> Result<bool, ErrorReranker> {
        if !self.merece_cargarse(presupuesto) {
            return Ok(false);
        }
        self.obtener().map(|_| true)
    }

    /// ¿Tiene sentido tener el modelo en disco y en memoria? Falso cuando G-1 sabe sin él que no
    /// se reordenará nunca. Lo preguntan [`Self::precalentar`] y quien decide bajar el GGUF: no
    /// se descargan 650 MB que no se van a usar.
    pub fn merece_cargarse(&self, presupuesto: PresupuestoProcesador) -> bool {
        self.decidir_sin_modelo(DOCUMENTOS_MINIMOS_PROCESADOR, presupuesto)
            .is_ok()
    }

    /// Estado del dispositivo del reranker si está en memoria (`None` si no: mirar no lo carga).
    /// Lo enseña `admin.status`: GPU o procesador, el motivo si se pidió GPU y no se usa, y las
    /// caídas al procesador desde la carga.
    pub fn estado_dispositivo(&self) -> Option<EstadoDispositivo> {
        self.carga.cargado().map(|m| m.estado())
    }

    /// ¿Hay un modelo en memoria ahora mismo?
    pub fn esta_cargado(&self) -> bool {
        self.carga.lista()
    }

    /// Suelta el modelo (`disposeReranker`). Idempotente y sin esperas: una carga en curso no
    /// se toca y una puntuación en curso conserva su propia referencia y termina con seguridad
    /// (la memoria se libera al acabar). En Node hacía falta un orden delicado de anulaciones
    /// para no puntuar sobre un contexto que se está liberando; aquí la cuenta de referencias lo
    /// garantiza sin más.
    pub fn liberar(&self) {
        self.carga.liberar();
    }

    /// Coste por token medido en el procesador, si ya se ha medido (para el estado y las
    /// pruebas; no mide).
    pub fn coste_procesador(&self) -> Option<CosteProcesador> {
        self.calibracion.medido()
    }

    /// Lo que G-1 decide sin el modelo: con la GPU descartada sin sondear y un presupuesto que
    /// no depende del coste (0), no se carga. Con la GPU pedida hay que cargar para saber si se
    /// puede usar. Regla única de [`Puntuador::puntuar_tramo`] y de [`Self::precalentar`].
    fn decidir_sin_modelo(
        &self,
        documentos: usize,
        presupuesto: PresupuestoProcesador,
    ) -> Result<(), ErrorReranker> {
        let averia = averiada();
        let sin_gpu = !pide_sondeo(
            &self.opciones.dispositivo,
            Plataforma::actual(),
            averia.as_deref(),
        );
        if let (true, Some(decision)) = (sin_gpu, presupuesto.sin_medir(documentos)) {
            admitir(decision)?;
        }
        Ok(())
    }
}

impl Puntuador for ProveedorReranker {
    fn puntuar(&self, consulta: &str, documentos: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
        self.obtener()?.puntuar(consulta, documentos)
    }

    /// G-1 con la medida del proceso. Lo que se decide sin el modelo (presupuesto 0: no
    /// reordenar nunca en el procesador) no lo carga: serían 650 MB de memoria para nada. Solo
    /// si se sabe sin sondear la gráfica que irá al procesador: con la GPU pedida hay que
    /// cargar para saber si se puede usar.
    fn puntuar_tramo(
        &self,
        consulta: &str,
        documentos: &[&str],
        presupuesto: PresupuestoProcesador,
    ) -> Result<Vec<f32>, ErrorReranker> {
        self.decidir_sin_modelo(documentos.len(), presupuesto)?;
        self.obtener()?.puntuar_con_presupuesto(
            consulta,
            documentos,
            presupuesto,
            &self.calibracion,
        )
    }
}

/// Resultado de reordenar un recall con degradación suave.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoRerank<T> {
    /// La lista final: reordenada, o la densa original si no se pudo.
    pub lista: Vec<Candidato<T>>,
    /// ¿Se reordenó de verdad? Falso con 0 o 1 candidatos y cuando se degradó.
    pub aplicado: bool,
    /// Milisegundos de cómputo (0 si no había nada que reordenar), para la telemetría.
    pub ms: u64,
    /// Si se degradó, la línea de aviso que el llamador escribe en stderr. La biblioteca
    /// no escribe en stderr por su cuenta: el aviso viaja en el resultado y quien posee la
    /// salida (la cáscara) decide dónde dejar constancia.
    pub aviso: Option<String>,
}

/// Reordena `primario` (ranking PRIMARIO en orden denso, sin las expansiones del grafo)
/// puntuando consulta × (trigger + lesson) de los primeros `pool` candidatos con
/// `puntuador`, con degradación suave: ante cualquier fallo devuelve la lista densa
/// original, `aplicado` falso y el aviso. Con 0 o 1 candidatos no calcula nada.
pub fn rerank_o_pasar<T: CandidatoRerank, P: Puntuador + ?Sized>(
    puntuador: &P,
    consulta: &str,
    primario: Vec<T>,
    ajustes: &Ajustes,
) -> ResultadoRerank<T> {
    let total = primario.len();
    if total <= 1 {
        return ResultadoRerank {
            lista: permutar(primario, &(0..total).collect::<Vec<_>>(), &[]),
            aplicado: false,
            ms: 0,
            aviso: None,
        };
    }
    let inicio = Instant::now();
    match puntuar_tramo(puntuador, consulta, &primario, ajustes) {
        Ok((orden, puntuaciones)) => ResultadoRerank {
            lista: permutar(primario, &orden, &puntuaciones),
            aplicado: true,
            ms: milisegundos(inicio),
            aviso: None,
        },
        Err(e) => ResultadoRerank {
            lista: permutar(primario, &(0..total).collect::<Vec<_>>(), &[]),
            aplicado: false,
            ms: milisegundos(inicio),
            aviso: Some(format!(
                "[engram] reranker no disponible; recall sin re-rankear: {e}"
            )),
        },
    }
}

/// Puntúa el tramo de precisión y calcula la permutación, sin consumir la lista: así un
/// fallo en cualquier punto deja intacto el orden denso para degradar.
fn puntuar_tramo<T: CandidatoRerank, P: Puntuador + ?Sized>(
    puntuador: &P,
    consulta: &str,
    primario: &[T],
    ajustes: &Ajustes,
) -> Result<(Vec<usize>, Vec<f64>), ErrorReranker> {
    let tramo = tamano_tramo(primario.len(), ajustes);
    let textos: Vec<String> = primario
        .iter()
        .take(tramo)
        .map(|c| texto_documento(c.trigger(), c.lesson(), ajustes.trunc))
        .collect();
    let documentos: Vec<&str> = textos.iter().map(String::as_str).collect();
    let puntuaciones: Vec<f64> = puntuador
        .puntuar_tramo(consulta, &documentos, ajustes.presupuesto_cpu)?
        .into_iter()
        .map(f64::from)
        .collect();
    // Con G-1 puede llegar solo un prefijo del tramo: se reordena ese prefijo y el resto queda
    // en la cola, en su orden. Solo se ACORTA el tramo; más puntuaciones de las pedidas siguen
    // siendo un error de `orden_rerank`.
    let efectivos = Ajustes {
        pool: ajustes.pool.min(puntuaciones.len()),
        ..*ajustes
    };
    let orden = orden_rerank(primario.len(), &puntuaciones, &efectivos)?;
    Ok((orden, puntuaciones))
}

fn milisegundos(desde: Instant) -> u64 {
    u64::try_from(desde.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    struct Doc(&'static str, &'static str);
    impl CandidatoRerank for Doc {
        fn trigger(&self) -> &str {
            self.0
        }
        fn lesson(&self) -> &str {
            self.1
        }
    }

    /// Puntuador falso: puntuación fija por documento, o fallo.
    struct Falso(Result<Vec<f32>, ErrorReranker>);
    impl Puntuador for Falso {
        fn puntuar(&self, _: &str, d: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
            if let Ok(v) = &self.0 {
                assert_eq!(v.len(), d.len());
            }
            self.0.clone()
        }
    }

    /// Puntuador falso con presupuesto: puntúa solo los `n` primeros.
    struct Prefijo(usize);
    impl Puntuador for Prefijo {
        fn puntuar(&self, _: &str, d: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
            Ok((0..d.len()).map(|i| i as f32 / 10.0).collect())
        }
        fn puntuar_tramo(
            &self,
            c: &str,
            d: &[&str],
            _: PresupuestoProcesador,
        ) -> Result<Vec<f32>, ErrorReranker> {
            let mut v = self.puntuar(c, d)?;
            v.truncate(self.0);
            Ok(v)
        }
    }

    fn docs() -> Vec<Doc> {
        vec![Doc("a", "x"), Doc("b", "y"), Doc("c", "z")]
    }

    #[test]
    fn reordena_y_anota() {
        let r = rerank_o_pasar(
            &Falso(Ok(vec![0.1, 0.9, 0.5])),
            "q",
            docs(),
            &Ajustes::default(),
        );
        assert!(r.aplicado && r.aviso.is_none());
        let t: Vec<&str> = r.lista.iter().map(|c| c.elemento.0).collect();
        assert_eq!(t, vec!["b", "c", "a"]);
        assert_eq!(r.lista[0].rerank_score, Some(f64::from(0.9f32)));
    }

    #[test]
    fn degrada_si_el_puntuador_falla() {
        let e = ErrorReranker::ParejaExcedeContexto {
            documento: 1,
            tokens: 3000,
            contexto: 2048,
        };
        let r = rerank_o_pasar(&Falso(Err(e)), "q", docs(), &Ajustes::default());
        assert!(!r.aplicado);
        let t: Vec<&str> = r.lista.iter().map(|c| c.elemento.0).collect();
        assert_eq!(t, vec!["a", "b", "c"]);
        assert!(r.lista.iter().all(|c| c.rerank_score.is_none()));
        let aviso = r.aviso.unwrap();
        assert!(aviso.starts_with("[engram] reranker no disponible; recall sin re-rankear: "));
        assert!(aviso.contains("3000"));
    }

    #[test]
    fn degrada_si_las_puntuaciones_no_son_validas() {
        let r = rerank_o_pasar(
            &Falso(Ok(vec![0.1, f32::NAN, 0.5])),
            "q",
            docs(),
            &Ajustes::default(),
        );
        assert!(!r.aplicado && r.aviso.is_some());
        assert_eq!(r.lista.len(), 3);
    }

    #[test]
    fn una_lista_corta_no_calcula() {
        let sin_uso = Falso(Err(ErrorReranker::ConstanteRrfInvalida));
        let r = rerank_o_pasar(&sin_uso, "q", vec![Doc("a", "x")], &Ajustes::default());
        assert!(!r.aplicado && r.aviso.is_none() && r.ms == 0);
        assert_eq!(r.lista.len(), 1);
    }

    #[test]
    fn un_prefijo_del_tramo_reordena_solo_ese_prefijo() {
        let docs4 = vec![Doc("a", ""), Doc("b", ""), Doc("c", ""), Doc("d", "")];
        let r = rerank_o_pasar(&Prefijo(2), "q", docs4, &Ajustes::default());
        assert!(r.aplicado && r.aviso.is_none());
        let t: Vec<&str> = r.lista.iter().map(|c| c.elemento.0).collect();
        // Los dos puntuados se reordenan (b puntúa más que a); c y d, cola en su orden.
        assert_eq!(t, vec!["b", "a", "c", "d"]);
        assert!(r.lista[2..].iter().all(|c| c.rerank_score.is_none()));
    }

    #[test]
    fn presupuesto_cero_no_carga_el_modelo_y_lo_dice() {
        let p =
            ProveedorReranker::nuevo(PathBuf::from("no-existe-ni-aqui.gguf"), Opciones::default());
        let ajustes = Ajustes {
            presupuesto_cpu: PresupuestoProcesador::Ms(0),
            ..Ajustes::default()
        };
        let r = rerank_o_pasar(&p, "q", docs(), &ajustes);
        assert!(!r.aplicado);
        let t: Vec<&str> = r.lista.iter().map(|c| c.elemento.0).collect();
        assert_eq!(t, vec!["a", "b", "c"]);
        // El motivo es el presupuesto, no el modelo ausente: ni se intentó cargar.
        let aviso = r.aviso.unwrap();
        assert!(aviso.contains("ENGRAM_RERANK_CPU_MS=0"), "{aviso}");
        assert!(!p.esta_cargado() && p.coste_procesador().is_none());
    }

    #[test]
    fn modelo_ausente_degrada_y_reintenta() {
        let p =
            ProveedorReranker::nuevo(PathBuf::from("no-existe-ni-aqui.gguf"), Opciones::default());
        assert!(!p.esta_cargado());
        let r = rerank_o_pasar(&p, "q", docs(), &Ajustes::default());
        assert!(!r.aplicado && r.aviso.is_some());
        assert!(!p.esta_cargado());
        p.liberar();
    }
}
