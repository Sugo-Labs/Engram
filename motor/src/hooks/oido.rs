//! Hook `oido`: el «oído» del toque en el hombro (evento `Stop` de Claude Code, `asyncRewake`).
//!
//! Proceso de LARGA vida (horas): se registra en el demonio como el oído de su sesión y se
//! queda conectado y dormido. Cuando el reloj del demonio decide despertar a la sesión, le
//! empuja `oido.toque`; entonces escribe el texto por stderr y sale con código 2, que es lo
//! ÚNICO que hace que Claude Code arranque un turno y muestre ese stderr al modelo.
//!
//! REGLA DE ORO: el código 2 es EXCLUSIVO del toque. Un 2 espurio despierta a la sesión sin
//! motivo y gasta cuota del usuario, así que ante cualquier error, duda o condición no
//! cumplida la salida es 0, inmediata y muda. Tampoco se escribe NUNCA por stdout.
//!
//! Condiciones para registrarse (todas, o salida 0): toque encendido (`ENGRAM_WAKE`), demonio
//! permitido (`ENGRAM_DAEMON` distinto de `0`: sin demonio no hay reloj que despierte a nadie),
//! `session_id` de texto no vacío y Claude Code con versión verificada
//! ([`CLAUDE_CODE_MIN_TOQUE`], leída del transcript porque el hook no la recibe por otra vía).
//!
//! Si la conexión se cae (el demonio se reinicia o se actualiza) reintenta conectar y
//! registrarse con espera creciente y ALEATORIZADA: sin la aleatoriedad, todos los oídos de
//! todas las ventanas reconectarían a la vez contra un demonio recién arrancado. Si al volver
//! hay un oído vivo para su sesión (`duplicado`) termina en silencio.
//!
//! El oído muere con su sesión (código 0, mudo), por dos caminos:
//! - Despedida: el hook de fin de sesión pide al demonio `oido.despedir` y el demonio le empuja
//!   `oido.despedida`.
//! - Ancestros: al arrancar captura la cadena de procesos que lo lanzaron
//!   ([`crate::proceso::ancestros`]: el intérprete de órdenes que lanza el hook, el cliente y los
//!   que haya por encima) y, si muere CUALQUIERA, sale. Es la red para cuando el cliente se cierra
//!   sin avisar (ventana cerrada, proceso matado): sin ella el oído quedaba vivo días, ocupando el
//!   hueco de su sesión y pudiendo recibir toques del proyecto que ya no despertaban a nadie, y
//!   reconectaba (y relanzaba el demonio) tras cada parada.
//!
//! SUPUESTO de la regla de ancestros: quien lanza el hook sigue vivo mientras el hook vive, porque
//! espera su código de salida y su stderr (sin eso `asyncRewake` no funcionaría). Si algún cliente
//! lanzara el hook a través de un intermediario que muere enseguida por diseño, el oído saldría
//! nada más nacer; para verlo en pruebas reales, cada salida por esta vía (y una cadena vacía) deja
//! una línea en el registro de los hooks con el motivo y la cadena capturada. Si la cadena no se
//! puede determinar, el oído se comporta como antes (sin esta vigilancia): prima no perder el toque.
//!
//! Cómo se combinan las esperas, sin espera activa: todo lo que puede despertar al oído llega por
//! UNA cola acotada ([`Senal`]). La alimentan el hilo vigía de `proceso::Vigia` (una vez, con el
//! ancestro muerto) y, por cada conexión, un hilo relé que reenvía los avisos del cliente con el
//! número de esa conexión (el relé termina cuando la conexión se cierra; un aviso de una conexión
//! antigua se ignora). Entre reintentos de reconexión el oído duerme EN esa misma cola, con tope,
//! así que una muerte lo despierta también entonces.
//!
//! Puerta pública: [`ejecutar`], [`ejecutar_con`], [`ejecutar_vigilando`], [`toque_encendido`],
//! [`Esperas`], [`ESPERAS`].

