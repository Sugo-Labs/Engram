//! El estado de la colmena tal como lo enseña el panel (`GET /api/hive/status`): UN dueño de cómo
//! se compone, para que el REST no decida por su cuenta qué significa «activada» ni «con alta».
//!
//! Como en Node, la ficha no pregunta a la conexión: dice si la colmena está activada
//! ([`colmena_activada`]), las URL configuradas, la identidad del nodo (`whoAmI`: lee el fichero de
//! alta, sin red) y los contadores de compartición. Si el nodo está conectado o no es asunto de
//! `admin.status` (la instantánea del enlace), no de esta ficha.
//!
//! Una divergencia con Node, a propósito: una identidad que EXISTE pero no se puede leer
//! (fichero truncado, clave incoherente) es `identidad_ilegible` con su motivo en `identity_error`.
//! Node la degradaba a `sin_alta`, y el panel invita entonces a dar de alta el nodo otra vez
//! sobre una clave que quizá solo hay que reparar.
//!
//! Puerta pública: [`estado_del_panel`] e [`IdentidadDelNodo`].

use std::path::Path;

use super::colmena_activada;
use super::identidad::Identidad;
use crate::almacen::estadisticas::Compartidas;
use crate::config::Config;
use crate::json::{objeto, Objeto, Valor};

/// Estado cuando la identidad existe pero no se puede leer.
pub const ESTADO_IDENTIDAD_ILEGIBLE: &str = "identidad_ilegible";

/// Lo que la ficha sabe de la identidad del nodo.
#[derive(Debug, Clone, PartialEq)]
pub enum IdentidadDelNodo {
    /// Hay alta: la forma pública de la identidad (`node_id`, `carnet_exp`, `joined_at`,
    /// `panel_url`).
    Alta(Valor),
    /// No hay fichero de identidad: el nodo no está dado de alta.
    SinAlta,
    /// El fichero existe pero no sirve; el texto dice por qué (sin claves ni carnet).
    Ilegible(String),
}

impl IdentidadDelNodo {
    /// Lee la identidad del fichero `ruta` (el de `Rutas::identidad_colmena`).
    pub fn leer(ruta: &Path) -> IdentidadDelNodo {
        match Identidad::cargar(ruta) {
            Ok(Some(i)) => IdentidadDelNodo::Alta(i.a_json_publico()),
            Ok(None) => IdentidadDelNodo::SinAlta,
            Err(e) => IdentidadDelNodo::Ilegible(e.to_string()),
        }
    }
}

/// Una URL configurada: ausente o vacía es `null` (`process.env.X || null`).
fn url(config: &Config, clave: &str) -> Valor {
    config
        .definida(clave)
        .map_or(Valor::Nulo, |u| Valor::Texto(u.to_string()))
}

