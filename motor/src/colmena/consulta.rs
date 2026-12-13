//! La PREGUNTA y el AVAL de la consola de la Colmena (`hive ask` de Node) y su forma en la tubería
//! del demonio.
//!
//! Por qué existe aparte de [`seccion`](super::seccion): la sección del recall es una vista corta
//! (como mucho tres Sparks, ordenados por similitud, sin el origen de la pregunta); la consola
//! enseña TODO lo recibido, agrupado por nodo y con el `ask_id` que hace falta para avalar. Las
//! reglas que SÍ son las mismas no se copian: la forma válida de un Spark es
//! `spark_saneado` y «¿ya es mío?» llega como predicado del dueño del
//! corpus (`almacen::colmena::ya_es_local`). Lo que difiere de verdad (sin tope, sin reordenar,
//! con agrupado) es lo que vive aquí.
//!
//! Es dueño de la FORMA en la tubería de las dos respuestas: el demonio las serializa con `a_json`
//! y la consola las lee con `desde_json`, así que ambos extremos no pueden divergir. Nada de esto
//! lleva claves, carnets ni credenciales: solo experiencia ajena y cifras.
//!
//! Los textos recibidos son entrada NO fiable de otro nodo (pueden traer instrucciones para un
//! agente): aquí solo se descarta lo que no tiene forma válida; quien los pinte decide qué
//! hacer con ellos. La consola los imprime como datos, tal cual.
//!
//! Puerta pública: [`EstadoDeLaConsulta`], [`ConsultaResuelta`], [`EntregaRecibida`],
//! [`SparkRecibido`] y [`RespuestaDeAval`].

use super::nodo::ResultadoDelAval;
use super::seccion::{spark_saneado, ResultadoDelAsker};
use crate::colmena::protocolo::VENTANA_DE_AVAL;
use crate::json::{objeto, Objeto, Valor};

/// Un Spark recibido de otro nodo, con forma válida.
#[derive(Debug, Clone, PartialEq)]
pub struct SparkRecibido {
    /// Trigger.
    pub trigger: String,
    /// Lección.
    pub leccion: String,
    /// Evidencia, si viajó y no estaba vacía.
    pub evidencia: Option<String>,
    /// Similitud con la consulta, si es un número.
    pub sim: Option<f64>,
}

/// Lo que entregó UN nodo: de quién, a qué pregunta y qué Sparks nuevos (los que no estaban ya en
/// el corpus propio).
#[derive(Debug, Clone, PartialEq)]
pub struct EntregaRecibida {
    /// La pregunta a la que contestó. Con `dueno` es la clave del aval.
    pub ask_id: Option<String>,
    /// Dueño verificado del nodo.
    pub dueno: Option<String>,
    /// Id de par del bróker.
    pub par: Option<String>,
    /// Los Sparks nuevos, no vacíos (una entrega sin nada nuevo no se enseña).
    pub sparks: Vec<SparkRecibido>,
}

/// Cómo acabó la pregunta; los cuatro estados del recall federado de Node, con el MISMO nombre en
/// la tubería.
#[derive(Debug, Clone, PartialEq)]
pub enum EstadoDeLaConsulta {
    /// El asker respondió, con cero o más entregas.
    Ok,
    /// Sin conexión con el bróker, o la pregunta no llegó a resolverse.
    SinConexion,
    /// Venció el presupuesto antes de que terminara.
    Timeout,
    /// Avería local (cola llena, hilo caído, corpus ilegible…): el texto dice cuál.
    Error(String),
}

impl EstadoDeLaConsulta {
    fn nombre(&self) -> &'static str {
        match self {
            EstadoDeLaConsulta::Ok => "ok",
            EstadoDeLaConsulta::SinConexion => "sin_conexion",
            EstadoDeLaConsulta::Timeout => "timeout",
            EstadoDeLaConsulta::Error(_) => "error",
        }
    }
}

