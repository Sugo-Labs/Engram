//! `POST /api/sesion`, `/api/sesion/latido` y `/api/sesion/cerrar`: la entrada y la salida del panel.
//!
//! La regla de quién puede entrar es de [`crate::demonio::accesos`]; aquí solo se comprueba la forma
//! de la petición y se traduce el resultado. El canje es la ÚNICA ruta de la API que se atiende sin
//! sesión, y por eso exige más que las demás: `Origin` presente (un navegador lo manda siempre en un
//! `POST`), `Content-Type` JSON (que un formulario de otra web no puede mandar) y un cuerpo mínimo.
//!
//! Todo vale que no abre sesión recibe la MISMA `401`, sin distinguir el motivo: decirlo ayudaría a
//! quien prueba vales ajenos. El motivo que importa al dueño queda en el registro, sin el vale.
//!
//! Quién lo presenta se mira ANTES de tocar el vale (así el del dueño sigue sin gastar), pero solo si
//! el vale existe: leer las tablas de sockets del núcleo cuesta megas y uno inventado no los vale.

use super::super::perimetro;
use super::super::propietario::{del_otro_extremo, Propietario};
use super::super::respuesta::json;
use super::super::sin_permiso;
use super::{cuerpo_o_vacio, rechazo};
use crate::demonio::accesos::{AccesosDelPanel, Canje, ClaveDeAcceso};
use crate::demonio::estado::Estado;
use crate::json::{objeto, Valor};
use crate::red::http::servidor::{ContextoConexion, MetodoHttp, PeticionHttp, RespuestaHttp};

/// Ruta del canje.
const RUTA: &str = "/api/sesion";

/// Tope del cuerpo del canje: `{"vale":"<64 dígitos>"}` ocupa 75 bytes.
const TOPE_DEL_CUERPO: usize = 512;

/// Lo que ve quien presenta un vale que no abre sesión.
const VALE_NO_SIRVE: &str = "Este enlace ya se ha usado o ha caducado. Vuelve a abrir el panel con engram panel o desde la extensión.";

/// ¿Es la petición de canje?
pub(in crate::demonio::rest) fn es_canje(p: &PeticionHttp) -> bool {
    p.metodo == MetodoHttp::Post && p.ruta == RUTA
}

/// `POST /api/sesion`, cuerpo `{"vale": "..."}`: cambia el vale por `{"sesion": "..."}`.
pub(in crate::demonio::rest) fn canjear(
    estado: &Estado,
    conexion: &ContextoConexion,
    p: &PeticionHttp,
) -> RespuestaHttp {
    // La guarda ya ha comprobado de quién es el `Origin` si viene; aquí falta que venga, y uno solo.
    let mut origenes = p.cabeceras.todas("origin");
    if !matches!((origenes.next(), origenes.next()), (Some(o), None) if !o.is_empty()) {
        return rechazo(
            403,
            "Falta la cabecera Origin: el panel se abre desde un navegador.",
        );
    }
    if !es_json(p) {
        return rechazo(415, "Se espera Content-Type: application/json.");
    }
    if p.cuerpo.len() > TOPE_DEL_CUERPO {
        return rechazo(413, "Cuerpo demasiado grande.");
    }
    let cuerpo = cuerpo_o_vacio(p);
    let Some(vale) = cuerpo
        .campo("vale")
        .and_then(Valor::como_texto)
        .and_then(ClaveDeAcceso::leer)
    else {
        return sin_permiso(VALE_NO_SIRVE);
    };
    abrir(
        &estado.accesos,
        &vale,
        || del_otro_extremo(conexion),
        |linea| estado.log(linea),
    )
}

/// Un vale con la forma debida: si existe y lo presenta quien puede, se cambia por una sesión.
fn abrir(
    accesos: &AccesosDelPanel,
    vale: &ClaveDeAcceso,
    de_quien: impl FnOnce() -> Propietario,
    registrar: impl Fn(&str),
) -> RespuestaHttp {
    if !accesos.conoce(vale) {
        return sin_permiso(VALE_NO_SIRVE);
    }
    let (admitido, aviso) = admision(&de_quien());
    if let Some(aviso) = aviso {
        registrar(&aviso);
    }
    if !admitido {
        return sin_permiso(VALE_NO_SIRVE);
    }
    match accesos.canjear(vale) {
        Ok(Canje::Abierta(clave)) => json(200, &objeto([("sesion", Valor::Texto(clave.texto()))])),
        Ok(Canje::NoVale) => sin_permiso(VALE_NO_SIRVE),
        Ok(Canje::Repetido) => {
            registrar(
                "[engramd] panel: un enlace de apertura se ha presentado dos veces; se ha cerrado la sesión que abrió",
            );
            sin_permiso(VALE_NO_SIRVE)
        }
        Err(e) => rechazo(500, &e.to_string()),
    }
}

/// ¿Puede presentar un vale? Y lo que haya que dejar en el registro. Donde el sistema sí dice de quién
/// es un socket, no haberlo averiguado es un rechazo: otro usuario puede provocarlo.
fn admision(de: &Propietario) -> (bool, Option<String>) {
    match de {
        Propietario::Propio => (true, None),
        #[cfg(not(target_os = "linux"))]
        Propietario::Desconocido => (true, None),
        Propietario::SinFila { en_wsl: true } => (
            true,
            Some("[engramd] panel: WSL no enseña de qué usuario es quien abre una sesión (admitido)".to_string()),
        ),
        Propietario::Ajeno => (
            false,
            Some("[engramd] panel: otro usuario de este equipo ha intentado abrir una sesión (rechazado)".to_string()),
        ),
        Propietario::SinFila { en_wsl: false } => (
            false,
            Some("[engramd] panel: el sistema no enseña de qué usuario es quien intenta abrir una sesión (rechazado)".to_string()),
        ),
        Propietario::Ilegible(motivo) => (
            false,
            Some(format!("[engramd] panel: no se ha podido comprobar de qué usuario es quien intenta abrir una sesión (rechazado): {motivo}")),
        ),
    }
}