/// La ficha de la colmena para el panel.
pub fn estado_del_panel(
    config: &Config,
    compartidas: &Compartidas,
    identidad: &IdentidadDelNodo,
) -> Valor {
    let activada = colmena_activada(config);
    let (identity, alta) = match identidad {
        IdentidadDelNodo::Alta(v) => (v.clone(), Some(true)),
        IdentidadDelNodo::SinAlta => (Valor::Nulo, Some(false)),
        IdentidadDelNodo::Ilegible(_) => (Valor::Nulo, None),
    };
    let estado = match (activada, alta) {
        (false, _) => "desactivada",
        (true, Some(true)) => "alta",
        (true, Some(false)) => "sin_alta",
        (true, None) => ESTADO_IDENTIDAD_ILEGIBLE,
    };
    let mut ficha = Objeto::new();
    ficha.insertar("hive_enabled", Valor::Booleano(activada));
    ficha.insertar("broker_url", url(config, "ENGRAM_HIVE_BROKER_URL"));
    ficha.insertar("panel_url", url(config, "ENGRAM_HIVE_PANEL_URL"));
    ficha.insertar("identity", identity);
    ficha.insertar("estado", Valor::Texto(estado.to_string()));
    ficha.insertar(
        "counts",
        objeto([
            ("total", Valor::Numero(compartidas.total as f64)),
            ("team", Valor::Numero(compartidas.team as f64)),
            ("private", Valor::Numero(compartidas.private as f64)),
        ]),
    );
    // Solo con identidad ilegible la ficha lleva un campo que Node no tiene; en todo lo demás es
    // la de Node (el diferencial del REST lo exige).
    if let IdentidadDelNodo::Ilegible(motivo) = identidad {
        ficha.insertar("identity_error", Valor::Texto(motivo.clone()));
    }
    Valor::Objeto(ficha)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::escribir;

    fn cuentas() -> Compartidas {
        Compartidas {
            total: 5,
            team: 2,
            private: 3,
        }
    }

    fn alta() -> IdentidadDelNodo {
        IdentidadDelNodo::Alta(objeto([
            ("node_id", Valor::Texto("nodo-a".into())),
            ("carnet_exp", Valor::Numero(1_780_001_800.0)),
            ("joined_at", Valor::Numero(1_780_000_000_000.0)),
            ("panel_url", Valor::Texto("https://panel.example".into())),
        ]))
    }

    fn estado(v: &Valor) -> &str {
        v.campo("estado").and_then(Valor::como_texto).unwrap()
    }

    #[test]
    fn apagada_sin_alta_es_la_ficha_de_node_sin_campos_extra() {
        let v = estado_del_panel(
            &Config::desde_pares([("ENGRAM_HIVE", "0")]),
            &cuentas(),
            &IdentidadDelNodo::SinAlta,
        );
        assert_eq!(
            escribir(&v).unwrap(),
            r#"{"hive_enabled":false,"broker_url":null,"panel_url":null,"identity":null,"estado":"desactivada","counts":{"total":5,"team":2,"private":3}}"#
        );
    }

    /// Como `whoAmI` de Node: la identidad se enseña aunque la colmena esté apagada.
    #[test]
    fn apagada_con_alta_enseña_la_identidad_y_sigue_diciendo_desactivada() {
        let v = estado_del_panel(
            &Config::desde_pares([("ENGRAM_HIVE", "0")]),
            &cuentas(),
            &alta(),
        );
        assert_eq!(estado(&v), "desactivada");
        assert_eq!(
            v.campo("identity")
                .and_then(|i| i.campo("node_id"))
                .and_then(Valor::como_texto),
            Some("nodo-a")
        );
    }

    #[test]
    fn activada_distingue_alta_y_sin_alta() {
        let config = Config::desde_pares([
            ("ENGRAM_HIVE", "1"),
            ("ENGRAM_HIVE_BROKER_URL", "wss://broker.example/ws"),
            ("ENGRAM_HIVE_PANEL_URL", ""),
        ]);
        let v = estado_del_panel(&config, &cuentas(), &alta());
        assert_eq!(v.campo("hive_enabled"), Some(&Valor::Booleano(true)));
        assert_eq!(
            v.campo("broker_url").and_then(Valor::como_texto),
            Some("wss://broker.example/ws")
        );
        assert_eq!(v.campo("panel_url"), Some(&Valor::Nulo));
        assert_eq!(estado(&v), "alta");
        assert!(v.campo("identity").and_then(Valor::como_objeto).is_some());
        assert!(v.campo("identity_error").is_none());
        let v = estado_del_panel(&config, &cuentas(), &IdentidadDelNodo::SinAlta);
        assert_eq!(estado(&v), "sin_alta");
        assert_eq!(v.campo("identity"), Some(&Valor::Nulo));
    }

    /// Una identidad que existe pero no se lee no es «sin alta»: el panel no debe invitar a dar de
    /// alta otra vez un nodo cuya clave quizá solo hay que reparar.
    #[test]
    fn una_identidad_ilegible_no_se_confunde_con_sin_alta() {
        let config = Config::desde_pares([("ENGRAM_HIVE", "1")]);
        let v = estado_del_panel(
            &config,
            &cuentas(),
            &IdentidadDelNodo::Ilegible("truncada".into()),
        );
        assert_eq!(estado(&v), ESTADO_IDENTIDAD_ILEGIBLE);
        assert_eq!(v.campo("identity"), Some(&Valor::Nulo));
        assert_eq!(
            v.campo("identity_error").and_then(Valor::como_texto),
            Some("truncada")
        );
    }

    #[test]
    fn leer_distingue_ausente_e_ilegible() {
        let d = std::env::temp_dir().join(format!("ficha-{}-{}", std::process::id(), "leer"));
        std::fs::create_dir_all(&d).unwrap();
        let ruta = d.join("hive-identity.json");
        assert_eq!(IdentidadDelNodo::leer(&ruta), IdentidadDelNodo::SinAlta);
        std::fs::write(&ruta, "{no es json").unwrap();
        assert!(matches!(
            IdentidadDelNodo::leer(&ruta),
            IdentidadDelNodo::Ilegible(_)
        ));
        let _ = std::fs::remove_dir_all(&d);
    }
}
