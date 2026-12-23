//! El demonio como PROCESO (`engram demonio`): primer plano, señales y salida con código.
//!
//! Hace lo que `bin/engramd.js`, en el mismo orden: cargar el `.env` sin pisar el entorno, resolver
//! la base de datos, enchufar los modelos reales ([`super::modelos`]), arrancar y esperar al cierre. No acepta argumentos ni órdenes (la gestión del
//! servicio de arranque es del instalador, no del demonio). Stdout no se usa jamás; el registro va
//! a `daemon.log` y a stderr.
//!
//! Códigos de salida (los de Node): 0 tras un cierre limpio y también cuando ya había un demonio
//! propio vivo (no es una avería); 1 si no pudo arrancar; [`CODIGO_BASE_OCUPADA`] (3) si otro
//! demonio posee ya esa base por otra ruta o con otro usuario (el servicio de arranque no lo
//! relanza: reintentar no lo arregla). Con un relevo en curso sobre la instalación sale con 1 sin
//! abrir la base, a propósito: así el gestor de servicios lo reintenta y vuelve al acabar el relevo.
//!
//! Un pánico en cualquier hilo se registra (con su ubicación) en `daemon.log` además de stderr:
//! un servicio sin consola perdería el rastro del único dato con el que se diagnostica. Los
//! pánicos de manejadores de petición se capturan antes y no llegan aquí (ver [`super::conexion`]);
//! esto cubre el resto.
//!
//! # Política de pánico (dueño único; el registro de la decisión es D-710)
//!
//! Estado actual (rust.md B.6: programa de larga duración con varios hilos, así `unwind`):
//! - `Cargo.toml` no declara `panic` en ningún perfil: `dev`, `test` y `release` quedan en el
//!   `unwind` por defecto. El demonio NO es «caer rápido bajo supervisor»: cae un hilo, no el proceso.
//! - `release` lleva `overflow-checks = true` (rust.md B.5; coste medido indistinguible del ruido):
//!   un desbordamiento entero es un pánico capturado, no un valor corrupto en silencio.
//! - Captura ÚNICA ([`crate::panico::capturar`]) en la cima de cada hilo de trabajo: conexión
//!   ([`super::conexion`], y otro por manejador con `protegido`: la petición recibe `internal`),
//!   aceptador de la tubería ([`super::aceptador`]) y aceptador HTTP (`red::http`), por vuelta del
//!   bucle: se registra y se sigue aceptando, con el `crate::red::freno::Freno` si se repite.
//!   El manejador de la API REST, el diagnóstico del `doctor` REST, el temporizador de descarga, la
//!   descarga de modelos, cada medida de un turno ([`super::medidas`]), cada paso del cierre y la
//!   trampa de SQLite capturan también.
//! - Todo `Mutex` se toma con [`crate::sincro::bloquear`] (o `unwrap_or_else(PoisonError::into_inner)`):
//!   el veneno se IGNORA a propósito y se sigue con el contenido. En el almacén es seguro porque
//!   `Almacen::escribir` deshace la transacción en el `Drop` al desenrollar; en el resto, las
//!   operaciones bajo cerrojo son atómicas. Ningún cerrojo propaga el veneno a otros hilos.
//! - El gancho de pánico escribe por [`super::registro::Registro::escribir_sin_bloqueo`] (`try_lock`;
//!   con el cerrojo tomado sale solo por stderr): un pánico dentro de la sección crítica del registro
//!   desenrolla con el cerrojo tomado y esperarlo colgaba el hilo. Ningún `Drop` escribe al registro.
//! - Hilo principal: sondea señales y el cierre; un pánico suyo desenrolla y termina el proceso
//!   (código 101), sin ejecutar el cierre ordenado. El precalentamiento de modelos, la comprobación
//!   de versión y los temporizadores capturan también y dejan la causa en el registro.
//! - Hilo de modelos/inferencia: la cuadrilla de `inferencia::hilos` captura el pánico de cada
//!   unidad y devuelve `HiloCaido`; el del llamante se relanza hacia la conexión, que lo captura.
//! - Hooks y consola (proceso corto): sin captura; un pánico termina el proceso con 101 y el mensaje
//!   por stderr (el hook cae a su salida segura en el cliente). El servidor MCP y el puente
//!   capturan en la cima de cada hilo de petición (`panico::capturar`): la petición recibe un error
//!   interno con la causa, se libera su turno y su marca de «en vuelo», y el proceso sigue.
//! - Fuentes de pánico que quedan, con `unwrap/expect/panic` ya vetados: índices y rebanadas,
//!   desbordamiento (ahora pánico también en `release`), dependencias, y
//!   FFI/`unsafe` (SQLite, núcleos vectoriales, `transmute` de la cuadrilla), donde un fallo real es
//!   violación de acceso y `catch_unwind` no lo atrapa. Un fallo de memoria aborta sin desenrollar.
//!
//! Puerta pública: [`servir_proceso`].

use super::ciclo::Demonio;
use super::modelos::Modelos;
use super::opciones::Opciones;
use super::registro::Registro;
use super::senales;
use crate::config::Config;
use crate::error::ErrorDemonio;
use crate::rutas::Rutas;
use std::time::Duration;

