//! Los tres mensajes del apretón (2.4) y la verificación del par en el orden fail-closed de 2.5.
//!
//! El núcleo Noise (`ApretonXX`) hace las fichas y el cifrado; [`super::super::suite`] da lo que
//! se firma; [`super::carga`] la forma estricta de la carga; `pares` dice si el carnet vale. Aquí
//! solo vive el ORDEN: primer fallo, error, y el apretón no sirve para nada más.

use super::carga::{escribir_carga, leer_carga, CargaLeida, FormaDeCarga};
use super::{ClavesDeSesion, ContextoDeSesion};
use crate::cifra::{ApretonXX, CanalNoise, RolNoise};
use crate::colmena::emparejar::SparkCompartido;
use crate::colmena::inyeccion::InstanteFijo;
use crate::colmena::pares::{ParVerificado, RechazoDePar};
use crate::colmena::rele::suite::{mensaje_de_firma, EtiquetaDePregunta, SecretoDePregunta};
use crate::colmena::rele::trama::DatosRele;
use crate::colmena::rele::{ErrorRele, PasoDeAdmision};
use crate::error::ErrorNoise;

/// Bytes exactos del mensaje 1: la efímera del iniciador y una carga vacía sin cifrar (2.4).
const BYTES_DEL_MENSAJE_1: usize = 32;

/// Iniciador tras el mensaje 1: lo que necesita para el 2 y el 3.
pub(super) struct EsperaDelIniciador {
    apreton: ApretonXX,
    owner_anunciado: String,
    secreto: SecretoDePregunta,
}

impl EsperaDelIniciador {
    pub(super) fn nueva(
        apreton: ApretonXX,
        owner_anunciado: String,
        secreto: SecretoDePregunta,
    ) -> EsperaDelIniciador {
        EsperaDelIniciador {
            apreton,
            owner_anunciado,
            secreto,
        }
    }
}

/// Respondedor tras el mensaje 2: lo que necesita para verificar el 3 y servir.
pub(super) struct EsperaDelRespondedor {
    apreton: ApretonXX,
    etiqueta: EtiquetaDePregunta,
    sparks: Vec<SparkCompartido>,
}

/// Un fallo de Noise al LEER un mensaje del otro extremo es siempre de forma: no descifra, no
/// mide lo que debe o trae una efímera de orden pequeño.
fn error_al_leer(e: ErrorNoise) -> ErrorRele {
    match e {
        ErrorNoise::MensajeCorto | ErrorNoise::MensajeLargo | ErrorNoise::Etiqueta => {
            ErrorRele::Formato("el mensaje del apretón no descifra o no mide lo que debe")
        }
        ErrorNoise::SecretoNulo => {
            ErrorRele::Formato("clave del otro extremo de orden pequeño (secreto nulo)")
        }
        ErrorNoise::FueraDeTurno | ErrorNoise::NoncesAgotados | ErrorNoise::Cifra(_) => {
            ErrorRele::Interno("el núcleo Noise no pudo leer el mensaje")
        }
    }
}

/// Al ESCRIBIR, el único fallo atribuible al otro extremo es su efímera de orden pequeño (se
/// descubre al acordar `ee`, 7.4); el resto es propio.
fn error_al_escribir(e: ErrorNoise) -> ErrorRele {
    match e {
        ErrorNoise::SecretoNulo => {
            ErrorRele::Formato("clave del otro extremo de orden pequeño (secreto nulo)")
        }
        ErrorNoise::FueraDeTurno
        | ErrorNoise::MensajeCorto
        | ErrorNoise::MensajeLargo
        | ErrorNoise::Etiqueta
        | ErrorNoise::NoncesAgotados
        | ErrorNoise::Cifra(_) => ErrorRele::Interno("el núcleo Noise no pudo escribir el mensaje"),
    }
}

