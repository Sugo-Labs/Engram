//! `engram desinstalar`: deshace lo que `engram instalar` cableó en los clientes y borra la carpeta
//! del motor, sin borrar jamás los datos salvo con `--borrar-datos`.
//!
//! Cáscara fina: toda la lógica (plan por dueños, aplicación, códigos de salida) vive en
//! `engram_motor::instalador::desinstalar`. Código de salida: 0 hecho, simulación o nada que
//! deshacer; 1 alguna acción falló; 2 uso erróneo; 3 el demonio no se deja parar.

use engram_motor::instalador::desinstalar::ejecutar_proceso;

/// Ejecuta la desinstalación con los argumentos que siguen a `desinstalar`.
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(args)
}
