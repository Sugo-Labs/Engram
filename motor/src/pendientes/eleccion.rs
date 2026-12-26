//! Qué pendientes se le dicen al usuario en el primer mensaje, cuáles van solo para el modelo y en
//! qué orden. Pura: recibe las filas, su cercanía y su parecido ya medidos, y el instante.
//!
//! El orden persigue dos cosas: que lo urgente y lo que se parece a lo que se pide salga primero, y
//! que con cuarenta en la lista los cinco huecos no los ocupen siempre los mismos. Por eso lo que no
//! tiene prioridad rota por la fecha en que se dijo, y un vencido o uno que espera respuesta solo pasan
//! delante hasta que se dicen.
//!
//! El parecido no cierra ni afirma nada: solo ordena. Desde cuánto cuenta depende de la cercanía
//! ([`Exigencia`]): lo que no es de aquí tiene que parecerse mucho más para salir.
//!
//! Puerta pública: [`Candidato`], [`reunir`], [`Exigencia`], [`anotar_parecidos`],
//! [`conviene_medir_parecido`], [`elegir`], [`Eleccion`], [`Titular`], [`Dicho`], [`mas_parecidos`],
//! [`anotar_sin_decir`], [`se_puede_repasar`] y [`es_atrasado`].

use std::cmp::Ordering;
use std::collections::HashMap;

use super::cercania::{Lugar, Nivel};
use crate::almacen::modelo::{Pendiente, Situacion};
use crate::almacen::pendientes::cadena::Relevo;
use crate::almacen::pendientes::estado::Espera;
use crate::almacen::IdMemoria;
use crate::vocabulario::clave_de_ambito;

const HORA_MS: i64 = 60 * 60 * 1000;
const DIA_MS: i64 = 24 * HORA_MS;

/// Cuántos se le dicen al usuario, como mucho.
const HUECOS: usize = 5;
/// Cuántas notas con condición recibe el modelo aparte.
const HUECOS_PARA_TI: usize = 5;
/// Uno con hora no se menciona hasta que le falta esto.
const ANTELACION_MS: i64 = 24 * HORA_MS;
/// Veces dicho sin que nadie haga nada desde las que se pregunta qué hacer con él.
const VECES_IGNORADO: i64 = 3;
/// Cuántos atrasados hacen falta para ofrecer el repaso.
const ATRASADOS_PARA_REPASO: usize = 10;
/// Desde qué edad es un atrasado.
const EDAD_DE_ATRASADO_MS: i64 = 14 * DIA_MS;
/// Cuánto vale una revisión, y cada cuánto se ofrece el repaso.
const VIGENCIA_DE_REPASO_MS: i64 = 30 * DIA_MS;

/// Las prioridades que no ceden su hueco a un ignorado: un relevo (o uno que se quedó sin decir), el que
/// le ha llegado el día y uno que se parece a lo que se pide.
const PRIORIDAD_FIJA: u8 = 2;

/// Un pendiente vivo visto desde la carpeta de una sesión.
#[derive(Debug, Clone)]
pub struct Candidato {
    /// La fila con su estado.
    pub fila: Pendiente,
    /// Cómo de cerca está.
    pub nivel: Nivel,
    /// Si ya toca porque se cerró el que tenía delante.
    pub relevo: Option<Relevo>,
    /// Parecido con lo que se busca, si llega a lo que exige su cercanía ([`anotar_parecidos`]).
    pub parecido: Option<f64>,
    /// Ya se le dio al asistente en esta sesión y el turno se cortó sin que lo dijera
    /// ([`anotar_sin_decir`]). Su fecha dice que está dicho, y es falso.
    pub sin_decir: bool,
}

impl Candidato {
    /// Identificador del pendiente.
    pub fn id(&self) -> IdMemoria {
        self.fila.id
    }

    /// ¿Es del modelo comprobar cuándo toca?
    fn con_condicion(&self) -> bool {
        self.fila.situacion() == Situacion::ConCondicion
    }

    /// ¿Se puede sacar hoy? Fuera los que esperan a otro, los pospuestos y los de hora lejana.
    fn toca(&self, ahora: i64) -> bool {
        self.fila.esperando_a.is_none()
            && !self.fila.pospuesta_en(ahora)
            && self
                .fila
                .due_at
                .is_none_or(|d| d <= ahora.saturating_add(ANTELACION_MS))
    }