/// Los bytes de un mensaje propio, acotados como datos de trama.
fn como_datos(mensaje: Vec<u8>) -> Result<DatosRele, ErrorRele> {
    DatosRele::nuevo(mensaje).map_err(|_| ErrorRele::Interno("mensaje propio fuera del tope"))
}

/// Iniciador: el mensaje 1 (ficha `e`, carga vacía).
pub(super) fn abrir(
    prologo: &[u8],
    claves: ClavesDeSesion,
) -> Result<(ApretonXX, DatosRele), ErrorRele> {
    let mut apreton = ApretonXX::nuevo(
        RolNoise::Iniciador,
        prologo,
        claves.estatica,
        claves.efimera,
    );
    let mensaje1 = apreton
        .escribir(|_| Vec::new())
        .map_err(error_al_escribir)?;
    Ok((apreton, como_datos(mensaje1)?))
}

/// Respondedor: lee el mensaje 1 (exactamente 32 bytes, carga vacía) y escribe el 2 con su carnet
/// y su firma sobre `h2`.
pub(super) fn contestar(
    prologo: &[u8],
    mensaje1: &DatosRele,
    etiqueta: EtiquetaDePregunta,
    sparks: Vec<SparkCompartido>,
    claves: ClavesDeSesion,
    ctx: &mut ContextoDeSesion<'_>,
) -> Result<(EsperaDelRespondedor, DatosRele), ErrorRele> {
    if mensaje1.bytes().len() != BYTES_DEL_MENSAJE_1 {
        return Err(ErrorRele::Formato(
            "mensaje 1 de longitud distinta de 32 bytes (carga no vacía)",
        ));
    }
    let mut apreton = ApretonXX::nuevo(
        RolNoise::Respondedor,
        prologo,
        claves.estatica,
        claves.efimera,
    );
    let leido = apreton.leer(mensaje1.bytes()).map_err(error_al_leer)?;
    if !leido.carga.is_empty() {
        return Err(ErrorRele::Formato("mensaje 1 con carga"));
    }
    let mensaje2 = escribir_firmado(&mut apreton, RolNoise::Respondedor, None, ctx)?;
    Ok((
        EsperaDelRespondedor {
            apreton,
            etiqueta,
            sparks,
        },
        mensaje2,
    ))
}

/// Iniciador: lee el mensaje 2, verifica al respondedor (pasos 1 a 6 y 8) y escribe el 3 con su
/// carnet, su firma sobre `h3` y el secreto de la pregunta. Devuelve el canal ya dividido.
pub(super) fn completar_como_iniciador(
    espera: EsperaDelIniciador,
    mensaje2: &DatosRele,
    ctx: &mut ContextoDeSesion<'_>,
) -> Result<(CanalNoise, ParVerificado, DatosRele), ErrorRele> {
    let EsperaDelIniciador {
        mut apreton,
        owner_anunciado,
        secreto,
    } = espera;
    let leido = apreton.leer(mensaje2.bytes()).map_err(error_al_leer)?; // paso 1
    let carga = leer_carga(&leido.carga, FormaDeCarga::DelRespondedor)?; // paso 2
    let par = verificar_par(&carga, &leido.hash_previo, RolNoise::Respondedor, ctx)?; // 3 a 6
                                                                                      // Paso 8: desde aquí el dueño de la entrega es el del CARNET; el de `offers` solo se compara.
    if par.owner != owner_anunciado {
        return Err(ErrorRele::Admision(PasoDeAdmision::Owner));
    }
    let mensaje3 = escribir_firmado(&mut apreton, RolNoise::Iniciador, Some(&secreto), ctx)?;
    let (canal, _) = apreton.terminar().map_err(error_al_escribir)?;
    Ok((canal, par, mensaje3))
}

