//! `engram preparar` (porte de `bin/setup.js`): el orquestador del corpus. Deja una instalación
//! FUNCIONAL en una máquina nueva: base creada y migrada, modelo descargado y caliente, vectores
//! y grafo rellenados, bloques de configuración del cliente impresos y salud validada.
//!
//! Pasos, en orden (los números y textos son los de Node):
//! 0 entorno · 1 ruta de instalación · 2 motor nativo · 3 modelo (`modelo::calentar`) · 4 base
//! de datos · 5 estado del corpus · 5.5 relleno · 6 bloques del cliente (`bloques::texto`) ·
//! 7 validación. Banderas: `--warmup-only` (solo el paso 3), `--checkpoint` y `-h`/`--help`.
//!
//! NO modifica `~/.claude.json` ni `~/.claude/settings.json`: imprime los bloques. Mutar a ciegas
//! esos ficheros (enormes y críticos) es el fallo «el merge deja un JSON inválido»; el cableado
//! idempotente es `engram instalar`.
//!
//! Códigos de salida: 0 al terminar; 1 en cualquier fallo de los pasos 2, 3 o 4 (`setup abortado`).
//! Los pasos 5.5 y 7 informan sus errores y no abortan.
//!
//! Divergencias con Node (D-253): el paso 0 no comprueba Node ni `node_modules` (el ejecutable no
//! los usa); el 2 abre la base propia; la descarga del modelo la hace [`crate::modelos::descarga`]
//! con progreso por líneas; los textos que nombraban ficheros u órdenes de Node nombran los de
//! Rust.
//!
//! Dueños: cada paso pide su regla a quien la tiene (ver `pasos`, `modelo`, `bloques`).
//!
//! Puerta pública: [`ejecutar`], [`ejecutar_proceso`], [`Preparacion`], [`Opciones`].

mod bloques;
mod modelo;
mod numeracion;
pub mod opciones;
mod pasos;
#[cfg(test)]
pub(crate) mod pruebas;
#[cfg(test)]
mod pruebas_vscode;

pub use opciones::Opciones;

use crate::config::Config;
use crate::herramientas::FuenteDeDocumento;
use crate::instalador::consola::Consola;
use crate::instalador::entorno::Entorno;
use crate::modelos::Proveedores;
use crate::recall::FuenteDeConsulta;
use crate::red::http::Opciones as OpcionesRed;
use crate::rutas::Rutas;
use numeracion::Numeracion;

/// Lo que `preparar` necesita del mundo, inyectable (las pruebas ponen carpetas temporales y un
/// embebedor sintético; el producto, el entorno y los modelos reales).
pub struct Preparacion<'a> {
    /// Raíz de la instalación, directorio personal, plataforma y variables.
    pub entorno: &'a Entorno,
    /// Configuración ya resuelta (entorno del proceso + `.env`).
    pub config: &'a Config,
    /// Quien embebe la frase de calentamiento.
    pub consultas: &'a dyn FuenteDeConsulta,
    /// Quien embebe los documentos que falten en el relleno.
    pub documentos: &'a dyn FuenteDeDocumento,
    /// Plazos y límites de la descarga del modelo.
    pub red: OpcionesRed,
    /// Reloj en ms (`Date.now()`): marca lo que escribe el relleno y la edad que mide la salud.
    pub reloj: fn() -> i64,
}

/// Línea horizontal de 70 caracteres.
fn regla() -> String {
    "─".repeat(70)
}

/// Un fallo de paso: `❌ setup abortado: <motivo>` y código 1.
fn abortar(consola: &mut Consola, motivo: &str) -> i32 {
    consola.linea("");
    consola.linea(&format!("❌ setup abortado: {motivo}"));
    1
}

/// Ejecuta `preparar` y devuelve el código de salida.
pub fn ejecutar(opciones: &Opciones, p: &Preparacion, consola: &mut Consola) -> i32 {
    consola.linea("");
    consola.linea("🐂  SUGO Engram — setup");
    consola.linea(&regla());
    if opciones.checkpoint {
        return match pasos::checkpoint(p, consola) {
            Ok(()) => 0,
            Err(e) => abortar(consola, &e),
        };
    }
    if opciones.solo_modelo {
        return match modelo::calentar(p, &mut Numeracion::completa(), consola) {
            Ok(()) => {
                consola.linea("\n✅ Modelo listo en caché.");
                0
            }
            Err(e) => abortar(consola, &e),
        };
    }
    match recorrer(p, opciones.desde_instalador, consola) {
        Ok(()) => {
            consola.linea("");
            // Con el instalador no hay «bloque de arriba» que revisar: lo cablea él.
            consola.linea(if opciones.desde_instalador {
                "✅ Base y modelo preparados."
            } else {
                "✅ setup completado. Revisa el bloque de config de arriba y reinicia el cliente MCP."
            });
            0
        }
        Err(e) => abortar(consola, &e),
    }
}

