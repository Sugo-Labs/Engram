//! El hilo de UNA conexión: saludo mutuo, lectura de líneas, reparto de métodos y respuesta.
//!
//! MODELO (decisión D-51): un hilo por conexión, con lecturas bloqueantes, y cada petición se
//! atiende EN LÍNEA en ese hilo. Es lo más plano posible (de la línea recibida a la respuesta no
//! hay más saltos que el reparto por tabla) y los 64 hilos del tope de conexiones son un coste
//! acotado. Node atendía las peticiones de una conexión concurrentemente y las respuestas podían
//! salir desordenadas; el cliente correla por `id`, así que atender en orden es indistinguible
//! para él. `tool.call` y `hook.event` (base de datos y modelos) TAMBIÉN se atienden en línea: un `recall`
//! lento retiene las demás peticiones de su conexión. Pasarlas a un hilo por petición (la tabla
//! de métodos ya las separa del resto) es una decisión de diseño pendiente, no un hecho.
//!
//! Protocolo (cada decisión con su fuente en `docs/daemon-ipc.md` y `servidor.js`):
//!
//! - El servidor saluda PRIMERO con `server_hello`.
//! - Una línea que no es JSON, o que no es un objeto con `id` y `method` de texto, se contesta
//!   `bad_request` y se cierra la conexión. Rareza R-1 de Node NO replicada (decisión D-50): allí
//!   una línea JSON que fuera un número, una cadena no vacía o `true` lanzaba una excepción sin
//!   capturar y TUMBABA el demonio entero, incluso sin autenticar; aquí es un `bad_request` con
//!   `id: null`. Un proceso local con acceso a la tubería no puede matar el demonio con `5\n`.
//! - Mientras la conexión no está autenticada solo caben 64 KiB y 5 s; pasados, se corta (sin
//!   mensaje en el caso del tamaño, con `unauthorized` en el del tiempo).
//! - Con un apagado en curso, cualquier petición recibe `shutting_down` (rareza R-5: en Node era
//!   inalcanzable porque destruía las conexiones en el mismo turno; aquí hay una ventana de
//!   gracia en la que de verdad se contesta, y el cliente de Rust reintenta lo que lo recibe).
//! - Un pánico en un manejador se captura, se registra y se contesta `internal`: la conexión y el
//!   demonio siguen. Un demonio vive meses; un fallo en una petición no puede tumbarlo.
//!
//! Los métodos no escriben en la conexión: devuelven un `Resultado` y este módulo lo envuelve.
//! Una escritura que falla o vence descarta la conexión (un marco a medias no es recuperable).
//!
//! `client` y `pid` del `auth` se aceptan y se ignoran: en Node solo se guardaban y ningún método
//! los leía.
//!
//! Puerta pública: `servir`.

use super::estado::Estado;
use super::reparto::{buscar, Peticion, Resultado};
use super::PROTO;
use crate::error::ErrorTuberia;
use crate::json::{objeto, Valor};
use crate::panico;
use crate::plazos::limite_tras;
use crate::tuberia::marco::{codificar_linea, decodificar_linea, LectorLineas};
use crate::tuberia::saludo::{
    mensaje_server_hello, nuevo_nonce, prueba_cliente, prueba_servidor, pruebas_iguales,
};
use crate::tuberia::transporte::Conexion;
use std::sync::Arc;
use std::time::Instant;

/// `params` ausente: el `undefined` de JavaScript.
static SIN_PARAMS: Valor = Valor::Nulo;

/// Qué hace el bucle tras tratar una línea.
enum Flujo {
    Seguir,
    Terminar,
}

/// Cuerpo del hilo de una conexión: sirve hasta que se cierra y limpia todo rastro.
pub(super) fn servir(estado: &Arc<Estado>, id: u64, conexion: &Arc<Conexion>) {
    if let Err(causa) = panico::capturar(|| bucle(estado, id, conexion)) {
        estado.log(&format!(
            "[engramd] pánico en una conexión (se cierra solo esa conexión): {causa}"
        ));
    }
    estado.conexiones.quitar(id);
    // Un oído muerto no puede seguir siendo destinatario.
    estado.oidos.baja(id);
    conexion.cerrar();
    // Se fue el ÚLTIMO cliente activo: empieza la cuenta atrás de la descarga de modelos. Los
    // oídos pasivos que sigan conectados no cuentan.
    if estado.conexiones.activas() == 0 {
        estado.armar_descarga(None);
    }
}

