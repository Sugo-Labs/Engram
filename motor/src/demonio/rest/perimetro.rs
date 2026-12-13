//! Guarda de perímetro del REST local: el ÚNICO sitio que decide si una petición puede pasar. Dos
//! puertas: [`permitida`] (de dónde viene) para toda petición y [`con_llave`] (quién la manda) para
//! toda la API.
//!
//! Porte de `#esPeticionLocalPermitida` de `src/http-server.js`. Tres capas, de la fuerte a la débil:
//!
//! 1. La dirección del SOCKET es loopback. Es la defensa real: no se falsifica, mientras que
//!    `Host` y `Origin` los fija a placer cualquier cliente que no sea un navegador. El servidor
//!    ya solo enlaza `127.0.0.1`, pero la comprobación se conserva por si un día se enlaza otra
//!    cosa o un proxy inverso de la misma máquina reenvía tráfico ajeno.
//! 2. `Host` es `127.0.0.1:<puerto>` o `localhost:<puerto>` con el puerto REAL de escucha
//!    (el del socket local, así vale también con puerto 0): un `Host` ajeno es un DNS-rebinding
//!    (un dominio del atacante resuelto a loopback).
//! 3. Si trae `Origin` (los navegadores lo mandan en cross-site y en los `POST`), ha de ser el del
//!    propio panel. Un `Origin` ajeno es una web de terceros haciendo CSRF contra el loopback.
//!    Sin `Origin` (curl, otro proceso local, el propio demonio) se deja pasar.
//!
//! El causante de que exista: cuando el REST está activo (opt-in con `ENGRAM_HTTP=1`, que también
//! arranca `engram panel`) varias rutas mutan el
//! corpus, así que un `fetch` desde cualquier página abierta en el navegador sería una escritura
//! sin autenticar. Por eso tampoco se emite jamás `Access-Control-Allow-Origin: *`.
//!
//! La llave: las tres capas solo frenan a un NAVEGADOR. Cualquier otro proceso de la máquina (y,
//! en una máquina compartida, cualquier otro usuario) fija `Host` a placer y llega por loopback,
//! así que sin más leería y escribiría el corpus. Por eso la API exige además
//! `Authorization: Bearer <llave>` con la llave del demonio (la de `daemon.token`, legible solo
//! por su dueño): quien puede leerla ya puede leer la base, de modo que no se amplía el perímetro.
//! Decisión del dueño (auditoría M7-05).
//!
//! Puerta pública: [`permitida`], [`con_llave`] y [`ESQUEMA_LLAVE`].

use crate::cifra::comparar_tiempo_constante;
use crate::red::http::servidor::{ContextoConexion, PeticionHttp};

/// Esquema de la cabecera `Authorization` que lleva la llave (RFC 6750). Lo manda el panel en cada
/// `fetch` (`web/panel/panel.js`) y lo anuncia la `401` en `WWW-Authenticate`.
pub(super) const ESQUEMA_LLAVE: &str = "Bearer";

/// ¿La petición puede continuar? `false` se responde `403` sin mirar nada más.
pub(super) fn permitida(conexion: &ContextoConexion, peticion: &PeticionHttp) -> bool {
    // `to_canonical` desmapea `::ffff:127.0.0.1` (la forma que da un socket de doble pila).
    if !conexion.remoto.ip().to_canonical().is_loopback() {
        return false;
    }
    let puerto = conexion.local.port();
    let host = peticion
        .cabeceras
        .obtener("host")
        .unwrap_or("")
        .to_ascii_lowercase();
    if host != format!("127.0.0.1:{puerto}") && host != format!("localhost:{puerto}") {
        return false;
    }
    // Una cabecera `Origin` vacía cuenta como ausente (misma regla que el REST de Node, donde
    // una cadena vacía es falsa): no es un navegador quien la manda.
    match peticion.cabeceras.obtener("origin") {
        Some(origen) if !origen.is_empty() => {
            let origen = origen.to_ascii_lowercase();
            origen == format!("http://127.0.0.1:{puerto}")
                || origen == format!("http://localhost:{puerto}")
        }
        _ => true,
    }
}

