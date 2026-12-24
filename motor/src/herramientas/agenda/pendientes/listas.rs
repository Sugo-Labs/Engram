//! `list` y `review`: qué pendientes se enseñan y en qué orden. Lo que se ve de cada uno es de
//! [`crate::formato::agenda`]; cuáles tocan en esta carpeta, de [`crate::pendientes::cercania`].
//!
//! Puerta pública (dentro de la familia): [`list`] y [`review`].

use super::super::super::contexto::{Base, Contexto};
use super::super::super::respuesta::Respuesta;
use super::{marcado, FECHA_INVALIDA};
use crate::almacen::modelo::Pendiente;
use crate::almacen::nombres_proyecto::{leer_nombres, NombresDeProyecto};
use crate::almacen::pendientes::cierre::listar_cerradas;
use crate::almacen::pendientes::listar_pendientes;
use crate::compat_js::recortar_js;
use crate::error::ErrorAlmacen;
use crate::formato::agenda::{
    indice_de_ambitos, otros_ambitos, render_cercanas, render_cerradas, render_pendientes,
    render_repaso, render_todas,
};
use crate::json::Valor;
use crate::pendientes::cercania::{DiscoReal, Lugar, Nivel};
use crate::pendientes::eleccion::{es_atrasado, se_puede_repasar};

/// Cuántos cerrados enseña `closed: true`.
pub(crate) const CERRADOS_VISIBLES: u32 = 20;
/// Tanda del repaso: lo que se comprueba de una sentada.
const TANDA_DE_REPASO: usize = 10;

fn nombres_de<B: Base>(cx: &Contexto<'_, B>) -> Result<NombresDeProyecto, ErrorAlmacen> {
    cx.base.con(|a| a.leer(leer_nombres))
}

/// Proyecto de la llamada (el pedido, el del canal o el del proceso), con su nombre vigente.
fn ambito_de<B: Base>(
    cx: &Contexto<'_, B>,
    args: &Valor,
    nombres: &NombresDeProyecto,
) -> Option<String> {
    let dado = cx.ambito.scope_de_llamada(args.campo("project_scope"), || {
        cx.entorno.ambito_local.clone()
    });
    nombres.vigente(dado.as_deref())
}

/// ¿Pide un proyecto concreto? Entonces la carpeta de la sesión no pinta nada.
fn pide_proyecto(args: &Valor) -> bool {
    args.campo("project_scope")
        .and_then(Valor::como_texto)
        .is_some_and(|t| !recortar_js(t).is_empty())
}

/// El lugar de la sesión, si el canal dijo en qué carpeta está. Mira el disco: se llama fuera del
/// almacén.
fn lugar_de<B: Base>(
    cx: &Contexto<'_, B>,
    args: &Valor,
    nombres: &NombresDeProyecto,
) -> Option<Lugar> {
    let carpeta = cx.origen.carpeta.as_deref()?;
    (!pide_proyecto(args)).then(|| {
        Lugar::nuevo(
            nombres,
            ambito_de(cx, args, nombres).as_deref(),
            Some(carpeta),
            cx.entorno.directorio_personal.as_deref(),
            &DiscoReal,
        )
    })
}

fn todas<B: Base>(cx: &Contexto<'_, B>) -> Result<Vec<Pendiente>, ErrorAlmacen> {
    let ahora = cx.ahora;
    cx.base
        .con(|a| a.leer(|l| listar_pendientes(l, None, ahora)))
}

/// Las que todavía no tocan, al final: las que esperan a otra y luego las pospuestas, por fecha. El
/// resto conserva su orden.
pub(crate) fn las_que_no_tocan_al_final<T>(
    filas: &mut [T],
    fila: impl Fn(&T) -> &Pendiente,
    ahora: i64,
) {
    filas.sort_by_key(|x| {
        let p = fila(x);
        match p.pospuesta_hasta.filter(|_| p.pospuesta_en(ahora)) {
            Some(hasta) => (2, hasta),
            None => (i32::from(p.esperando_a.is_some()), 0),
        }
    });
}

/// `list`: los de esta carpeta con su detalle; con `all`, todos en breve; con `closed`, los últimos
/// cerrados.
pub(super) fn list<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let hecho = if marcado(args, "closed") {
        cerrados(cx)
    } else if marcado(args, "all") {
        todas(cx).map(|filas| {
            let filas: Vec<Pendiente> = filas
                .into_iter()
                .filter(|f| !f.es_senal_de_limite())
                .collect();
            Respuesta::Texto(render_todas(&filas))
        })
    } else {
        nombres_de(cx).and_then(|nombres| match lugar_de(cx, args, &nombres) {
            Some(lugar) => de_esta_carpeta(cx, args, &nombres, &lugar),
            None => de_un_proyecto(cx, args, &nombres),
        })
    };
    hecho.unwrap_or_else(|e| Respuesta::Error(format!("pending list: {}", e.mensaje_cliente())))
}

fn cerrados<B: Base>(cx: &Contexto<'_, B>) -> Result<Respuesta, ErrorAlmacen> {
    let filas = cx
        .base
        .con(|a| a.leer(|l| listar_cerradas(l, CERRADOS_VISIBLES)))?;
    Ok(Respuesta::Texto(render_cerradas(&filas, cx.entorno.zona)))
}