    /// ¿Tiene sitio en esta carpeta? Lo que no es de aquí, solo si se parece; una nota con condición
    /// de otra carpeta, ni así: el rescate es para lo que pide el usuario, no para lo que comprueba
    /// el modelo.
    fn viene_al_caso(&self) -> bool {
        self.sin_decir
            || self.nivel.es_cercano()
            || (self.parecido.is_some() && !(self.nivel == Nivel::Lejano && self.con_condicion()))
    }

    /// ¿Ha llegado su hora o su día y no se ha dicho desde entonces?
    fn le_llego_el_dia(&self, ahora: i64) -> Option<i64> {
        // De las dos fechas, la última que ya ha pasado: la otra puede ser aún futura.
        let dia = [self.fila.due_at, self.fila.pospuesta_hasta]
            .into_iter()
            .flatten()
            .filter(|d| *d <= ahora)
            .max()?;
        self.fila.dicha_en.is_none_or(|d| d < dia).then_some(dia)
    }

    /// Orden de rotación: antes los que nunca se han dicho (el más reciente primero), luego los que
    /// hace más que no se dicen.
    fn turno(&self) -> (bool, i64, IdMemoria) {
        match self.fila.dicha_en {
            None => (false, self.fila.created_at.saturating_neg(), self.id()),
            Some(d) => (true, d, self.id()),
        }
    }

    /// Prioridad de más a menos; en empate decide [`Candidato::turno`].
    fn prioridad(&self, ahora: i64) -> (u8, i64) {
        if self.sin_decir || self.relevo.is_some() {
            (0, 0)
        } else if let Some(dia) = self.le_llego_el_dia(ahora) {
            (1, dia)
        } else if self.parecido.is_some() {
            (2, 0)
        } else if self.fila.espera == Espera::Usuario && self.fila.dicha_en.is_none() {
            (3, 0)
        } else {
            (4, 0)
        }
    }
}

/// Los pendientes vivos vistos desde `lugar`. Las señales de límite de uso no son encargos: no entran.
pub fn reunir(filas: Vec<Pendiente>, lugar: &Lugar, relevos: Vec<Relevo>) -> Vec<Candidato> {
    let mut relevos: HashMap<IdMemoria, Relevo> = relevos.into_iter().map(|r| (r.id, r)).collect();
    filas
        .into_iter()
        .filter(|f| !f.es_senal_de_limite())
        .map(|fila| Candidato {
            nivel: lugar.nivel(
                fila.project_scope.as_deref(),
                fila.carpeta_origen.as_deref(),
            ),
            relevo: relevos.remove(&fila.id),
            parecido: None,
            sin_decir: false,
            fila,
        })
        .collect()
}

/// Desde qué parecido cuenta un pendiente. Los valores son anclajes medidos del embebedor activo
/// (`recall::anclajes`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Exigencia {
    /// Para los que tienen que ver con la carpeta (por su proyecto o porque nacieron en ella).
    pub cerca: f64,
    /// Para los demás; `None`, no cuentan.
    pub lejos: Option<f64>,
}

impl Exigencia {
    /// El menor parecido que le sirve a alguien.
    pub fn minimo(&self) -> f64 {
        self.lejos.map_or(self.cerca, |l| l.min(self.cerca))
    }

    fn para(&self, nivel: Nivel) -> Option<f64> {
        match nivel {
            Nivel::Propio | Nivel::Dentro | Nivel::Encima | Nivel::NacioAqui => Some(self.cerca),
            Nivel::Lejano => self.lejos,
        }
    }
}

/// Anota en cada candidato su parecido, solo si llega a lo que exige su cercanía.
pub fn anotar_parecidos(
    candidatos: &mut [Candidato],
    parecidos: &HashMap<IdMemoria, f64>,
    exigencia: &Exigencia,
) {
    for c in candidatos {
        let minimo = exigencia.para(c.nivel);
        c.parecido = parecidos
            .get(&c.id())
            .copied()
            .filter(|p| minimo.is_some_and(|m| *p >= m));
    }
}

/// Anota cuáles se dieron para decir y no se dijeron: vuelven a salir los mismos.
pub fn anotar_sin_decir(candidatos: &mut [Candidato], ids: &[IdMemoria]) {
    for c in candidatos {
        c.sin_decir = ids.contains(&c.id());
    }
}

