//! `POST /api/sesion`, `/api/sesion/latido` y `/api/sesion/cerrar`: la entrada y la salida del panel.
//!
//! La regla de quién puede entrar es de [`crate::demonio::accesos`]; aquí solo se comprueba la forma
//! de la petición y se traduce el resultado. El canje es la ÚNICA ruta de la API que se atiende sin
//! sesión, y por eso exige más que las demás: `Origin` presente (un navegador lo manda siempre en un
//! `POST`), `Content-Type` JSON (que un formulario de otra web no puede mandar) y un cuerpo mínimo.
//!
//! Un vale que no abre sesión recibe la MISMA `401` sea cual sea el motivo: decirlo ayudaría a quien
//! prueba vales ajenos. El motivo que importa al dueño queda en el registro, sin el vale. La única
//! excepción es no haber podido averiguar de quién es el navegador: el vale es bueno y quien lo trae
//! es casi siempre el dueño, que sin saber qué pasa abriría enlaces nuevos una y otra vez. Se le dice
//! cómo quitar la comprobación ([`SIN_COMPROBAR_DUENO`]), que solo puede hacer él: vive en su `.env`.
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

/// La variable con la que el usuario quita la comprobación de quién abre el panel.
const SIN_COMPROBAR_DUENO: &str = "ENGRAM_PANEL_SIN_COMPROBAR_DUENO";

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
        || {
            if estado.opciones.config.booleano(SIN_COMPROBAR_DUENO, false) {
                Propietario::SinComprobar
            } else {
                del_otro_extremo(conexion)
            }
        },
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
    let (admision, aviso) = admision(&de_quien());
    if let Some(aviso) = aviso {
        registrar(&aviso);
    }
    if let Err(respuesta) = admision {
        return sin_permiso(&respuesta);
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

/// ¿Puede presentar un vale? (Si no, qué se le responde.) Y lo que haya que dejar en el registro.
/// Donde el sistema sí dice de quién es un socket, no haberlo averiguado es un rechazo: otro usuario
/// puede provocarlo.
fn admision(de: &Propietario) -> (Result<(), String>, Option<String>) {
    let no_se_sabe = || {
        Err(format!(
            "Engram no ha podido comprobar que este navegador es de tu usuario, y no ha abierto el panel. Si eres tú, añade {SIN_COMPROBAR_DUENO}=1 a tu .env de Engram y reinicia el demonio: dejará de mirar qué usuario de este equipo abre el panel."
        ))
    };
    let (admision, linea) = match de {
        Propietario::Propio => return (Ok(()), None),
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        Propietario::Desconocido => return (Ok(()), None),
        Propietario::SinComprobar => (
            Ok(()),
            format!("no se mira de qué usuario es quien abre una sesión, por {SIN_COMPROBAR_DUENO} (admitido)"),
        ),
        Propietario::SinFila { en_wsl: true } => (
            Ok(()),
            "WSL no enseña de qué usuario es quien abre una sesión (admitido)".to_string(),
        ),
        Propietario::Ajeno => (
            Err(VALE_NO_SIRVE.to_string()),
            format!("otro usuario de este equipo ha intentado abrir una sesión (rechazado). Si eras tú con otra cuenta, {SIN_COMPROBAR_DUENO}=1 lo permite"),
        ),
        Propietario::SinFila { en_wsl: false } => (
            no_se_sabe(),
            format!("el sistema no enseña de qué usuario es quien intenta abrir una sesión (rechazado). Si eras tú, {SIN_COMPROBAR_DUENO}=1 quita la comprobación"),
        ),
        Propietario::Ilegible(motivo) => (
            no_se_sabe(),
            format!("no se ha podido comprobar de qué usuario es quien intenta abrir una sesión (rechazado): {motivo}. Si eras tú, {SIN_COMPROBAR_DUENO}=1 quita la comprobación"),
        ),
    };
    (admision, Some(format!("[engramd] panel: {linea}")))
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

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    #[test]
    fn donde_el_sistema_no_lo_publica_se_admite_sin_decir_nada() {
        let a = AccesosDelPanel::default();
        let (estado, lineas, _) =
            presentar(&a, &a.emitir_vale().unwrap(), Propietario::Desconocido);
        assert_eq!((estado, lineas), (200, Vec::new()));
    }

    /// Quitar la comprobación admite, pero deja dicho por qué no se ha mirado.
    #[test]
    fn sin_comprobar_se_admite_y_se_dice_en_el_registro() {
        let a = AccesosDelPanel::default();
        let (estado, lineas, _) =
            presentar(&a, &a.emitir_vale().unwrap(), Propietario::SinComprobar);
        assert_eq!((estado, lineas.len()), (200, 1));
        assert!(lineas[0].contains(SIN_COMPROBAR_DUENO), "{}", lineas[0]);
    }

    /// Todo rechazo nombra en el registro cómo salir de él. En la respuesta, solo si no se ha sabido
    /// de quién es: a otro usuario no se le dice que el vale era bueno.
    #[test]
    fn el_rechazo_dice_como_quitar_la_comprobacion() {
        for (de, _) in rechazados() {
            let (admision, aviso) = admision(&de);
            assert!(aviso.unwrap().contains(SIN_COMPROBAR_DUENO), "{de:?}");
            let respuesta = admision.unwrap_err();
            if de == Propietario::Ajeno {
                assert_eq!(respuesta, VALE_NO_SIRVE);
            } else {
                assert!(respuesta.contains(SIN_COMPROBAR_DUENO), "{de:?}");
            }
        }
    }

    /// La variable que se nombra existe en el catálogo, apagada y con el texto que la explica.
    #[test]
    fn la_variable_esta_en_el_catalogo_y_viene_apagada() {
        let entrada = crate::catalogo::buscar_entrada(SIN_COMPROBAR_DUENO).unwrap();
        assert_eq!(entrada.por_defecto, Valor::Booleano(false));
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