use super::canario::registrar as anotar_en_registro;
use super::demonio::{conectar, permitido};
use super::transcript::{compara_version, version_claude_code, CLAUDE_CODE_MIN_TOQUE};
use super::{Contexto, Resultado};
use crate::cifra::bytes_aleatorios;
use crate::compat_js::recortar_js;
use crate::demonio::oidos::{EMPUJE_DESPEDIDA, EMPUJE_TOQUE};
use crate::json::{leer, Objeto, Valor};
use crate::plazos::limite_tras;
use crate::proceso::{ancestros, Proceso, Vigia};
use crate::tuberia::{ambito_del_proceso, Aviso, Cliente, ContextoRutas, TIEMPO_LLAMADA};
use std::cmp::Ordering;
use std::path::Path;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

/// Espera inicial y tope entre reintentos de reconexión (la espera real es aleatoria entre la
/// mitad y el total del tope vigente).
///
/// La inicial es larga (10-20 s) A PROPÓSITO: al final de una actualización el instalador para
/// el demonio y lo relanza por el servicio del sistema; un oído que reconectase en 2 s ganaría
/// esa carrera y dejaría un demonio arrancado desde el proceso de un hook en lugar de por su
/// supervisor. Al oído no le corre prisa: un toque unos segundos tarde es irrelevante.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Esperas {
    /// Tope de la primera espera.
    pub inicial: Duration,
    /// Tope máximo al que crece (se duplica en cada vuelta fallida).
    pub maxima: Duration,
}

/// Los tiempos de producción (los mismos que `bin/hook-oido.js`).
pub const ESPERAS: Esperas = Esperas {
    inicial: Duration::from_millis(20_000),
    maxima: Duration::from_millis(60_000),
};

/// Capacidad de la cola de señales. Escriben en ella el vigía (una vez) y los relés (los avisos de
/// la conexión, que son pocos: el toque, la despedida o la caída); si se llenara, el relé espera
/// (contrapresión) a que el oído la vacíe, que es lo único que hace.
const CAPACIDAD_SENALES: usize = 16;

/// Tipo de la línea del registro de los hooks que deja el oído al salir por su sesión.
const TIPO_SALIDA: &str = "oido_salida";

/// Lo que despierta al oído.
enum Senal {
    /// Aviso del cliente de la conexión número `conexion` (las anteriores ya se cerraron).
    Aviso {
        /// Número de la conexión de la que viene.
        conexion: u64,
        /// El aviso.
        aviso: Aviso,
    },
    /// Murió este proceso de la cadena que lanzó al oído.
    AncestroMuerto(Proceso),
}

/// Resultado de un intento de conectar y registrarse.
enum Registro {
    /// Oído vivo: la conexión abierta mantiene vivo el proceso.
    Registrado(Box<Cliente>, Receiver<Aviso>),
    /// Ya hay un oído vivo para esta sesión.
    Duplicado,
    /// No hay demonio (ni se pudo arrancar, o no saluda bien).
    SinDemonio,
}

/// Cómo terminó una reconexión.
enum Reconexion {
    /// Registrado de nuevo, con su relé en marcha.
    Lista(Box<Cliente>),
    /// Ya hay un oído vivo para esta sesión.
    Duplicado,
    /// Murió un ancestro mientras se esperaba.
    AncestroMuerto(Proceso),
}

/// ¿Está encendido el toque en el hombro (`ENGRAM_WAKE`, por defecto sí)? Sin toque no hay oídos:
/// ni se registran ni hay que despedirlos. Una sola regla para el oído y para el fin de sesión.
pub fn toque_encendido(ctx: &Contexto) -> bool {
    ctx.config.booleano("ENGRAM_WAKE", true)
}

/// Lógica del hook con los tiempos de producción.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar_con(ctx, crudo, ESPERAS)
}

/// Lógica del hook con tiempos de reconexión explícitos (las pruebas los acortan), vigilando la
/// cadena de ancestros del proceso.
pub fn ejecutar_con(ctx: &mut Contexto, crudo: &str, esperas: Esperas) -> Resultado {
    ejecutar_vigilando(ctx, crudo, esperas, ancestros)
}