/// Respondedor: lee el mensaje 3 y verifica al iniciador (pasos 1 a 7). Devuelve el canal ya
/// dividido y los Sparks que ahora sí se pueden servir.
pub(super) fn completar_como_respondedor(
    espera: EsperaDelRespondedor,
    mensaje3: &DatosRele,
    ctx: &mut ContextoDeSesion<'_>,
) -> Result<(CanalNoise, ParVerificado, Vec<SparkCompartido>), ErrorRele> {
    let EsperaDelRespondedor {
        mut apreton,
        etiqueta,
        sparks,
    } = espera;
    let leido = apreton.leer(mensaje3.bytes()).map_err(error_al_leer)?; // paso 1
    let carga = leer_carga(&leido.carga, FormaDeCarga::DelIniciador)?; // paso 2
    let par = verificar_par(&carga, &leido.hash_previo, RolNoise::Iniciador, ctx)?; // 3 a 6
    let Some(secreto) = carga.secreto.as_ref() else {
        return Err(ErrorRele::Formato("mensaje 3 sin secreto de la pregunta"));
    };
    // Paso 7, en tiempo constante.
    if !etiqueta.corresponde_a(secreto) {
        return Err(ErrorRele::Admision(PasoDeAdmision::SecretoAsk));
    }
    let (canal, _) = apreton.terminar().map_err(error_al_escribir)?;
    Ok((canal, par, sparks))
}

/// Pasos 3 a 6 de 2.5, en ese orden: el carnet vale ahora, es del tenant propio, no es este
/// nodo, y la firma sobre `hash_previo` y la huella del carnet verifica con su `cnf.pem`.
fn verificar_par(
    carga: &CargaLeida,
    hash_previo: &[u8; 32],
    firmante: RolNoise,
    ctx: &mut ContextoDeSesion<'_>,
) -> Result<ParVerificado, ErrorRele> {
    let par = ctx
        .verificador
        .verificar(&carga.carnet, &mut InstanteFijo(ctx.momento.pared_ms))
        .map_err(|r| match r {
            RechazoDePar::CarnetCaducado => ErrorRele::CarnetCaducado,
            RechazoDePar::Otro(motivo) => ErrorRele::CarnetRechazado(motivo),
        })?;
    if par.tenant != ctx.credencial.tenant() {
        return Err(ErrorRele::Admision(PasoDeAdmision::Tenant));
    }
    if par.node_id == ctx.credencial.node_id() {
        return Err(ErrorRele::Admision(PasoDeAdmision::Reflexion));
    }
    let firmado = mensaje_de_firma(firmante, hash_previo, &carga.carnet);
    par.clave
        .verificar(&firmado, &carga.firma)
        .map_err(|_| ErrorRele::Admision(PasoDeAdmision::Firma))?;
    Ok(par)
}

/// Escribe el siguiente mensaje del apretón con la carga firmada: pide el carnet propio UNA vez,
/// justo antes, y firma el `h` que el núcleo entrega TRAS las fichas y ANTES de cifrar la carga.
fn escribir_firmado(
    apreton: &mut ApretonXX,
    firmante: RolNoise,
    secreto: Option<&SecretoDePregunta>,
    ctx: &mut ContextoDeSesion<'_>,
) -> Result<DatosRele, ErrorRele> {
    let carnet = ctx
        .credencial
        .carnet_para_firmar(ctx.momento)
        .map_err(ErrorRele::CarnetPropio)?;
    let credencial = &*ctx.credencial;
    let mut fallo = None;
    let mensaje = apreton
        .escribir(|h| {
            let firma = credencial.firmar(&mensaje_de_firma(firmante, h, &carnet));
            // El núcleo solo admite una carga ya hecha: un fallo se guarda aquí y el mensaje
            // escrito con la carga vacía se tira sin enviarlo.
            escribir_carga(&carnet, &firma, secreto).unwrap_or_else(|e| {
                fallo = Some(e);
                Vec::new()
            })
        })
        .map_err(error_al_escribir)?;
    if let Some(e) = fallo {
        return Err(e);
    }
    como_datos(mensaje)
}
