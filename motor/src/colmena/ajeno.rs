//! Lo que llega de otros nodos: el único paso por el que un Spark ajeno entra en el programa.
//!
//! Un nodo con carnet válido controla cada byte de lo que entrega, así que aquí se convierte UNA
//! vez en algo que se puede enseñar: textos saneados y acotados ([`sanear_texto`]), origen de una
//! línea ([`sanear_origen`]), similitud fiable ([`similitud_remota`]) y sin vacíos ni repetidos. El
//! recall, la consola, el Panel y los registros reciben ya estos tipos y no vuelven a decidirlo.
//!
//! Dueño también del reparto de huecos ([`repartir`]): por turnos entre nodos, para que la similitud
//! que declara un par (solo tenemos su palabra) no baste para quedarse con todo.
//!
//! Puerta pública: [`EntregaDePar`], [`SparkAjeno`], [`SparkRecibido`] y [`spark_con_forma_valida`].

use crate::captura::lint::{EVIDENCIA_MAXIMA, LECCION_DURA, TRIGGER_MAXIMO};
use crate::json::Valor;
use crate::saneado::{parece_vacio, sanear_multilinea, sanear_origen, sanear_texto};

/// Un Spark ajeno tal como se puede enseñar.
#[derive(Debug, Clone, PartialEq)]
pub struct SparkRecibido {
    /// Trigger.
    pub trigger: String,
    /// Lección.
    pub leccion: String,
    /// Evidencia, si viajó y no estaba vacía.
    pub evidencia: Option<String>,
    /// Similitud con la consulta según quien lo entrega, si es creíble.
    pub sim: Option<f64>,
}

/// Un Spark ajeno ya admitido: lo que se enseña y, aparte, el texto con el que llegó.
///
/// Por qué se guarda el original: «ya es mío» compara el hash del contenido, y una lección normal
/// con saltos de línea deja de coincidir con la copia local en cuanto se sanea. Es privado y solo
/// sale hacia esa comparación ([`SparkAjeno::es_mio`]).
#[derive(Clone, PartialEq)]
pub struct SparkAjeno {
    /// Lo que se puede enseñar.
    pub visible: SparkRecibido,
    original: (String, String),
}

/// Sin el original: un `{:?}` que acabe en un registro no debe llevar texto sin sanear.
impl std::fmt::Debug for SparkAjeno {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.visible.fmt(f)
    }
}

impl SparkAjeno {
    /// El Spark del cable, o `None` si no tiene forma válida o se queda vacío al sanearlo.
    pub fn del_cable(v: &Valor) -> Option<SparkAjeno> {
        let (trigger, leccion) = experiencia(v)?;
        let visible = SparkRecibido {
            trigger: sanear_texto(trigger, TRIGGER_MAXIMO),
            leccion: sanear_texto(leccion, LECCION_DURA),
            evidencia: texto_de(v, "evidence")
                .map(|t| sanear_texto(t, EVIDENCIA_MAXIMA))
                .filter(|t| !parece_vacio(t)),
            sim: similitud_remota(v),
        };
        if parece_vacio(&visible.trigger) || parece_vacio(&visible.leccion) {
            return None;
        }
        Some(SparkAjeno {
            visible,
            original: (trigger.to_owned(), leccion.to_owned()),
        })
    }

    /// ¿Ya está en el corpus propio, según `ya_local(trigger, lesson)`? Se pregunta con el texto
    /// original y, si no, con el limpio que conserva los saltos: si no, un carácter invisible
    /// bastaría para colar como nuevo un Spark que ya es de uno.
    ///
    /// # Errors
    /// El error de `ya_local`.
    pub fn es_mio<E>(
        &self,
        ya_local: &mut impl FnMut(&str, &str) -> Result<bool, E>,
    ) -> Result<bool, E> {
        let (trigger, leccion) = (&self.original.0, &self.original.1);
        if ya_local(trigger, leccion)? {
            return Ok(true);
        }
        let limpio = (sanear_multilinea(trigger), sanear_multilinea(leccion));
        if limpio == self.original {
            return Ok(false);
        }
        ya_local(&limpio.0, &limpio.1)
    }

    /// ¿Se verían igual? Solo cuenta la experiencia, como en el hash del almacén.
    fn se_ve_igual(&self, otro: &SparkAjeno) -> bool {
        self.visible.trigger == otro.visible.trigger && self.visible.leccion == otro.visible.leccion
    }
}

/// Lo que contestó UN nodo, ya admitido.
#[derive(Debug, Clone, PartialEq)]
pub struct EntregaDePar {
    /// `node_id` del carnet VERIFICADO del par: por él se reparten los turnos. Jamás sale de un
    /// campo del mensaje. No se enseña.
    pub nodo: String,
    /// Dueño verificado del nodo, saneado, si queda algo que enseñar.
    pub dueno: Option<String>,
    /// Id de par que asignó el bróker, saneado.
    pub par: Option<String>,
    /// La pregunta a la que contestó: con el dueño es la clave para avalar la entrega.
    pub ask_id: Option<String>,
    /// Sparks admitidos, sin dos que se vean iguales.
    pub sparks: Vec<SparkAjeno>,
}