/// Los pasos 0 a 7, en el orden de Node. Con `desde_instalador` se omiten el 6 (bloques para pegar)
/// y el 7 (validación): el instalador ya cableó el cliente y valida UNA vez al cerrar su flujo, y
/// los pasos que quedan se numeran sobre los que de verdad se ejecutan.
fn recorrer(p: &Preparacion, desde_instalador: bool, consola: &mut Consola) -> Result<(), String> {
    let mut pasos_numerados = if desde_instalador {
        Numeracion::del_instalador()
    } else {
        Numeracion::completa()
    };
    consola.linea(&format!("\n{} Entorno", pasos_numerados.rotulo("0")));
    consola.linea(&format!("  Motor: engram {}", p.entorno.version));
    consola.linea("  ✓ Ejecutable propio: no necesita Node ni node_modules.");
    consola.linea(&format!(
        "  Ruta de instalación: {}",
        p.entorno.raiz.replace('\\', "/")
    ));
    pasos::motor_nativo(p, &mut pasos_numerados, consola)?;
    modelo::calentar(p, &mut pasos_numerados, consola)?;
    let vacio = pasos::base_de_datos(p, &mut pasos_numerados, consola)?;
    pasos::estado_del_corpus(vacio, &mut pasos_numerados, consola);
    pasos::rellenar_corpus(p, &mut pasos_numerados, consola);
    if desde_instalador {
        return Ok(());
    }
    consola.linea(&format!(
        "\n{} Config del cliente — pega estos bloques (rutas ya resueltas)",
        pasos_numerados.rotulo("6")
    ));
    consola.linea(&regla());
    for l in bloques::texto(p.entorno)? {
        consola.linea(&l);
    }
    consola.linea(&regla());
    pasos::validar(p, &mut pasos_numerados, consola);
    Ok(())
}

/// Punto de entrada del ejecutable.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    let opciones = match opciones::GRAMATICA.leer_en_proceso(args) {
        Ok(l) => Opciones::de(&l),
        Err(codigo) => return codigo,
    };
    let mut consola = Consola::estandar();
    let preparado = Rutas::detectar().map_err(|e| e.to_string()).and_then(|r| {
        Entorno::del_proceso(
            r.raiz().to_string_lossy().into_owned(),
            crate::instalador::version_claude::ejecutor_claude_real(),
        )
        .map_err(|e| e.to_string())
    });
    let entorno = match preparado {
        Ok(e) => e,
        Err(m) => return abortar(&mut consola, &m),
    };
    // El `.env` ANTES de calentar, rellenar o validar: sin él, en una máquina con otro backend
    // el setup calentaría el modelo equivocado y la validación daría un falso desajuste.
    let mut config = Config::desde_pares(entorno.variables.clone());
    // Un `.env` ilegible no aborta (se sigue con el entorno del proceso) pero tampoco pasa en
    // silencio: si no, se calentaría el modelo por defecto sin que nadie supiera por qué.
    if let Err(e) = config.cargar_env(&Rutas::desde_raiz(&entorno.raiz).archivo_env()) {
        consola.linea(&format!(
            "  ⚠️  {e}. Se sigue con el entorno del proceso, sin el .env."
        ));
    }
    let modelos = Proveedores::desde_config(&config, std::path::Path::new(&entorno.raiz), None);
    let p = Preparacion {
        entorno: &entorno,
        config: &config,
        consultas: &*modelos.embebedor,
        documentos: &*modelos.embebedor,
        red: OpcionesRed::default(),
        reloj: crate::compat_js::ahora_ms,
    };
    let codigo = ejecutar(&opciones, &p, &mut consola);
    let _ = std::io::Write::flush(&mut std::io::stdout());
    codigo
}
