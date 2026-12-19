//! Aplicación del plan: ejecuta cada acción en orden y cuenta lo que falla.
//!
//! Política de errores (distinta de Node, a propósito): Node abortaba todo el
//! instalador en la primera excepción de E/S y, al revés, regeneraba desde vacío un JSON ilegible.
//! Aquí una acción que falla se informa con el fichero y la causa, NO toca su fichero, y el resto
//! del plan sigue; el código de salida final lo refleja. Única excepción: si falla la acción del
//! ejecutable se detiene todo, porque los hooks y el servidor se cablean hacia ese fichero y
//! dejarlos apuntando a un ejecutable que no está rompería cada evento del cliente. Al desinstalar
//! la precondición equivalente es la parada del demonio (`Tipo::Parar`). Segunda parada, para los
//! planes con punto de no retorno (`Plan::irreversible_desde`): si algo falló antes de él, el plan
//! se corta ahí y `retenido` lo dice.
//!
//! Puerta pública: [`aplicar_plan`], [`aplicar_plan_con`], [`Propias`], [`ResumenAplicacion`].

use super::accion::{Accion, Cierre, Efecto, Plan, Tipo};
use super::clientes_mcp::{self, Filtro};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::error::ErrorInstalador;
use super::origen::Origen;
use super::{
    carpetas_cableadas, datos_producto, ejecutable, env_fichero, espejo, extension_editor,
    ficheros_md, hooks_antigravity, hooks_claude, hooks_proyectos, mcp, mcp_antigravity,
    orden_en_path, permisos, poda, skills, vscode,
};
use std::path::Path;

/// Resultado de aplicar el plan.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ResumenAplicacion {
    /// Cuántas acciones fallaron.
    pub errores: usize,
    /// ¿Se detuvo el plan antes de terminar (falló el ejecutable)?
    pub detenido: bool,
    /// Posiciones (en `plan.acciones`) de las acciones que fallaron.
    pub fallidas: Vec<usize>,
    /// ¿Se cortó el plan al llegar a `irreversible_desde` por haber fallado algo antes?
    pub retenido: bool,
}

/// Aplica una acción y dice cómo cerró. Solo el MCP puede cerrar con aviso; el resto, al no fallar,
/// están completas.
fn aplicar_accion(cx: &mut Contexto, accion: &Accion) -> Result<Cierre, ErrorInstalador> {
    let hecho = match &accion.efecto {
        Efecto::Mcp { ruta } => return mcp::aplicar(cx, ruta),
        Efecto::OrdenEnPath => return orden_en_path::aplicar(cx),
        Efecto::RetirarOrdenEnPath => return orden_en_path::aplicar_retirada(cx),
        Efecto::Ninguno => Ok(()),
        Efecto::Ejecutable { origen, destino } => {
            ejecutable::aplicar(cx, origen.as_deref(), destino)
        }
        Efecto::Espejo => espejo::aplicar(cx),
        Efecto::Env { ruta, api_key, gpu } => {
            env_fichero::aplicar(cx, ruta, api_key.as_deref(), *gpu)
        }
        Efecto::ClaudeMd {
            ruta,
            puede_empujar,
            topics,
        } => ficheros_md::aplicar_claude_md(cx, ruta, *puede_empujar, topics),
        Efecto::BloqueReglas { ruta, topics } => {
            ficheros_md::aplicar_bloque_reglas(cx, ruta, topics)
        }
        Efecto::RetirarBloque { ruta } => ficheros_md::aplicar_retirar_bloque(cx, ruta),
        Efecto::BloqueClaudeGlobal { ruta } => ficheros_md::aplicar_claude_global(cx, ruta),
        Efecto::Borrar { ruta } => ficheros_md::aplicar_borrar(ruta),
        Efecto::RestaurarClaudeMd { ruta, respaldo } => {
            ficheros_md::aplicar_restaurar_claude_md(ruta, respaldo)
        }
        Efecto::HooksAntigravity { ruta } => hooks_antigravity::aplicar(cx, ruta),
        Efecto::Extension => extension_editor::aplicar_paso(cx),
        Efecto::RetirarExtension => {
            extension_editor::aplicar_retirada(cx);
            Ok(())
        }
        Efecto::McpAntigravity { ruta } => mcp_antigravity::aplicar(cx, ruta),
        Efecto::Skills { origen, destino } => skills::aplicar(cx, origen, destino),
        Efecto::SkillsIncrustadas {
            origen,
            destino,
            nombres,
        } => skills::aplicar_incrustadas(cx, origen, destino, nombres),
        Efecto::HooksClaude { ruta, hooks, toque } => hooks_claude::aplicar(cx, ruta, hooks, toque),
        Efecto::Permisos { objetivos } => permisos::aplicar(cx, objetivos),
        Efecto::Podar { rutas } => {
            poda::aplicar(cx, rutas);
            Ok(())
        }
        Efecto::McpCliente {
            ruta,
            clave,
            origen,
        } => {
            let cambiado = clientes_mcp::sustituir(
                cx,
                ruta,
                clave,
                &Filtro::NodeDe(origen.clone()),
                &format!("Servidor MCP de {ruta} pasado de la 4.x a la 5.0."),
            )?;
            // El plan vio una entrada que arranca la 4.x y la sustitución no cambió nada: repetir
            // la orden daría lo mismo, así que se dice qué quitar a mano (regla general de 11).
            if cambiado || !Path::new(ruta).is_file() {
                Ok(())
            } else {
                Err(ErrorInstalador::Manual(format!(
                    "no se ha podido cambiar solo: quita a mano de {ruta}, bajo «{clave}», la entrada que arranca la 4.x ({origen}/src/server.js) y deja la de esta instalación ({} mcp).",
                    cx.entorno.ejecutable_instalado()
                )))
            }
        }
        Efecto::HooksNodeProyecto { ruta, origen } => {
            hooks_proyectos::aplicar(cx, ruta, &Origen::de_raiz(origen))
        }
        Efecto::AvisoNode => Ok(()),
        Efecto::Retener { motivo } => Err(ErrorInstalador::Manual(motivo.clone())),
        Efecto::RetirarMcpCliente { ruta, clave } => mcp::aplicar_retirada_en(cx, ruta, clave),
        Efecto::RetirarHooksClaude { ruta } => hooks_claude::aplicar_retirada(cx, ruta),
        Efecto::RetirarMcp { ruta } => mcp::aplicar_retirada(cx, ruta),
        Efecto::RetirarMcpUsuario => mcp::aplicar_retirada_usuario(cx),
        Efecto::RetirarHooksAntigravity { ruta } => hooks_antigravity::aplicar_retirada(cx, ruta),
        Efecto::RetirarMcpAntigravity { ruta } => mcp_antigravity::aplicar_retirada(cx, ruta),
        Efecto::RetirarSkills { origen, destino } => skills::aplicar_retirada(cx, origen, destino),
        Efecto::RetirarVscode { ruta } => vscode::aplicar_retirada(cx, ruta),
        Efecto::OlvidarCarpetas { raiz } => carpetas_cableadas::aplicar_olvido(raiz),
        Efecto::RetirarMotor => ejecutable::aplicar_retirada(cx),
        Efecto::BorrarDatos { ruta } => datos_producto::aplicar_retirada(ruta),
        // Necesitan el servicio del sistema, que no es del entorno: los aplica quien lo monta
        // (`aplicar_plan_con` con su cierre). Llegar aquí es un error de montaje, no del usuario.
        Efecto::PararDemonio | Efecto::RetirarArranque => Err(ErrorInstalador::Entorno(
            "esta acción necesita el servicio del sistema y solo la aplica el desinstalador"
                .to_string(),
        )),
    };
    hecho.map(|()| Cierre::Completo)
}

