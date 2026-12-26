//! Ciclo de vida del demonio: arranque, espera del cierre y apagado ordenado con tope de tiempo.
//!
//! ORDEN DE ARRANQUE (el del contrato; los clientes lo asumen y reintentan con retroceso):
//!
//! 1. Registro (con su banner) y carpeta de la base.
//! 2. Enlace del punto de conexión: ES el cerrojo de instancia única ([`super::instancia`]).
//!    Justo después, el cerrojo de posesión de la base ([`super::cerrojo_base`]), ANTES del
//!    testigo y del almacén (el caso habitual, mismo extremo, sigue saliendo como `YaCorriendo`).
//!    Cubre la misma base por otra ruta o con otro usuario, que dan otro extremo. Con ambos ya
//!    tomados, el enlace para la 5.0 y la 5.1 ([`EnlaceAnterior`]).
//! 3. Testigo de autenticación ([`super::testigo`]). Va DESPUÉS del enlace: un segundo demonio no
//!    llega a escribir nada y deja intacto el testigo del primero.
//! 4. Almacén ([`super::base_datos`]): se abre y migra AQUÍ, con el enlace ya ganado, así que un
//!    segundo demonio no llega a tocar el fichero. Un fallo de apertura es un fallo de arranque. Los
//!    modelos NO se cargan aquí: son perezosos ([`super::modelos`]).
//! 5. Estado, hilo de aceptación y primera cuenta atrás de la descarga: el arranque cuenta como
//!    cero clientes, así que un demonio levantado y al que nadie se conecta nunca no deja sus
//!    modelos residentes para siempre.
//! 6. Ya «listo», la Colmena ([`super::colmena`]) si `ENGRAM_HIVE=1` y el nodo tiene alta, y el
//!    precalentamiento de los modelos en segundo plano si se pidió (como Node, tras el enlace: no
//!    retrasa ni el saludo ni la primera conexión).
//!
//! Divergencia con Node: el hilo de aceptación arranca AL FINAL, con todo listo. En
//! Node el enlace aceptaba conexiones ya en el paso 2 y las destruía sin saludo hasta estar
//! `listo`; aquí esas conexiones esperan en la cola del sistema unos milisegundos y reciben su
//! saludo normal. Para el cliente es indistinguible (o mejor: no tiene que reintentar).
//!
//! Rarezas R-2 y R-3: el registro se crea antes de calcular el extremo, así que
//! cualquier fallo de arranque deja su línea en `daemon.log`; y la carpeta de la base (donde viven el
//! testigo y el registro) se CREA si no existe. Node escribía el testigo antes de abrir la base y, sin carpeta, fallaba con
//! un mensaje engañoso; la carpeta hace falta de todos modos y exigir que otro la cree no aporta nada.
//!
//! APAGADO ORDENADO (rarezas R-4 y R-5). En Node el
//! cierre no tenía tope de tiempo y no contestaba `shutting_down` a nadie. Aquí:
//!
//! 1. Se marca el apagado: desde ese instante toda petición recibe `shutting_down`.
//! 2. Se deja de aceptar (se despierta y se une el hilo de aceptación).
//! 3. Se espera, con tope, a que terminen las peticiones en curso.
//! 4. Ventana de gracia corta durante la que las conexiones siguen contestando `shutting_down` a
//!    lo que llegue (el cliente de Rust reintenta contra un demonio nuevo lo que lo recibe).
//! 5. Se cierran las conexiones y se espera, con tope, a que terminen sus hilos; con el mismo
//!    tope, al precalentamiento de los modelos (una carga no se interrumpe: si sigue, se abandona).
//!    Después se para el enlace de la Colmena, que usa el almacén: sale antes del mantenimiento y del
//!    cierre. Su plazo es el de los hilos de conexión; si vence, se registra y se sigue.
//!    Antes de los dos, con los clientes y el panel ya fuera (nadie más encola), se vacía la cola de
//!    las medidas de los turnos ([`super::medidas`]), que usa los modelos y el almacén. Su límite es
//!    el MISMO instante en el que vence la espera del paso 3: no alarga el tope del cierre, y lo que
//!    no dé tiempo se cuenta como descartado y queda en el registro.
//! 6. Mantenimiento del almacén ([`super::cierre`]), con los clientes ya fuera: nadie escribe
//!    mientras se poda y se reteje el grafo.
//! 7. Se borra el testigo SOLO si sigue siendo el nuestro (y el socket, en el paso 2, también SOLO
//!    si sigue siendo el nuestro: en un reinicio solapado el demonio nuevo ya escribió los suyos).
//! 8. Se cierra el almacén, DESPUÉS de retirar testigo y socket (como Node): un cliente nuevo ya no
//!    nos encuentra cuando la conexión se cierra.
//!
//! No todos los pasos tienen tope: la unión de los hilos de aceptación, del temporizador, del reloj de
//! toques y del retejido del grafo (que deja su cálculo a medias en cuanto ve el apagado) y el
//! mantenimiento del paso 6 esperan sin plazo, así que el cierre no está acotado de
//! extremo a extremo. Las esperas de los pasos 3 y 5 (con el vaciado de las medidas) y la parada de
//! la Colmena sí lo tienen. Un
//! cliente que no lee no retiene el cierre indefinidamente (sus escrituras tienen tope y el cierre
//! cancela las que estén en curso), pero los topes de varios clientes bloqueados se suman.
//!
//! Puerta pública: [`Demonio`].

