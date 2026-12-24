//! Pasos de `engram preparar` que tocan la base: abrirla, informar del corpus, rellenar lo que
//! falte y validar la instalación; y `--checkpoint`.
//!
//! Dueños: apertura y migración, del almacén ([`Almacen::abrir`] en mantenimiento, idempotente);
//! recuento, de [`estadisticas`]; relleno y grafo, de `reparar_corpus` (el MISMO código que la
//! herramienta `repair` y que `engram almacen reparar`); validación, de [`crate::salud`] (el mismo
//! diagnóstico que `engram verificar` y que la verificación posterior del instalador).

use super::{Numeracion, Preparacion};
use crate::almacen::consola::abrir_con;
use crate::almacen::estadisticas::estadisticas;
use crate::almacen::{Almacen, ModoAlmacen};
use crate::herramientas::consulta::reparar_corpus;
use crate::instalador::consola::Consola;
use crate::instalador::orden_en_path::orden;
use crate::json::Valor;
use crate::rutas::Rutas;
use crate::salud::{diagnosticar, Estado, HechosCorpus, Informe, Mundo};
use std::path::PathBuf;
use std::sync::Mutex;

/// Ruta de la base (`MCP_MEMORY_DB` o `<raíz>/data/memories.db`).
fn ruta_bd(p: &Preparacion) -> PathBuf {
    Rutas::desde_raiz(&p.entorno.raiz).base_de(p.config)
}

/// Abre la base en mantenimiento (la crea y migra si hace falta). La carpeta de datos que falte se
/// crea: una instalación sin repositorio al lado no la trae (R-7).
fn abrir(p: &Preparacion) -> Result<Almacen, String> {
    let ruta = ruta_bd(p);
    if let Some(dir) = ruta.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Por la puerta común de las órdenes de consola: mismo perfil activo y mismo aviso de perfil
    // incompatible que `engram almacen` (Node abría con `openDatabase` en los dos casos).
    abrir_con(&ruta, ModoAlmacen::Mantenimiento, p.reloj, p.config)
        .map(|(a, _)| a)
        .map_err(|e| e.to_string())
}

/// Paso 2: la base se abre y se cierra (el motor nativo es el propio ejecutable: no hay binarios
/// que compilar ni extensiones que localizar, que es lo que este paso diagnosticaba en Node).
///
/// # Errors
/// El texto del fallo, con la causa y qué mirar.
pub fn motor_nativo(
    p: &Preparacion,
    numeracion: &mut Numeracion,
    consola: &mut Consola,
) -> Result<(), String> {
    consola.linea(&format!(
        "\n{} Motor nativo (SQLite integrada)",
        numeracion.rotulo("2")
    ));
    abrir(p).map_err(|e| {
        format!(
            "no se pudo abrir la base de datos. Causas típicas:\n   - La carpeta de datos no es escribible o el disco está lleno.\n   - La ruta de `MCP_MEMORY_DB` no existe o apunta a un fichero que no es de Engram.\n   Detalle: {e}"
        )
    })?;
    consola.linea("  ✓ SQLite integrada: la base abre y migra correctamente.");
    Ok(())
}

/// Paso 4: crea o migra la base y cuenta sus memorias. Devuelve `true` si el corpus está vacío.
///
/// # Errors
/// El texto del fallo al abrir o al contar.
pub fn base_de_datos(
    p: &Preparacion,
    numeracion: &mut Numeracion,
    consola: &mut Consola,
) -> Result<bool, String> {
    consola.linea(&format!("\n{} Base de datos", numeracion.rotulo("4")));
    let mut almacen = abrir(p)?;
    let total = almacen
        .leer(|l| estadisticas(l, false).map(|e| e.total))
        .map_err(|e| e.mensaje_cliente())?;
    // El rótulo es literal como en Node: con `MCP_MEMORY_DB` la ruta real es otra.
    consola.linea(&format!(
        "  ✓ BD inicializada en data/memories.db — {total} memorias."
    ));
    Ok(total == 0)
}

