//! JSON del plan, en las dos direcciones: [`Plan::desde_json`] y [`Plan::a_json`]. Lo mandan el
//! modelo y el panel y lo guardará la tabla de propuestas, así que es entrada NO fiable: un campo
//! desconocido, un tipo equivocado o una operación desconocida dan un error con tipo que dice qué
//! operación (por posición) y qué campo, nunca un pánico.
//!
//! Forma (spec §7.3): una lista de objetos con el discriminante `op` y los campos de cada
//! operación, p. ej. `{"op":"retocar","id":12,"lesson":"...","motivo":"..."}`. `"base"` como capa
//! significa la capa implícita. Un campo OPCIONAL con `null` cuenta como ausente; en un campo
//! obligatorio, `null` es un tipo equivocado.

use super::plan::{NuevaEntrada, Operacion, Plan, OPERACIONES_MAX};
use super::textos::{Leccion, Motivo, Trigger};
use super::{capa_desde_texto, error, nombre_visible, Revision};
use crate::almacen::capas::{recortado, CuandoDeCapa, NombreDeCapa, PatronesDeCapa};
use crate::almacen::id::IdMemoria;
use crate::compat_js::{es_entero_js, ENTERO_SEGURO_JS};
use crate::error::{ErrorAlmacen, MotivoPreferencias};
use crate::json::{Objeto, Valor};

/// Lector de los campos de UNA operación (o de un objeto anidado dentro de ella): comprueba que no
/// haya campos desconocidos y da cada campo con su tipo, con errores que nombran la operación y el
/// campo (con `prefijo` en los anidados: `en.trigger`).
struct Campos<'a> {
    operacion: usize,
    prefijo: &'static str,
    objeto: &'a Objeto,
}

