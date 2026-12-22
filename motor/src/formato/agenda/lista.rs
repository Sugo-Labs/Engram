//! Las listas de pendientes: los de una carpeta o un proyecto (con su detalle), todos (en breve), los
//! cerrados y la tanda del repaso. Recibe las filas ya elegidas y ordenadas: aquí solo se escriben.
//!
//! Puerta pública (la reexporta [`super`]): [`render_pendientes`], [`render_cercanas`],
//! [`render_todas`], [`render_cerradas`], [`render_repaso`], [`linea_de_siguientes`],
//! [`linea_de_condicion`] y [`orden_de_cierre`].

use super::etiqueta_temporal;
use crate::almacen::modelo::{Pendiente, Situacion};
use crate::almacen::pendientes::cadena::Dependiente;
use crate::almacen::pendientes::cierre::PendienteCerrada;
use crate::almacen::pendientes::estado::Espera;
use crate::almacen::IdMemoria;
use crate::compat_js::{comparar_locale, fecha_corta_local, ZonaHoraria};
use crate::pendientes::cercania::Nivel;
use crate::vocabulario::clave_de_ambito;

/// Cuántos dependientes se nombran al cerrar o reabrir uno.
const SIGUIENTES_VISIBLES: usize = 5;

/// Cómo se le pide a un modelo que cierre un pendiente al hacerlo: la orden y lo que exige.
pub fn orden_de_cierre(id: IdMemoria) -> String {
    format!("al cumplirla, con la prueba en `proof`: `pending done {id}`")
}

/// Cómo se escribe la condición de un pendiente.
pub fn linea_de_condicion(condicion: &str) -> String {
    format!("cuando: {condicion}")
}

fn fecha(ms: i64, zona: ZonaHoraria) -> String {
    fecha_corta_local(ms, zona).unwrap_or_else(|| "sin fecha".to_string())
}

/// Lo que hay que saber de un pendiente además de su título: `(event)` o su plazo, si despierta, si
/// está pospuesto, a quién o a cuál espera, de qué proyecto es y quién lo apuntó. Lo que no tiene no
/// se menciona.
fn marcas(f: &Pendiente, ahora: i64, zona: ZonaHoraria, con_proyecto: bool) -> String {
    let mut m = etiqueta_temporal(f.due_at, ahora);
    if f.wake_origin.is_some() {
        m.push_str(" · 🔔 despierta la sesión");
    }
    if let Some(hasta) = f.pospuesta_hasta.filter(|h| *h > ahora) {
        m.push_str(&format!(" · ⏸ pospuesta hasta {}", fecha(hasta, zona)));
    }
    if let Situacion::EnEspera(id) = f.situacion() {
        m.push_str(&format!(" · ⏭ después de #{id}"));
    }
    if f.espera == Espera::Usuario {
        m.push_str(" · 👤 espera al usuario");
    }
    if let Some(p) = f.project_scope.as_deref().filter(|_| con_proyecto) {
        m.push_str(&format!(" · «{p}»"));
    }
    if let Some(q) = firma(
        f.generated_by_client.as_deref(),
        f.generated_by_model.as_deref(),
    ) {
        m.push_str(&format!(" · apuntado por {q}"));
    }
    m
}

/// Con qué nombre firma quien apuntó algo: su programa o, si no se sabe, su modelo.
fn firma<'a>(cliente: Option<&'a str>, modelo: Option<&'a str>) -> Option<&'a str> {
    cliente.or(modelo).filter(|q| !q.is_empty())
}

/// Un pendiente entero: su línea y, debajo, su condición y su detalle si difiere del título.
fn completo(f: &Pendiente, ahora: i64, zona: ZonaHoraria, con_proyecto: bool) -> Vec<String> {
    let mut lineas = vec![format!(
        "📋 #{} · {} · {}",
        f.id,
        marcas(f, ahora, zona, con_proyecto),
        f.trigger
    )];
    if let Some(c) = &f.condicion {
        lineas.push(format!("↳ {}", linea_de_condicion(c)));
    }
    if !f.lesson.is_empty() && f.lesson != f.trigger {
        lineas.push(format!("↳ {}", f.lesson));
    }
    lineas
}

/// `render(rows, {now})`: los pendientes de un proyecto, con su detalle.
pub fn render_pendientes(filas: &[Pendiente], ahora: i64, zona: ZonaHoraria) -> String {
    filas
        .iter()
        .flat_map(|f| completo(f, ahora, zona, false))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Los pendientes de una carpeta, con su detalle y, si no son del propio proyecto, de cuál son. Al
/// final, cuántos quedan fuera.
pub fn render_cercanas(
    filas: &[(Nivel, Pendiente)],
    lejanas: usize,
    ahora: i64,
    zona: ZonaHoraria,
) -> String {
    let mut lineas: Vec<String> = filas
        .iter()
        .flat_map(|(nivel, f)| completo(f, ahora, zona, *nivel != Nivel::Propio))
        .collect();
    if lejanas > 0 {
        lineas.push(format!(
            "\n*(+{lejanas} en otros proyectos: `pending list` con `all: true`)*"
        ));
    }
    lineas.join("\n")
}

/// Los pendientes agrupados por clave de proyecto, con más pendientes primero y, en empate, por
/// nombre; los que no tienen proyecto, al final. El nombre es el de la fila más reciente del grupo.
pub(super) fn por_proyecto(filas: &[Pendiente]) -> Vec<(Option<&str>, Vec<&Pendiente>)> {
    let mut grupos: Vec<(Option<String>, Vec<&Pendiente>)> = Vec::new();
    for f in filas {
        let clave = clave_de_ambito(f.project_scope.as_deref());
        match grupos.iter_mut().find(|(k, _)| *k == clave) {
            Some((_, g)) => g.push(f),
            None => grupos.push((clave, vec![f])),
        }
    }
    let mut lista: Vec<(Option<&str>, Vec<&Pendiente>)> = grupos
        .into_iter()
        .map(|(clave, g)| {
            let nombre = clave.and_then(|_| mas_reciente(&g)?.project_scope.as_deref());
            (nombre, g)
        })
        .collect();
    lista.sort_by(|(na, a), (nb, b)| match (na, nb) {
        (Some(na), Some(nb)) => b.len().cmp(&a.len()).then_with(|| comparar_locale(na, nb)),
        _ => na.is_none().cmp(&nb.is_none()),
    });
    lista
}

/// La fila cambiada más tarde; en empate, la primera.
pub(super) fn mas_reciente<'a>(grupo: &[&'a Pendiente]) -> Option<&'a Pendiente> {
    grupo
        .iter()
        .copied()
        .reduce(|m, f| if f.updated_at > m.updated_at { f } else { m })
}