fn bucle(estado: &Arc<Estado>, id: u64, conexion: &Arc<Conexion>) {
    let limites = &estado.opciones.limites;
    let nonce_s = match nuevo_nonce() {
        Ok(n) => n,
        Err(e) => {
            estado.log(&format!("[engramd] no se pudo saludar: {e}"));
            return;
        }
    };
    let hello = mensaje_server_hello(&nonce_s, &estado.opciones.version, PROTO);
    if !enviar(estado, conexion, &hello) {
        return;
    }
    let mut lector = LectorLineas::con_limite(limites.limite_pre_auth);
    let mut autenticado = false;
    let limite_saludo = limite_tras(Instant::now(), limites.tiempo_saludo);
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        loop {
            match lector.siguiente() {
                Ok(Some(linea)) => {
                    let mut ctx = Linea {
                        estado,
                        id,
                        conexion,
                        nonce_s: &nonce_s,
                        autenticado: &mut autenticado,
                        lector: &mut lector,
                    };
                    if let Flujo::Terminar = ctx.tratar(&linea) {
                        return;
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    exceso(estado, conexion, autenticado);
                    return;
                }
            }
        }
        // Solo el saludo tiene fecha límite: las conexiones autenticadas viven hasta que el
        // cliente cierra (los oídos viven horas).
        let limite = (!autenticado).then_some(limite_saludo);
        match conexion.leer(&mut buffer, limite) {
            Ok(0) => return,
            Ok(n) => lector.empujar(&buffer[..n]),
            Err(ErrorTuberia::Timeout(_)) => {
                enviar_error_y_cerrar(
                    estado,
                    conexion,
                    &Valor::Numero(0.0),
                    &ErrorTuberia::Unauthorized("timeout de handshake".to_string()),
                );
                return;
            }
            Err(_) => return,
        }
    }
}

/// La línea superó el límite de su fase.
fn exceso(estado: &Estado, conexion: &Conexion, autenticado: bool) {
    if autenticado {
        // Una línea legítima demasiado grande: error cortés y cierre ordenado.
        enviar_error_y_cerrar(
            estado,
            conexion,
            &Valor::Nulo,
            &ErrorTuberia::BadRequest("línea supera 32 MiB".to_string()),
        );
    } else {
        // Antes de autenticar solo puede ser una inundación: se corta sin ceremonia.
        estado.log(&format!(
            "[engramd] conexión pre-auth cerrada: superó {} bytes sin autenticar (posible DoS)",
            estado.opciones.limites.limite_pre_auth
        ));
        conexion.cerrar();
    }
}

/// Lo que hace falta para tratar una línea de una conexión.
struct Linea<'a> {
    estado: &'a Arc<Estado>,
    id: u64,
    conexion: &'a Arc<Conexion>,
    nonce_s: &'a str,
    autenticado: &'a mut bool,
    lector: &'a mut LectorLineas,
}

