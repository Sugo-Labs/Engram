//! GPU o procesador, con su porqué, dado lo que se pide y lo que hay. Es el ÚNICO dueño de esa
//! decisión: al cargar ([`elegir_con`]), en cada puntuación ([`Eleccion::vigente`]) y para saber
//! sin cargar nada si hará falta mirar la gráfica ([`pide_sondeo`]).

use super::preferencia::{Fuente, Pedido, Preferencia};
use super::sondeo::{Plataforma, Sondeo};

/// Versión mínima del controlador (`cuDriverGetVersion`): 11000 = CUDA 11.0, la ISA 7.0 del
/// PTX que emite el motor. Más antiguo no entiende el módulo y fallaría tarde y sin explicación.
pub const CONTROLADOR_MINIMO: i32 = 11000;

/// Capacidad de cómputo mínima: 6.1 es la primera con `dp4a`, el producto entero que usa la
/// variante sin tensores. Por debajo (Maxwell, `sm_60`) no hay vía.
const CAPACIDAD_MINIMA: (i32, i32) = (6, 1);

/// Desde 8.0 (Ampere) hay `mma` entero con la forma del emisor: variante de tensores.
const CAPACIDAD_TENSORES: (i32, i32) = (8, 0);

/// `CU_COMPUTEMODE_PROHIBITED`: la gráfica no admite contextos de este proceso.
const MODO_PROHIBIDO: i32 = 2;

/// Variante de los núcleos de producto según la capacidad de la gráfica.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Variante {
    /// Núcleos con instrucciones de tensores (capacidad de cómputo suficiente).
    Tensores,
    /// Núcleos de producto escalar entero `dp4a`, para gráficas anteriores a las de tensores.
    Dp4a,
}

impl Variante {
    /// Nombre estable de la variante, el que se enseña en el estado.
    pub fn nombre(self) -> &'static str {
        match self {
            Self::Tensores => "tensores",
            Self::Dp4a => "dp4a",
        }
    }
}

/// Decisión final: la gráfica a abrir o el procesador con su porqué.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Eleccion {
    /// La gráfica a abrir.
    Gpu {
        /// Índice de la gráfica en el controlador.
        indice: i32,
        /// Núcleos que le corresponden por su capacidad de cómputo.
        variante: Variante,
    },
    /// Se usa el procesador.
    Procesador {
        /// El porqué, tal como lo ve el usuario.
        motivo: String,
    },
}

impl Eleccion {
    /// La elección que vale AHORA: la de la carga, salvo que la GPU se haya averiado después en
    /// este proceso (G-7, `averiada` con su motivo), que manda al procesador. Es la decisión de
    /// cada puntuación; vive aquí para que «GPU o procesador» tenga un solo dueño.
    pub fn vigente(&self, averiada: Option<&str>) -> Eleccion {
        match (self, averiada) {
            (Eleccion::Gpu { .. }, Some(detalle)) => procesador(motivo_averiada(detalle)),
            _ => self.clone(),
        }
    }
}

fn procesador(motivo: impl Into<String>) -> Eleccion {
    Eleccion::Procesador {
        motivo: motivo.into(),
    }
}

/// Motivo de la GPU averiada en el proceso (G-7), con el error que la averió si se conoce.
fn motivo_averiada(detalle: &str) -> String {
    let base = "GPU desactivada en este proceso tras un fallo grave; se reactiva al reiniciar";
    if detalle.is_empty() {
        base.to_string()
    } else {
        format!("{base} ({detalle})")
    }
}

fn version_cuda(version: i32) -> String {
    format!("{}.{}", version / 1000, (version % 1000) / 10)
}

/// Decide dispositivo sobre un sondeo ya hecho. Orden de las comprobaciones (el de §4.3 de la
/// especificación): lo que no necesita mirar la gráfica va primero, así el motivo es el más
/// básico posible y no se enseña un fallo de controlador a quien ni pidió GPU.
///
/// `averiada` es el marcador por proceso de un error pegajoso (G-7): tras uno, el contexto de
/// CUDA no es fiable hasta reiniciar, de modo que aunque el sondeo parezca sano se usa el
/// procesador.
///
/// Se descartan las gráficas integradas: la petición es de GPU dedicada (G-4), y la integrada
/// comparte memoria con el sistema, lo que rompe las cuentas de memoria libre del reranker.
pub fn elegir(p: &Preferencia, so: Plataforma, sondeo: &Sondeo, averiada: bool) -> Eleccion {
    elegir_con(p, so, averiada.then_some(""), || sondeo.clone())
}