/// Paso 5: estado del corpus. Ya no se siembra: arranca VACÍO a propósito. El ADN da el
/// conocimiento operativo y el corpus se llena con la experiencia del propio usuario (el antiguo
/// seed duplicaba el ADN como memorias y quedaba rancio al actualizarlo).
pub fn estado_del_corpus(vacio: bool, numeracion: &mut Numeracion, consola: &mut Consola) {
    consola.linea(&format!("\n{} Estado del corpus", numeracion.rotulo("5")));
    if vacio {
        consola.linea("  Corpus vacío — correcto: el ADN (recursos/adn.json) ya da el conocimiento operativo;");
        consola.linea(
            "  el corpus se llena con TU experiencia (remember + captura al cierre). Sin seed.",
        );
    } else {
        consola.linea("  El corpus ya tiene memorias.");
    }
}

/// Paso 5.5: backfill del corpus (vectores ausentes y grafo). Es lo que hace que una REINSTALACIÓN
/// materialice lo que falte sin tocar el corpus a mano: el arreglo vive en el ciclo de instalación.
/// Un fallo se informa y NO aborta (como en Node).
pub fn rellenar_corpus(p: &Preparacion, numeracion: &mut Numeracion, consola: &mut Consola) {
    consola.linea(&format!(
        "\n{} Backfill del corpus (vectores ausentes + grafo)",
        numeracion.rotulo("5.5")
    ));
    let almacen = match abrir(p) {
        Ok(a) => Mutex::new(a),
        Err(e) => {
            consola.linea(&format!("  (omitido: {e})"));
            return;
        }
    };
    let datos = crate::rutas::datos_de(std::path::Path::new(&p.entorno.raiz));
    let mut registro = Vec::new();
    let resultado = reparar_corpus(
        &almacen,
        p.documentos,
        Some(&datos),
        (p.reloj)(),
        false,
        &mut registro,
    );
    match resultado {
        Ok(informe) => {
            let acciones = informe
                .campo("repaired")
                .and_then(Valor::como_lista)
                .unwrap_or(&[]);
            for a in acciones {
                if let Some(d) = a.campo("detail").and_then(Valor::como_texto) {
                    consola.linea(&format!("  · {d}"));
                }
            }
        }
        Err(corte) => consola.linea(&format!("  (omitido: {})", corte.mensaje())),
    }
}

/// Paso 7: validación de la instalación de principio a fin (la misma salud que `verificar`).
/// Un fallo de validación se informa y NO aborta.
pub fn validar(p: &Preparacion, numeracion: &mut Numeracion, consola: &mut Consola) {
    consola.linea(&format!(
        "\n{} Validación de la instalación (de principio a fin)",
        numeracion.rotulo("7")
    ));
    let ruta = ruta_bd(p);
    match HechosCorpus::abrir(&ruta, ModoAlmacen::Mantenimiento, p.reloj, p.config) {
        Ok(hechos) => {
            let mut mundo =
                Mundo::del_proceso(p.config.clone(), PathBuf::from(&p.entorno.raiz), &ruta);
            mundo.hogar = Some(PathBuf::from(&p.entorno.home));
            mundo.cwd = PathBuf::from(&p.entorno.cwd);
            let informe = diagnosticar(&hechos, &mundo, (p.reloj)());
            for c in &informe.comprobaciones {
                let icono = match c.estado {
                    Estado::Ok => "✅",
                    Estado::Aviso => "🟡",
                    Estado::Fallo => "❌",
                };
                consola.linea(&format!("  {icono} {}", c.etiqueta));
            }
            consola.linea(&format!("\n  {}", informe.resumen()));
            for texto in lineas_de_cierre(&informe, &orden(p.entorno, "preparar")) {
                consola.linea(&format!("  {texto}"));
            }
        }
        Err(e) => consola.linea(&format!("  No se pudo validar (¿BD/modelo?): {e}")),
    }
    consola.linea(&format!(
        "\n  Más chequeos: `{}` (entorno) · `{}` (corpus).",
        orden(p.entorno, "doctor"),
        orden(p.entorno, "almacen estadisticas")
    ));
    consola.linea("  Reinicia el cliente MCP: las tools y los hooks se cargan al ARRANCAR.");
}