impl Linea<'_> {
    fn tratar(&mut self, linea: &[u8]) -> Flujo {
        let valor = match decodificar_linea(linea) {
            // Líneas en blanco: se ignoran (keepalive tolerante).
            Ok(None) => return Flujo::Seguir,
            Ok(Some(v)) => v,
            Err(_) => {
                enviar_error_y_cerrar(
                    self.estado,
                    self.conexion,
                    &Valor::Nulo,
                    &ErrorTuberia::BadRequest("línea no es JSON válido".to_string()),
                );
                return Flujo::Terminar;
            }
        };
        // Debe ser un objeto con `id` (la CLAVE, aunque valga `null`) y `method` de texto. Si no, se
        // devuelve el `id` que traiga (o `null`: también para los escalares, ver R-1).
        let metodo = valor.campo("method").and_then(Valor::como_texto);
        let id = valor.campo("id");
        let (Some(metodo), Some(id)) = (metodo, id) else {
            enviar_error_y_cerrar(
                self.estado,
                self.conexion,
                id.unwrap_or(&SIN_PARAMS),
                &ErrorTuberia::BadRequest("falta id o method".to_string()),
            );
            return Flujo::Terminar;
        };
        let params = valor.campo("params").unwrap_or(&SIN_PARAMS);

        // Con el apagado en curso, TODO recibe `shutting_down` (también sin autenticar, como Node).
        if self.estado.apagando() {
            responder(
                self.estado,
                self.conexion,
                id,
                Err(ErrorTuberia::ShuttingDown(
                    "el daemon se está cerrando".to_string(),
                )),
            );
            return Flujo::Seguir;
        }
        if !*self.autenticado {
            return self.saludo(id, metodo, params);
        }
        self.despachar(id, metodo, params)
    }

    /// Saludo mutuo, lado servidor. Se verifica `proof_c` y se contesta `proof_s`: el token nunca
    /// viaja y un extremo que no lo conozca no puede producir ninguna de las dos pruebas.
    fn saludo(&mut self, id: &Valor, metodo: &str, params: &Valor) -> Flujo {
        let rechazo = |mensaje: &str| {
            enviar_error_y_cerrar(
                self.estado,
                self.conexion,
                id,
                &ErrorTuberia::Unauthorized(mensaje.to_string()),
            );
            Flujo::Terminar
        };
        if metodo != "auth" {
            return rechazo("primer mensaje debe ser auth");
        }
        let (Some(nonce_c), Some(proof_c)) = (
            params.campo("nonce_c").and_then(Valor::como_texto),
            params.campo("proof_c").and_then(Valor::como_texto),
        ) else {
            return rechazo("auth mal formado: faltan nonce_c/proof_c");
        };
        let testigo = self.estado.testigo().valor();
        let esperado = prueba_cliente(testigo, self.nonce_s, nonce_c);
        // Tiempo constante: un `==` cortaría en el primer byte distinto y filtraría por tiempo
        // cuántos coinciden.
        if !pruebas_iguales(proof_c, &esperado) {
            return rechazo("proof_c inválido: el cliente no prueba el token");
        }
        *self.autenticado = true;
        self.lector
            .fijar_limite(self.estado.opciones.limites.limite_linea);
        let proof_s = prueba_servidor(testigo, self.nonce_s, nonce_c);
        // `version` y `proto` se repiten en el resultado por comodidad, aunque el cliente ya los
        // tiene del saludo.
        let resultado = objeto([
            ("ok", Valor::Booleano(true)),
            ("proof_s", Valor::Texto(proof_s)),
            (
                "version",
                Valor::Texto(self.estado.opciones.version.clone()),
            ),
            ("proto", Valor::Numero(PROTO as f64)),
        ]);
        if responder(self.estado, self.conexion, id, Ok(resultado)) {
            Flujo::Seguir
        } else {
            Flujo::Terminar
        }
    }

    /// Reparto por tabla de una petición autenticada.
    fn despachar(&mut self, id: &Valor, metodo: &str, params: &Valor) -> Flujo {
        // Petición en curso hasta que se envíe la respuesta: el apagado espera a que baje a 0.
        let _en_curso = self.estado.peticion();
        let peticion = Peticion::nueva(self.estado, self.id, self.conexion, metodo, params);
        let resultado: Resultado = match buscar(metodo) {
            None => Err(ErrorTuberia::BadRequest(format!(
                "método desconocido: {metodo}"
            ))),
            Some(m) => protegido(self.estado, metodo, || (m.ejecutar)(&peticion)),
        };
        let enviada = responder(self.estado, self.conexion, id, resultado);
        // Responder PRIMERO y cerrar DESPUÉS: quien pidió el apagado recibe su respuesta.
        if let Some(motivo) = peticion.cierre_pedido() {
            self.estado.solicitar_cierre(motivo);
        }
        if peticion.toques_pedidos() {
            self.estado.despertar_toques();
        }
        if enviada {
            Flujo::Seguir
        } else {
            Flujo::Terminar
        }
    }
}

/// Ejecuta un manejador capturando su pánico: se registra y la petición recibe `internal`. La
/// conexión y el demonio siguen (un manejador roto no puede dejar sin servicio a todos los clientes).
fn protegido(estado: &Estado, metodo: &str, f: impl FnOnce() -> Resultado) -> Resultado {
    panico::capturar(f).unwrap_or_else(|causa| {
        estado.log(&format!(
            "[engramd] pánico en el manejador de {metodo} (la petición recibe un error y el demonio sigue): {causa}"
        ));
        Err(ErrorTuberia::Internal(
            "error interno del demonio".to_string(),
        ))
    })
}