/// Cada cuánto el hilo principal mira las señales entre esperas del cierre.
const SONDEO_SENALES: Duration = Duration::from_millis(100);

/// Código de salida cuando la base ya la posee otro demonio ([`ErrorDemonio::BaseOcupada`]). Ni 0
/// (no es un cierre limpio ni un demonio propio ya vivo) ni 1 (avería): distinto para que quien
/// supervisa pueda no reintentar. Único dueño: el servicio de Linux y el cliente que lo lanza lo leen
/// de aquí.
pub const CODIGO_BASE_OCUPADA: i32 = 3;

/// Sirve hasta que se pide el cierre y devuelve el código de salida del proceso.
pub fn servir_proceso() -> i32 {
    // La base, su `-wal`, las copias y los registros los crean piezas distintas (SQLite entre
    // ellas): con la máscara, todo lo que nazca de este proceso es solo para el usuario.
    #[cfg(unix)]
    crate::escritura_atomica::mascara::cerrar_la_del_proceso();
    let rutas = match Rutas::detectar() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("engram demonio: {e}");
            return 1;
        }
    };
    // El entorno manda sobre el `.env` (no se pisa nada ya definido), como `loadEnv` de Node. Un
    // `.env` ilegible no impide arrancar: se avisa y se sigue con el entorno que hay.
    let mut config = Config::desde_proceso();
    if let Err(e) = config.cargar_env(&rutas.archivo_env()) {
        eprintln!("engram demonio: aviso: {e}");
    }
    let ruta_bd = rutas.base_de(&config);
    let modelos = Modelos::reales(&config, rutas.raiz());
    let mut opciones = Opciones::nuevas(ruta_bd, rutas.raiz(), config);
    opciones.registro_a_stderr = true;
    modelos.enchufar(&mut opciones);
    servir(opciones)
}

/// El cuerpo de [`servir_proceso`] sobre unas opciones ya resueltas.
fn servir(opciones: Opciones) -> i32 {
    senales::instalar();
    let raiz = opciones.raiz.clone();
    let demonio = match Demonio::arrancar(opciones) {
        Ok(d) => d,
        Err(ErrorDemonio::YaCorriendo(_)) => return 0,
        Err(ErrorDemonio::BaseOcupada(m)) => {
            eprintln!("engram demonio: {m}");
            return CODIGO_BASE_OCUPADA;
        }
        Err(e) => {
            // `arrancar` ya lo dejó en el registro; esto es para quien lo lanzó a mano.
            eprintln!("engram demonio: {e}");
            return 1;
        }
    };
    let estado = std::sync::Arc::clone(demonio.estado());
    sanear_arranque_en_segundo_plano(&raiz, &estado.registro);
    // Vía SIN bloqueo: el pánico puede estar desenrollando desde dentro del propio registro con su
    // cerrojo tomado, y `Mutex` no es reentrante (ver `Registro::escribir_sin_bloqueo`).
    std::panic::set_hook(Box::new(move |info| {
        estado
            .registro
            .escribir_sin_bloqueo(&format!("[engramd] pánico: {info}"));
    }));
    let motivo = loop {
        if let Some(s) = senales::pendiente() {
            break s.to_string();
        }
        if let Some(m) = demonio.esperar_cierre(SONDEO_SENALES) {
            break m;
        }
    };
    demonio.apagar(&motivo);
    0
}

/// Autorreparación de la entrada de arranque rota (ver
/// [`crate::servicio::entorno::sanear_entrada_huerfana`]), fuera del camino de la puesta en
/// servicio: consultar el registro lanza procesos del sistema con tope de tiempo y el demonio ya
/// está aceptando conexiones, así que no debe esperar a esto. Hilo de un solo uso (acaba al
/// terminar la consulta; si el demonio cierra antes, el proceso lo arrastra sin daño: la baja es
/// idempotente y la repetirá el siguiente arranque). Mejor esfuerzo: todo desenlace va al registro
/// y nunca cambia el código de salida ni retrasa el cierre.
fn sanear_arranque_en_segundo_plano(raiz: &std::path::Path, registro: &std::sync::Arc<Registro>) {
    let raiz = raiz.to_path_buf();
    let registro_hilo = std::sync::Arc::clone(registro);
    let lanzado = std::thread::Builder::new()
        .name("engram-saneo-arranque".to_string())
        .spawn(move || {
            let mut emitir = |m: crate::servicio::Mensaje| {
                registro_hilo.escribir(&format!("[engramd] {}", m.texto))
            };
            if let Err(e) = crate::servicio::entorno::sanear_entrada_huerfana(&raiz, &mut emitir) {
                registro_hilo.escribir(&format!(
                    "[engramd] no se pudo sanear la entrada de arranque: {e}"
                ));
            }
        });
    if let Err(e) = lanzado {
        registro.escribir(&format!(
            "[engramd] no se pudo lanzar el saneo de la entrada de arranque: {e}"
        ));
    }
}