/// Lo que `preparar` dice cuando una validación queda rota (a mano, con los bloques de config
/// pegables más arriba): la frase de Node, con la orden tal como se teclea en este equipo.
fn rojo_al_preparar(preparar: &str) -> String {
    format!("Pega la config de arriba, reinicia el cliente y re-ejecuta `{preparar}` para confirmar verde.")
}

/// Las líneas de cierre de la validación: las decide el dueño de la regla (el cierre del
/// instalador) para que cada clase de rojo diga lo mismo aquí que allí; este paso solo aporta su
/// frase de «repite» y imprime sin iconos de nivel.
fn lineas_de_cierre(informe: &Informe, preparar: &str) -> Vec<String> {
    crate::instalador::presentacion::cierre_de_validacion(informe, &rojo_al_preparar(preparar))
        .into_iter()
        .map(|(_, texto)| texto.to_string())
        .collect()
}

/// `--checkpoint`: consolida el WAL antes de copiar la base a otra máquina.
///
/// # Errors
/// El texto del fallo al abrir o al consolidar.
pub fn checkpoint(p: &Preparacion, consola: &mut Consola) -> Result<(), String> {
    consola.linea("\n[checkpoint] Consolidando WAL en memories.db");
    let mut almacen = abrir(p)?;
    let (en_wal, trasladadas) = almacen.consolidar_wal().map_err(|e| e.to_string())?;
    // La misma forma que `db.pragma(...)` de better-sqlite3: una lista con una fila.
    consola.linea(&format!(
        "  ✓ wal_checkpoint(TRUNCATE) ejecutado: [{{\"busy\":0,\"log\":{en_wal},\"checkpointed\":{trasladadas}}}]"
    ));
    consola
        .linea("  Ahora puedes copiar data/memories.db como archivo único (el -wal queda vacío).");
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn informe(por_hacer: bool, validacion_rota: bool) -> Informe {
        let mut i = Informe::default();
        i.anadir("bd", "Base", Estado::Ok, "ok".into(), None);
        if por_hacer {
            i.anadir_por_hacer("clientes_en_node", "Clientes en Node", "x".into(), None);
        }
        if validacion_rota {
            i.anadir("hook_stop", "Hook Stop", Estado::Fallo, "x".into(), None);
        }
        i
    }

    /// Causa raíz: todo rojo mandaba «re-ejecuta `engram preparar`», también cuando lo único rojo
    /// es «por hacer a mano» (clientes que siguen en la 4.x), que repetir no arregla. Es el gemelo
    /// del cierre del instalador, y ahora lo decide el mismo dueño.
    #[test]
    fn lo_que_queda_por_hacer_no_manda_repetir_preparar() {
        let texto = |i: &Informe| lineas_de_cierre(i, "engram preparar").join("\n");
        let rojo = rojo_al_preparar("engram preparar");
        assert_eq!(texto(&informe(false, false)), "");
        let por_hacer = texto(&informe(true, false));
        assert!(por_hacer.contains("QUEDA ESTO POR HACER"), "{por_hacer}");
        assert!(!por_hacer.contains("engram preparar"), "{por_hacer}");
        assert_eq!(texto(&informe(false, true)), rojo);
        let ambas = texto(&informe(true, true));
        assert!(
            ambas.contains(&rojo) && ambas.contains("QUEDA ESTO POR HACER"),
            "{ambas}"
        );
    }
}
