//! `engram demonio`: el demonio de la tubería local, en primer plano.
//!
//! Sustituye al `node bin/engramd.js` de la 4.x: no tiene argumentos ni subórdenes (instalar, parar
//! y consultar el servicio de arranque son del instalador). Se detiene con `Ctrl+C`, `SIGTERM` o
//! `admin.shutdown`. Stdout no se usa nunca; el registro va a `daemon.log` y a stderr.
//!
//! Es el demonio del producto: abre el almacén, enchufa los modelos reales y sirve el contrato
//! completo (herramientas, eventos de hook, REST local y puente con la Colmena). Es el único
//! demonio: lo lanzan el cliente y el servicio de arranque (`rutas::demonio`, D-722).

use engram_motor::demonio;

/// Sirve hasta que se pide el cierre. Código 0 tras un cierre limpio o si ya había un demonio
/// propio vivo; 1 si no pudo arrancar; 2 si se le pasaron argumentos.
pub fn ejecutar(args: &[String]) -> i32 {
    if let Err(codigo) = demonio::GRAMATICA.leer_en_proceso(args) {
        return codigo;
    }
    demonio::servir_proceso()
}