impl<'a> Campos<'a> {
    fn nuevos(
        operacion: usize,
        prefijo: &'static str,
        valor: &'a Valor,
        admitidos: &[&str],
    ) -> Result<Campos<'a>, ErrorAlmacen> {
        let Some(objeto) = valor.como_objeto() else {
            return Err(if prefijo.is_empty() {
                error(MotivoPreferencias::OperacionNoEsObjeto { operacion })
            } else {
                error(MotivoPreferencias::TipoEquivocado {
                    operacion,
                    campo: prefijo.trim_end_matches('.').to_owned(),
                    esperado: "un objeto",
                })
            });
        };
        if let Some((campo, _)) = objeto.iter().find(|(k, _)| !admitidos.contains(k)) {
            return Err(error(MotivoPreferencias::CampoDesconocido {
                operacion,
                campo: format!("{prefijo}{}", recortado(campo)),
            }));
        }
        Ok(Campos {
            operacion,
            prefijo,
            objeto,
        })
    }

    fn nombre(&self, campo: &str) -> String {
        format!("{}{campo}", self.prefijo)
    }

    fn tipo(&self, campo: &str, esperado: &'static str) -> ErrorAlmacen {
        error(MotivoPreferencias::TipoEquivocado {
            operacion: self.operacion,
            campo: self.nombre(campo),
            esperado,
        })
    }

    fn texto_invalido(&self, campo: &str, detalle: String) -> ErrorAlmacen {
        error(MotivoPreferencias::TextoInvalido {
            operacion: self.operacion,
            campo: self.nombre(campo),
            detalle,
        })
    }

    /// El campo, si viene y no es `null`.
    fn opcional(&self, campo: &str) -> Option<&'a Valor> {
        self.objeto.obtener(campo).filter(|v| !v.es_nulo())
    }

    fn obligatorio(&self, campo: &str) -> Result<&'a Valor, ErrorAlmacen> {
        match self.objeto.obtener(campo) {
            None => Err(error(MotivoPreferencias::FaltaCampo {
                operacion: self.operacion,
                campo: self.nombre(campo),
            })),
            Some(v) => Ok(v),
        }
    }

    fn como_texto(&self, campo: &str, v: &'a Valor) -> Result<&'a str, ErrorAlmacen> {
        v.como_texto().ok_or_else(|| self.tipo(campo, "un texto"))
    }

    fn texto(&self, campo: &str) -> Result<&'a str, ErrorAlmacen> {
        self.como_texto(campo, self.obligatorio(campo)?)
    }

    fn texto_opcional(&self, campo: &str) -> Result<Option<&'a str>, ErrorAlmacen> {
        self.opcional(campo)
            .map(|v| self.como_texto(campo, v))
            .transpose()
    }

    fn entero(&self, campo: &str, v: &Valor, esperado: &'static str) -> Result<i64, ErrorAlmacen> {
        match v.como_numero() {
            Some(n) if es_entero_js(n) && n.abs() <= ENTERO_SEGURO_JS => Ok(n as i64),
            _ => Err(self.tipo(campo, esperado)),
        }
    }

    fn como_id(&self, campo: &str, v: &Valor) -> Result<IdMemoria, ErrorAlmacen> {
        const ESPERADO: &str = "un id de preferencia (entero mayor que 0)";
        v.como_numero()
            .and_then(|n| IdMemoria::desde_js(n).ok())
            .ok_or_else(|| self.tipo(campo, ESPERADO))
    }

    fn id(&self, campo: &str) -> Result<IdMemoria, ErrorAlmacen> {
        self.como_id(campo, self.obligatorio(campo)?)
    }

    fn lista(&self, campo: &str) -> Result<&'a [Valor], ErrorAlmacen> {
        self.obligatorio(campo)?
            .como_lista()
            .ok_or_else(|| self.tipo(campo, "una lista"))
    }

    fn ids(&self, campo: &str) -> Result<Vec<IdMemoria>, ErrorAlmacen> {
        self.lista(campo)?
            .iter()
            .map(|v| self.como_id(campo, v))
            .collect()
    }

    fn capa_de(&self, texto: &str) -> Result<Option<NombreDeCapa>, ErrorAlmacen> {
        capa_desde_texto(texto).map_err(|e| self.de_capas(e))
    }

    fn nombre_de(&self, texto: &str) -> Result<NombreDeCapa, ErrorAlmacen> {
        NombreDeCapa::nuevo(texto).map_err(|e| self.de_capas(e))
    }

    /// Envuelve un error del registro de capas con la posición de la operación.
    fn de_capas(&self, e: ErrorAlmacen) -> ErrorAlmacen {
        match e {
            ErrorAlmacen::Capas { motivo } => error(MotivoPreferencias::Capa {
                operacion: self.operacion,
                motivo,
            }),
            otro => otro,
        }
    }

    /// Capa de destino: `"base"` o el nombre de una capa.
    fn capa(&self, campo: &str) -> Result<Option<NombreDeCapa>, ErrorAlmacen> {
        let texto = self.texto(campo)?;
        self.capa_de(texto)
    }

    fn trigger(&self, texto: &str) -> Result<Trigger, ErrorAlmacen> {
        Trigger::nuevo(texto).map_err(|d| self.texto_invalido("trigger", d))
    }

    fn leccion(&self, texto: &str) -> Result<Leccion, ErrorAlmacen> {
        Leccion::nueva(texto).map_err(|d| self.texto_invalido("lesson", d))
    }

    fn motivo(&self) -> Result<Motivo, ErrorAlmacen> {
        Motivo::nuevo(self.texto("motivo")?).map_err(|d| self.texto_invalido("motivo", d))
    }

    fn cuando(&self, texto: &str) -> Result<CuandoDeCapa, ErrorAlmacen> {
        CuandoDeCapa::nuevo(texto).map_err(|e| self.de_capas(e))
    }

    fn patrones(&self, campo: &str, v: &Valor) -> Result<PatronesDeCapa, ErrorAlmacen> {
        let lista = v
            .como_lista()
            .ok_or_else(|| self.tipo(campo, "una lista de textos"))?;
        let textos = lista
            .iter()
            .map(|p| {
                p.como_texto()
                    .ok_or_else(|| self.tipo(campo, "una lista de textos"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        PatronesDeCapa::nuevos(&textos).map_err(|e| self.de_capas(e))
    }

    fn nueva_entrada(&self, v: &Valor) -> Result<NuevaEntrada, ErrorAlmacen> {
        let c = Campos::nuevos(self.operacion, "en.", v, &["capa", "trigger", "lesson"])?;
        Ok(NuevaEntrada {
            capa: c.capa("capa")?,
            trigger: c.trigger(c.texto("trigger")?)?,
            lesson: c.leccion(c.texto("lesson")?)?,
        })
    }
}

/// Campos que admite cada operación (`op` incluido). Única fuente: el lector comprueba contra
/// ella y el escritor emite exactamente estos.
fn admitidos(op: &str) -> Option<&'static [&'static str]> {
    Some(match op {
        "crear" => &["op", "capa", "trigger", "lesson", "orden"],
        "retocar" => &["op", "id", "trigger", "lesson", "motivo"],
        "mover" => &["op", "id", "capa"],
        "fundir" => &["op", "ids", "en", "motivo"],
        "partir" => &["op", "id", "en", "motivo"],
        "retirar" => &["op", "id", "motivo"],
        "ordenar" => &["op", "capa", "ids"],
        "crear_capa" => &["op", "nombre", "cuando", "ficheros"],
        "retocar_capa" => &["op", "nombre", "cuando", "ficheros"],
        "retirar_capa" => &["op", "nombre"],
        "restaurar" => &["op", "revision"],
        _ => return None,
    })
}

/// Lee UNA operación (`operacion` = posición desde 1).
fn operacion_desde_json(operacion: usize, v: &Valor) -> Result<Operacion, ErrorAlmacen> {
    let Some(objeto) = v.como_objeto() else {
        return Err(error(MotivoPreferencias::OperacionNoEsObjeto { operacion }));
    };
    let op = match objeto.obtener("op") {
        None => {
            return Err(error(MotivoPreferencias::FaltaCampo {
                operacion,
                campo: "op".to_owned(),
            }))
        }
        Some(Valor::Texto(op)) => op.as_str(),
        Some(_) => {
            return Err(error(MotivoPreferencias::TipoEquivocado {
                operacion,
                campo: "op".to_owned(),
                esperado: "un texto",
            }))
        }
    };
    let Some(lista) = admitidos(op) else {
        return Err(error(MotivoPreferencias::OperacionDesconocida {
            operacion,
            op: recortado(op),
        }));
    };
    let c = Campos::nuevos(operacion, "", v, lista)?;
    Ok(match op {
        "crear" => Operacion::Crear {
            capa: c.capa("capa")?,
            trigger: c.trigger(c.texto("trigger")?)?,
            lesson: c.leccion(c.texto("lesson")?)?,
            orden: c
                .opcional("orden")
                .map(|v| c.entero("orden", v, "un entero"))
                .transpose()?,
        },
        "retocar" => Operacion::Retocar {
            id: c.id("id")?,
            trigger: c
                .texto_opcional("trigger")?
                .map(|t| c.trigger(t))
                .transpose()?,
            lesson: c
                .texto_opcional("lesson")?
                .map(|t| c.leccion(t))
                .transpose()?,
            motivo: c.motivo()?,
        },
        "mover" => Operacion::Mover {
            id: c.id("id")?,
            capa: c.capa("capa")?,
        },
        "fundir" => Operacion::Fundir {
            ids: c.ids("ids")?,
            en: c.nueva_entrada(c.obligatorio("en")?)?,
            motivo: c.motivo()?,
        },
        "partir" => Operacion::Partir {
            id: c.id("id")?,
            en: c
                .lista("en")?
                .iter()
                .map(|v| c.nueva_entrada(v))
                .collect::<Result<_, _>>()?,
            motivo: c.motivo()?,
        },
        "retirar" => Operacion::Retirar {
            id: c.id("id")?,
            motivo: c.motivo()?,
        },
        "ordenar" => Operacion::Ordenar {
            capa: c.capa("capa")?,
            ids: c.ids("ids")?,
        },
        "crear_capa" => Operacion::CrearCapa {
            nombre: c.nombre_de(c.texto("nombre")?)?,
            cuando: c.cuando(c.texto("cuando")?)?,
            ficheros: c.patrones("ficheros", c.obligatorio("ficheros")?)?,
        },
        "retocar_capa" => Operacion::RetocarCapa {
            nombre: c.nombre_de(c.texto("nombre")?)?,
            cuando: c
                .texto_opcional("cuando")?
                .map(|t| c.cuando(t))
                .transpose()?,
            ficheros: c
                .opcional("ficheros")
                .map(|v| c.patrones("ficheros", v))
                .transpose()?,
        },
        "retirar_capa" => Operacion::RetirarCapa {
            nombre: c.nombre_de(c.texto("nombre")?)?,
        },
        // `admitidos` ya descartó cualquier otro nombre: este brazo solo puede ser `restaurar`.
        _ => {
            let valor = c.obligatorio("revision")?;
            let n = c.entero("revision", valor, "un entero no negativo")?;
            Operacion::Restaurar {
                revision: Revision::nueva(n)
                    .map_err(|_| c.tipo("revision", "un entero no negativo"))?,
            }
        }
    })
}

fn texto(t: &str) -> Valor {
    Valor::Texto(t.to_owned())
}

fn capa_a_json(capa: Option<&NombreDeCapa>) -> Valor {
    texto(nombre_visible(capa))
}

fn ids_a_json(ids: &[IdMemoria]) -> Valor {
    Valor::Lista(ids.iter().map(|id| id.a_json()).collect())
}

fn patrones_a_json(p: &PatronesDeCapa) -> Valor {
    Valor::Lista(
        p.como_lista()
            .iter()
            .map(|x| texto(x.como_texto()))
            .collect(),
    )
}

fn nueva_entrada_a_json(e: &NuevaEntrada) -> Valor {
    let mut o = Objeto::new();
    o.insertar("capa", capa_a_json(e.capa.as_ref()));
    o.insertar("trigger", texto(e.trigger.como_texto()));
    o.insertar("lesson", texto(e.lesson.como_texto()));
    Valor::Objeto(o)
}

fn operacion_a_json(op: &Operacion) -> Valor {
    let mut o = Objeto::new();
    o.insertar("op", texto(op.nombre()));
    match op {
        Operacion::Crear {
            capa,
            trigger,
            lesson,
            orden,
        } => {
            o.insertar("capa", capa_a_json(capa.as_ref()));
            o.insertar("trigger", texto(trigger.como_texto()));
            o.insertar("lesson", texto(lesson.como_texto()));
            if let Some(n) = orden {
                o.insertar("orden", Valor::Numero(*n as f64));
            }
        }
        Operacion::Retocar {
            id,
            trigger,
            lesson,
            motivo,
        } => {
            o.insertar("id", id.a_json());
            if let Some(t) = trigger {
                o.insertar("trigger", texto(t.como_texto()));
            }
            if let Some(l) = lesson {
                o.insertar("lesson", texto(l.como_texto()));
            }
            o.insertar("motivo", texto(motivo.como_texto()));
        }
        Operacion::Mover { id, capa } => {
            o.insertar("id", id.a_json());
            o.insertar("capa", capa_a_json(capa.as_ref()));
        }
        Operacion::Fundir { ids, en, motivo } => {
            o.insertar("ids", ids_a_json(ids));
            o.insertar("en", nueva_entrada_a_json(en));
            o.insertar("motivo", texto(motivo.como_texto()));
        }
        Operacion::Partir { id, en, motivo } => {
            o.insertar("id", id.a_json());
            o.insertar(
                "en",
                Valor::Lista(en.iter().map(nueva_entrada_a_json).collect()),
            );
            o.insertar("motivo", texto(motivo.como_texto()));
        }
        Operacion::Retirar { id, motivo } => {
            o.insertar("id", id.a_json());
            o.insertar("motivo", texto(motivo.como_texto()));
        }
        Operacion::Ordenar { capa, ids } => {
            o.insertar("capa", capa_a_json(capa.as_ref()));
            o.insertar("ids", ids_a_json(ids));
        }
        Operacion::CrearCapa {
            nombre,
            cuando,
            ficheros,
        } => {
            o.insertar("nombre", texto(nombre.como_texto()));
            o.insertar("cuando", texto(cuando.como_texto()));
            o.insertar("ficheros", patrones_a_json(ficheros));
        }
        Operacion::RetocarCapa {
            nombre,
            cuando,
            ficheros,
        } => {
            o.insertar("nombre", texto(nombre.como_texto()));
            if let Some(c) = cuando {
                o.insertar("cuando", texto(c.como_texto()));
            }
            if let Some(f) = ficheros {
                o.insertar("ficheros", patrones_a_json(f));
            }
        }
        Operacion::RetirarCapa { nombre } => {
            o.insertar("nombre", texto(nombre.como_texto()));
        }
        Operacion::Restaurar { revision } => {
            o.insertar("revision", Valor::Numero(revision.valor() as f64));
        }
    }
    Valor::Objeto(o)
}

impl Plan {
    /// Lee un plan de su JSON (lista de operaciones) y lo valida con [`Plan::nuevo`]. El tope de
    /// operaciones se mira ANTES de leer ninguna.
    ///
    /// # Errors
    ///
    /// [`MotivoPreferencias::PlanNoEsLista`], [`MotivoPreferencias::DemasiadasOperaciones`], los
    /// de forma de cada operación (objeto, `op`, campos desconocidos, que faltan o de otro tipo,
    /// textos, nombres y patrones de capa) con su posición, y los de [`Plan::nuevo`].
    pub fn desde_json(valor: &Valor) -> Result<Plan, ErrorAlmacen> {
        let lista = valor
            .como_lista()
            .ok_or_else(|| error(MotivoPreferencias::PlanNoEsLista))?;
        if lista.len() > OPERACIONES_MAX {
            return Err(error(MotivoPreferencias::DemasiadasOperaciones {
                maximo: OPERACIONES_MAX,
                recibidas: lista.len(),
            }));
        }
        let operaciones = lista
            .iter()
            .enumerate()
            .map(|(i, v)| operacion_desde_json(i + 1, v))
            .collect::<Result<Vec<_>, _>>()?;
        Plan::nuevo(operaciones)
    }

    /// El plan como JSON, con los nombres de campo de la spec §7.3. [`Plan::desde_json`] lo lee
    /// de vuelta y da el mismo plan.
    pub fn a_json(&self) -> Valor {
        Valor::Lista(self.operaciones().iter().map(operacion_a_json).collect())
    }
}