/// [`elegir`] con el sondeo perezoso y el motivo de la avería: `sondear` solo se llama si la
/// decisión depende de la gráfica, de modo que quien no pidió GPU no abre la biblioteca del
/// controlador. Es la que usa el reranker al cargar.
pub fn elegir_con(
    p: &Preferencia,
    so: Plataforma,
    averiada: Option<&str>,
    sondear: impl FnOnce() -> Sondeo,
) -> Eleccion {
    match (p.pedido, p.fuente) {
        (Pedido::Procesador, _) => return procesador("no se ha pedido GPU"),
        (Pedido::Vulkan | Pedido::Metal, _) => {
            return procesador(format!(
                "sin motor {} en esta versión",
                if p.pedido == Pedido::Vulkan {
                    "Vulkan"
                } else {
                    "Metal"
                }
            ));
        }
        (Pedido::Integrada, _) => {
            return procesador("sin motor para la GPU integrada en esta versión")
        }
        (Pedido::Npu, _) => return procesador("sin motor para NPU en esta versión"),
        // En Node `auto` solo tomaba la integrada y nunca la dedicada; sin motor de
        // integrada, lo coherente es procesador (no se promociona a la dedicada).
        (Pedido::Auto, Fuente::EngramDevice) => {
            return procesador(
                "ENGRAM_DEVICE=auto no toma la GPU dedicada y no hay motor de integrada",
            );
        }
        (Pedido::Auto | Pedido::Nvidia, _) => {}
    }

    if so == Plataforma::MacOs {
        return procesador("macOS: sin GPU NVIDIA");
    }
    if let Some(detalle) = averiada {
        return procesador(motivo_averiada(detalle));
    }
    let sondeo = sondear();
    if let Some(error) = &sondeo.error {
        return procesador(error.clone());
    }
    let Some(version) = sondeo.version_controlador else {
        return procesador("sin controlador NVIDIA");
    };
    if version < CONTROLADOR_MINIMO {
        return procesador(format!(
            "controlador demasiado antiguo: soporta CUDA {} y hace falta {} o superior",
            version_cuda(version),
            version_cuda(CONTROLADOR_MINIMO)
        ));
    }
    if sondeo.dispositivos.is_empty() {
        return procesador("sin dispositivo NVIDIA");
    }

    // El controlador las ordena de la más rápida a la más lenta (`CUDA_DEVICE_ORDER`), así
    // que la primera apta es la mejor.
    let apta = sondeo.dispositivos.iter().find(|d| {
        !d.integrada && d.capacidad >= CAPACIDAD_MINIMA && d.modo_computo != MODO_PROHIBIDO
    });
    match apta {
        Some(d) => Eleccion::Gpu {
            indice: d.indice,
            variante: if d.capacidad >= CAPACIDAD_TENSORES {
                Variante::Tensores
            } else {
                Variante::Dp4a
            },
        },
        None => {
            let detalle: Vec<String> = sondeo
                .dispositivos
                .iter()
                .map(|d| {
                    let causa = if d.integrada {
                        "integrada".to_string()
                    } else if d.modo_computo == MODO_PROHIBIDO {
                        "modo de cómputo prohibido".to_string()
                    } else {
                        format!("capacidad {}.{}", d.capacidad.0, d.capacidad.1)
                    };
                    format!("{} ({causa})", d.nombre)
                })
                .collect();
            procesador(format!(
                "ninguna NVIDIA utilizable (hace falta capacidad {}.{} o superior, dedicada y no prohibida): {}",
                CAPACIDAD_MINIMA.0,
                CAPACIDAD_MINIMA.1,
                detalle.join("; ")
            ))
        }
    }
}