/// ¿Cambiaría algo saber a cuáles se parece el mensaje? Medirlo cuesta embeberlo.
pub fn conviene_medir_parecido(candidatos: &[Candidato], ahora: i64) -> bool {
    let mut para_decir = 0usize;
    let mut para_ti = 0usize;
    for c in candidatos.iter().filter(|c| c.toca(ahora)) {
        if !c.nivel.es_cercano() {
            return true;
        }
        if c.con_condicion() {
            para_ti += 1;
        } else {
            para_decir += 1;
        }
    }
    para_decir > HUECOS || para_ti > HUECOS_PARA_TI
}

/// Uno que hay que decirle al usuario.
#[derive(Debug, Clone, Copy)]
pub struct Dicho<'a> {
    /// Cuál.
    pub candidato: &'a Candidato,
    /// Se le ha dicho ya varias veces sin respuesta: hay que preguntarle qué hace con él.
    pub preguntar: bool,
}

/// De quién es la lista de una carpeta: con qué nombre se titula.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Titular<'a> {
    /// De la carpeta de la sesión: lo suyo no nombra ningún proyecto.
    #[default]
    Carpeta,
    /// De este proyecto.
    Proyecto(&'a str),
    /// De varios. La carpeta solo los agrupa: su nombre no es el de ninguno.
    Varios,
}

/// Lo elegido para el primer mensaje.
#[derive(Debug, Clone, Default)]
pub struct Eleccion<'a> {
    /// De quién son los de esta carpeta.
    pub titular: Titular<'a>,
    /// Los que se le dicen al usuario.
    pub dichos: Vec<Dicho<'a>>,
    /// Las notas con condición que comprueba el modelo.
    pub para_ti: Vec<&'a Candidato>,
    /// Los demás de esta carpeta, para que el modelo los reconozca.
    pub resto: Vec<&'a Candidato>,
    /// Cuántos hay vivos en esta carpeta.
    pub total: usize,
    /// Cuántos atrasados hay si toca ofrecer el repaso.
    pub repaso: Option<usize>,
}

/// Reparte los candidatos. `repaso_ofrecido_en` es la última vez que se ofreció el repaso.
pub fn elegir(
    candidatos: &[Candidato],
    ahora: i64,
    repaso_ofrecido_en: Option<i64>,
) -> Eleccion<'_> {
    let cercanos = || candidatos.iter().filter(|c| c.nivel.es_cercano());
    let mut de_hoy: Vec<&Candidato> = candidatos
        .iter()
        .filter(|c| c.toca(ahora) && c.viene_al_caso())
        .collect();
    de_hoy.sort_by(|a, b| por_prioridad(a, b, ahora));
    let (mut para_ti, normales): (Vec<_>, Vec<_>) =
        de_hoy.into_iter().partition(|c| c.con_condicion());
    para_ti.truncate(HUECOS_PARA_TI);

    let atrasados = cercanos().filter(|c| es_atrasado(&c.fila, ahora)).count();
    let repaso = (atrasados >= ATRASADOS_PARA_REPASO
        && !normales.is_empty()
        && caduco(repaso_ofrecido_en, ahora))
    .then_some(atrasados);

    let dichos = con_hueco_para_un_ignorado(&normales, repaso.is_some(), ahora);
    let elegidos: Vec<IdMemoria> = dichos
        .iter()
        .map(|d| d.candidato.id())
        .chain(para_ti.iter().map(|c| c.id()))
        .collect();
    let mut resto: Vec<&Candidato> = cercanos().filter(|c| !elegidos.contains(&c.id())).collect();
    resto.sort_by(|a, b| por_prioridad(a, b, ahora));
    Eleccion {
        titular: titular_de(cercanos),
        dichos,
        para_ti,
        resto,
        total: cercanos().count(),
        repaso,
    }
}

/// Manda el proyecto de la propia carpeta. Si no tiene nada suyo, el de lo que hay a su alrededor,
/// siempre que sea uno solo.
fn titular_de<'a, I: Iterator<Item = &'a Candidato>>(cercanos: impl Fn() -> I) -> Titular<'a> {
    let proyecto = |c: &'a Candidato| {
        let nombre = c.fila.project_scope.as_deref()?;
        Some((clave_de_ambito(Some(nombre))?, nombre))
    };
    let propios = || cercanos().filter(|c| c.nivel == Nivel::Propio);
    if propios().next().is_some() {
        return propios()
            .find_map(proyecto)
            .map_or(Titular::Carpeta, |(_, nombre)| Titular::Proyecto(nombre));
    }
    let mut de_alrededor = cercanos().filter_map(proyecto);
    let Some((clave, nombre)) = de_alrededor.next() else {
        return Titular::Carpeta;
    };
    if de_alrededor.all(|(otra, _)| otra == clave) {
        Titular::Proyecto(nombre)
    } else {
        Titular::Varios
    }
}