impl EntregaDePar {
    /// Admite una entrega recién llegada. `nodo`, `dueno` y `par` son los de la sesión (el carnet y
    /// el bróker), no los que diga el documento.
    pub fn del_cable(
        nodo: &str,
        dueno: Option<&str>,
        par: Option<&str>,
        ask_id: Option<&str>,
        crudos: &[Valor],
    ) -> EntregaDePar {
        let mut sparks: Vec<SparkAjeno> = Vec::new();
        for s in crudos.iter().filter_map(SparkAjeno::del_cable) {
            if !sparks.iter().any(|x| x.se_ve_igual(&s)) {
                sparks.push(s);
            }
        }
        let origen = |t: Option<&str>| t.map(sanear_origen).filter(|t| !t.is_empty());
        EntregaDePar {
            nodo: nodo.to_owned(),
            dueno: origen(dueno),
            par: origen(par),
            ask_id: ask_id.map(str::to_owned),
            sparks,
        }
    }
}

/// Reparte `huecos` entre los nodos que entregaron `candidatos` (cada uno con el índice de su
/// entrega): por rondas, el mejor Spark que le quede a cada nodo, y dentro de la ronda por
/// similitud. Sin tope por nodo: si solo contestó uno, los llena él. Lo que se vería igual que algo
/// ya elegido no gasta hueco.
///
/// DIFERENCIA DELIBERADA CON NODE: allí se ordenaba todo por la similitud que declara cada par, y
/// uno que mintiera se quedaba con todos los huecos.
pub(super) fn repartir(
    entregas: &[EntregaDePar],
    candidatos: Vec<(usize, SparkAjeno)>,
    huecos: usize,
) -> Vec<(usize, SparkAjeno)> {
    let sim = |s: &SparkAjeno| s.visible.sim.unwrap_or(0.0);
    let mut colas: Vec<(&str, Vec<(usize, SparkAjeno)>)> = Vec::new();
    for (i, s) in candidatos {
        let nodo = entregas.get(i).map_or("", |e| e.nodo.as_str());
        match colas.iter_mut().find(|(n, _)| *n == nodo) {
            Some((_, cola)) => cola.push((i, s)),
            None => colas.push((nodo, vec![(i, s)])),
        }
    }
    let mut colas: Vec<_> = colas
        .into_iter()
        .map(|(_, mut cola)| {
            // Estable: a igual similitud, el que llegó antes.
            cola.sort_by(|a, b| sim(&b.1).total_cmp(&sim(&a.1)));
            cola.into_iter()
        })
        .collect();
    let mut elegidos: Vec<(usize, SparkAjeno)> = Vec::new();
    while elegidos.len() < huecos {
        let mut ronda: Vec<(usize, SparkAjeno)> = Vec::new();
        for cola in &mut colas {
            let nuevo =
                cola.find(|(_, s)| !elegidos.iter().chain(&ronda).any(|(_, x)| x.se_ve_igual(s)));
            ronda.extend(nuevo);
        }
        if ronda.is_empty() {
            break;
        }
        ronda.sort_by(|a, b| sim(&b.1).total_cmp(&sim(&a.1)));
        elegidos.extend(ronda);
    }
    elegidos.truncate(huecos);
    elegidos
}

/// La similitud que declara un Spark remoto: finita y en [0, 1], o `None`. Lo que se sale es un nodo
/// mintiendo para colarse arriba o un campo corrupto, y se trata como ausente. No se recalcula: no
/// tenemos el vector del Spark remoto.
fn similitud_remota(v: &Valor) -> Option<f64> {
    match v.campo("sim") {
        Some(Valor::Numero(n)) if (0.0..=1.0).contains(n) => Some(*n),
        _ => None,
    }
}

/// La experiencia (`trigger`, `lesson`) de un Spark recibido si los dos son texto.
fn experiencia(v: &Valor) -> Option<(&str, &str)> {
    Some((texto_de(v, "trigger")?, texto_de(v, "lesson")?))
}

/// ¿Tiene forma válida este Spark recibido? Es lo que cuenta el acuse de la entrega (`n` de 5.3 de
/// la especificación del relé), que forma parte del protocolo: por eso no mira si queda vacío al
/// sanearlo.
pub fn spark_con_forma_valida(v: &Valor) -> bool {
    experiencia(v).is_some()
}

/// Campo de texto de un objeto JSON, o `None` si no es objeto, falta o no es texto.
fn texto_de<'a>(v: &'a Valor, clave: &str) -> Option<&'a str> {
    v.como_objeto()
        .and_then(|o| o.obtener(clave))
        .and_then(Valor::como_texto)
}

#[cfg(test)]
mod pruebas;