/// ¿La petición trae la llave del demonio? Exige UNA sola cabecera `Authorization` con el esquema
/// `Bearer` (sin distinguir mayúsculas, como manda la RFC 7235) y la llave exacta, comparada en
/// tiempo constante para no filtrar por tiempo cuántos caracteres acierta un tanteo. Varias
/// cabeceras `Authorization` se rechazan: no hay forma inequívoca de elegir una. Una llave vacía
/// no abre nada (defensa ante un testigo que no se hubiera generado).
pub(super) fn con_llave(peticion: &PeticionHttp, llave: &str) -> bool {
    let mut valores = peticion.cabeceras.todas("authorization");
    let (Some(valor), None) = (valores.next(), valores.next()) else {
        return false;
    };
    let Some((esquema, credencial)) = valor.trim().split_once(' ') else {
        return false;
    };
    !llave.is_empty()
        && esquema.eq_ignore_ascii_case(ESQUEMA_LLAVE)
        && comparar_tiempo_constante(credencial.trim().as_bytes(), llave.as_bytes())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::red::http::servidor::MetodoHttp;
    use std::net::SocketAddr;

    fn contexto(remoto: &str) -> ContextoConexion {
        ContextoConexion {
            remoto: remoto.parse::<SocketAddr>().unwrap(),
            local: "127.0.0.1:4000".parse::<SocketAddr>().unwrap(),
        }
    }

    fn peticion(cabeceras: &[(&str, &str)]) -> PeticionHttp {
        PeticionHttp::de_prueba(MetodoHttp::Get, "/", cabeceras)
    }

    #[test]
    fn deja_pasar_lo_local_con_y_sin_origen() {
        let c = contexto("127.0.0.1:5555");
        assert!(permitida(&c, &peticion(&[("Host", "127.0.0.1:4000")])));
        assert!(permitida(&c, &peticion(&[("Host", "LOCALHOST:4000")])));
        assert!(permitida(
            &c,
            &peticion(&[
                ("Host", "localhost:4000"),
                ("Origin", "http://127.0.0.1:4000")
            ])
        ));
        assert!(permitida(
            &c,
            &peticion(&[("Host", "localhost:4000"), ("Origin", "")])
        ));
        assert!(permitida(
            &contexto("[::ffff:127.0.0.1]:5555"),
            &peticion(&[("Host", "127.0.0.1:4000")])
        ));
    }

    #[test]
    fn rechaza_socket_host_u_origen_ajenos() {
        let local = contexto("127.0.0.1:5555");
        // Socket de otra máquina aunque las cabeceras sean impecables.
        assert!(!permitida(
            &contexto("192.168.1.20:5555"),
            &peticion(&[("Host", "127.0.0.1:4000")])
        ));
        // DNS-rebinding, puerto distinto y Host ausente.
        assert!(!permitida(
            &local,
            &peticion(&[("Host", "evil.example:4000")])
        ));
        assert!(!permitida(&local, &peticion(&[("Host", "127.0.0.1:4001")])));
        assert!(!permitida(&local, &peticion(&[("Host", "127.0.0.1")])));
        assert!(!permitida(&local, &peticion(&[])));
        // CSRF desde una web de terceros.
        assert!(!permitida(
            &local,
            &peticion(&[
                ("Host", "127.0.0.1:4000"),
                ("Origin", "https://evil.example")
            ])
        ));
        assert!(!permitida(
            &local,
            &peticion(&[
                ("Host", "127.0.0.1:4000"),
                ("Origin", "http://127.0.0.1:4001")
            ])
        ));
        assert!(!permitida(
            &local,
            &peticion(&[("Host", "127.0.0.1:4000"), ("Origin", "null")])
        ));
    }

    #[test]
    fn la_llave_va_en_una_sola_cabecera_bearer_exacta() {
        let llave = "a1b2c3";
        let con = |cabeceras: &[(&str, &str)]| con_llave(&peticion(cabeceras), llave);
        assert!(con(&[("Authorization", "Bearer a1b2c3")]));
        assert!(con(&[("authorization", "bearer  a1b2c3 ")]));
        assert!(!con(&[]));
        assert!(!con(&[("Authorization", "")]));
        assert!(!con(&[("Authorization", "Bearer")]));
        assert!(!con(&[("Authorization", "a1b2c3")]));
        assert!(!con(&[("Authorization", "Basic a1b2c3")]));
        assert!(!con(&[("Authorization", "Bearer a1b2c4")]));
        assert!(!con(&[("Authorization", "Bearer a1b2c3x")]));
        assert!(!con(&[
            ("Authorization", "Bearer a1b2c3"),
            ("Authorization", "Bearer a1b2c3")
        ]));
        // Una llave vacía no abre nada, ni con una cabecera que la «repita».
        assert!(!con_llave(&peticion(&[("Authorization", "Bearer ")]), ""));
    }
}