/// Aplica efectos que no son de ficheros del entorno: devuelve `None` si no es de los suyos.
pub type Propias<'a> =
    &'a mut dyn FnMut(&mut Contexto, &Efecto) -> Option<Result<(), ErrorInstalador>>;

/// Aplica el plan completo, informando de cada acción.
pub fn aplicar_plan(cx: &mut Contexto, plan: &Plan) -> ResumenAplicacion {
    aplicar_plan_con(cx, plan, &mut |_, _| None)
}

/// Como [`aplicar_plan`], pero antes de cada acción pregunta a `propias` si ella aplica el efecto
/// (el desinstalador, que monta el servicio del sistema, atiende así la parada del demonio y la
/// entrada de arranque sin que el contexto de todas las acciones tenga que cargar con él).
pub fn aplicar_plan_con(cx: &mut Contexto, plan: &Plan, propias: Propias<'_>) -> ResumenAplicacion {
    let mut resumen = ResumenAplicacion::default();
    for (indice, accion) in plan.acciones.iter().enumerate() {
        // Punto de no retorno: con una retirada previa fallida no se borra lo que esa retirada aún
        // necesita (el motor al que sigue apuntando un cliente). Se corta ANTES de ejecutarla.
        if plan.irreversible_desde == Some(indice) && resumen.errores > 0 {
            resumen.retenido = true;
            break;
        }
        let resultado = match propias(cx, &accion.efecto) {
            Some(r) => r.map(|()| Cierre::Completo),
            None => aplicar_accion(cx, accion),
        };
        match resultado {
            // Aviso ya emitido por la propia acción: un ✅ final lo contradiría (causa raíz: el
            // paso MCP sin `claude` salía con aviso y con ✅ a la vez). Mismo nivel que usa el
            // «revisar a mano».
            Ok(Cierre::ConAviso) => cx.consola.log(Nivel::Aviso, &accion.titulo),
            Ok(Cierre::Completo) => match accion.tipo {
                // La extensión escribe sus propias líneas (éxito o aviso por editor): un ✅ final
                // contradiría un aviso.
                Tipo::Omitir | Tipo::Extension => cx.consola.log(Nivel::Info, &accion.titulo),
                // No se hizo nada: no puede salir con el ✅ de lo hecho.
                Tipo::Manual => cx.consola.log(
                    Nivel::Aviso,
                    &format!("REVISAR A MANO · {}: {}", accion.titulo, accion.descripcion),
                ),
                _ => cx.consola.log(Nivel::Exito, &accion.titulo),
            },
            Err(e) => {
                resumen.errores += 1;
                resumen.fallidas.push(indice);
                cx.consola
                    .log(Nivel::Error, &format!("{}: {e}", accion.titulo));
                // Precondiciones del resto del plan: el ejecutable (los hooks apuntan a él) y, al
                // desinstalar, el demonio parado (nada se borra con él vivo).
                if matches!(accion.tipo, Tipo::Ejecutable | Tipo::Parar)
                    || matches!(e, ErrorInstalador::DemonioVivo(_))
                {
                    resumen.detenido = true;
                    break;
                }
            }
        }
    }
    resumen
}