/// Como [`ejecutar_con`], vigilando los procesos que dé `vigilados` (se pide SOLO si se cumplen las
/// condiciones de registro: un hook que sale enseguida no recorre procesos). Las pruebas vigilan a
/// hijos suyos en vez de a sus ancestros reales.
pub fn ejecutar_vigilando(
    ctx: &mut Contexto,
    crudo: &str,
    esperas: Esperas,
    vigilados: impl FnOnce() -> Vec<Proceso>,
) -> Resultado {
    // Un fallo o una duda es SIEMPRE salida muda con código 0 (regla de oro).
    if !toque_encendido(ctx) || !permitido(ctx) {
        return Resultado::muda();
    }
    let recortado = recortar_js(crudo);
    let evento = if recortado.is_empty() {
        Valor::Nulo
    } else {
        match leer(recortado) {
            Ok(e) => e,
            Err(_) => return Resultado::muda(),
        }
    };
    // Un `session_id` solo de espacios VALE (no se recorta): solo la cadena vacía se rechaza.
    let Some(sesion) = evento
        .campo("session_id")
        .and_then(Valor::como_texto)
        .filter(|s| !s.is_empty())
    else {
        return Resultado::muda();
    };
    let version = evento
        .campo("transcript_path")
        .and_then(Valor::como_texto)
        .and_then(|ruta| version_claude_code(Path::new(ruta)));
    match version {
        Some(v) if compara_version(&v, CLAUDE_CODE_MIN_TOQUE) != Ordering::Less => {}
        _ => return Resultado::muda(),
    }
    let ambito = ambito_del_proceso(&ctx.config, &ContextoRutas::del_proceso());
    let oido = Oido {
        ctx,
        sesion,
        ambito: ambito.as_deref(),
        esperas,
        vigilados: vigilados(),
    };
    oido.escuchar()
}

/// Un oído ya validado: su sesión, su ámbito, sus tiempos y los procesos que vigila.
struct Oido<'a> {
    ctx: &'a Contexto,
    sesion: &'a str,
    ambito: Option<&'a str>,
    esperas: Esperas,
    vigilados: Vec<Proceso>,
}

