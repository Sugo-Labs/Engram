//! Qué dispositivo se pide por el entorno (`ENGRAM_DEVICE`, `ENGRAM_GPU`), con la precedencia
//! y las degradaciones de Node. Solo lee el [`Config`]: no decide qué se usa.

use crate::compat_js::{a_minusculas, recortar_js};
use crate::config::Config;

/// Qué dispositivo se pide por el entorno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pedido {
    /// Procesador (por defecto, o `off`/`cpu`/`0`/`false`).
    Procesador,
    /// GPU NVIDIA dedicada (`ENGRAM_GPU=cuda`, `ENGRAM_DEVICE=gpu`).
    Nvidia,
    /// GPU integrada (`ENGRAM_DEVICE=igpu`): sin motor en esta fase.
    Integrada,
    /// `ENGRAM_GPU=vulkan`: sin motor en esta fase.
    Vulkan,
    /// `ENGRAM_GPU=metal`: sin motor en esta fase.
    Metal,
    /// `ENGRAM_DEVICE=npu`: sin motor en esta fase.
    Npu,
    /// `ENGRAM_GPU=auto|on|1|true` (NVIDIA si es utilizable) o `ENGRAM_DEVICE=auto` (en Node,
    /// la integrada y NUNCA la dedicada: aquí, procesador). Lo distingue [`Fuente`].
    Auto,
}

impl Pedido {
    /// Nombre estable para el estado que se enseña.
    pub fn nombre(self) -> &'static str {
        match self {
            Self::Procesador => "cpu",
            Self::Nvidia => "gpu",
            Self::Integrada => "igpu",
            Self::Vulkan => "vulkan",
            Self::Metal => "metal",
            Self::Npu => "npu",
            Self::Auto => "auto",
        }
    }
}

/// Variable de la que salió el pedido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fuente {
    /// `ENGRAM_DEVICE`.
    EngramDevice,
    /// `ENGRAM_GPU`.
    EngramGpu,
    /// Ninguna de las dos estaba definida (o ambas vacías).
    PorDefecto,
}

impl Fuente {
    /// Nombre estable para el estado que se enseña (el mismo texto que `getDeviceStatus`).
    pub fn nombre(self) -> &'static str {
        match self {
            Self::EngramDevice => "ENGRAM_DEVICE",
            Self::EngramGpu => "ENGRAM_GPU",
            Self::PorDefecto => "default",
        }
    }
}

/// Resultado de leer el entorno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferencia {
    /// Qué se pidió.
    pub pedido: Pedido,
    /// De qué variable salió.
    pub fuente: Fuente,
    /// Valores no reconocidos que se han degradado a procesador (nunca a GPU en silencio).
    pub avisos: Vec<String>,
}

/// Valor de una variable normalizado como Node (`String(v||'').trim().toLowerCase()`).
fn valor(config: &Config, clave: &str) -> String {
    a_minusculas(recortar_js(config.texto(clave).unwrap_or("")))
}

