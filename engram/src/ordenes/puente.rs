//! `engram puente`: relé de líneas JSON hacia el demonio por entrada y salida estándar.
//!
//! Lo lanza la extensión de VS Code y lo mantiene vivo; stdout es protocolo puro y stderr solo
//! lleva el fallo fatal de arranque. El protocolo está documentado en `engram_motor::puente`.

use engram_motor::puente;

/// Sirve el puente hasta que el cliente cierra la entrada. Código 0 al cerrarse limpio; 1 si no
/// pudo empezar (sin raíz de instalación); 2 ante un argumento (nada se arranca).
pub fn ejecutar(args: &[String]) -> i32 {
    if let Err(codigo) = puente::GRAMATICA.leer_en_proceso(args) {
        return codigo;
    }
    match puente::servir_proceso() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("engram puente: {e}");
            1
        }
    }
}
