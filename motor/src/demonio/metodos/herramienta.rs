//! `tool.call`: despacho de una herramienta MCP.
//!
//! Orden de las comprobaciones (el de Node, observable en los códigos de error):
//! 1. `params.name` de texto no vacío, si no `bad_request` «falta params.name».
//! 2. `params.session_id` de texto no vacío, si no `bad_request` «falta params.session_id
//!    (obligatorio en tool.call)».
//! 3. `engram_reload` equivale a `admin.reload`, se decide ANTES de mirar la lista (así responde
//!    aunque no se anuncie).
//! 4. Nombre fuera de la lista anunciada: `unknown_tool` (antes del despacho, para dar el código
//!    estable en vez de un `isError` que el cliente confundiría con un fallo de la herramienta).
//!    Antes de crear sesión, una clave que el esquema de la herramienta no declara es un error de la
//!    herramienta (`isError`) y no se ejecuta nada ([`herramientas::validar_claves`]).
//! 5. Se resuelve (y crea) la sesión y, si la clave `client_scope` viaja, se fija su scope. La
//!    presencia de la clave importa: ausente = host anterior a 4.10.0 y no se toca; con `null` o
//!    vacío el cliente AFIRMA «sin proyecto». `client_cwd` (carpeta de trabajo) y `client_id`
//!    (programa) son opcionales: si faltan o no valen, la sesión sigue con lo que supiera.
//! 6. Despacho. `get_adn` se sirve aquí (no toca la base); las demás herramientas anunciadas
//!    (todas portadas al marco común, [`crate::herramientas`]) se ejecutan con el contexto de la
//!    sesión; `not_implemented` queda solo para un nombre que el marco aún no conozca. Los
//!    errores de la propia herramienta viajan DENTRO del resultado (`isError`), no como error del
//!    protocolo (que se reserva para fallos fuera del despacho).
//!
//! Contexto de una herramienta del marco: el almacén del demonio, quien embebe documentos y
//! consultas y quien reordena ([`crate::demonio::opciones::Documentos`], `Consultas` y
//! `Reordenador`; sin modelos, los dobles «no disponible»), la colmena (el puente del demonio,
//! [`crate::demonio::colmena::ColmenaDelDemonio`]), el entorno leído de la configuración del demonio, el ámbito, el tope del
//! supersede automático y el estado del render escalonado de la SESIÓN, la comprobación de
//! ficheros del proceso y el instante de la llamada (leído UNA vez aquí). Sus efectos los escribe este método:
//! las líneas al registro del demonio (donde Node escribía por `stderr`), los eventos al canario con
//! el instante y el pid de este proceso, y el espejo de preferencias del usuario con la identidad
//! del corpus de este demonio (su base).
//!
//! Ámbito local de una sesión que no informó el suyo: el de Node en el demonio
//! (`resolveProjectScope({cwd: ''})`): `ENGRAM_PROJECT_SCOPE` o «sin proyecto». La carpeta de
//! trabajo del demonio es la de la instalación y estamparía «Engram» a todas las sesiones.
//!
//! Puerta pública: [`tool_call`].

use super::admin::{no_implementado, respuesta_reload};
use super::texto_recortado;
use crate::adn::compositor::{render_bloque, Seleccion};
use crate::adn::Adn;
use crate::almacen::preferencias::{Conjunto, Parte, Revision};
use crate::almacen::IdMemoria;
use crate::compat_js::ahora_ms;
use crate::demonio::estado::Estado;
use crate::demonio::herramientas;
use crate::demonio::opciones::Opciones;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::demonio::sesiones::{nombre_de_cliente, Ambito, Sesiones};
use crate::error::{ErrorAlmacen, ErrorTuberia};
use crate::espejo_preferencias::regenerar_de_base;
use crate::herramientas::respuesta::forma_mcp;
use crate::herramientas::{
    ejecutar, Contexto, EntornoHerramientas, Herramienta, PresupuestoAuto, SesionDePreferencias,
    SesionDeRender,
};
use crate::hooks::canario::registrar_evento;
use crate::json::Valor;
use crate::recall::anclajes::umbrales_organicos;
use crate::rutas::ajena::carpeta_ajena;
use crate::rutas::Rutas;
use crate::salud::Mundo;
use crate::tuberia::{resolver_ambito, ContextoRutas};
use std::collections::HashSet;
use std::path::Path;