use super::aceptador;
use super::base_datos::BaseDelDemonio;
use super::cerrojo_base::CerrojoDeBase;
use super::cierre;
use super::estado::Estado;
use super::instancia::enlazar;
use super::opciones::Opciones;
use super::registro::Registro;
use super::rest;
use super::testigo::Testigo;
use crate::actualizador::cerrojo;
use crate::actualizador::diario::Apertura;
use crate::carpeta_privada::{self, Ambito, Esfuerzo};
use crate::error::ErrorDemonio;
use crate::json::Valor;
use crate::plazos::limite_tras;
use crate::red::http::servidor::ServidorHttp;
use crate::rutas::Rutas;
use crate::tuberia::extremo::anterior::EnlaceAnterior;
use crate::tuberia::extremo::{
    carpeta_de_la_base, carpeta_de_los_hooks, resolver_instancia, ruta_registro, Instancia,
};
use crate::tuberia::transporte::{nadie_escucha, Escucha};
use crate::tuberia::usuario::nombre_usuario;
use crate::tuberia::ContextoRutas;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Un demonio en marcha.
pub struct Demonio {
    estado: Arc<Estado>,
    escucha: Option<Arc<Escucha>>,
    aceptador: Option<JoinHandle<()>>,
    cierre: Receiver<String>,
    extremo: String,
    ruta_testigo: PathBuf,
    /// Panel REST local si `ENGRAM_HTTP` lo pidió y pudo arrancar (ver [`super::rest`]).
    rest: Option<ServidorHttp>,
    /// Para que las versiones anteriores que sigan abiertas nos encuentren. Se retira al caer.
    enlace_anterior: Option<EnlaceAnterior>,
    /// Posesión de la base: se suelta al caer el demonio, DESPUÉS de cerrar el almacén en
    /// `apagar` (que consume `self`).
    _cerrojo: Option<CerrojoDeBase>,
}