impl Oido<'_> {
    /// Monta la cola y la vigilancia y escucha hasta salir. La vigilancia vive hasta el final de
    /// esta función y la cola se suelta ANTES (dentro de [`Oido::atender`]): así el vigía nunca
    /// queda bloqueado entregando a una cola que nadie va a leer cuando se le ordena parar.
    fn escuchar(&self) -> Resultado {
        let (tx, rx) = sync_channel::<Senal>(CAPACIDAD_SENALES);
        let al_vigia = tx.clone();
        // Sin hilo vigía (el sistema no lo deja crear) se sigue como antes: prima el toque.
        let _vigia = Vigia::lanzar(&self.vigilados, move |p| {
            let _ = al_vigia.send(Senal::AncestroMuerto(p));
        })
        .ok();
        self.atender(rx, &tx)
    }

    /// El bucle del oído (ver la cabecera del módulo).
    fn atender(&self, rx: Receiver<Senal>, tx: &SyncSender<Senal>) -> Resultado {
        let mut conexion = 1u64;
        let mut cliente = match self.conectar_y_registrar() {
            Ok(Registro::Registrado(c, avisos)) => {
                if !reenviar(avisos, conexion, tx) {
                    c.cerrar();
                    return Resultado::muda();
                }
                c
            }
            _ => return Resultado::muda(),
        };
        if self.vigilados.is_empty() {
            self.anotar("sin_cadena", None);
        }
        // Registrado: dormido y sin temporizadores hasta que llegue algo. `rx` no se desconecta
        // nunca (este hilo guarda un emisor), así que el `Err` es imposible y se trata como fin.
        while let Ok(senal) = rx.recv() {
            match senal {
                Senal::Aviso { conexion: de, .. } if de != conexion => {}
                Senal::Aviso {
                    aviso: Aviso::Empuje { metodo, params },
                    ..
                } => {
                    if metodo == EMPUJE_TOQUE {
                        cliente.cerrar();
                        return toque(&params);
                    }
                    if metodo == EMPUJE_DESPEDIDA {
                        cliente.cerrar();
                        self.anotar("despedida", None);
                        return Resultado::muda();
                    }
                }
                // Caída no voluntaria (o canal cerrado, que es lo mismo): reconectar.
                Senal::Aviso {
                    aviso: Aviso::Caida,
                    ..
                } => {
                    cliente.cerrar();
                    match self.reconectar(&rx, tx, &mut conexion) {
                        Reconexion::Lista(nuevo) => cliente = nuevo,
                        Reconexion::Duplicado => return Resultado::muda(),
                        Reconexion::AncestroMuerto(p) => {
                            self.anotar("ancestro_muerto", Some(p));
                            return Resultado::muda();
                        }
                    }
                }
                Senal::AncestroMuerto(p) => {
                    cliente.cerrar();
                    self.anotar("ancestro_muerto", Some(p));
                    return Resultado::muda();
                }
            }
        }
        cliente.cerrar();
        Resultado::muda()
    }

    /// Conecta (arrancando el demonio si hace falta) y registra el oído de la sesión.
    ///
    /// # Errors
    ///
    /// Los de la llamada `oido.registrar`; antes de devolverlos se cierra la conexión, para no dejar
    /// una conexión viva sin oído registrado detrás (el reintento abrirá otra).
    fn conectar_y_registrar(&self) -> Result<Registro, crate::error::ErrorTuberia> {
        let Ok(cliente) = conectar(self.ctx) else {
            return Ok(Registro::SinDemonio);
        };
        let avisos = cliente.tomar_avisos();
        let mut params = Objeto::new();
        params.insertar("session_id", Valor::Texto(self.sesion.to_string()));
        params.insertar(
            "client_scope",
            self.ambito
                .map_or(Valor::Nulo, |a| Valor::Texto(a.to_string())),
        );
        match cliente.llamar("oido.registrar", Valor::Objeto(params), TIEMPO_LLAMADA) {
            Ok(r) if r.campo("estado").and_then(Valor::como_texto) == Some("registrado") => {
                match avisos {
                    Some(a) => Ok(Registro::Registrado(Box::new(cliente), a)),
                    // Imposible (el canal solo se toma una vez y es esta la única toma), pero sin
                    // canal no hay oído que valga: se cierra y se trata como «sin demonio».
                    None => {
                        cliente.cerrar();
                        Ok(Registro::SinDemonio)
                    }
                }
            }
            Ok(_) => {
                cliente.cerrar();
                Ok(Registro::Duplicado)
            }
            Err(e) => {
                cliente.cerrar();
                Err(e)
            }
        }
    }

    /// Reintenta conectar y registrarse hasta lograrlo, durmiendo en la cola de señales entre
    /// intentos (una muerte de un ancestro lo despierta). Nunca devuelve por error: un demonio aún
    /// no listo o una conexión rota son «otra vuelta» con el doble de tope, hasta `esperas.maxima`.
    fn reconectar(
        &self,
        rx: &Receiver<Senal>,
        tx: &SyncSender<Senal>,
        conexion: &mut u64,
    ) -> Reconexion {
        let mut tope = self.esperas.inicial;
        loop {
            if let Some(p) = dormir_vigilando(rx, espera_aleatoria(tope)) {
                return Reconexion::AncestroMuerto(p);
            }
            match self.conectar_y_registrar() {
                Ok(Registro::Duplicado) => return Reconexion::Duplicado,
                Ok(Registro::Registrado(c, avisos)) => {
                    *conexion += 1;
                    if reenviar(avisos, *conexion, tx) {
                        return Reconexion::Lista(c);
                    }
                    // Sin relé no se oiría nada: se suelta y se reintenta.
                    c.cerrar();
                }
                Ok(Registro::SinDemonio) | Err(_) => {}
            }
            tope = (tope * 2).min(self.esperas.maxima);
        }
    }

    /// Deja en el registro de los hooks por qué sale el oído y qué cadena vigilaba (diagnóstico de
    /// la regla de ancestros en máquinas reales). NUNCA por stdout ni stderr: la salida del hook es
    /// contrato con el cliente. Con el registro apagado no se anota nada.
    fn anotar(&self, motivo: &str, caido: Option<Proceso>) {
        let Some(ruta) = self.ctx.registro_canary() else {
            return;
        };
        let cadena = self
            .vigilados
            .iter()
            .map(|p| Valor::Numero(f64::from(p.pid)))
            .collect();
        anotar_en_registro(
            &ruta,
            TIPO_SALIDA,
            vec![
                ("session_id", Valor::Texto(self.sesion.to_string())),
                ("motivo", Valor::Texto(motivo.to_string())),
                ("ancestros", Valor::Lista(cadena)),
                (
                    "caido",
                    caido.map_or(Valor::Nulo, |p| Valor::Numero(f64::from(p.pid))),
                ),
            ],
        );
    }
}