fn de_esta_carpeta<B: Base>(
    cx: &Contexto<'_, B>,
    args: &Valor,
    nombres: &NombresDeProyecto,
    lugar: &Lugar,
) -> Result<Respuesta, ErrorAlmacen> {
    let (mut cercanas, lejanas): (Vec<_>, Vec<_>) = todas(cx)?
        .into_iter()
        .filter(|f| !f.es_senal_de_limite())
        .map(|f| {
            let nivel = lugar.nivel(f.project_scope.as_deref(), f.carpeta_origen.as_deref());
            (nivel, f)
        })
        .partition(|(nivel, _)| nivel.es_cercano());
    if cercanas.is_empty() {
        let lejanas: Vec<Pendiente> = lejanas.into_iter().map(|(_, f)| f).collect();
        return Ok(ninguna_aqui(cx, args, nombres, &lejanas));
    }
    las_que_no_tocan_al_final(&mut cercanas, |(_, f)| f, cx.ahora);
    Ok(Respuesta::Texto(render_cercanas(
        &cercanas,
        lejanas.len(),
        cx.ahora,
        cx.entorno.zona,
    )))
}

/// Las de un proyecto y las globales: lo que se pide con `project_scope`, y lo que hay cuando el
/// canal no dice la carpeta.
fn de_un_proyecto<B: Base>(
    cx: &Contexto<'_, B>,
    args: &Valor,
    nombres: &NombresDeProyecto,
) -> Result<Respuesta, ErrorAlmacen> {
    let ambito = ambito_de(cx, args, nombres);
    let ahora = cx.ahora;
    let mut propias = cx
        .base
        .con(|a| a.leer(|l| listar_pendientes(l, ambito.as_deref(), ahora)))?;
    if propias.is_empty() {
        return Ok(ninguna_aqui(cx, args, nombres, &todas(cx)?));
    }
    las_que_no_tocan_al_final(&mut propias, |f| f, ahora);
    Ok(Respuesta::Texto(render_pendientes(
        &propias,
        ahora,
        cx.entorno.zona,
    )))
}

/// Sin nada aquí: el índice de los otros proyectos, para que no parezca que no hay nada en ninguno.
fn ninguna_aqui<B: Base>(
    cx: &Contexto<'_, B>,
    args: &Valor,
    nombres: &NombresDeProyecto,
    filas: &[Pendiente],
) -> Respuesta {
    let otros = otros_ambitos(filas, ambito_de(cx, args, nombres).as_deref());
    if otros.is_empty() {
        return Respuesta::Texto("📋 No hay acciones pendientes.".to_string());
    }
    let total: usize = otros.iter().map(|g| g.cuenta).sum();
    let Some(indice) = indice_de_ambitos(&otros, cx.entorno.zona) else {
        return Respuesta::Error(format!("pending list: {FECHA_INVALIDA}"));
    };
    Respuesta::Texto(format!(
        "📋 No hay acciones pendientes en este proyecto.\n\n🗂 Pendientes vivas en OTROS proyectos ({total}):\n{indice}\n\n*si buscas una de estas, repite `pending list` con su `project_scope`*"
    ))
}

/// `review`: una tanda para repasar. Primero los atrasados, que son los que cuenta el ofrecimiento del
/// repaso; luego lo que nadie ha revisado y es más antiguo. Con `project_scope`, solo ese proyecto; sin
/// él, los de esta carpeta; con `all`, todos, también los que hoy no toca repasar.
pub(super) fn review<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let nombres = match nombres_de(cx) {
        Ok(n) => n,
        Err(e) => return Respuesta::Error(format!("pending review: {}", e.mensaje_cliente())),
    };
    let lugar = lugar_de(cx, args, &nombres);
    let clave = nombres.clave_vigente(ambito_de(cx, args, &nombres).as_deref());
    let ahora = cx.ahora;
    let entra = |f: &Pendiente| {
        if marcado(args, "all") {
            return true;
        }
        if !se_puede_repasar(f, ahora) {
            return false;
        }
        let proyecto = f.project_scope.as_deref();
        match &lugar {
            Some(l) => l.nivel(proyecto, f.carpeta_origen.as_deref()).es_cercano(),
            None if pide_proyecto(args) => nombres.clave_vigente(proyecto) == clave,
            None => {
                Lugar::nuevo(&nombres, clave.as_deref(), None, None, &DiscoReal)
                    .nivel(proyecto, None)
                    == Nivel::Propio
            }
        }
    };
    let mut filas = match todas(cx) {
        Ok(f) => f,
        Err(e) => return Respuesta::Error(format!("pending review: {}", e.mensaje_cliente())),
    };
    filas.retain(|f| !f.es_senal_de_limite() && entra(f));
    filas.sort_by_key(|f| (!es_atrasado(f, ahora), f.revisada_en, f.created_at, f.id));
    let total = filas.len();
    filas.truncate(TANDA_DE_REPASO);
    Respuesta::Texto(render_repaso(&filas, total, ahora, cx.entorno.zona))
}