/// `POST /api/sesion/latido`: el usuario sigue ahí aunque no pida datos. Haber llegado hasta aquí ya
/// ha renovado la sesión.
pub(super) fn latido() -> RespuestaHttp {
    RespuestaHttp::vacia(204)
}

/// `POST /api/sesion/cerrar`: olvida la sesión que manda la petición.
pub(super) fn cerrar(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    if let Some(clave) = perimetro::clave_de_sesion(p) {
        estado.accesos.cerrar(&clave);
    }
    RespuestaHttp::vacia(204)
}

/// ¿El cuerpo se declara JSON? Se admiten parámetros (`; charset=utf-8`).
fn es_json(p: &PeticionHttp) -> bool {
    p.cabeceras.obtener("content-type").is_some_and(|t| {
        let tipo = t.split(';').next().unwrap_or_default();
        tipo.trim().eq_ignore_ascii_case("application/json")
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Presenta `vale` y devuelve el estado de la respuesta, las líneas del registro y cuántas veces se
    /// ha preguntado de quién es.
    fn presentar(
        accesos: &AccesosDelPanel,
        vale: &ClaveDeAcceso,
        de: Propietario,
    ) -> (u16, Vec<String>, u32) {
        let (lineas, preguntas) = (RefCell::new(Vec::new()), Cell::new(0));
        let r = abrir(
            accesos,
            vale,
            || {
                preguntas.set(preguntas.get() + 1);
                de
            },
            |linea| lineas.borrow_mut().push(linea.to_string()),
        );
        (r.estado, lineas.into_inner(), preguntas.get())
    }

    fn rechazados() -> [(Propietario, &'static str); 3] {
        [
            (Propietario::Ajeno, "otro usuario de este equipo"),
            (
                Propietario::SinFila { en_wsl: false },
                "el sistema no enseña de qué usuario",
            ),
            (
                Propietario::Ilegible("motivo del fallo".to_string()),
                "(rechazado): motivo del fallo",
            ),
        ]
    }

    #[test]
    fn solo_se_admite_a_quien_se_sabe_propio_y_a_wsl_sin_fila() {
        let a = AccesosDelPanel::default();
        let (estado, lineas, _) = presentar(&a, &a.emitir_vale().unwrap(), Propietario::Propio);
        assert_eq!((estado, lineas), (200, Vec::new()));

        let wsl = Propietario::SinFila { en_wsl: true };
        let (estado, lineas, _) = presentar(&a, &a.emitir_vale().unwrap(), wsl);
        assert_eq!((estado, lineas.len()), (200, 1));
        assert!(lineas[0].contains("WSL no enseña"), "{}", lineas[0]);
    }

    #[cfg(not(target_os = "linux"))]
    #[test]
    fn donde_el_sistema_no_lo_publica_se_admite_sin_decir_nada() {
        let a = AccesosDelPanel::default();
        let (estado, lineas, _) =
            presentar(&a, &a.emitir_vale().unwrap(), Propietario::Desconocido);
        assert_eq!((estado, lineas), (200, Vec::new()));
    }

    #[test]
    fn un_rechazo_no_gasta_el_vale_y_queda_en_el_registro_sin_el() {
        let a = AccesosDelPanel::default();
        for (de, dice) in rechazados() {
            let vale = a.emitir_vale().unwrap();
            let (estado, lineas, _) = presentar(&a, &vale, de);
            assert_eq!((estado, lineas.len()), (401, 1), "{dice}");
            assert!(lineas[0].contains(dice), "{}", lineas[0]);
            assert!(!lineas[0].contains(&vale.texto()));
            assert_eq!(presentar(&a, &vale, Propietario::Propio).0, 200, "{dice}");
        }
    }

    /// Volver a presentar un vale gastado cierra la sesión de su dueño: tampoco puede hacerlo otro.
    #[test]
    fn un_rechazo_tampoco_revoca_la_sesion_que_abrio_el_vale() {
        let a = AccesosDelPanel::default();
        for (de, dice) in rechazados() {
            let vale = a.emitir_vale().unwrap();
            let Canje::Abierta(sesion) = a.canjear(&vale).unwrap() else {
                panic!("el vale era nuevo");
            };
            assert_eq!(presentar(&a, &vale, de).0, 401, "{dice}");
            assert!(a.autorizar(&sesion), "{dice}");
        }
    }

    #[test]
    fn por_un_vale_inventado_no_se_pregunta_de_quien_es() {
        let a = AccesosDelPanel::default();
        let real = a.emitir_vale().unwrap();
        let inventado = ClaveDeAcceso::leer(&"0".repeat(64)).unwrap();
        let (estado, lineas, preguntas) = presentar(&a, &inventado, Propietario::Ajeno);
        assert_eq!((estado, lineas, preguntas), (401, Vec::new(), 0));
        assert_eq!(presentar(&a, &real, Propietario::Propio).2, 1);
    }
}