/// Lanza el relé de los avisos de la conexión `conexion` hacia la cola de señales. Termina cuando
/// el cliente se cierra (su canal se desconecta: se reenvía como una caída de ESA conexión, que el
/// oído ignora si ya no es la vigente) o cuando el oído ya no escucha. `false` si el sistema no
/// deja crear el hilo.
fn reenviar(avisos: Receiver<Aviso>, conexion: u64, tx: &SyncSender<Senal>) -> bool {
    let tx = tx.clone();
    std::thread::Builder::new()
        .name("oido-rele".to_string())
        .spawn(move || {
            for aviso in avisos.iter() {
                if tx.send(Senal::Aviso { conexion, aviso }).is_err() {
                    return;
                }
            }
            let _ = tx.send(Senal::Aviso {
                conexion,
                aviso: Aviso::Caida,
            });
        })
        .is_ok()
}

/// Duerme `espera` en la cola de señales. `Some` si entretanto murió un ancestro; los avisos que
/// lleguen son de conexiones ya cerradas y se descartan.
fn dormir_vigilando(rx: &Receiver<Senal>, espera: Duration) -> Option<Proceso> {
    let limite = limite_tras(Instant::now(), espera);
    loop {
        let resto = limite.saturating_duration_since(Instant::now());
        match rx.recv_timeout(resto) {
            Ok(Senal::AncestroMuerto(p)) => return Some(p),
            Ok(Senal::Aviso { .. }) => {}
            Err(RecvTimeoutError::Timeout) => return None,
            // Imposible (el oído guarda un emisor); si ocurriera, se duerme lo que quedaba.
            Err(RecvTimeoutError::Disconnected) => {
                std::thread::sleep(resto);
                return None;
            }
        }
    }
}

/// Entrega del toque: el texto va por stderr con salto de línea y el código es 2. Un `texto`
/// ausente o que no es cadena entrega una línea vacía (también despierta a la sesión).
fn toque(params: &Valor) -> Resultado {
    let texto = params
        .campo("texto")
        .and_then(Valor::como_texto)
        .unwrap_or_default();
    Resultado {
        stdout: String::new(),
        stderr: format!("{texto}\n"),
        codigo: 2,
    }
}