/// ¿Necesita la decisión mirar la gráfica? Falso si [`elegir_con`] decide procesador sin sondear
/// (no se pidió GPU, macOS, avería...): entonces se sabe sin cargar nada que el reranker irá al
/// procesador. Sale de la propia `elegir_con`, para no repetir su orden de comprobaciones.
pub fn pide_sondeo(p: &Preferencia, so: Plataforma, averiada: Option<&str>) -> bool {
    let mut pide = false;
    elegir_con(p, so, averiada, || {
        pide = true;
        Sondeo::default()
    });
    pide
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::dispositivo::pruebas::{cuda, cuda_pedida, motivo, pref, sondeo};

    #[test]
    fn por_defecto_la_gpu_no_se_usa_aunque_haya_una_apta() {
        let s = sondeo(vec![cuda(0, (8, 9))]);
        let e = elegir(&pref(&[]), Plataforma::Windows, &s, false);
        assert_eq!(motivo(e), "no se ha pedido GPU");
    }

    #[test]
    fn capacidades_y_variante() {
        use Variante::*;
        let casos = [
            ((5, 2), None),
            ((6, 0), None),
            ((6, 1), Some(Dp4a)),
            ((7, 5), Some(Dp4a)),
            ((8, 0), Some(Tensores)),
            ((8, 9), Some(Tensores)),
            ((12, 0), Some(Tensores)),
        ];
        for (cap, variante) in casos {
            let s = sondeo(vec![cuda(3, cap)]);
            let e = elegir(&cuda_pedida(), Plataforma::Linux, &s, false);
            match variante {
                Some(v) => assert_eq!(
                    e,
                    Eleccion::Gpu {
                        indice: 3,
                        variante: v
                    },
                    "cap {cap:?}"
                ),
                None => {
                    let m = motivo(e);
                    assert!(m.contains("ninguna NVIDIA utilizable"), "cap {cap:?}: {m}");
                    assert!(m.contains(&format!("capacidad {}.{}", cap.0, cap.1)));
                }
            }
        }
    }

    #[test]
    fn auto_por_engram_gpu_equivale_a_nvidia() {
        let s = sondeo(vec![cuda(0, (8, 9))]);
        let p = pref(&[("ENGRAM_GPU", "auto")]);
        assert_eq!(
            elegir(&p, Plataforma::Windows, &s, false),
            Eleccion::Gpu {
                indice: 0,
                variante: Variante::Tensores
            }
        );
        let p = pref(&[("ENGRAM_DEVICE", "gpu")]);
        assert!(matches!(
            elegir(&p, Plataforma::Windows, &s, false),
            Eleccion::Gpu { .. }
        ));
    }

    #[test]
    fn engram_device_auto_no_toma_la_dedicada() {
        let s = sondeo(vec![cuda(0, (8, 9))]);
        let p = pref(&[("ENGRAM_DEVICE", "auto")]);
        assert!(motivo(elegir(&p, Plataforma::Windows, &s, false)).contains("auto"));
    }

    #[test]
    fn motores_inexistentes_dan_procesador_con_su_motivo() {
        let s = sondeo(vec![cuda(0, (8, 9))]);
        for (pares, texto) in [
            (("ENGRAM_GPU", "vulkan"), "Vulkan"),
            (("ENGRAM_GPU", "metal"), "Metal"),
            (("ENGRAM_DEVICE", "igpu"), "integrada"),
            (("ENGRAM_DEVICE", "npu"), "NPU"),
        ] {
            let m = motivo(elegir(&pref(&[pares]), Plataforma::Windows, &s, false));
            assert!(m.contains(texto), "{pares:?}: {m}");
        }
    }

    #[test]
    fn sin_biblioteca_sin_controlador_y_controlador_antiguo() {
        let p = cuda_pedida();
        let sin_nada = Sondeo::default();
        assert_eq!(
            motivo(elegir(&p, Plataforma::Windows, &sin_nada, false)),
            "sin controlador NVIDIA"
        );

        let con_error = Sondeo {
            error: Some("no se pudo abrir la biblioteca del controlador".into()),
            ..Sondeo::default()
        };
        assert_eq!(
            motivo(elegir(&p, Plataforma::Linux, &con_error, false)),
            "no se pudo abrir la biblioteca del controlador"
        );

        let antiguo = Sondeo {
            version_controlador: Some(10020),
            dispositivos: vec![cuda(0, (8, 9))],
            error: None,
        };
        let m = motivo(elegir(&p, Plataforma::Linux, &antiguo, false));
        assert!(m.contains("10.2") && m.contains("11.0"), "{m}");

        // El mínimo exacto sí vale.
        let justo = Sondeo {
            version_controlador: Some(CONTROLADOR_MINIMO),
            dispositivos: vec![cuda(0, (8, 9))],
            error: None,
        };
        assert!(matches!(
            elegir(&p, Plataforma::Linux, &justo, false),
            Eleccion::Gpu { .. }
        ));
    }

    #[test]
    fn sin_dispositivos() {
        let s = sondeo(vec![]);
        assert_eq!(
            motivo(elegir(&cuda_pedida(), Plataforma::Linux, &s, false)),
            "sin dispositivo NVIDIA"
        );
    }

    #[test]
    fn modo_prohibido_e_integrada_se_descartan_y_se_toma_la_primera_apta() {
        let mut prohibida = cuda(0, (8, 9));
        prohibida.modo_computo = MODO_PROHIBIDO;
        let mut integrada = cuda(1, (8, 9));
        integrada.integrada = true;

        let s = sondeo(vec![prohibida.clone()]);
        let m = motivo(elegir(&cuda_pedida(), Plataforma::Windows, &s, false));
        assert!(m.contains("prohibido"), "{m}");

        let s = sondeo(vec![integrada.clone()]);
        let m = motivo(elegir(&cuda_pedida(), Plataforma::Windows, &s, false));
        assert!(m.contains("integrada"), "{m}");

        // Con otra gráfica detrás, se salta a la apta y se devuelve SU índice.
        let s = sondeo(vec![prohibida, integrada, cuda(2, (7, 5)), cuda(3, (8, 9))]);
        assert_eq!(
            elegir(&cuda_pedida(), Plataforma::Windows, &s, false),
            Eleccion::Gpu {
                indice: 2,
                variante: Variante::Dp4a
            }
        );
        // Modo exclusivo (3) no se descarta: lo resuelve el contexto al abrir.
        let mut exclusiva = cuda(0, (8, 9));
        exclusiva.modo_computo = 3;
        assert!(matches!(
            elegir(
                &cuda_pedida(),
                Plataforma::Windows,
                &sondeo(vec![exclusiva]),
                false
            ),
            Eleccion::Gpu { .. }
        ));
    }

    #[test]
    fn macos_nunca_intenta_nada_y_la_averia_manda() {
        let s = sondeo(vec![cuda(0, (8, 9))]);
        assert_eq!(
            motivo(elegir(&cuda_pedida(), Plataforma::MacOs, &s, false)),
            "macOS: sin GPU NVIDIA"
        );
        // Aunque el sondeo esté sano, tras un error pegajoso no se vuelve a la GPU.
        let m = motivo(elegir(&cuda_pedida(), Plataforma::Windows, &s, true));
        assert!(m.contains("desactivada"), "{m}");
        // Si no se pidió GPU, la avería no cambia el motivo.
        assert_eq!(
            motivo(elegir(&pref(&[]), Plataforma::Windows, &s, true)),
            "no se ha pedido GPU"
        );
        // Con el motivo de la avería, el estado lo enseña.
        let m = motivo(elegir_con(
            &cuda_pedida(),
            Plataforma::Windows,
            Some("CUDA_ERROR_ILLEGAL_ADDRESS"),
            || s.clone(),
        ));
        assert!(
            m.contains("desactivada") && m.contains("ILLEGAL_ADDRESS"),
            "{m}"
        );
    }

    #[test]
    fn la_eleccion_vigente_cae_al_procesador_si_la_gpu_se_averia_despues() {
        let gpu = Eleccion::Gpu {
            indice: 0,
            variante: Variante::Tensores,
        };
        assert_eq!(gpu.vigente(None), gpu);
        let m = motivo(gpu.vigente(Some("acceso ilegal")));
        assert!(
            m.contains("desactivada") && m.contains("acceso ilegal"),
            "{m}"
        );
        let cpu = procesador("no se ha pedido GPU");
        assert_eq!(cpu.vigente(Some("acceso ilegal")), cpu);
    }

    #[test]
    fn solo_se_sondea_si_la_decision_depende_de_la_grafica() {
        let w = Plataforma::Windows;
        assert!(pide_sondeo(&cuda_pedida(), w, None));
        assert!(!pide_sondeo(&pref(&[]), w, None));
        assert!(!pide_sondeo(&cuda_pedida(), Plataforma::MacOs, None));
        assert!(!pide_sondeo(&cuda_pedida(), w, Some("")));
        // `elegir_con` no llama al sondeo cuando no hace falta.
        let e = elegir_con(&pref(&[]), w, None, || panic!("no debía sondear"));
        assert_eq!(motivo(e), "no se ha pedido GPU");
    }
}
