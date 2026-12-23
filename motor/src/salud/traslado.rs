//! Lo que queda de la 4.x (Node) tras un traslado: clientes que la siguen arrancando y memorias que
//! se guardaron en ella después.
//!
//! Por qué: tras el relevo, un cliente cableado según el README de la 4.x (Cursor, Gemini CLI, el
//! ámbito local de un proyecto…) sigue arrancándola y guardando en su base vieja; nada lo decía y
//! el informe salía en verde. El recorrido y la regla son los del instalador
//! (`instalador::inventario_node` y `instalador::politica_node`), para que la salud avise de lo
//! mismo que el instalador cambia o explica, ni más ni menos.
//!
//! No repite lo que ya cubre la comprobación de migración (`hooks_migrar`: el `.mcp.json` y los
//! ajustes de Claude Code de esta carpeta y los globales, `~/.claude.json` y Antigravity). Nivel
//! fallo (como `hooks_migrar`): ese cliente parte la memoria en dos.
//!
//! Las memorias: si la instalación tiene sello del traslado, se cuenta (con la regla del sello) lo
//! que la 4.x de origen tiene y esta no; algo ahí es la prueba de que un cliente la siguió usando.
//!
//! Puerta pública (del módulo padre): `traslado`.

use super::informe::{Estado, Informe, Remedio};
use super::mundo::{Mundo, Traslado};
use crate::instalador::hooks_claude::hay_hooks_de_la_instalacion;
use crate::instalador::inventario_node::{inventariar, Alcance};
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
    traslado_memorias(&leido, informe);
}

/// Memorias guardadas en la 4.x de origen después del traslado (solo si hay sello).
fn traslado_memorias(leido: &Traslado, informe: &mut Informe) {
    let error = |causa: &str| {
        (
            Estado::Aviso,
            format!("no se pudo comparar con la 4.x de origen ({causa})"),
        )
    };
    let (estado, detalle) = match leido {
        Traslado::SinSello => return,
        Traslado::Ilegible(causa) => error(causa),
        Traslado::Sellado {
            sin_cambios: true, ..
        } => (
            Estado::Ok,
            "la 4.x de origen no ha cambiado desde el traslado".to_string(),
        ),
        Traslado::Sellado {
            raiz_origen,
            base_origen,
            faltan,
            sin_cambios: false,
        } => match faltan {
            Ok(Some(0)) => (
                Estado::Ok,
                format!(
                    "la 4.x de origen ({}) no tiene memorias que falten aquí",
                    raiz_origen.display()
                ),
            ),
            Ok(Some(n)) => (
                Estado::Aviso,
                format!(
                    "la 4.x de origen ({}) tiene {n} memoria(s) que no están aquí: algún cliente siguió usándola tras el traslado. Están a salvo en {}; mira «Clientes que siguen usando la 4.x».",
                    raiz_origen.display(),
                    base_origen.display()
                ),
            ),
            Ok(None) => (
                Estado::Ok,
                "la 4.x de origen ya no está en disco: no hay nada que comparar".to_string(),
            ),
            Err(causa) => error(causa),
        },
    };
    informe.anadir(
        "traslado_memorias",
        "Memorias guardadas en la 4.x después del traslado",
        estado,
        detalle,
        None,
    );
}

/// ¿Están los hooks de ESTA instalación en los ajustes globales de Claude Code? Si no, los de un
/// proyecto no se quitan solos (y lo que se avisa cambia). La pregunta es la del instalador: un
/// solo dueño para que el plan, su cierre y la salud digan lo mismo.
fn hooks_de_usuario(mundo: &Mundo, global: &Path) -> bool {
    hay_hooks_de_la_instalacion(&texto(global), &texto(&mundo.raiz.join("bin")))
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
    // FALLO y no aviso: un sitio que sigue arrancando la 4.x guarda en su base vieja y no hay
    // fusión de corpus, así que la memoria queda partida sin que nadie lo note. `verificar` debe
    // salir con error; quien consume el informe (instalar, relevo, preparar) lo muestra como
    // «te queda esto por hacer» sin dar por rota una operación que sí se completó.
    informe.anadir_por_hacer(
        "clientes_en_node",
        "Clientes que siguen usando la 4.x (Node)",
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
                faltan: Ok(Some(0)),
                sin_cambios: false,
            }),
            arranque: Arc::new(|| super::super::arranque::Arranque::SinProblema),
            medicion: Arc::new(|| None),
            permisos: Arc::new(Vec::new),
            base_en_disco_de_windows: None,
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

    /// Un proyecto de la carpeta de lanzamiento que arranca la 4.x trasladada sale como FALLO con el
    /// remedio del instalador; pasado a la 5.0, la línea desaparece. Apagada, nunca sale.
    #[test]
    fn un_proyecto_en_node_sale_como_fallo_y_al_pasarlo_desaparece() {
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
        assert_eq!(estado, Estado::Fallo);
        let mut informe = Informe::default();
        traslado(&mundo, &mut informe);
        assert_eq!(
            informe
                .por_hacer()
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["clientes_en_node"],
            "es algo por hacer, no una validación rota"
        );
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

    /// La línea de memorias con la costura inyectada (sin bases reales).
    fn memorias(leido: Traslado) -> Option<(Estado, String)> {
        let mut informe = Informe::default();
        traslado_memorias(&leido, &mut informe);
        informe
            .comprobaciones
            .into_iter()
            .find(|c| c.id == "traslado_memorias")
            .map(|c| (c.estado, c.detalle))
    }

    /// Sin sello no hay línea; 0 es verde; N es aviso con la cifra y dónde están; sin base de origen,
    /// verde con su texto; un fallo al contar o un sello ilegible, aviso con la causa.
    #[test]
    fn las_memorias_de_la_4x_tras_el_traslado_se_cuentan_por_la_costura() {
        let sellado = |faltan| Traslado::Sellado {
            raiz_origen: "/n/o".into(),
            base_origen: "/n/o/data/memories.db".into(),
            faltan,
            sin_cambios: false,
        };
        assert_eq!(memorias(Traslado::SinSello), None);
        let (e, d) = memorias(sellado(Ok(Some(0)))).unwrap();
        assert!(
            e == Estado::Ok && d.contains("no tiene memorias que falten aquí"),
            "{d}"
        );
        let (e, d) = memorias(sellado(Ok(Some(3)))).unwrap();
        assert_eq!(e, Estado::Aviso);
        assert!(d.contains("tiene 3 memoria(s)"), "{d}");
        assert!(
            d.contains(&Path::new("/n/o/data/memories.db").display().to_string()),
            "{d}"
        );
        let (e, d) = memorias(sellado(Ok(None))).unwrap();
        assert!(e == Estado::Ok && d.contains("ya no está en disco"), "{d}");
        // Origen intacto desde el traslado: verde sin haber contado.
        let intacto = Traslado::Sellado {
            raiz_origen: "/n/o".into(),
            base_origen: "/n/o/data/memories.db".into(),
            faltan: Ok(Some(0)),
            sin_cambios: true,
        };
        let (e, d) = memorias(intacto).unwrap();
        assert_eq!(
            (e, d.as_str()),
            (
                Estado::Ok,
                "la 4.x de origen no ha cambiado desde el traslado"
            )
        );
        let (e, d) = memorias(sellado(Err("base rota".into()))).unwrap();
        assert!(e == Estado::Aviso && d.contains("(base rota)"), "{d}");
        let (e, _) = memorias(Traslado::Ilegible("sello roto".into())).unwrap();
        assert_eq!(e, Estado::Aviso);
    }
}
