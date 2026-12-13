//! Poda de copias de seguridad `.bak-*` ya acumuladas.
//!
//! Por qué es una acción aparte: la retención de `respaldo::respaldar` solo actúa al ESCRIBIR. Una
//! instalación cuyo contenido ya no cambia nunca dispararía la poda y arrastraría sus `.bak-*`
//! viejos para siempre. Esta acción recorre las rutas que el instalador GESTIONA, derivadas de las
//! propias acciones ya construidas (una acción de escritura nueva entra sola en la poda, sin
//! lista a mano), y retira el exceso dejando [`RETENCION`] por fichero. Incluye los ficheros que
//! hoy no necesitan cambios (`Omitir`): un fichero al día sale del plan sin escribirse y sus
//! copias de corridas viejas no caerían jamás. Solo se añade al plan si HAY exceso; la segunda
//! pasada no encuentra candidatos.
//!
//! Puerta pública: [`planificar`], [`aplicar`].

use super::accion::{Accion, Efecto, Tipo};
use super::consola::Nivel;
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::estilo_ruta::norm_path;
use super::respaldo::{podar_respaldos, respaldos_sobrantes, RETENCION};
use crate::compat_js::recortar_js;
use std::collections::HashSet;

/// Rutas respaldables que gestionan las acciones, sin repetidos (por ruta normalizada, conservando
/// la primera forma vista). La ruta del allowlist agrupa varios ficheros con ` · `: se expande. Se
/// excluyen las acciones que no gestionan un fichero respaldable (borrar, enlazar, podar,
/// ejecutable).
fn rutas_gestionadas(acciones: &[Accion]) -> Vec<String> {
    let mut vistas = HashSet::new();
    let mut rutas = Vec::new();
    for a in acciones {
        if !matches!(a.tipo, Tipo::Crear | Tipo::Fusionar | Tipo::Omitir) {
            continue;
        }
        for p in a.ruta.split(" · ") {
            let ruta = recortar_js(p);
            if !ruta.is_empty() && vistas.insert(norm_path(ruta)) {
                rutas.push(ruta.to_string());
            }
        }
    }
    rutas
}

/// Planifica la poda; `None` si no hay copias sobrantes.
pub fn planificar(entorno: &Entorno, acciones: &[Accion]) -> Option<Accion> {
    let rutas = rutas_gestionadas(acciones);
    let sobrantes: usize = rutas
        .iter()
        .map(|r| respaldos_sobrantes(entorno, r).len())
        .sum();
    (sobrantes > 0).then(|| Accion {
        titulo: "Poda de backups .bak-* acumulados".to_string(),
        ruta: rutas.join(" · "),
        tipo: Tipo::Podar,
        descripcion: format!(
            "podar {sobrantes} backup(s) .bak-* antiguos (retención: {RETENCION} por fichero)"
        ),
        efecto: Efecto::Podar { rutas },
    })
}

/// Aplica la poda y cuenta lo borrado.
pub fn aplicar(cx: &mut Contexto, rutas: &[String]) {
    let total: usize = rutas
        .iter()
        .map(|r| podar_respaldos(cx.entorno, r).len())
        .sum();
    if total > 0 {
        cx.consola.log(
            Nivel::Info,
            &format!("backups .bak-* podados: {total} (retención {RETENCION}/fichero)."),
        );
    }
}