impl Demonio {
    /// Arranca el demonio: enlaza el extremo, escribe el testigo y empieza a aceptar.
    ///
    /// Los fallos de arranque se escriben también en el registro antes de devolverse (el servicio
    /// de arranque no tiene consola: el registro es lo único que verá quien diagnostique).
    ///
    /// # Errors
    ///
    /// [`ErrorDemonio::YaCorriendo`] si ya hay un demonio propio vivo (no es una avería);
    /// [`ErrorDemonio::EndpointAjeno`] si el extremo lo ocupa otro proceso;
    /// [`ErrorDemonio::TestigoInseguro`] si no se puede crear el testigo en exclusiva;
    /// [`ErrorDemonio::Arranque`] si falla otra pieza del arranque, incluido un diario del
    /// actualizador que dice que una sustitución quedó a medias o un relevo en curso sobre la
    /// instalación (`actualizador::cerrojo::relevo_en_curso`) o una carpeta que es de otra cuenta
    /// ([`crate::carpeta_privada`]): entonces no se enlaza ni se abre nada.
    pub fn arrancar(opciones: Opciones) -> Result<Self, ErrorDemonio> {
        let contexto = ContextoRutas::del_proceso();
        let ruta_bd = opciones.ruta_bd.to_string_lossy().into_owned();
        // La carpeta de la base es donde viven el testigo y el registro. Se deriva de la ruta, sin
        // depender del cálculo del extremo: así el registro existe ANTES de que pueda fallar nada
        // más (R-2 de la especificación: en Node un fallo al calcular el extremo ocurría antes de
        // que hubiera registro y no dejaba ni una línea en `daemon.log`).
        let carpeta = PathBuf::from(carpeta_de_la_base(&contexto, &ruta_bd));
        // Lo primero, antes de escribir nada: aquí se cierran las instalaciones que nacieron
        // abiertas a otras cuentas, porque es lo único que pasa en todas tras actualizar.
        let privada = Ambito::de_la_instalacion(&opciones.raiz).con_base(&opciones.ruta_bd);
        let permisos = privada.asegurar(Esfuerzo::Arranque);
        // R-3: la carpeta se CREA si falta, y antes del registro (que, si no la encuentra, se
        // desactiva para siempre) y del testigo.
        carpeta_privada::crear(&carpeta).map_err(|e| {
            ErrorDemonio::Arranque(format!(
                "no se pudo crear la carpeta de la base {}: {e}",
                carpeta.display()
            ))
        })?;
        let ruta_log = ruta_registro(&contexto, &ruta_bd);
        let registro = Registro::nuevo(ruta_log.clone(), opciones.registro_a_stderr);
        if let Some(motivo) = permisos.negativa() {
            let fallo = ErrorDemonio::Arranque(motivo);
            // En una carpeta de otra cuenta el registro puede ser un enlace a un fichero nuestro:
            // entonces el motivo solo lo lleva el error.
            if !ruta_log.is_symlink() {
                registrar_fallo_de_arranque(&registro, &fallo);
            }
            return Err(fallo);
        }
        for linea in permisos.lineas() {
            registro.escribir(&format!("[engramd] {linea}"));
        }
        registro.escribir(&format!(
            "[engramd] SUGO Engram daemon — arrancando (pid {}) · log {}",
            std::process::id(),
            ruta_log.display()
        ));
        // Guarda del diario del actualizador, ANTES de enlazar y de abrir el almacén: con una
        // sustitución a medias `bin/` y la base pueden estar mezcladas, y un demonio que
        // escribiera ahora estorbaría a `engram actualizar --recuperar`. La regla es del diario
        // (`Apertura`); aquí solo se acata, y antes del enlace no hay nada que deshacer.
        let datos = Rutas::desde_raiz(&opciones.raiz).datos();
        if let Some(aviso) = Apertura::en(&datos).aviso() {
            let fallo = ErrorDemonio::Arranque(format!("el almacén no se abre: {aviso}"));
            registrar_fallo_de_arranque(&registro, &fallo);
            return Err(fallo);
        }
        // Guarda del relevo, también antes de enlazar y de abrir: mientras un relevo sustituye la
        // base, un gestor de servicios (launchd con `KeepAlive`, systemd tras un fallo) relanzaba
        // el demonio recién parado y el relevo salía con 3. Se sale con fallo de arranque (1), que
        // ambos gestores reintentan (systemd a los 5 s; launchd con su espaciado), así que el
        // demonio vuelve solo al terminar el relevo. Una consulta rota no impide arrancar.
        if cerrojo::relevo_en_curso(&datos).unwrap_or(false) {
            let fallo = ErrorDemonio::Arranque(
                "hay un relevo desde la 4.x en curso sobre esta instalación: el demonio no arranca hasta que termine".to_string(),
            );
            registrar_fallo_de_arranque(&registro, &fallo);
            return Err(fallo);
        }
        let instancia = match nombre_usuario()
            .and_then(|u| resolver_instancia(&contexto, &u, &ruta_bd, &opciones.config))
        {
            Ok(i) => i,
            Err(e) => {
                let fallo = ErrorDemonio::Arranque(e.to_string());
                registrar_fallo_de_arranque(&registro, &fallo);
                return Err(fallo);
            }
        };

        // 2. El enlace ES el cerrojo.
        let escucha = match enlazar(&instancia.extremo, &instancia.ruta_token, &registro) {
            Ok(e) => Arc::new(e),
            Err(e) => {
                registrar_fallo_de_arranque(&registro, &e);
                return Err(e);
            }
        };
        // 2b. Posesión de la base: el extremo no ve la misma base por otra ruta o con otro usuario.
        let cerrojo = match CerrojoDeBase::tomar(&opciones.ruta_bd, &registro) {
            Ok(c) => c,
            Err(e) => {
                registrar_fallo_de_arranque(&registro, &e);
                escucha.retirar_socket();
                return Err(e);
            }
        };
        // Declarado tras el cerrojo: cae antes que él, también si el arranque falla más abajo.
        let enlace_anterior = enlazar_el_sitio_anterior(&instancia, cerrojo.is_some(), &registro);
        // 3. Testigo.
        let testigo = match Testigo::crear(&instancia.ruta_token) {
            Ok(t) => t,
            Err(e) => {
                registrar_fallo_de_arranque(&registro, &e);
                escucha.retirar_socket();
                return Err(e);
            }
        };
        // 4. Almacén. Con el enlace y el testigo ya nuestros: si no abre, se deshace lo creado.
        let base = match BaseDelDemonio::abrir(&opciones, &registro) {
            Ok(b) => b,
            Err(e) => {
                registrar_fallo_de_arranque(&registro, &e);
                testigo.retirar();
                escucha.retirar_socket();
                return Err(e);
            }
        };
        // Al abrirla, SQLite crea el `-wal` y el `-shm` con los permisos de su carpeta: si la base
        // está fuera de la instalación, esa carpeta no es nuestra y puede estar abierta.
        for linea in privada.proteger_la_base_de_fuera().lineas() {
            registro.escribir(&format!("[engramd] {linea}"));
        }
        crate::hooks::cerrojo::barrer(
            &carpeta_de_los_hooks(&contexto, &ruta_bd),
            std::time::SystemTime::now(),
        );
        // 5. Estado y aceptación.
        // Una petición de apagado basta: las siguientes sobran (ver `Estado::solicitar_cierre`).
        let (tx, cierre) = sync_channel(1);
        let ruta_bd = opciones.ruta_bd.clone();
        let version = opciones.version.clone();
        let estado = match Estado::nuevo(opciones, registro, testigo, base, tx) {
            Ok(e) => e,
            Err(e) => {
                // El registro ya se movió: solo queda deshacer lo creado.
                escucha.retirar_socket();
                return Err(e);
            }
        };
        let aceptador = match aceptador::lanzar(Arc::clone(&estado), Arc::clone(&escucha)) {
            Ok(h) => h,
            Err(e) => {
                let fallo =
                    ErrorDemonio::Arranque(format!("no se pudo crear el hilo de aceptación: {e}"));
                registrar_fallo_de_arranque(&estado.registro, &fallo);
                estado.testigo().retirar();
                escucha.retirar_socket();
                return Err(fallo);
            }
        };
        estado.armar_descarga(None);
        // Lo que venció con el demonio parado se intenta ya; después, a la próxima hora.
        estado.despertar_toques();
        estado.armar_retejido();
        estado.log(&format!(
            "[engramd] listo · endpoint {} · v{version} · BD {}",
            instancia.extremo,
            ruta_bd.display()
        ));
        // El panel REST es opcional y NO crítico: si no arranca (puerto ocupado...) el demonio
        // sigue sirviendo la tubería y `admin.status.http` queda apagado.
        let rest = rest::lanzar(&estado);
        // La Colmena es opcional y NO crítica: sin alta, sin URL o con la identidad ilegible el
        // demonio sigue sirviendo y `admin.status.hive` dice por qué (regla de oro: lo local jamás
        // depende de la Colmena). Va ya «listo» y con el almacén abierto: el enlace empareja contra
        // él y lee el sello del corpus para anunciar su espacio de embeddings.
        estado.colmena.arrancar(&estado);
        if let Some(m) = estado.opciones.modelos.clone() {
            m.al_arrancar(&estado);
        }
        Ok(Self {
            estado,
            escucha: Some(escucha),
            aceptador: Some(aceptador),
            cierre,
            extremo: instancia.extremo,
            ruta_testigo: instancia.ruta_token,
            rest,
            enlace_anterior,
            _cerrojo: cerrojo,
        })
    }

