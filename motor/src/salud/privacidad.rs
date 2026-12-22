//! ¿Pueden entrar otras cuentas del equipo en la carpeta de Engram? Solo aparece cuando hay algo que
//! decir: con todo cerrado el informe es el de siempre.
//!
//! Qué se mira, qué es un fallo y con qué orden se arregla lo dice su dueño,
//! [`crate::carpeta_privada`]; aquí solo se le da forma de comprobación.

use super::informe::{Estado, Informe, Remedio};
use super::mundo::Mundo;
use crate::carpeta_privada::{Ambito, Hallazgo};
use std::path::Path;
use std::sync::Arc;

/// Quien mira los permisos. Costura: el oráculo de Node no tiene esta comprobación.
pub type LectorDePermisos = Arc<dyn Fn() -> Vec<Hallazgo> + Send + Sync>;

/// El de verdad: la instalación `raiz` y su base `ruta_bd`.
pub(super) fn lector_del_proceso(raiz: &Path, ruta_bd: &Path) -> LectorDePermisos {
    let ambito = Ambito::de_la_instalacion(raiz).con_base(ruta_bd);
    Arc::new(move || ambito.examinar(true).hallazgos)
}

/// Una sola comprobación con todo lo encontrado: el fallo manda sobre el aviso, y el botón solo
/// aparece si pulsarlo lo arregla.
pub(super) fn privacidad(mundo: &Mundo, informe: &mut Informe) {
    let hallazgos = (mundo.permisos)();
    if hallazgos.is_empty() {
        return;
    }
    let detalles: Vec<String> = hallazgos.iter().map(Hallazgo::texto).collect();
    informe.anadir(
        "permisos",
        "Permisos de la carpeta (solo tu usuario)",
        if hallazgos.iter().any(Hallazgo::es_fallo) {
            Estado::Fallo
        } else {
            Estado::Aviso
        },
        detalles.join(" "),
        hallazgos
            .iter()
            .any(Hallazgo::lo_arregla_instalar)
            .then(Remedio::hooks),
    );
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::carpeta_privada::Que;
    use std::path::PathBuf;

    fn informe_con(que: Vec<Que>) -> Informe {
        let mut mundo = Mundo::de_prueba(Path::new("base"));
        mundo.permisos = Arc::new(move || {
            que.iter()
                .cloned()
                .map(|que| Hallazgo {
                    ruta: PathBuf::from("carpeta"),
                    que,
                })
                .collect()
        });
        let mut informe = Informe::default();
        privacidad(&mundo, &mut informe);
        informe
    }

    #[test]
    fn la_carpeta_abierta_y_la_de_otro_son_fallo_y_lo_que_no_se_arregla_es_aviso() {
        assert!(informe_con(vec![]).comprobaciones.is_empty());

        let abierta = informe_con(vec![Que::Abierta]);
        let c = &abierta.comprobaciones[0];
        assert_eq!(c.estado, Estado::Fallo);
        assert_eq!(c.remedio, Some(Remedio::hooks()));
        assert!(
            c.detalle.contains(&Remedio::hooks().orden_manual()),
            "{}",
            c.detalle
        );

        // Aquí el instalador no puede: la orden va en el texto y no hay botón que engañe.
        let ajena = informe_con(vec![Que::DeOtraCuenta("EQUIPO\\otra".to_string())]);
        let c = &ajena.comprobaciones[0];
        assert_eq!(c.estado, Estado::Fallo);
        assert_eq!(c.remedio, None);

        for que in [Que::PermisosNegados, Que::AjenosDentro(3)] {
            let c = &informe_con(vec![que]).comprobaciones[0];
            assert_eq!((c.estado, &c.remedio), (Estado::Fallo, &None));
        }

        let disco = informe_con(vec![Que::DiscoSinPermisos]);
        assert_eq!(disco.comprobaciones[0].estado, Estado::Aviso);
        assert!(disco.ok());
    }
}
