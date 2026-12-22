//! El REST local del demonio y la entrega del panel web: porte de `src/http-server.js`.
//!
//! Vive DENTRO del proceso del demonio (decisión de arquitectura): cada ruta llama a la misma
//! función interna que el método `admin.*`/`tool.call` equivalente de la tubería, de modo que no
//! hay lógica de datos en este módulo, solo traducción HTTP ⇄ JSON. Un segundo servidor con su
//! propio acceso a la base queda descartado: sería otro escritor del almacén.
//!
//! Un dueño por regla:
//! - `perimetro`: la guarda (socket, `Host`, `Origin`) y de dónde se lee la sesión de la API.
//! - `propietario`: de qué usuario es el proceso que llama (solo Linux lo dice).
//! - `doctor`: el diagnóstico de entorno, con caché, tope y un solo vuelo.
//! - `estatico`: el panel incrustado.
//! - `respuesta`: la forma de las respuestas JSON.
//! - `rutas`: las rutas de la API, cada familia en su módulo.
//! - este módulo: el orden del enrutado (guarda → CORS → preflight → estático → canje → sesión →
//!   rutas → 404).
//!
//! Servidor HTTP: el de [`crate::red::http::servidor`], solo loopback.
//!
//! Puerta pública: [`ManejadorRest`], [`lanzar`] e [`incidencias_del_panel`].

mod doctor;
mod estatico;
mod perimetro;
mod propietario;
mod respuesta;
mod rutas;