    /// Estado compartido (las pruebas leen contadores y las cáscaras lo registran).
    pub fn estado(&self) -> &Arc<Estado> {
        &self.estado
    }

    /// Punto de conexión en el que escucha.
    pub fn extremo(&self) -> &str {
        &self.extremo
    }

    /// Fichero del testigo de autenticación.
    pub fn ruta_testigo(&self) -> &std::path::Path {
        &self.ruta_testigo
    }

    /// Espera hasta `tope` a que alguien pida el apagado (`admin.shutdown`). Devuelve el motivo.
    /// `None` si venció el tiempo sin petición: el llamador aprovecha para mirar las señales.
    pub fn esperar_cierre(&self, tope: Duration) -> Option<String> {
        match self.cierre.recv_timeout(tope) {
            Ok(motivo) => Some(motivo),
            Err(RecvTimeoutError::Timeout) => None,
            // Imposible mientras el estado viva (guarda el emisor); si ocurriera, cerrar es lo seguro.
            Err(RecvTimeoutError::Disconnected) => Some("canal de cierre perdido".to_string()),
        }
    }

    /// Empuja un toque al oído que corresponda (sesión exacta o, si no, el proyecto), por el mismo
    /// camino que el reloj de toques (`buscar` + `entregar` con el tope de escritura). Devuelve si
    /// pudo escribir. Es el punto de entrada de las pruebas de la tubería de oídos, que simulan un
    /// toque sin pasar por la base.
    pub fn empujar_toque(
        &self,
        session_id: Option<&str>,
        scope: Option<&str>,
        texto: &str,
        pending_id: Valor,
    ) -> bool {
        let e = &self.estado;
        match e.oidos.buscar(session_id, scope, &e.nombres_de_proyecto()) {
            Some(oido) => e.oidos.entregar(
                &oido,
                texto,
                pending_id,
                e.opciones.limites.tiempo_escritura,
            ),
            None => false,
        }
    }