/// Espera aleatoria entre la mitad y el total de `tope`.
fn espera_aleatoria(tope: Duration) -> Duration {
    // Un fallo del generador del sistema (imposible en la práctica) degrada a la mitad: la
    // aleatoriedad solo sirve para desincronizar, no para la seguridad.
    let fraccion = bytes_aleatorios(4)
        .ok()
        .and_then(|b| b.first_chunk::<4>().copied())
        .map(|b| f64::from(u32::from_le_bytes(b)) / f64::from(u32::MAX))
        .unwrap_or(0.0);
    tope.mul_f64(0.5 + 0.5 * fraccion)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::config::Config;
    use crate::demonio::{Demonio, Opciones as OpcionesDemonio};
    use crate::proceso::identificar;
    use crate::proceso::pruebas_hijos::{es_hijo, orden_de_hijo};
    use crate::rutas::Rutas;
    use std::path::PathBuf;
    use std::process::Child;

    /// Esperas largas a propósito: en estas pruebas la muerte o la despedida deben ganar siempre a
    /// cualquier reintento de reconexión (que intentaría arrancar un demonio inexistente).
    const ESPERAS_LARGAS: Esperas = Esperas {
        inicial: Duration::from_secs(40),
        maxima: Duration::from_secs(40),
    };
    /// Tope para lo que debe ocurrir enseguida.
    const PRONTO: Duration = Duration::from_secs(20);

    #[test]
    #[ignore = "hijo de las pruebas del oído"]
    fn hijo_dormido() {
        if es_hijo() {
            // Se corta solo: si la prueba muere antes de matarlo, no queda vivo para siempre.
            std::thread::sleep(Duration::from_secs(60));
            std::process::exit(0);
        }
    }

    /// Un demonio de verdad en este proceso, sobre una base temporal propia (su extremo sale de la
    /// ruta de la base: ningún otro demonio de la máquina lo ve), y el transcript de un Claude Code
    /// con versión suficiente para el toque.
    struct Banco {
        c: Carpeta,
        demonio: Option<Demonio>,
        config: Config,
        transcript: PathBuf,
    }

    impl Banco {
        fn nuevo() -> Banco {
            // Carpeta corta: el socket del demonio cuelga de aquí y en macOS la temporal del
            // sistema ya agota `sun_path` (104 bytes).
            let c = Carpeta::corta("oido");
            c.ruta_socket_cabe();
            let tmp = c.fichero("tmp");
            std::fs::create_dir_all(&tmp).unwrap();
            let bd = c.fichero("memorias.db");
            let transcript = c.fichero("t.jsonl");
            std::fs::write(&transcript, "{\"type\":\"user\",\"version\":\"2.1.400\"}\n").unwrap();
            let texto = |p: &Path| p.to_string_lossy().into_owned();
            let config = Config::desde_pares([
                ("TMPDIR", texto(&tmp)),
                // Sin red: el demonio de pruebas no puede bajar modelos.
                ("HF_ENDPOINT", "http://127.0.0.1:1".to_string()),
                ("MCP_MEMORY_DB", texto(&bd)),
                ("ENGRAM_HOOK_LOG", texto(&c.fichero("hook.log"))),
            ]);
            let raiz = Rutas::detectar().unwrap().raiz().to_path_buf();
            let mut o = OpcionesDemonio::nuevas(&bd, raiz, config.clone());
            o.ruta_env = c.fichero(".env");
            let demonio = Some(Demonio::arrancar(o).unwrap());
            Banco {
                c,
                demonio,
                config,
                transcript,
            }
        }

        fn d(&self) -> &Demonio {
            self.demonio.as_ref().unwrap()
        }

        fn ctx(&self) -> Contexto {
            Contexto::nuevo(self.config.clone(), Rutas::desde_raiz(self.c.ruta()))
        }

        fn evento(&self, sesion: &str) -> String {
            crate::json::escribir(&crate::json::objeto([
                ("session_id", Valor::Texto(sesion.to_string())),
                (
                    "transcript_path",
                    Valor::Texto(self.transcript.to_string_lossy().into_owned()),
                ),
            ]))
            .unwrap()
        }

        /// Lanza el oído de `sesion` en un hilo, vigilando `vigilados`, y espera a que se registre.
        fn oido(&self, sesion: &str, vigilados: Vec<Proceso>) -> Receiver<Resultado> {
            let (tx, rx) = sync_channel(1);
            let mut ctx = self.ctx();
            let evento = self.evento(sesion);
            std::thread::spawn(move || {
                let r = ejecutar_vigilando(&mut ctx, &evento, ESPERAS_LARGAS, move || vigilados);
                let _ = tx.send(r);
            });
            let inicio = Instant::now();
            while self.d().estado().oidos.de_sesion(sesion).is_none() {
                assert!(inicio.elapsed() < PRONTO, "el oído no llegó a registrarse");
                std::thread::sleep(Duration::from_millis(20));
            }
            rx
        }

        fn registro(&self) -> String {
            std::fs::read_to_string(self.c.fichero("hook.log")).unwrap_or_default()
        }
    }

    impl Drop for Banco {
        fn drop(&mut self) {
            if let Some(d) = self.demonio.take() {
                d.apagar("prueba");
            }
        }
    }

    /// Un hijo dormido de esta prueba (el «cliente» que lanzó al oído) y su identidad.
    fn lanzador(b: &Banco) -> (Child, Proceso) {
        let hijo = orden_de_hijo("hooks::oido::pruebas::hijo_dormido", b.c.ruta())
            .spawn()
            .unwrap();
        let p = identificar(hijo.id()).unwrap();
        (hijo, p)
    }

    fn matar(mut hijo: Child) {
        hijo.kill().unwrap();
        hijo.wait().unwrap();
    }

    #[test]
    fn si_muere_quien_lo_lanzo_sale_mudo_con_0_y_lo_anota() {
        let b = Banco::nuevo();
        let (hijo, p) = lanzador(&b);
        let rx = b.oido("s-ancestro", vec![p]);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        matar(hijo);
        assert_eq!(rx.recv_timeout(PRONTO).unwrap(), Resultado::muda());
        let registro = b.registro();
        assert!(registro.contains("\"type\":\"oido_salida\""), "{registro}");
        assert!(
            registro.contains("\"motivo\":\"ancestro_muerto\""),
            "{registro}"
        );
        assert!(
            registro.contains(&format!("\"caido\":{}", p.pid)),
            "{registro}"
        );
        // Su conexión se cerró: el demonio lo da de baja.
        let inicio = Instant::now();
        while b.d().estado().oidos.total() > 0 {
            assert!(inicio.elapsed() < PRONTO, "el oído no se dio de baja");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn si_muere_quien_lo_lanzo_mientras_espera_para_reconectar_tambien_sale() {
        let mut b = Banco::nuevo();
        let (hijo, p) = lanzador(&b);
        let rx = b.oido("s-reconexion", vec![p]);
        // El demonio se va: el oído ve la caída y se pone a esperar para reconectar (40 s).
        if let Some(d) = b.demonio.take() {
            d.apagar("prueba");
        }
        std::thread::sleep(Duration::from_millis(1500));
        assert!(rx.try_recv().is_err(), "sigue esperando para reconectar");
        let inicio = Instant::now();
        matar(hijo);
        assert_eq!(rx.recv_timeout(PRONTO).unwrap(), Resultado::muda());
        assert!(
            inicio.elapsed() < Duration::from_secs(15),
            "no esperó al reintento"
        );
        assert!(b.registro().contains("\"motivo\":\"ancestro_muerto\""));
    }

    /// El fin de sesión (hook `SessionEnd`) despide a SU oído, que sale mudo con 0; el de otra
    /// sesión sigue. Con la cadena vacía el oído funciona igual y lo anota.
    #[test]
    fn el_fin_de_sesion_despide_a_su_oido_y_no_a_otro() {
        let b = Banco::nuevo();
        let rx = b.oido("s-fin", Vec::new());
        let otro = b.oido("s-otra", Vec::new());
        let mut ctx = b.ctx();
        let fin = super::super::session_end::ejecutar(&mut ctx, &b.evento("s-fin"));
        assert_eq!(fin, Resultado::muda());
        assert_eq!(rx.recv_timeout(PRONTO).unwrap(), Resultado::muda());
        assert!(otro.recv_timeout(Duration::from_millis(300)).is_err());
        assert!(b.d().estado().oidos.de_sesion("s-otra").is_some());
        let registro = b.registro();
        assert!(registro.contains("\"motivo\":\"despedida\""), "{registro}");
        assert!(registro.contains("\"motivo\":\"sin_cadena\""), "{registro}");
        // El otro sale con su propio toque (y el banco se desmonta limpio).
        assert!(b
            .d()
            .empujar_toque(Some("s-otra"), None, "fin", Valor::Numero(1.0)));
        assert_eq!(otro.recv_timeout(PRONTO).unwrap().codigo, 2);
    }

    /// La regla de oro intacta: el toque sigue saliendo con 2 y su texto por stderr, aunque se
    /// vigile a un lanzador vivo.
    #[test]
    fn el_toque_sigue_saliendo_con_2() {
        let b = Banco::nuevo();
        let (hijo, p) = lanzador(&b);
        let rx = b.oido("s-toque", vec![p]);
        assert!(b
            .d()
            .empujar_toque(Some("s-toque"), None, "hola", Valor::Numero(7.0)));
        let r = rx.recv_timeout(PRONTO).unwrap();
        assert_eq!(
            r,
            Resultado {
                stdout: String::new(),
                stderr: "hola\n".to_string(),
                codigo: 2,
            }
        );
        matar(hijo);
        assert!(!b.registro().contains("oido_salida"));
    }

    /// Sin toque o sin demonio permitido no se pide la cadena (ni se conecta): salida muda.
    #[test]
    fn sin_condiciones_no_se_recorre_la_cadena() {
        let b = Banco::nuevo();
        for (clave, valor) in [("ENGRAM_WAKE", "0"), ("ENGRAM_DAEMON", "0")] {
            let mut ctx = b.ctx();
            ctx.config = Config::desde_pares([(clave, valor)]);
            let r = ejecutar_vigilando(&mut ctx, &b.evento("s"), ESPERAS_LARGAS, || {
                panic!("no debía pedir la cadena")
            });
            assert_eq!(r, Resultado::muda());
        }
    }
}