use crate::almacen::memorias::cobertura_leccion;
use crate::consola::doctor::diagnostico_del_proceso;
use crate::demonio::estado::Estado;
use crate::json::Valor;
use crate::red::http::servidor::{
    ContextoConexion, LimitesServidor, Manejador, MetodoHttp, PeticionHttp, RespuestaHttp,
    ServidorHttp, Suceso,
};
use doctor::{Proveedor, ServicioDoctor};
use respuesta::error_json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Sucesos del servidor HTTP del panel en este proceso (rechazos por tope, conexiones
/// descartadas, pánicos, fallos al aceptar o al crear hilos).
static INCIDENCIAS_DEL_PANEL: AtomicU64 = AtomicU64::new(0);

/// Incidencias del panel REST registradas en este proceso (las enseña `health`).
///
/// Por qué un total del proceso y no los [`crate::red::http::servidor::Contadores`] del servidor:
/// `health` no ve el servidor (vive en el estado del demonio y el diagnóstico solo recibe el
/// mundo), y la foto de cada servidor es de quien lo maneja. El detalle de cada incidencia está en
/// su línea del registro del demonio (auditoría 09/12, M7-06).
pub fn incidencias_del_panel() -> u64 {
    INCIDENCIAS_DEL_PANEL.load(Ordering::Relaxed)
}

/// Cabecera `Access-Control-Allow-Methods`: `PUT` entra por la pestaña de configuración
/// (`PUT /api/env`) y sin anunciarlo el navegador ni intentaría la petición real tras el preflight.
const METODOS_PERMITIDOS: &str = "GET, POST, PUT, OPTIONS";

/// Puerto por defecto del panel (el de Node) cuando `ENGRAM_HTTP_PORT` falta o no es válido.
const PUERTO_POR_DEFECTO: f64 = 3001.0;

/// Arranca el panel REST si el entorno lo pide (`ENGRAM_HTTP` a `1` o `true`), SOLO en loopback: las
/// rutas mutan el corpus y su única autenticación es la sesión del panel, así que jamás se
/// exponen a la red. Devuelve el servidor vivo (quien lo guarda lo cierra al apagar) y deja anotado
/// su puerto para `admin.status`. Un fallo no es crítico: se registra y el demonio sigue sin REST.
///
/// La línea del registro lleva la URL a secas, que no abre nada: la que sí abre lleva un vale y la
/// compone `engram panel` (`consola::panel`), que lo pide por la tubería.
///
/// `ENGRAM_HTTP_PORT`, por el lector único ([`crate::config::Config::numero`]): un entero de 0 a 65535 (el 0 pide
/// uno efímero, útil en pruebas) o, ausente o no válido, 3001 con aviso.
pub fn lanzar(estado: &Arc<Estado>) -> Option<ServidorHttp> {
    let config = &estado.opciones.config;
    if !config.booleano("ENGRAM_HTTP", false) {
        return None;
    }
    let puerto = config
        .numero("ENGRAM_HTTP_PORT")
        .unwrap_or(PUERTO_POR_DEFECTO);
    // El catálogo acota el puerto a 0..=65535 (D-731): la conversión no pierde nada.
    let manejador = Arc::new(ManejadorRest::nuevo(Arc::clone(estado)));
    let resultado = ServidorHttp::iniciar(puerto as u16, LimitesServidor::default(), manejador)
        .map_err(|e| e.to_string());
    match resultado {
        Ok(servidor) => {
            estado.anotar_rest(Some(servidor.puerto()));
            estado.log(&format!(
                "[engramd] panel REST en http://127.0.0.1:{}/ (ENGRAM_HTTP)",
                servidor.puerto()
            ));
            Some(servidor)
        }
        Err(motivo) => {
            estado.log(&format!(
                "[engramd] no pude arrancar el panel REST (no crítico): {motivo}"
            ));
            None
        }
    }
}

/// Enrutador del REST local: lleva el estado del demonio al que traduce cada ruta.
pub struct ManejadorRest {
    estado: Arc<Estado>,
    doctor: ServicioDoctor,
}

impl ManejadorRest {
    /// Enrutador sobre el estado de un demonio en marcha.
    pub fn nuevo(estado: Arc<Estado>) -> ManejadorRest {
        let para_el_calculo = Arc::clone(&estado);
        let proveedor: Arc<Proveedor> = Arc::new(move || diagnostico_del_estado(&para_el_calculo));
        ManejadorRest {
            estado,
            doctor: ServicioDoctor::nuevo(proveedor),
        }
    }

    /// El orden de decisión es el de Node y es de seguridad: la guarda va ANTES de cualquier otra
    /// cosa (incluido el preflight, para que un navegador ajeno no llegue a lanzar la petición
    /// real), y la `403` no lleva cabeceras CORS.
    fn enrutar(&self, conexion: &ContextoConexion, peticion: &PeticionHttp) -> RespuestaHttp {
        if !perimetro::permitida(conexion, peticion) {
            return sin_almacenar(error_json(
                403,
                "Origen u Host no permitido: el panel local solo acepta peticiones same-origin (127.0.0.1/localhost).",
            ));
        }
        let respuesta = if peticion.metodo == MetodoHttp::Options {
            RespuestaHttp::vacia(204)
        } else {
            self.ruta(conexion, peticion)
        };
        con_cors(respuesta, peticion)
    }

    /// Las rutas, por ruta y método exactos. El estático va ANTES de la sesión y sin ella: el
    /// panel tiene que cargar para poder leer el vale de su URL, y sus ficheros son la interfaz
    /// incrustada en el ejecutable, sin datos del corpus ni de la configuración. Todo lo demás
    /// (la API y lo desconocido) la exige: un `404` sin sesión revelaría qué rutas existen.
    fn ruta(&self, conexion: &ContextoConexion, peticion: &PeticionHttp) -> RespuestaHttp {
        if peticion.metodo == MetodoHttp::Get {
            if let Some(estatica) = estatico::servir(&peticion.ruta) {
                return estatica;
            }
        }
        sin_almacenar(self.api(conexion, peticion))
    }

    /// La API (y lo desconocido), tras la sesión. El canje del vale va antes: es lo que la abre.
    fn api(&self, conexion: &ContextoConexion, peticion: &PeticionHttp) -> RespuestaHttp {
        if rutas::sesion::es_canje(peticion) {
            return rutas::sesion::canjear(&self.estado, conexion, peticion);
        }
        let autorizada = perimetro::clave_de_sesion(peticion)
            .is_some_and(|clave| self.estado.accesos.autorizar(&clave));
        if !autorizada {
            return sin_permiso(SIN_SESION);
        }
        if let Some(respuesta) = rutas::despachar(&self.estado, &self.doctor, peticion) {
            return respuesta;
        }
        error_json(
            404,
            &format!(
                "No encontrado: {} {}",
                peticion.metodo.nombre(),
                peticion.ruta
            ),
        )
    }
}

/// Marca una respuesta de la API como no almacenable.
///
/// PORQUÉ: lleva datos del corpus y de la configuración; sin `no-store` el navegador (o un proxy
/// del equipo) puede dejarlos en su caché y servirlos de nuevo con el panel ya cerrado o bloqueado.
/// Lo estático NO lo lleva: es la interfaz incrustada, sin datos, y cachearla es lo deseable.
fn sin_almacenar(respuesta: RespuestaHttp) -> RespuestaHttp {
    respuesta.con_cabecera("Cache-Control", "no-store")
}

/// El mensaje de una petición a la API sin sesión, o con una que ya no vale.
const SIN_SESION: &str = "La sesión del panel no existe o ha caducado: vuelve a abrirlo con `engram panel` o desde la extensión.";

/// La `401`, con un mensaje fijo que no repite nada de lo recibido: ni un vale ni una clave acaban
/// en una respuesta. `WWW-Authenticate` es obligatoria en una `401` (RFC 7235) y dice qué esquema se
/// espera.
fn sin_permiso(mensaje: &str) -> RespuestaHttp {
    error_json(401, mensaje).con_cabecera("WWW-Authenticate", perimetro::ESQUEMA_SESION)
}

/// Cabeceras CORS. Same-origin no necesita `Access-Control-Allow-Origin`; si el navegador manda
/// `Origin` (siempre en los `POST`) se refleja, ya validado por la guarda. Nunca `*`: reabriría el
/// CSRF desde cualquier web.
fn con_cors(respuesta: RespuestaHttp, peticion: &PeticionHttp) -> RespuestaHttp {
    let mut r = respuesta;
    if let Some(origen) = peticion.cabeceras.obtener("origin") {
        if !origen.is_empty() {
            r = r.con_cabecera("Access-Control-Allow-Origin", origen);
        }
    }
    r.con_cabecera("Vary", "Origin")
        .con_cabecera("Access-Control-Allow-Methods", METODOS_PERMITIDOS)
        .con_cabecera("Access-Control-Allow-Headers", "Content-Type")
}

impl Manejador for ManejadorRest {
    /// Lo que el servidor HTTP cuenta como notable va al registro del demonio, una línea por suceso,
    /// y suma una incidencia para `health`.
    fn suceso(&self, suceso: &Suceso) {
        INCIDENCIAS_DEL_PANEL.fetch_add(1, Ordering::Relaxed);
        let linea = match suceso {
            Suceso::RechazadaPorTope { tope } => {
                format!("conexión rechazada: tope de {tope} conexiones simultáneas")
            }
            Suceso::ManejadorEnPanico { mensaje } => {
                format!("una ruta entró en pánico (se respondió 500): {mensaje}")
            }
            Suceso::AceptadorEnPanico { mensaje } => {
                format!("el hilo aceptador entró en pánico (se sigue aceptando): {mensaje}")
            }
            Suceso::FalloAlAceptar { error } => format!("falló accept: {error}"),
            Suceso::FalloAlCrearHilo { error } => {
                format!("no se pudo crear el hilo de una conexión: {error}")
            }
            Suceso::ConexionDescartada { motivo } => {
                format!("conexión descartada sin atender: {motivo}")
            }
            Suceso::ConexionEnPanico { mensaje } => {
                format!(
                    "el hilo de una conexión entró en pánico (se cerró esa conexión): {mensaje}"
                )
            }
        };
        self.estado.log(&format!("[engramd] panel REST: {linea}"));
    }

    fn atender(&self, conexion: &ContextoConexion, peticion: &PeticionHttp) -> RespuestaHttp {
        self.enrutar(conexion, peticion)
    }
}

/// El diagnóstico de entorno de este demonio como JSON: la cobertura del corpus se lee del almacén
/// ya abierto (una lectura breve, sin abrir una segunda conexión) y el resto lo toma
/// [`diagnostico_del_proceso`], el mismo dueño que la orden `engram doctor`. La lectura del almacén
/// NO retiene el cerrojo durante el sondeo de la gráfica, que es lo lento.
fn diagnostico_del_estado(estado: &Estado) -> Result<Valor, String> {
    let corpus = estado
        .base
        .con(|a| a.leer(cobertura_leccion))
        .map_err(|e| e.mensaje_cliente());
    Ok(diagnostico_del_proceso(&estado.opciones.config, corpus).a_json())
}