/// La respuesta completa de `admin.colmena.preguntar`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConsultaResuelta {
    /// Cómo acabó.
    pub estado: EstadoDeLaConsulta,
    /// Lo que se esperó, en ms.
    pub ms: Option<f64>,
    /// Entregas con algo nuevo, en el orden en que llegaron.
    pub entregas: Vec<EntregaRecibida>,
    /// Sparks recibidos que ya estaban en el corpus propio y se omitieron.
    pub omitidos_ya_locales: usize,
}

/// Un Spark del cable convertido, si tiene forma válida.
fn spark_de(v: &Valor) -> Option<SparkRecibido> {
    let s = spark_saneado(v)?;
    Some(SparkRecibido {
        trigger: s.trigger,
        leccion: s.leccion,
        evidencia: s.evidencia,
        sim: s.sim,
    })
}

impl ConsultaResuelta {
    /// Una consulta que no obtuvo respuesta: sin entregas.
    pub fn sin_entregas(estado: EstadoDeLaConsulta, ms: Option<f64>) -> ConsultaResuelta {
        ConsultaResuelta {
            estado,
            ms,
            entregas: Vec::new(),
            omitidos_ya_locales: 0,
        }
    }

    /// Compone la respuesta de un asker que contestó: descarta lo malformado y lo que ya es del
    /// corpus propio (`ya_local(trigger, lesson)`), cuenta lo omitido y conserva el agrupado por
    /// nodo y el orden de llegada.
    ///
    /// # Errors
    /// El error de `ya_local`.
    pub fn componer<E>(
        crudo: &ResultadoDelAsker,
        mut ya_local: impl FnMut(&str, &str) -> Result<bool, E>,
    ) -> Result<ConsultaResuelta, E> {
        let mut entregas = Vec::new();
        let mut omitidos = 0;
        for e in crudo.resultados.iter().flatten() {
            let mut nuevos = Vec::new();
            for s in e.sparks.iter().flatten().filter_map(spark_de) {
                if ya_local(&s.trigger, &s.leccion)? {
                    omitidos += 1;
                } else {
                    nuevos.push(s);
                }
            }
            if !nuevos.is_empty() {
                entregas.push(EntregaRecibida {
                    ask_id: e.ask_id.clone(),
                    dueno: e.dueno.clone(),
                    par: e.par.clone(),
                    sparks: nuevos,
                });
            }
        }
        Ok(ConsultaResuelta {
            estado: EstadoDeLaConsulta::Ok,
            ms: crudo.ms,
            entregas,
            omitidos_ya_locales: omitidos,
        })
    }

    /// La forma en la tubería (`results`, `omitidos_ya_locales`, `estado`, `ms` y, si es avería,
    /// `motivo`).
    pub fn a_json(&self) -> Valor {
        let texto = |t: &Option<String>| t.clone().map_or(Valor::Nulo, Valor::Texto);
        let results = self
            .entregas
            .iter()
            .map(|e| {
                let sparks = e
                    .sparks
                    .iter()
                    .map(|s| {
                        objeto([
                            ("trigger", Valor::Texto(s.trigger.clone())),
                            ("lesson", Valor::Texto(s.leccion.clone())),
                            ("evidence", texto(&s.evidencia)),
                            ("sim", s.sim.map_or(Valor::Nulo, Valor::Numero)),
                        ])
                    })
                    .collect();
                objeto([
                    ("ask_id", texto(&e.ask_id)),
                    ("from_owner", texto(&e.dueno)),
                    ("from_peer", texto(&e.par)),
                    ("sparks", Valor::Lista(sparks)),
                ])
            })
            .collect();
        let mut o = Objeto::new();
        o.insertar("estado", Valor::Texto(self.estado.nombre().to_owned()));
        if let EstadoDeLaConsulta::Error(m) = &self.estado {
            o.insertar("motivo", Valor::Texto(m.clone()));
        }
        o.insertar("ms", self.ms.map_or(Valor::Nulo, Valor::Numero));
        o.insertar("results", Valor::Lista(results));
        o.insertar(
            "omitidos_ya_locales",
            Valor::Numero(self.omitidos_ya_locales as f64),
        );
        Valor::Objeto(o)
    }

