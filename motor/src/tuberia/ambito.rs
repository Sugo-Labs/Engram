//! Ámbito de proyecto del proceso llamante (`client_scope`): porte de
//! `resolveProjectScope` de `src/project-scope.js`.
//!
//! Por qué lo resuelve el CLIENTE y viaja en cada `tool.call`: el demonio corre con
//! su propia carpeta de instalación como directorio actual, así que cualquier
//! heurística de `basename(cwd)` dentro de él devolvería el proyecto del motor para
//! TODO el mundo (caso real 27/07/2026: un `handoff get` desde otro workspace
//! devolvió el handoff del motor). Solo el proceso llamante, que el IDE arranca con
//! el cwd del workspace, conoce el proyecto real. `None` es un valor legítimo («sin
//! proyecto») distinto de «el campo no viajó».
//!
//! Precedencia: ámbito explícito, luego `ENGRAM_PROJECT_SCOPE`, luego el nombre de la
//! carpeta actual, salvo que esa carpeta sea el directorio personal del usuario
//! (entonces `None`: el nombre de la carpeta sería el del usuario y ensuciaría el
//! catálogo de proyectos con una entrada falsa).
//!
//! A diferencia de Node, ninguna función lee el entorno global: las entradas son
//! explícitas. [`ambito_del_proceso`] es el único punto que las recoge del
//! [`Config`] y del contexto.
//!
//! Puerta pública: [`resolver_ambito`], [`ambito_del_proceso`].

use super::compat_node::ContextoRutas;
use crate::compat_js::{a_minusculas, recortar_js};
use crate::config::Config;
use crate::rutas::directorio_personal_de;

/// `resolveProjectScope({explicit, env, cwd, home})` con entradas explícitas.
///
/// - `explicito`: ámbito que el llamador fijó a mano (manda sobre todo).
/// - `entorno`: valor de `ENGRAM_PROJECT_SCOPE`.
/// - `cwd`: directorio de trabajo del proceso.
/// - `home`: directorio personal del usuario; `None` desactiva la guarda.
///
/// Devuelve siempre un texto no vacío o `None`: un ámbito vacío equivaldría a un
/// proyecto llamado «» y ensuciaría los filtros.
pub fn resolver_ambito(
    ctx: &ContextoRutas,
    explicito: Option<&str>,
    entorno: Option<&str>,
    cwd: &str,
    home: Option<&str>,
) -> Option<String> {
    let exp = explicito.map(recortar_js).unwrap_or("");
    if !exp.is_empty() {
        return Some(exp.to_string());
    }
    let del_entorno = entorno.map(recortar_js).unwrap_or("");
    if !del_entorno.is_empty() {
        return Some(del_entorno.to_string());
    }
    // Comparación en minúsculas SIEMPRE, no solo en Windows: allí es obligatoria (el
    // sistema de ficheros no distingue), y en Unix un falso positivo exigiría dos
    // rutas que solo difieran en la caja, cuyo único efecto es «sin proyecto»,
    // justo el valor seguro. Un criterio único evita ramas por plataforma.
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        if !cwd.is_empty() && a_minusculas(&ctx.resolver(cwd)) == a_minusculas(&ctx.resolver(h)) {
            return None;
        }
    }
    let nombre = ctx.nombre_base(cwd);
    let base = recortar_js(&nombre);
    (!base.is_empty()).then(|| base.to_string())
}

/// Ámbito del proceso en marcha: entorno de `config`, `cwd` del contexto y
/// directorio personal tomado de `USERPROFILE` (Windows) o `HOME` (Unix).
///
/// Divergencia asumida con `os.homedir()`: Node cae al directorio de perfil del
/// sistema si esa variable falta; aquí, sin variable, la guarda del directorio
/// personal no se aplica. Con el entorno normal de un IDE la variable siempre está.
pub fn ambito_del_proceso(config: &Config, ctx: &ContextoRutas) -> Option<String> {
    // El dueño de la clave del directorio personal es `rutas`: aquí no se repite el `match`.
    let home = directorio_personal_de(ctx.plataforma, config);
    resolver_ambito(
        ctx,
        None,
        config.texto("ENGRAM_PROJECT_SCOPE"),
        &ctx.cwd,
        home.as_deref(),
    )
}

#[cfg(test)]
mod pruebas {
    use super::super::compat_node::Plataforma;
    use super::*;

    fn win() -> ContextoRutas {
        ContextoRutas::nuevo(Plataforma::Windows, r"C:\Users\Ana\Proyectos\Alfa")
    }

    #[test]
    fn precedencia() {
        let c = win();
        let cwd = &c.cwd;
        assert_eq!(
            resolver_ambito(&c, Some("  Explicito "), Some("Env"), cwd, None),
            Some("Explicito".to_string())
        );
        assert_eq!(
            resolver_ambito(&c, Some("   "), Some(" Env "), cwd, None),
            Some("Env".to_string())
        );
        assert_eq!(
            resolver_ambito(&c, None, None, cwd, None),
            Some("Alfa".to_string())
        );
    }

    #[test]
    fn carpeta_personal_es_sin_proyecto() {
        let c = win();
        let home = r"C:\Users\Ana";
        assert_eq!(
            resolver_ambito(&c, None, None, r"c:\users\ana\", Some(home)),
            None
        );
        // El entorno manda sobre la guarda, como en Node.
        assert_eq!(
            resolver_ambito(&c, None, Some("Forzado"), home, Some(home)),
            Some("Forzado".to_string())
        );
        // Un subdirectorio del home sí es un proyecto.
        assert_eq!(
            resolver_ambito(&c, None, None, r"C:\Users\Ana\Beta", Some(home)),
            Some("Beta".to_string())
        );
    }

    #[test]
    fn raiz_o_vacio_es_sin_proyecto() {
        let c = win();
        assert_eq!(resolver_ambito(&c, None, None, r"C:\", None), None);
        assert_eq!(resolver_ambito(&c, None, None, "", None), None);
    }

    #[test]
    fn del_proceso_lee_la_config() {
        let c = win();
        let cfg = Config::desde_pares([("ENGRAM_PROJECT_SCOPE", "Desde Env")]);
        assert_eq!(ambito_del_proceso(&cfg, &c), Some("Desde Env".to_string()));
        let cfg = Config::desde_pares([("USERPROFILE", r"C:\Users\Ana\Proyectos\Alfa")]);
        assert_eq!(ambito_del_proceso(&cfg, &c), None);
    }
}