    /// Apagado ordenado y con tope (ver la cabecera del módulo). Consume el demonio.
    pub fn apagar(mut self, motivo: &str) {
        let e = Arc::clone(&self.estado);
        if !e.empezar_apagado() {
            return;
        }
        e.log(&format!("[engramd] cierre limpio ({motivo})"));
        let limites = e.opciones.limites.clone();
        // La descarga de modelos no tiene nada que hacer en un demonio que muere.
        e.cancelar_descarga();
        e.temporizador.detener();
        e.detener_toques();
        e.detener_retejido();
        // 2. Dejar de aceptar: despertar y unir el hilo de aceptación y soltar el extremo YA (en
        // Windows cierra la instancia en espera; en Unix borra el socket y cierra la escucha), así
        // los clientes nuevos dejan de encontrarlo mientras se despide a los que ya están. El
        // socket solo se borra si sigue siendo el nuestro, y antes el enlace que lleva a él.
        if let Some(esc) = self.escucha.take() {
            esc.detener();
            if let Some(h) = self.aceptador.take() {
                let _ = h.join();
            }
            self.enlace_anterior = None;
            esc.retirar_socket();
        }
        // El panel REST se cierra con la tubería: sus peticiones usan el almacén y no cuentan como
        // peticiones en curso, así que han de estar fuera antes del mantenimiento y del cierre del
        // almacén. Un REST que nunca arrancó no tiene nada que cerrar.
        if let Some(r) = self.rest.take() {
            e.anotar_rest(None);
            if !r.cerrar() {
                e.log("[engramd] aviso: el panel REST no cerró todas sus conexiones a tiempo; se cierra igualmente");
            }
        }
        // 3. Peticiones en curso, con tope.
        let limite = limite_tras(Instant::now(), limites.espera_en_vuelo);
        while e.peticiones_en_curso() > 0 && Instant::now() < limite {
            std::thread::sleep(Duration::from_millis(5));
        }
        if e.peticiones_en_curso() > 0 {
            e.log(
                "[engramd] aviso: se cierra con peticiones aún en curso (tope de espera agotado)",
            );
        }
        // 4. Ventana de gracia: lo que llegue ahora recibe `shutting_down`.
        if e.conexiones.total() > 0 {
            std::thread::sleep(limites.gracia_clientes);
        }
        // 5. Cerrar las conexiones y esperar a sus hilos.
        e.conexiones.cerrar_todas();
        if !e.conexiones.esperar_hilos(limites.espera_hilos) {
            e.log(&format!(
                "[engramd] aviso: {} hilos no terminaron a tiempo; se cierra igualmente",
                e.conexiones.hilos()
            ));
        }
        // Las medidas de los turnos, antes que los modelos y el almacén que usan y con el límite de
        // las peticiones en curso, para que el cierre no dure más por ellas.
        let sin_medir = e.medidas.vaciar(limite);
        if sin_medir > 0 {
            e.log(&format!(
                "[engramd] aviso: {sin_medir} turnos quedan sin medir (tope de espera del cierre agotado)"
            ));
        }
        if let Some(m) = &e.opciones.modelos {
            m.al_apagar(&e, limites.espera_hilos);
        }
        // 5b. La Colmena, con los clientes ya fuera y ANTES de tocar el almacén (su hilo empareja
        // contra él). El plazo es el de los hilos de conexión; si vence se registra y se sigue.
        e.colmena.parar(&e, limites.espera_hilos);
        // 6. Mantenimiento del almacén, con todos los clientes ya fuera.
        cierre::ejecutar(&e.base, &e.opciones, &e.registro);
        // 7. Testigo: solo si sigue siendo el nuestro.
        e.testigo().retirar();
        // 8. Almacén: lo último, tras retirar testigo y socket.
        e.base.cerrar(&e.registro);
    }
}