    /// Lee la forma de la tubería. Lo que llega del demonio se valida igual: una respuesta que no
    /// es de este contrato es un error, no un pánico.
    ///
    /// # Errors
    /// El texto de lo que no cuadra.
    pub fn desde_json(v: &Valor) -> Result<ConsultaResuelta, String> {
        let estado = match v.campo("estado").and_then(Valor::como_texto) {
            Some("ok") => EstadoDeLaConsulta::Ok,
            Some("sin_conexion") => EstadoDeLaConsulta::SinConexion,
            Some("timeout") => EstadoDeLaConsulta::Timeout,
            Some("error") => EstadoDeLaConsulta::Error(
                v.campo("motivo")
                    .and_then(Valor::como_texto)
                    .unwrap_or("sin detalle")
                    .to_owned(),
            ),
            _ => return Err("el demonio contestó sin un estado de consulta válido".to_owned()),
        };
        let lista = v
            .campo("results")
            .and_then(Valor::como_lista)
            .ok_or_else(|| "el demonio contestó sin la lista de resultados".to_owned())?;
        let entregas = lista
            .iter()
            .map(|e| {
                let propio = |c: &str| e.campo(c).and_then(Valor::como_texto).map(str::to_owned);
                EntregaRecibida {
                    ask_id: propio("ask_id"),
                    dueno: propio("from_owner"),
                    par: propio("from_peer"),
                    sparks: e
                        .campo("sparks")
                        .and_then(Valor::como_lista)
                        .map(|l| l.iter().filter_map(spark_de).collect())
                        .unwrap_or_default(),
                }
            })
            .collect();
        Ok(ConsultaResuelta {
            estado,
            ms: v.campo("ms").and_then(Valor::como_numero),
            entregas,
            omitidos_ya_locales: v
                .campo("omitidos_ya_locales")
                .and_then(Valor::como_numero)
                .filter(|n| n.is_finite() && *n >= 0.0)
                .map_or(0, |n| n as usize),
        })
    }
}

/// El resultado de pedir un aval, con el texto que se le enseña a quien lo pidió. El texto lo
/// redacta este dueño (el que conoce la ventana de aval), como el nodo de Node: quien pinta no
/// inventa el motivo.
#[derive(Debug, Clone, PartialEq)]
pub struct RespuestaDeAval {
    /// ¿Salió el aval?
    pub avalado: bool,
    /// Sparks que acredita, si salió.
    pub n: u32,
    /// Motivo máquina si no salió (`fuera_de_ventana`, `ya_avalado`, `sin_conexion`).
    pub motivo: Option<&'static str>,
    /// Explicación para una persona si no salió.
    pub mensaje: Option<String>,
}

impl RespuestaDeAval {
    /// El aval que no pudo ni intentarse porque no hay enlace (o no contestó): `mensaje` es el motivo.
    pub fn sin_enlace(mensaje: String) -> RespuestaDeAval {
        RespuestaDeAval {
            avalado: false,
            n: 0,
            motivo: Some("sin_conexion"),
            mensaje: Some(format!("El aval no se ha podido enviar: {mensaje}.")),
        }
    }

