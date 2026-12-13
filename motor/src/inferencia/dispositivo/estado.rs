//! Lo que se enseña en `admin.status` y `doctor`: qué se pidió, qué se usa y, si se pidió GPU y
//! no se usa, por qué.

use super::eleccion::Eleccion;
use super::preferencia::{Pedido, Preferencia};
use crate::json::{objeto, Valor};

/// Lo que se enseña en `admin.status` y `doctor` (los campos de `getDeviceStatus` de Node, más
/// las caídas al procesador a mitad de un recall, que Node no tenía).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstadoDispositivo {
    /// Lo pedido por el usuario (`cpu`, `gpu`, `auto`...).
    pub pedido: String,
    /// Variable de entorno de la que salió el pedido.
    pub fuente: String,
    /// `cpu` o `gpu`.
    pub activo: String,
    /// Nombre de la gráfica en uso; `None` con el procesador.
    pub nombre: Option<String>,
    /// Por qué se pidió GPU y no se usa (ausente si no se pidió o si se usa).
    pub fallo: Option<String>,
    /// Avisos de valores no reconocidos que se degradaron a procesador.
    pub avisos: Vec<String>,
    /// Lotes que fallaron en la GPU y se repitieron en el procesador (G-7) desde la carga.
    pub caidas: u64,
    /// Motivo de la última de esas caídas.
    pub ultima_caida: Option<String>,
}

impl EstadoDispositivo {
    /// Forma JSON del estado (`effective`, `deviceName`, `requested`, `source`, `failure`,
    /// `warnings`), la de `accelerators.plan` de `doctor --json`. Es el ÚNICO sitio que la
    /// escribe: `doctor` y `admin.status` (bloque `device_status.reranker`) se la piden aquí, para
    /// que el motivo de «pediste GPU y no la usas» salga con las mismas claves en las dos
    /// superficies y no pueda divergir. Las caídas a mitad de recall (G-7) las añade quien las
    /// enseña (`admin.status`): el doctor no ha cargado el modelo y no tiene ninguna.
    pub fn a_json(&self) -> Valor {
        let opcional = |t: Option<&str>| t.map_or(Valor::Nulo, |t| Valor::Texto(t.to_owned()));
        objeto([
            ("effective", Valor::Texto(self.activo.clone())),
            ("deviceName", opcional(self.nombre.as_deref())),
            ("requested", Valor::Texto(self.pedido.clone())),
            ("source", Valor::Texto(self.fuente.clone())),
            ("failure", opcional(self.fallo.as_deref())),
            (
                "warnings",
                Valor::Lista(
                    self.avisos
                        .iter()
                        .map(|a| Valor::Texto(a.clone()))
                        .collect(),
                ),
            ),
        ])
    }
}

/// Estado para `admin.status` y `doctor`. `nombre` es el de la gráfica en uso (lo conoce quien
/// la abrió, no la elección). `fallo` solo se rellena si se pidió GPU y no se usa.
pub fn estado(p: &Preferencia, eleccion: &Eleccion, nombre: Option<&str>) -> EstadoDispositivo {
    let (activo, fallo) = match eleccion {
        Eleccion::Gpu { .. } => ("gpu", None),
        Eleccion::Procesador { motivo } => (
            "cpu",
            (p.pedido != Pedido::Procesador).then(|| motivo.clone()),
        ),
    };
    EstadoDispositivo {
        pedido: p.pedido.nombre().to_string(),
        fuente: p.fuente.nombre().to_string(),
        activo: activo.to_string(),
        nombre: nombre.map(str::to_string),
        fallo,
        avisos: p.avisos.clone(),
        caidas: 0,
        ultima_caida: None,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::dispositivo::pruebas::{cuda, cuda_pedida, pref, sondeo};
    use crate::inferencia::dispositivo::{elegir, Plataforma, Sondeo};

    #[test]
    fn a_json_lleva_el_motivo_de_no_usar_la_gpu() {
        let p = cuda_pedida();
        let e = elegir(&p, Plataforma::Windows, &Sondeo::default(), false);
        let j = estado(&p, &e, None).a_json();
        let texto = |c: &str| j.campo(c).and_then(Valor::como_texto).map(str::to_owned);
        assert_eq!(texto("effective").as_deref(), Some("cpu"));
        assert_eq!(texto("requested").as_deref(), Some("gpu"));
        assert_eq!(texto("source").as_deref(), Some("ENGRAM_GPU"));
        assert_eq!(texto("failure").as_deref(), Some("sin controlador NVIDIA"));
        assert_eq!(j.campo("deviceName"), Some(&Valor::Nulo));
    }

    #[test]
    fn estado_refleja_pedido_uso_y_fallo() {
        let p = cuda_pedida();
        let s = sondeo(vec![cuda(0, (8, 9))]);
        let e = elegir(&p, Plataforma::Windows, &s, false);
        let st = estado(&p, &e, Some("GPU de prueba 0"));
        assert_eq!(
            (st.pedido.as_str(), st.fuente.as_str(), st.activo.as_str()),
            ("gpu", "ENGRAM_GPU", "gpu")
        );
        assert_eq!(st.nombre.as_deref(), Some("GPU de prueba 0"));
        assert!(st.fallo.is_none());

        let e = elegir(&p, Plataforma::Windows, &Sondeo::default(), false);
        let st = estado(&p, &e, None);
        assert_eq!(st.activo, "cpu");
        assert_eq!(st.fallo.as_deref(), Some("sin controlador NVIDIA"));

        // Sin pedir nada no hay «fallo»: el procesador es lo esperado.
        let p = pref(&[]);
        let e = elegir(&p, Plataforma::Windows, &Sondeo::default(), false);
        let st = estado(&p, &e, None);
        assert_eq!((st.fuente.as_str(), st.fallo), ("default", None));
    }
}