/// Los primeros de `normales`, con el último hueco para el ignorado que hace más que no se dice si no
/// ha entrado por su orden. Si ese hueco es de uno con [`PRIORIDAD_FIJA`], espera a otra sesión. Con el
/// repaso delante no se pregunta por ninguno: ya se ofrece verlos todos.
fn con_hueco_para_un_ignorado<'a>(
    normales: &[&'a Candidato],
    hay_repaso: bool,
    ahora: i64,
) -> Vec<Dicho<'a>> {
    let mut elegidos: Vec<&Candidato> = normales.iter().copied().take(HUECOS).collect();
    let ignorado = normales
        .iter()
        .copied()
        .filter(|c| !hay_repaso && c.fila.veces_dicha >= VECES_IGNORADO)
        .min_by_key(|c| c.turno());
    if let Some(i) = ignorado.filter(|i| !elegidos.iter().any(|c| c.id() == i.id())) {
        if let Some(ultimo) = elegidos
            .last_mut()
            .filter(|c| c.prioridad(ahora).0 > PRIORIDAD_FIJA)
        {
            *ultimo = i;
        }
    }
    elegidos
        .into_iter()
        .map(|candidato| Dicho {
            candidato,
            preguntar: ignorado.is_some_and(|i| i.id() == candidato.id()),
        })
        .collect()
}

fn por_prioridad(a: &Candidato, b: &Candidato, ahora: i64) -> Ordering {
    a.prioridad(ahora)
        .cmp(&b.prioridad(ahora))
        .then_with(|| por_parecido(a, b))
        .then_with(|| a.turno().cmp(&b.turno()))
}

/// Más parecido primero; sin parecido, al final.
fn por_parecido(a: &Candidato, b: &Candidato) -> Ordering {
    let p = |c: &Candidato| c.parecido.unwrap_or(f64::NEG_INFINITY);
    p(b).total_cmp(&p(a))
}

/// ¿Tiene sentido repasarlo hoy? No mientras espera a otro, está pospuesto o le falta para su hora: ya
/// hay una decisión tomada sobre cuándo toca.
pub fn se_puede_repasar(fila: &Pendiente, ahora: i64) -> bool {
    fila.esperando_a.is_none()
        && !fila.pospuesta_en(ahora)
        && fila.due_at.is_none_or(|d| d <= ahora)
}

/// ¿Es de los que hay que repasar? Los cuenta el ofrecimiento y son los primeros que da `review`.
pub fn es_atrasado(fila: &Pendiente, ahora: i64) -> bool {
    se_puede_repasar(fila, ahora)
        && fila.created_at < ahora.saturating_sub(EDAD_DE_ATRASADO_MS)
        && caduco(fila.revisada_en, ahora)
}

/// ¿No ha pasado nunca, o hace más de [`VIGENCIA_DE_REPASO_MS`]?
fn caduco(cuando: Option<i64>, ahora: i64) -> bool {
    cuando.is_none_or(|c| c < ahora.saturating_sub(VIGENCIA_DE_REPASO_MS))
}

/// Los `n` que más se parecen a lo que se busca, de más a menos. Entran también los pospuestos (se
/// pueden haber cumplido antes de su día), pero no los que esperan a otro, que aún no tocan, ni las
/// notas con condición de otra carpeta.
pub fn mas_parecidos(candidatos: &[Candidato], n: usize) -> Vec<&Candidato> {
    let mut lista: Vec<&Candidato> = candidatos
        .iter()
        .filter(|c| c.parecido.is_some() && c.viene_al_caso() && c.fila.esperando_a.is_none())
        .collect();
    lista.sort_by(|a, b| por_parecido(a, b).then_with(|| a.turno().cmp(&b.turno())));
    lista.truncate(n);
    lista
}

#[cfg(test)]
#[path = "pruebas_eleccion.rs"]
pub(crate) mod pruebas;