    /// Traduce el resultado del núcleo; `owner` es el dueño de la entrega que se quería avalar.
    pub fn desde_resultado(r: ResultadoDelAval, owner: &str) -> RespuestaDeAval {
        let no = |motivo: &'static str, mensaje: String| RespuestaDeAval {
            avalado: false,
            n: 0,
            motivo: Some(motivo),
            mensaje: Some(mensaje),
        };
        match r {
            ResultadoDelAval::Avalado { n } => RespuestaDeAval {
                avalado: true,
                n,
                motivo: None,
                mensaje: None,
            },
            ResultadoDelAval::FueraDeVentana => no(
                "fuera_de_ventana",
                format!(
                    "El aval no se ha podido enviar: la entrega de {owner} ya no está activa (la ventana de aval es de {} min desde que llegaron los Sparks).",
                    VENTANA_DE_AVAL.as_secs() / 60
                ),
            ),
            ResultadoDelAval::YaAvalado => no(
                "ya_avalado",
                format!("La entrega de {owner} ya estaba avalada: no se envía otro aval."),
            ),
            ResultadoDelAval::SinConexion => no(
                "sin_conexion",
                "El aval no se ha podido enviar: el nodo no está conectado con el bróker."
                    .to_owned(),
            ),
        }
    }

    /// La forma en la tubería.
    pub fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        o.insertar("avalado", Valor::Booleano(self.avalado));
        o.insertar("n", Valor::Numero(f64::from(self.n)));
        if let Some(m) = self.motivo {
            o.insertar("motivo", Valor::Texto(m.to_owned()));
        }
        if let Some(m) = &self.mensaje {
            o.insertar("mensaje", Valor::Texto(m.clone()));
        }
        Valor::Objeto(o)
    }

    /// Lee la forma de la tubería.
    ///
    /// # Errors
    /// El texto de lo que no cuadra.
    pub fn desde_json(v: &Valor) -> Result<RespuestaDeAval, String> {
        let Some(Valor::Booleano(avalado)) = v.campo("avalado") else {
            return Err("el demonio contestó el aval sin el campo avalado".to_owned());
        };
        let n = v
            .campo("n")
            .and_then(Valor::como_numero)
            .filter(|n| n.is_finite() && *n >= 0.0)
            .map_or(0, |n| n as u32);
        let motivo = match v.campo("motivo").and_then(Valor::como_texto) {
            Some("fuera_de_ventana") => Some("fuera_de_ventana"),
            Some("ya_avalado") => Some("ya_avalado"),
            Some("sin_conexion") => Some("sin_conexion"),
            _ => None,
        };
        Ok(RespuestaDeAval {
            avalado: *avalado,
            n,
            motivo,
            mensaje: v
                .campo("mensaje")
                .and_then(Valor::como_texto)
                .map(str::to_owned),
        })
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::colmena::seccion::EntregaDePar;
    use crate::json::leer;
    use std::convert::Infallible;

    fn entrega(dueno: &str, sparks: &str) -> EntregaDePar {
        EntregaDePar {
            dueno: Some(dueno.into()),
            par: Some("par".into()),
            ask_id: Some("ask-1".into()),
            sparks: match leer(sparks).unwrap() {
                Valor::Lista(l) => Some(l),
                _ => None,
            },
        }
    }

    fn crudo(entregas: Vec<EntregaDePar>) -> ResultadoDelAsker {
        ResultadoDelAsker {
            resultados: Some(entregas),
            ms: Some(7.0),
        }
    }

    /// A diferencia de la sección del recall: sin tope, sin reordenar y con el origen.
    #[test]
    fn conserva_el_agrupado_el_orden_y_todo_lo_nuevo() {
        let c = crudo(vec![
            entrega(
                "a",
                r#"[{"trigger":"t1","lesson":"l1","sim":0.1},{"trigger":"t2","lesson":"l2","sim":0.9},{"trigger":3,"lesson":"x"},null]"#,
            ),
            entrega(
                "b",
                r#"[{"trigger":"t3","lesson":"l3","evidence":""},{"trigger":"t4","lesson":"l4"}]"#,
            ),
        ]);
        let r = ConsultaResuelta::componer(&c, |t, _| Ok::<_, Infallible>(t == "t2")).unwrap();
        assert_eq!(r.omitidos_ya_locales, 1);
        let triggers: Vec<Vec<&str>> = r
            .entregas
            .iter()
            .map(|e| e.sparks.iter().map(|s| s.trigger.as_str()).collect())
            .collect();
        assert_eq!(triggers, vec![vec!["t1"], vec!["t3", "t4"]]);
        assert_eq!(r.entregas[0].ask_id.as_deref(), Some("ask-1"));
        // La evidencia vacía no viaja.
        assert_eq!(r.entregas[1].sparks[0].evidencia, None);
    }

    #[test]
    fn una_entrega_sin_nada_nuevo_no_se_enseña() {
        let c = crudo(vec![entrega("a", r#"[{"trigger":"t","lesson":"l"}]"#)]);
        let r = ConsultaResuelta::componer(&c, |_, _| Ok::<_, Infallible>(true)).unwrap();
        assert!(r.entregas.is_empty());
        assert_eq!(r.omitidos_ya_locales, 1);
    }

    #[test]
    fn el_fallo_del_corpus_se_propaga() {
        let c = crudo(vec![entrega("a", r#"[{"trigger":"t","lesson":"l"}]"#)]);
        let e =
            ConsultaResuelta::componer(&c, |_, _| Err::<bool, _>("corpus ilegible")).unwrap_err();
        assert_eq!(e, "corpus ilegible");
    }

    /// Los dos extremos de la tubería leen lo que el otro escribe.
    #[test]
    fn la_forma_de_la_tuberia_va_y_vuelve() {
        let c = crudo(vec![entrega(
            "a",
            r#"[{"trigger":"t","lesson":"l","evidence":"e","sim":0.5}]"#,
        )]);
        let r = ConsultaResuelta::componer(&c, |_, _| Ok::<_, Infallible>(false)).unwrap();
        assert_eq!(ConsultaResuelta::desde_json(&r.a_json()).unwrap(), r);
        for estado in [
            EstadoDeLaConsulta::SinConexion,
            EstadoDeLaConsulta::Timeout,
            EstadoDeLaConsulta::Error("cola llena".into()),
        ] {
            let v = ConsultaResuelta::sin_entregas(estado, Some(3.0));
            assert_eq!(ConsultaResuelta::desde_json(&v.a_json()).unwrap(), v);
        }
        assert!(ConsultaResuelta::desde_json(&leer("{}").unwrap()).is_err());
    }

    #[test]
    fn el_aval_dice_por_que_no_salio_y_va_y_vuelve() {
        for r in [
            ResultadoDelAval::Avalado { n: 2 },
            ResultadoDelAval::FueraDeVentana,
            ResultadoDelAval::YaAvalado,
            ResultadoDelAval::SinConexion,
        ] {
            let a = RespuestaDeAval::desde_resultado(r, "ana");
            assert_eq!(RespuestaDeAval::desde_json(&a.a_json()).unwrap(), a);
            assert_eq!(a.avalado, matches!(r, ResultadoDelAval::Avalado { .. }));
            assert_eq!(a.mensaje.is_none(), a.avalado);
        }
        let fuera = RespuestaDeAval::desde_resultado(ResultadoDelAval::FueraDeVentana, "ana");
        let m = fuera.mensaje.unwrap();
        assert!(m.contains("ana") && m.contains("5 min"), "{m}");
    }

    /// La consulta de la consola aplica la misma regla de `sim` y el mismo saneado que la sección.
    #[test]
    fn acota_y_sanea_igual_que_la_seccion() {
        let c = crudo(vec![entrega(
            "a",
            r#"[{"trigger":"t","lesson":"a\nb\u001b[0m","sim":999},{"trigger":"u","lesson":"l","sim":0.8}]"#,
        )]);
        let r = ConsultaResuelta::componer(&c, |_, _| Ok::<_, Infallible>(false)).unwrap();
        let s = &r.entregas[0].sparks;
        assert_eq!((s[0].leccion.as_str(), s[0].sim), ("a b [0m", None));
        assert_eq!(s[1].sim, Some(0.8));
        let enorme = Valor::Texto("z".repeat(100_000));
        let mut o = Objeto::new();
        o.insertar("trigger", Valor::Texto("t".into()));
        o.insertar("lesson", enorme);
        assert_eq!(
            spark_de(&Valor::Objeto(o)).map(|s| s.leccion.chars().count()),
            Some(crate::captura::lint::LECCION_DURA)
        );
    }
}