/// `kind` de `get_adn`: cualquier valor que no sea uno de los tres cae a `all`.
fn seleccion(args: Option<&Valor>) -> Seleccion {
    match args
        .and_then(|a| a.campo("kind"))
        .and_then(Valor::como_texto)
    {
        Some("reflex") => Seleccion::Reflejos,
        Some("reference") => Seleccion::Referencia,
        _ => Seleccion::Todo,
    }
}

/// `get_adn`: el genoma, leído del disco en cada llamada (editar `recursos/adn.json` lo
/// reemplaza sin reiniciar), con el MISMO render que el empuje del hook de arranque: dos
/// renders driftearían.
fn get_adn(p: &Peticion, args: Option<&Valor>) -> Valor {
    match Adn::de_raiz(&p.estado.opciones.raiz) {
        Ok(adn) => forma_mcp(
            format!(
                "**🧬 ADN DE SUGO ENGRAM v{}**\n\n{}",
                adn.version,
                render_bloque(&adn, seleccion(args))
            ),
            false,
        ),
        Err(e) => forma_mcp(format!("get_adn: {e}"), true),
    }
}

/// `tool.call`.
///
/// # Errors
///
/// [`ErrorTuberia::BadRequest`] si falta `params.name` o `params.session_id`;
/// [`ErrorTuberia::UnknownTool`] si la herramienta no se anuncia; [`ErrorTuberia::NotImplemented`]
/// si está anunciada pero no tiene manejador; [`ErrorTuberia::Internal`] si el fichero de
/// herramientas es ilegible.
pub fn tool_call(p: &Peticion) -> Resultado {
    let nombre = match p.params.campo("name") {
        Some(Valor::Texto(n)) if !n.is_empty() => n.as_str(),
        _ => return Err(ErrorTuberia::BadRequest("falta params.name".to_string())),
    };
    let session_id = match p.params.campo("session_id") {
        Some(Valor::Texto(s)) if !s.is_empty() => s.as_str(),
        _ => {
            return Err(ErrorTuberia::BadRequest(
                "falta params.session_id (obligatorio en tool.call)".to_string(),
            ))
        }
    };
    if nombre == "engram_reload" {
        return Ok(respuesta_reload());
    }
    let conocida =
        herramientas::existe(nombre).map_err(|e| ErrorTuberia::Internal(e.to_string()))?;
    if !conocida {
        return Err(ErrorTuberia::UnknownTool(format!(
            "tool no registrada: {nombre}"
        )));
    }
    // Clave ajena = error de la herramienta ANTES de crear sesión o escribir nada: una clave mal
    // nombrada (`detalle` por `detail`) perdía el texto sin aviso. Ver `validar_claves`.
    let args = p.params.campo("args");
    if let Err(mensaje) = herramientas::validar_claves(nombre, args) {
        return Ok(forma_mcp(mensaje, true));
    }
    let ambito = p
        .params
        .campo("client_scope")
        .map(|v| Ambito::desde_normalizado(texto_recortado(Some(v))));
    let texto = |campo: &str| p.params.campo(campo).and_then(Valor::como_texto);
    let carpeta = texto("client_cwd").and_then(carpeta_ajena);
    let cliente = texto("client_id").and_then(nombre_de_cliente);
    p.estado.sesiones.resolver(session_id, |s| {
        if let Some(a) = ambito {
            s.ambito = a;
        }
        if let Some(c) = carpeta {
            s.origen.carpeta = Some(c.to_owned());
        }
        if cliente.is_some() {
            s.origen.cliente = cliente;
        }
    });
    // Despacho en vuelo: mientras no baje a 0, la descarga de modelos no libera nada (un cálculo
    // en curso con su modelo liberado debajo casca en nativo, y el cliente puede haberse ido ya).
    let _despacho = p.estado.despacho();
    if nombre == "get_adn" {
        return Ok(get_adn(p, args));
    }
    match Herramienta::desde_nombre(nombre) {
        Some(h) => Ok(del_marco(p, h, session_id, args)),
        None => Err(no_implementado(&format!("tool {nombre}"))),
    }
}