/// Lee `ENGRAM_DEVICE` y `ENGRAM_GPU` con la precedencia de Node: si `ENGRAM_DEVICE` es válida
/// manda sobre `ENGRAM_GPU`, salvo la excepción heredada.
///
/// Excepción heredada: `ENGRAM_DEVICE=cpu` era inerte en versiones anteriores y muchos `.env`
/// lo conservan; no debe anular una petición de GPU explícita en `ENGRAM_GPU`, o actualizar
/// apagaría la GPU de quien ya la tenía pedida.
///
/// Un `ENGRAM_DEVICE` desconocido se ignora con aviso (como Node, que cae a `ENGRAM_GPU`) y
/// un `ENGRAM_GPU` desconocido da procesador con aviso: una errata no debe encender la GPU.
pub fn preferencia(config: &Config) -> Preferencia {
    let mut avisos = Vec::new();
    let dispositivo = valor(config, "ENGRAM_DEVICE");
    let gpu = valor(config, "ENGRAM_GPU");

    let heredado = dispositivo == "cpu"
        && matches!(
            gpu.as_str(),
            "cuda" | "vulkan" | "metal" | "auto" | "true" | "1" | "on"
        );
    if !heredado {
        let pedido = match dispositivo.as_str() {
            "cpu" => Some(Pedido::Procesador),
            "gpu" => Some(Pedido::Nvidia),
            "igpu" => Some(Pedido::Integrada),
            "npu" => Some(Pedido::Npu),
            "auto" => Some(Pedido::Auto),
            "" => None,
            otro => {
                avisos.push(format!(
                    "ENGRAM_DEVICE={otro} no es un valor conocido (cpu, gpu, igpu, npu, auto): se ignora"
                ));
                None
            }
        };
        if let Some(pedido) = pedido {
            return Preferencia {
                pedido,
                fuente: Fuente::EngramDevice,
                avisos,
            };
        }
    }

    let (pedido, fuente) = match gpu.as_str() {
        "" => (Pedido::Procesador, Fuente::PorDefecto),
        "off" | "cpu" | "0" | "false" => (Pedido::Procesador, Fuente::EngramGpu),
        "true" | "1" | "on" | "auto" => (Pedido::Auto, Fuente::EngramGpu),
        "cuda" => (Pedido::Nvidia, Fuente::EngramGpu),
        "vulkan" => (Pedido::Vulkan, Fuente::EngramGpu),
        "metal" => (Pedido::Metal, Fuente::EngramGpu),
        otro => {
            avisos.push(format!(
                "ENGRAM_GPU={otro} no es un valor conocido: se usa el procesador"
            ));
            (Pedido::Procesador, Fuente::EngramGpu)
        }
    };
    Preferencia {
        pedido,
        fuente,
        avisos,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::dispositivo::pruebas::pref;

    fn pidio(pares: &[(&str, &str)]) -> (Pedido, Fuente) {
        let p = pref(pares);
        (p.pedido, p.fuente)
    }

    #[test]
    fn por_defecto_procesador_sin_avisos() {
        let p = pref(&[]);
        assert_eq!(
            (p.pedido, p.fuente),
            (Pedido::Procesador, Fuente::PorDefecto)
        );
        assert!(p.avisos.is_empty());
        // Definidas pero vacías o en blanco equivalen a no definidas.
        assert_eq!(
            pidio(&[("ENGRAM_GPU", "  "), ("ENGRAM_DEVICE", "")]),
            (Pedido::Procesador, Fuente::PorDefecto)
        );
    }

    #[test]
    fn engram_gpu_cada_valor() {
        use Pedido::*;
        let casos = [
            ("off", Procesador),
            ("cpu", Procesador),
            ("0", Procesador),
            ("false", Procesador),
            ("true", Auto),
            ("1", Auto),
            ("on", Auto),
            ("auto", Auto),
            ("cuda", Nvidia),
            ("vulkan", Vulkan),
            ("metal", Metal),
            // Sin distinguir mayúsculas ni espacios, como Node.
            (" CUDA ", Nvidia),
            ("Auto", Auto),
        ];
        for (valor, esperado) in casos {
            assert_eq!(
                pidio(&[("ENGRAM_GPU", valor)]),
                (esperado, Fuente::EngramGpu),
                "ENGRAM_GPU={valor:?}"
            );
        }
    }

    #[test]
    fn engram_device_cada_valor_y_manda_sobre_gpu() {
        use Pedido::*;
        let casos = [
            ("cpu", Procesador),
            ("gpu", Nvidia),
            ("igpu", Integrada),
            ("npu", Npu),
            ("auto", Auto),
            (" GPU ", Nvidia),
        ];
        for (valor, esperado) in casos {
            assert_eq!(
                pidio(&[("ENGRAM_DEVICE", valor)]),
                (esperado, Fuente::EngramDevice),
                "ENGRAM_DEVICE={valor:?}"
            );
        }
        // Si se fija, manda sobre ENGRAM_GPU (también apagándola).
        assert_eq!(
            pidio(&[("ENGRAM_DEVICE", "igpu"), ("ENGRAM_GPU", "cuda")]),
            (Integrada, Fuente::EngramDevice)
        );
        assert_eq!(
            pidio(&[("ENGRAM_DEVICE", "gpu"), ("ENGRAM_GPU", "off")]),
            (Nvidia, Fuente::EngramDevice)
        );
    }

    #[test]
    fn excepcion_heredada_device_cpu_no_anula_una_gpu_explicita() {
        for gpu in ["cuda", "vulkan", "metal", "auto", "true", "1", "on"] {
            let p = pref(&[("ENGRAM_DEVICE", "cpu"), ("ENGRAM_GPU", gpu)]);
            assert_eq!(p.fuente, Fuente::EngramGpu, "ENGRAM_GPU={gpu}");
            assert_ne!(p.pedido, Pedido::Procesador, "ENGRAM_GPU={gpu}");
        }
        // Con ENGRAM_GPU apagada o ausente, `cpu` sigue mandando.
        for gpu in ["off", "0", "false", "cpu", ""] {
            assert_eq!(
                pidio(&[("ENGRAM_DEVICE", "cpu"), ("ENGRAM_GPU", gpu)]),
                (Pedido::Procesador, Fuente::EngramDevice),
                "ENGRAM_GPU={gpu:?}"
            );
        }
        // La excepción es solo de `cpu`: otro valor de ENGRAM_DEVICE no se cede.
        assert_eq!(
            pidio(&[("ENGRAM_DEVICE", "npu"), ("ENGRAM_GPU", "cuda")]),
            (Pedido::Npu, Fuente::EngramDevice)
        );
    }

    #[test]
    fn valores_basura_nunca_encienden_la_gpu_y_avisan() {
        let p = pref(&[("ENGRAM_GPU", "turbo")]);
        assert_eq!(p.pedido, Pedido::Procesador);
        assert_eq!(p.avisos.len(), 1);
        assert!(p.avisos[0].contains("turbo"));

        // ENGRAM_DEVICE desconocido: se ignora (con aviso) y decide ENGRAM_GPU, como Node.
        let p = pref(&[("ENGRAM_DEVICE", "quantum"), ("ENGRAM_GPU", "cuda")]);
        assert_eq!((p.pedido, p.fuente), (Pedido::Nvidia, Fuente::EngramGpu));
        assert_eq!(p.avisos.len(), 1);
        assert!(p.avisos[0].contains("quantum"));

        // Basura en las dos: procesador y dos avisos.
        let p = pref(&[("ENGRAM_DEVICE", "x"), ("ENGRAM_GPU", "y")]);
        assert_eq!(p.pedido, Pedido::Procesador);
        assert_eq!(p.avisos.len(), 2);
    }
}
