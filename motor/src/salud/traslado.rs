//! Lo que queda de la 4.x (Node) tras un traslado: clientes que la siguen arrancando.
//!
//! Por qué: tras el relevo, un cliente cableado según el README de la 4.x (Cursor, Gemini CLI, el
//! ámbito local de un proyecto…) sigue arrancándola y guardando en su base vieja; nada lo decía y
//! el informe salía en verde. El recorrido y la regla son los del instalador
//! (`instalador::inventario_node` y `instalador::politica_node`), para que la salud avise de lo
//! mismo que el instalador cambia o explica, ni más ni menos.
//!
//! No repite lo que ya cubre la comprobación de migración (`hooks_migrar`: el `.mcp.json` y los
//! ajustes de Claude Code de esta carpeta y los globales, `~/.claude.json` y Antigravity). Nivel
//! aviso, como un cliente en Node.
//!
//! Puerta pública (del módulo padre): `traslado`.

use super::cableado::{HooksClaude, EVENTOS_CLAUDE};
use super::informe::{Estado, Informe, Remedio};
use super::mundo::{Mundo, Traslado};
use crate::instalador::inventario_node::{inventariar, Alcance};
use crate::instalador::ordenes_propias::es_orden_de_la_instalacion;
use crate::instalador::origen::Origen;
use crate::instalador::politica_node::{describir, pendientes, ContextoPlan};
use crate::tuberia::Plataforma;
use std::path::Path;

/// Texto de una ruta para el inventario (trabaja con texto, como el instalador).
fn texto(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// Las comprobaciones de lo que queda de la 4.x (solo si el mundo las pide).
pub(super) fn traslado(mundo: &Mundo, informe: &mut Informe) {
    if !mundo.revisa_traslado {
        return;
    }
    let leido = (mundo.traslado)(&mundo.raiz);
    clientes_en_node(mundo, &leido, informe);
}

/// ¿Están los hooks de ESTA instalación en los ajustes globales de Claude Code? Si no, los de un
/// proyecto no se quitan solos (y lo que se avisa cambia).
fn hooks_de_usuario(mundo: &Mundo, global: &Path) -> bool {
    let bin = texto(&mundo.raiz.join("bin"));
    HooksClaude::leer(global).is_some_and(|h| {
        EVENTOS_CLAUDE
            .iter()
            .flat_map(|ev| h.de(ev))
            .any(|c| es_orden_de_la_instalacion(c, &bin))
    })
}

/// Sitios que siguen arrancando la 4.x y no cubre `hooks_migrar`.
fn clientes_en_node(mundo: &Mundo, leido: &Traslado, informe: &mut Informe) {
    let Some(hogar) = &mundo.hogar else {
        return;
    };
    let mut carpetas = vec![texto(&mundo.cwd)];
    carpetas.extend(mundo.proyectos_extra.iter().map(|p| texto(p)));
    let alcance = Alcance {
        plataforma: Plataforma::actual(),
        home: texto(hogar),
        appdata: mundo.config.texto("APPDATA").map(str::to_string),
        carpetas,
    };
    let origen = match leido {
        Traslado::Sellado { raiz_origen, .. } => Some(Origen::de_raiz(&texto(raiz_origen))),
        Traslado::SinSello | Traslado::Ilegible(_) => None,
    };
    let global = hogar.join(".claude").join("settings.json");
    let cx = ContextoPlan {
        hooks_de_usuario: hooks_de_usuario(mundo, &global),
        ya_cubiertos: vec![
            texto(&mundo.cwd.join(".mcp.json")),
            texto(&global),
            texto(&mundo.cwd.join(".claude").join("settings.json")),
        ],
        raiz_propia: texto(&mundo.raiz),
    };
    let quedan = pendientes(&inventariar(&alcance), origen.as_ref(), &cx);
    if quedan.is_empty() {
        return;
    }
    informe.anadir(
        "clientes_en_node",
        "Clientes que siguen usando la 4.x (Node)",
        Estado::Aviso,
        format!(
            "{} sitio(s) siguen arrancando la 4.x y guardarían en su base vieja, no en esta: {}. Ejecuta engram instalar --apply para pasar los que se pueden cambiar solos; el resto se arregla a mano (lo explica el instalador).",
            quedan.len(),
            describir(&quedan)
        ),
        quedan.iter().any(|p| p.reparable).then(Remedio::hooks),
    );
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::{escribir, Valor};
    use std::sync::Arc;

    /// Mundo de pruebas en `base` cuya instalación se trasladó desde `base/n/o`.
    fn mundo_en(base: &Path) -> Mundo {
        let (hogar, cwd, raiz) = (base.join("home"), base.join("ws"), base.join("raiz"));
        std::fs::create_dir_all(&hogar).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        let origen = base.join("n").join("o");
        Mundo {
            config: crate::config::Config::desde_pares(Vec::<(String, String)>::new()),
            ejecutable: raiz.join("bin").join("engram"),
            raiz,
            hogar: Some(hogar),
            cwd,
            corpus: None,
            version_esperada: None,
            version_de: Arc::new(|_| None),
            revisa_extension_de_editor: false,
            proyectos_extra: Vec::new(),
            revisa_traslado: true,
            traslado: Arc::new(move |_| Traslado::Sellado {
                raiz_origen: origen.clone(),
                base_origen: origen.join("data").join("memories.db"),
            }),
        }
    }

    fn linea(mundo: &Mundo) -> Option<(Estado, String, bool)> {
        let mut informe = Informe::default();
        traslado(mundo, &mut informe);
        informe
            .comprobaciones
            .into_iter()
            .find(|c| c.id == "clientes_en_node")
            .map(|c| (c.estado, c.detalle, c.remedio.is_some()))
    }

    /// Un proyecto de la carpeta de lanzamiento que arranca la 4.x trasladada sale como aviso con el
    /// remedio del instalador; pasado a la 5.0, la línea desaparece. Apagada, nunca sale.
    #[test]
    fn un_proyecto_en_node_sale_como_aviso_y_al_pasarlo_desaparece() {
        let base = std::env::temp_dir().join(format!("engram-salud-tras-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mut mundo = mundo_en(&base);
        let p1 = base.join("p1");
        std::fs::create_dir_all(&p1).unwrap();
        mundo.proyectos_extra = vec![p1.clone()];
        let servidor = base.join("n").join("o").join("src").join("server.js");
        let js = |s: &str| escribir(&Valor::Texto(s.to_string())).unwrap();
        std::fs::write(
            p1.join(".mcp.json"),
            format!(
                r#"{{"mcpServers":{{"engram":{{"command":"node","args":[{}]}}}}}}"#,
                js(&servidor.to_string_lossy())
            ),
        )
        .unwrap();
        let (estado, detalle, remedio) = linea(&mundo).unwrap();
        assert_eq!(estado, Estado::Aviso);
        assert!(
            detalle.starts_with("1 sitio(s) siguen arrancando la 4.x"),
            "{detalle}"
        );
        assert!(
            detalle.contains(&p1.to_string_lossy().into_owned()),
            "{detalle}"
        );
        assert!(remedio);
        mundo.revisa_traslado = false;
        assert_eq!(linea(&mundo), None);
        mundo.revisa_traslado = true;
        std::fs::write(
            p1.join(".mcp.json"),
            r#"{"mcpServers":{"engram":{"command":"/r/bin/engram","args":["mcp"]}}}"#,
        )
        .unwrap();
        assert_eq!(linea(&mundo), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