/// El tope del supersede automático de una sesión: cada consulta pasa por el mapa de sesiones
/// (bajo su cerrojo), así que comprobar y gastar es atómico entre llamadas de la misma sesión.
struct PresupuestoDeSesion<'a> {
    sesiones: &'a Sesiones,
    id: &'a str,
}

impl PresupuestoAuto for PresupuestoDeSesion<'_> {
    fn limites(&self) -> (u32, u32) {
        self.sesiones.resolver(self.id, |s| {
            (s.auto_supersede.max, s.auto_supersede.verdad_minima)
        })
    }
    fn reservar(&self) -> bool {
        self.sesiones.resolver(self.id, |s| {
            let a = &mut s.auto_supersede;
            let libre = a.aplicados < a.max;
            if libre {
                a.aplicados += 1;
            }
            libre
        })
    }
    fn devolver(&self) {
        self.sesiones.resolver(self.id, |s| {
            let a = &mut s.auto_supersede;
            a.aplicados = a.aplicados.saturating_sub(1);
        });
    }
}

/// El estado del render escalonado de una sesión, en su registro del mapa (cada consulta pasa por su
/// cerrojo).
struct RenderDeSesion<'a> {
    sesiones: &'a Sesiones,
    id: &'a str,
}

impl SesionDeRender for RenderDeSesion<'_> {
    fn servidos(&self) -> HashSet<IdMemoria> {
        self.sesiones.resolver(self.id, |s| s.ids_servidos.clone())
    }
    fn cabecera_mostrada(&self) -> bool {
        self.sesiones.resolver(self.id, |s| s.cabecera_mostrada)
    }
    fn anotar(&self, completos: &[IdMemoria]) {
        self.sesiones.resolver(self.id, |s| {
            s.ids_servidos.extend(completos.iter().copied());
            s.cabecera_mostrada = true;
        });
    }
}

/// Identidad y repaso de preferencias de una sesión MCP, en su registro del mapa de sesiones (cada
/// consulta pasa por su cerrojo, así que anotar y exigir son atómicos entre llamadas de la sesión).
struct PreferenciasDeSesion<'a> {
    sesiones: &'a Sesiones,
    id: &'a str,
}

impl SesionDePreferencias for PreferenciasDeSesion<'_> {
    fn identificador(&self) -> &str {
        self.id
    }
    fn anotar_repaso(&self, capa: &str, revision: Revision, parte: Parte) {
        self.sesiones
            .resolver(self.id, |s| s.repaso.anotar(capa, revision, parte));
    }
    fn exigir_repaso(&self, conjunto: &Conjunto) -> Result<(), ErrorAlmacen> {
        self.sesiones
            .resolver(self.id, |s| s.repaso.exigir(conjunto))
    }
}

/// El entorno resuelto de las herramientas desde la configuración del demonio. Dueño único: lo usan
/// las herramientas y los eventos de hook (que componen el mismo recall y la misma agenda), así que
/// una variable nueva se lee en un solo sitio. `con_salud` solo para `health`.
pub(super) fn entorno_de_herramientas(opciones: &Opciones, con_salud: bool) -> EntornoHerramientas {
    let config = &opciones.config;
    let local = resolver_ambito(
        &ContextoRutas::del_proceso(),
        None,
        config.texto("ENGRAM_PROJECT_SCOPE"),
        "",
        None,
    );
    let anclajes = crate::rutas::datos_de(&opciones.raiz);
    let entorno = EntornoHerramientas::nuevo(
        config,
        umbrales_organicos(config, &anclajes).as_ref(),
        local,
    )
    .con_anclajes(anclajes);
    if con_salud {
        return entorno.con_salud(mundo_de_salud(opciones));
    }
    entorno
}

