//! Los métodos del mapa del corpus: `admin.grafo` y `admin.grafoEntidad`.
//!
//! Adaptadores finos: sacan los parámetros de la petición, llaman a la puerta de [`crate::mapa`]
//! y devuelven su JSON. Ninguna regla vive aquí. Los parámetros mal formados se tratan como en
//! el resto de métodos del panel: se ignoran y rige el valor por defecto (sin carpetas no se
//! enciende nada; una revisión que no es texto no coincide con ninguna y responde `caducado`).
//!
//! No tienen gemelo en Node: no entran en la prueba diferencial.
//!
//! Puerta pública: [`grafo`] y [`grafo_entidad`].

use crate::config::Config;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::ErrorTuberia;
use crate::herramientas::Base;
use crate::json::Valor;
use crate::mapa::{obtener_mapa, pares_entidad};

/// `admin.grafo`: el mapa del corpus. Parámetro opcional `carpetas` (lista de rutas absolutas;
/// los topes los aplica el dueño del encendido). Puede escribir: si el corpus cambió, coloca y
/// guarda las posiciones antes de responder.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si falla la lectura del almacén o el grafo no es colocable.
pub fn grafo(p: &Peticion) -> Resultado {
    mapa_del_corpus(&p.estado.base, p.params, &p.estado.opciones.config)
}

/// Núcleo de [`grafo`]. Visible para el REST del panel (`POST /api/mapa`): los dos adaptadores
/// llaman a este mismo cuerpo, así que no hay una segunda conversión que mantener.
pub(crate) fn mapa_del_corpus<B: Base>(base: &B, params: &Valor, config: &Config) -> Resultado {
    let carpetas: Vec<String> = params
        .campo("carpetas")
        .and_then(Valor::como_lista)
        .unwrap_or(&[])
        .iter()
        .filter_map(|c| c.como_texto().map(str::to_owned))
        .collect();
    obtener_mapa(base, config, &carpetas).map_err(|e| ErrorTuberia::Internal(e.to_string()))
}

/// `admin.grafoEntidad`: pares por entidad compartida. Parámetro `revision`, la del mapa al que
/// pertenecen los índices; si ya no es la vigente responde `{"caducado": true}`.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si falla la lectura del almacén o el grafo no es colocable.
pub fn grafo_entidad(p: &Peticion) -> Resultado {
    entidad_del_corpus(&p.estado.base, p.params)
}

/// Núcleo de [`grafo_entidad`]. Visible para el REST del panel por la misma razón que
/// [`mapa_del_corpus`].
pub(crate) fn entidad_del_corpus<B: Base>(base: &B, params: &Valor) -> Resultado {
    let revision = params
        .campo("revision")
        .and_then(Valor::como_texto)
        .unwrap_or("");
    pares_entidad(base, revision).map_err(|e| ErrorTuberia::Internal(e.to_string()))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::memorias::{alta, NuevaMemoria};
    use crate::almacen::pruebas_comunes::{almacen_vacio, vector_de_semilla, Carpeta};
    use crate::almacen::{Almacen, PERFIL_POR_DEFECTO};
    use crate::json::objeto;
    use std::sync::Mutex;

    fn base_con(c: &Carpeta, sparks: i64) -> Mutex<Almacen> {
        let mut a = almacen_vacio(c);
        for i in 1..=sparks {
            let m = NuevaMemoria {
                trigger: format!("spark {i}"),
                lesson: format!("lección {i}"),
                vector: vector_de_semilla(i, PERFIL_POR_DEFECTO.dimension),
                ..NuevaMemoria::default()
            };
            a.escribir(|t| alta(t, &m)).unwrap();
        }
        Mutex::new(a)
    }

    fn config() -> Config {
        Config::desde_pares(std::iter::empty::<(String, String)>())
    }

    #[test]
    fn grafo_ignora_los_parametros_mal_formados_como_el_resto_del_panel() {
        let c = Carpeta::nueva();
        let base = base_con(&c, 3);
        for params in [
            Valor::Nulo,
            objeto([("carpetas", Valor::Texto("no es lista".into()))]),
            objeto([(
                "carpetas",
                Valor::Lista(vec![Valor::Numero(1.0), Valor::Nulo]),
            )]),
        ] {
            let r = mapa_del_corpus(&base, &params, &config()).unwrap();
            assert_eq!(
                r.campo("nodos").and_then(Valor::como_lista).map(<[_]>::len),
                Some(3)
            );
        }
    }

    #[test]
    fn grafo_entidad_sin_revision_valida_responde_caducado() {
        let c = Carpeta::nueva();
        let base = base_con(&c, 3);
        for params in [
            Valor::Nulo,
            objeto([("revision", Valor::Numero(7.0))]),
            objeto([("revision", Valor::Texto("vieja".into()))]),
        ] {
            let r = entidad_del_corpus(&base, &params).unwrap();
            assert_eq!(r.campo("caducado"), Some(&Valor::Booleano(true)));
        }
        let mapa = mapa_del_corpus(&base, &Valor::Nulo, &config()).unwrap();
        let revision = mapa.campo("revision").cloned().unwrap();
        let r = entidad_del_corpus(&base, &objeto([("revision", revision)])).unwrap();
        assert!(r.campo("entidad").is_some());
    }
}