/// `{id, error: {code, message}}`.
fn mensaje_error(id: &Valor, e: &ErrorTuberia) -> Valor {
    objeto([
        ("id", id.clone()),
        (
            "error",
            objeto([
                ("code", Valor::Texto(e.codigo().to_string())),
                ("message", Valor::Texto(e.mensaje().to_string())),
            ]),
        ),
    ])
}

/// Envía la respuesta de una petición. Devuelve si pudo escribirla.
fn responder(estado: &Estado, conexion: &Conexion, id: &Valor, resultado: Resultado) -> bool {
    let mensaje = match resultado {
        Ok(r) => objeto([("id", id.clone()), ("result", r)]),
        Err(e) => mensaje_error(id, &e),
    };
    enviar(estado, conexion, &mensaje)
}

/// Envía un error y cierra la conexión de forma ORDENADA (`socket.end()` de Node): el error se
/// escribe antes de cerrar y la entrada pendiente se vacía con cotas, así que el cliente alcanza a
/// leerlo aunque siguiera enviando.
fn enviar_error_y_cerrar(estado: &Estado, conexion: &Conexion, id: &Valor, e: &ErrorTuberia) {
    enviar(estado, conexion, &mensaje_error(id, e));
    // `cerrar` a secas descartaría la entrada que el cliente aún tiene en vuelo y, en macOS, con
    // ella el error recién escrito (el cliente vería un corte sin motivo); la despedida la vacía
    // con cotas.
    conexion.cerrar_ordenado();
}

/// Escribe un mensaje como una línea. Si no se puede (el cliente se fue, no lee y vence el tope de
/// escritura, mensaje no serializable) descarta la conexión y devuelve `false`: un marco a
/// medias dejaría al cliente sin poder interpretar nada más.
fn enviar(estado: &Estado, conexion: &Conexion, mensaje: &Valor) -> bool {
    let linea = match codificar_linea(mensaje) {
        Ok(l) => l,
        Err(e) => {
            estado.log(&format!("[engramd] respuesta no serializable: {e}"));
            return false;
        }
    };
    let limite = limite_tras(Instant::now(), estado.opciones.limites.tiempo_escritura);
    match conexion.escribir(&linea, Some(limite)) {
        Ok(()) => true,
        Err(_) => {
            conexion.cerrar();
            false
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::demonio::opciones::Opciones;
    use crate::demonio::registro::Registro;
    use crate::demonio::testigo::Testigo;
    use std::sync::mpsc::sync_channel;

    #[test]
    fn un_panico_en_un_manejador_se_convierte_en_error_interno_y_queda_registrado() {
        let dir = std::env::temp_dir().join(format!("engram-conexion-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, _rx) = sync_channel(1);
        let opciones = Opciones::nuevas(dir.join("m.db"), &dir, Config::default());
        let registro = Registro::nuevo(dir.join("daemon.log"), false);
        let base = crate::demonio::base_datos::BaseDelDemonio::abrir(&opciones, &registro).unwrap();
        let estado = Estado::nuevo(
            opciones,
            registro,
            Testigo::crear(&dir.join("daemon.token")).unwrap(),
            base,
            tx,
        )
        .unwrap();
        // Sin el gancho de pánico por defecto el mensaje del pánico de prueba no ensucia la salida.
        let previo = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = protegido(&estado, "prueba.panico", || panic!("fallo inducido"));
        std::panic::set_hook(previo);
        assert_eq!(r.unwrap_err().codigo(), "internal");
        let log = std::fs::read_to_string(dir.join("daemon.log")).unwrap();
        assert!(
            log.contains("pánico en el manejador de prueba.panico"),
            "{log}"
        );
        assert!(log.contains("fallo inducido"), "{log}");
        // Un manejador que sí responde pasa tal cual.
        assert!(protegido(&estado, "ok", || Ok(Valor::Nulo)).is_ok());
        estado.temporizador.detener();
        estado.detener_toques();
        estado.medidas.vaciar(std::time::Instant::now());
        estado.base.cerrar(&estado.registro);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