/// Lo que mira el diagnóstico de salud fuera del almacén (`package.json`, carpeta de trabajo,
/// usuario). Dueño único: la herramienta `health` y `GET /mcp/health?verbose=true` del REST local
/// lo construyen aquí, no cada uno a su manera.
pub(in crate::demonio) fn mundo_de_salud(opciones: &Opciones) -> Mundo {
    Mundo::del_proceso(
        opciones.config.clone(),
        opciones.raiz.clone(),
        &opciones.ruta_bd,
    )
}

/// Ejecuta una herramienta del marco con el contexto de la sesión y escribe sus efectos.
fn del_marco(p: &Peticion, h: Herramienta, session_id: &str, args: Option<&Valor>) -> Valor {
    let opciones = &p.estado.opciones;
    let rutas = Rutas::desde_raiz(&opciones.raiz);
    let canario = rutas.log_hook(opciones.config.texto("ENGRAM_HOOK_LOG"));
    // Solo `health` mira fuera del almacén (`package.json`, carpeta de trabajo, usuario): las demás
    // herramientas no pagan esas lecturas en cada llamada.
    let entorno = entorno_de_herramientas(opciones, h == Herramienta::Health);
    let (ambito, origen) = p
        .estado
        .sesiones
        .resolver(session_id, |s| (s.ambito.clone(), s.origen.clone()));
    let presupuesto = PresupuestoDeSesion {
        sesiones: &p.estado.sesiones,
        id: session_id,
    };
    let existe = |r: &str| Path::new(r).exists();
    let sesion = RenderDeSesion {
        sesiones: &p.estado.sesiones,
        id: session_id,
    };
    let preferencias = PreferenciasDeSesion {
        sesiones: &p.estado.sesiones,
        id: session_id,
    };
    let mut cx = Contexto {
        base: &p.estado.base,
        documentos: opciones.documentos.0.as_ref(),
        consultas: opciones.consultas.0.as_ref(),
        reranker: opciones.reordenador.0.as_ref(),
        colmena: &p.estado.colmena,
        sesion: &sesion,
        preferencias: &preferencias,
        entorno: &entorno,
        ambito: &ambito,
        origen: &origen,
        presupuesto: &presupuesto,
        existe: &existe,
        ahora: ahora_ms(),
        efectos: Default::default(),
    };
    let respuesta = ejecutar(h, &mut cx, args);
    for linea in &cx.efectos.registro {
        p.estado.log(linea);
    }
    if let Some(conjunto) = &cx.efectos.espejo {
        regenerar_espejo(p.estado, conjunto);
    }
    if cx.efectos.rearmar_reloj {
        p.estado.rearmar_toques();
    }
    if let Some(ruta) = &canario {
        for e in cx.efectos.canario {
            registrar_evento(ruta, ahora_ms(), e.fuente, std::process::id(), e.carga);
        }
    }
    respuesta.a_mcp()
}

/// Regenera el espejo de preferencias tras un cambio. El dueño del fichero es el corpus de ESTE
/// demonio (ver [`regenerar_de_base`]). Lo piden también las rutas de preferencias del REST local,
/// que no tienen conexión de tubería: un solo sitio sabe de quién es el fichero y cómo se avisa en
/// el log.
pub(in crate::demonio) fn regenerar_espejo(estado: &Estado, conjunto: &Conjunto) {
    let opciones = &estado.opciones;
    if let Some(linea) = regenerar_de_base(&opciones.config, &opciones.ruta_bd, conjunto) {
        estado.log(&linea);
    }
}