/// Deja en el sitio de la 5.0 y la 5.1 un enlace a nuestro socket. Es un favor a los programas de
/// esas versiones que sigan abiertos: si no se puede, se dice en el registro y se sigue.
///
/// Con la base en exclusiva no puede haber otro demonio nuestro, así que lo que haya ahí sobra. Sin
/// ella (discos sin cerrojos) solo se toca si nadie contesta.
fn enlazar_el_sitio_anterior(
    instancia: &Instancia,
    en_exclusiva: bool,
    registro: &Registro,
) -> Option<EnlaceAnterior> {
    let anterior = instancia.anterior.as_deref()?;
    if !en_exclusiva && !nadie_escucha(anterior) {
        return None;
    }
    EnlaceAnterior::poner(anterior, &instancia.extremo).unwrap_or_else(|motivo| {
        registro.escribir(&format!(
            "[engramd] aviso: los programas de Engram 5.0 o 5.1 que sigan abiertos no encontrarán a este demonio hasta que los cierres y los vuelvas a abrir: {motivo}"
        ));
        None
    })
}

fn registrar_fallo_de_arranque(registro: &Registro, e: &ErrorDemonio) {
    match e {
        ErrorDemonio::YaCorriendo(_) => registro.escribir(
            "[engramd] ya hay un daemon corriendo en este endpoint — saliendo (código 0)",
        ),
        otro => registro.escribir(&format!("[engramd] fallo en el arranque: {otro}")),
    }
}