/// Todos los pendientes, agrupados por proyecto: solo `#id` y título.
pub fn render_todas(filas: &[Pendiente]) -> String {
    if filas.is_empty() {
        return "📋 No hay acciones pendientes.".to_string();
    }
    let mut lineas = vec![format!("📋 Pendientes en total: {}", filas.len())];
    for (proyecto, grupo) in por_proyecto(filas) {
        lineas.push(format!(
            "\n🗂 {} ({})",
            proyecto.unwrap_or("Sin proyecto"),
            grupo.len()
        ));
        lineas.extend(grupo.iter().map(|f| format!("#{} · {}", f.id, f.trigger)));
    }
    lineas.join("\n")
}

/// Los cerrados, con cómo, cuándo, quién y con qué prueba o por qué motivo.
pub fn render_cerradas(filas: &[PendienteCerrada], zona: ZonaHoraria) -> String {
    if filas.is_empty() {
        return "📋 No hay pendientes cerrados.".to_string();
    }
    let mut lineas =
        vec!["📋 Últimos cerrados (`reopen` con su id devuelve uno a la lista)".to_string()];
    for f in filas {
        let proyecto = f
            .project_scope
            .as_deref()
            .map_or_else(String::new, |p| format!(" · «{p}»"));
        let quien = f
            .cerrada_por
            .as_deref()
            .map_or_else(String::new, |q| format!(" · cerrado por {q}"));
        lineas.push(format!(
            "#{} · {} el {}{quien}{proyecto} · {}",
            f.id,
            f.cierre.como_texto(),
            fecha(f.cerrada_en, zona),
            f.trigger
        ));
        if let Some(p) = &f.prueba {
            lineas.push(format!("↳ {p}"));
        }
    }
    lineas.join("\n")
}

/// La tanda del repaso: los pendientes con su historia y qué hacer con cada uno.
pub fn render_repaso(filas: &[Pendiente], total: usize, ahora: i64, zona: ZonaHoraria) -> String {
    if filas.is_empty() {
        return "📋 No hay pendientes que repasar.".to_string();
    }
    let mut lineas = vec![format!(
        "🔎 REPASO DE PENDIENTES ({} de {total})",
        filas.len()
    )];
    for f in filas {
        lineas.push(String::new());
        lineas.extend(completo(f, ahora, zona, true));
        let revisado = match f.revisada_en {
            None => "sin revisar".to_string(),
            Some(r) => format!(
                "revisado el {}{}",
                fecha(r, zona),
                f.revisada_por
                    .as_deref()
                    .map_or_else(String::new, |q| format!(" por {q}"))
            ),
        };
        lineas.push(format!(
            "↳ apuntado el {} · {revisado}",
            fecha(f.created_at, zona)
        ));
    }
    lineas.push(INSTRUCCIONES_DE_REPASO.to_string());
    lineas.join("\n")
}

const INSTRUCCIONES_DE_REPASO: &str = "
QUÉ HACER CON CADA UNO: compruébalo tú contra el código, git o lo que se dijo. Hazlo tú, en esta conversación; no lo encargues a un subagente. No preguntes lo que puedas comprobar.
- Hecho: `done` con `proof`.
- Ya sin sentido: `cancel` con el motivo en `proof`.
- Sigue sin hacer: `edit` con su id (y `waits_for: \"user\"` si depende del usuario).
Al acabar, un resumen en tres líneas y, como mucho, tres preguntas sobre los que esperan al usuario.";

/// Los pendientes que iban después de otro, en una línea. `None` si no hay ninguno.
pub fn linea_de_siguientes(filas: &[Dependiente]) -> Option<String> {
    if filas.is_empty() {
        return None;
    }
    let mut partes: Vec<String> = filas
        .iter()
        .take(SIGUIENTES_VISIBLES)
        .map(|d| match &d.condicion {
            Some(c) => format!("#{} · {} ({})", d.id, d.trigger, linea_de_condicion(c)),
            None => format!("#{} · {}", d.id, d.trigger),
        })
        .collect();
    if filas.len() > SIGUIENTES_VISIBLES {
        partes.push(format!("y {} más", filas.len() - SIGUIENTES_VISIBLES));
    }
    Some(partes.join("; "))
}

#[cfg(test)]
#[path = "pruebas_lista.rs"]
pub(super) mod pruebas;
