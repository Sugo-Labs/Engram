//! La colmena (porte de `src/hive-protocol.js`, `hive-carnet.js`,
//! `hive-daemon.js`, `hive-peer-auth.js` y de los cálculos de `hive-node.js`/`hive-recall.js`).
//!
//! Por qué casi todo sin red: la lógica de la colmena (contrato del cable, máquina de reconexión, carnet,
//! relé cifrado, gate de compartición y sección del recall) es determinista y se prueba byte a
//! byte; WebSocket, TLS y Ed25519 son otra pieza que se cuelga de las costuras de aquí (los
//! rasgos de [`inyeccion`] y [`carnet::RenovadorDeCarnet`], las órdenes de [`reconexion::Orden`]).
//! No hay WebRTC: los Sparks viajan cifrados de extremo a extremo por el bróker (contrato 0.6.0).
//!
//! - [`inyeccion`]: reloj y azar inyectables (nada de tiempo ni azar ocultos).
//! - [`protocolo`]: tipos de mensaje, sobre común y constantes del contrato.
//! - [`pares`]: qué carnet de par vale ahora (verificación y refetch del JWKS con enfriamiento).
//! - [`alta`]: el alta del nodo (canje de la clave contra el panel), que crea la identidad.
//! - [`consulta`]: la pregunta y el aval de la consola, y su forma en la tubería del demonio.
//! - [`identidad`]: el fichero de identidad del nodo (clave privada y carnet), atómico y privado.
//! - [`rele`]: el relé cifrado entre nodos (suite y trama del cable).
//! - [`carnet`]: carnet vigente con renovación y reintentos.
//! - [`reconexion`]: máquina pura de conexión del demonio (sucesos a órdenes).
//! - [`emparejar`]: `matchLocal`, los Sparks propios que se ofrecen a otro nodo.
//! - [`ajeno`]: lo que llega de otros nodos, saneado una vez, y el reparto de huecos entre ellos.
//! - [`seccion`]: `buildHiveSection`, la sección «Colmena» del recall.
//! - [`recall`]: los diales del recall federado y cómo se resume cómo acabó la pregunta.
//! - [`enlace`]: el HILO de la Colmena, que sí abre el WebSocket y une el núcleo puro con la red.
//! - [`panel`]: las peticiones al panel de la colmena (renovación del carnet y JWKS), con red y plazo.
//! - [`ficha`]: el estado de la colmena que enseña el panel web (`/api/hive/status`), sin red.
//!
//! La red solo entra por `enlace`, `panel` y `alta` (el canje único de la clave de alta); el resto
//! sigue siendo puro.
//!
//! Puerta pública: los submódulos, [`colmena_activada`], [`transporte_admitido`],
//! [`QUIEN_PUEDE_LEERLOS`] y [`OCULTAR_NO_BORRA_COPIAS`].

pub mod ajeno;
pub mod alta;
pub mod carnet;
pub mod consulta;
pub mod emparejar;
pub mod enlace;
pub mod ficha;
pub mod identidad;
pub mod inyeccion;
pub mod nodo;
pub mod panel;
pub mod pares;
pub mod protocolo;
pub mod recall;
pub mod reconexion;
pub mod rele;
pub mod seccion;

use crate::config::Config;
use crate::red::Url;

/// Quién puede leer un Spark compartido, para todo texto que lo cuente. El nodo solo comprueba la
/// empresa del que pregunta: los bloqueos entre grupos los aplica el bróker, así que prometer «solo
/// tu grupo» sería falso.
pub const QUIEN_PUEDE_LEERLOS: &str = "los puede leer cualquiera de tu empresa en la Colmena, salvo los bloqueos entre grupos que ponga su administrador";

/// Lo que ocultar no puede hacer; se dice en cada sitio que propone ocultar.
pub const OCULTAR_NO_BORRA_COPIAS: &str =
    "Ocultar un Spark no borra las copias que otros ya hayan recibido.";

/// ¿Puede la Colmena hablar con `url`? Solo cifrado (`wss://`, `https://`), salvo contra el bucle
/// local, donde el tráfico no sale de la máquina y sirve para desarrollo y pruebas.
///
/// Por qué (FIX MED-1 de Node, `assertTransporteCifrado`): el carnet es una credencial al portador
/// y viaja en el `hello` al bróker y en la renovación contra el panel; sobre `ws://` o `http://`
/// hacia otra máquina cualquiera en el camino podría robarlo y suplantar al nodo. Un solo dueño
/// para el bróker y el panel: si la regla cambia, cambia para los dos.
pub fn transporte_admitido(url: &Url) -> bool {
    url.esquema().es_cifrado() || url.es_bucle_local()
}

/// Cómo pinta Node el mensaje de un fallo en una plantilla: `${e?.message || e}`. Un error SIN
/// mensaje se pinta por su nombre (`Error`), no vacío. Una sola regla para todo fallo que llega del
/// transporte (resolución, creación y conexión del nodo, renovación del carnet): quien registra un
/// fallo se la pide a este dueño y no la recalcula.
pub(crate) fn mensaje_de_error(mensaje: &str) -> &str {
    if mensaje.is_empty() {
        "Error"
    } else {
        mensaje
    }
}

/// ¿Está activada la colmena? Solo el literal `1` en `ENGRAM_HIVE`: cualquier otra cosa (`true`,
/// `yes`, vacío) la deja apagada, igual que Node. Por qué tan estricto: activarla abre una conexión
/// saliente permanente, así que no se interpreta «parecido a sí».
pub fn colmena_activada(config: &Config) -> bool {
    config.texto("ENGRAM_HIVE") == Some("1")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn solo_el_literal_uno_activa_la_colmena() {
        let con = |v: &str| Config::desde_pares([("ENGRAM_HIVE", v)]);
        assert!(colmena_activada(&con("1")));
        for v in ["", "0", "true", "yes", " 1", "11"] {
            assert!(!colmena_activada(&con(v)), "{v:?}");
        }
        assert!(!colmena_activada(&Config::desde_pares::<
            [(&str, &str); 0],
            _,
            _,
        >([])));
    }
}
