//! El transporte tras el apretón (2.6 y 3.4): registros cifrados con el canal, sus contadores por
//! sentido, la entrega troceada del respondedor y su recepción y acuse en el iniciador.
//!
//! El cifrado y el nonce implícito son de `CanalNoise`: un registro perdido, repetido o fuera de
//! orden no descifra, y tras eso el canal queda roto en los dos sentidos. El formato de cada
//! registro, el troceo y el reensamblado con topes son de [`crate::colmena::rele::registro`]; la
//! forma del documento, de [`crate::colmena::rele::documento`]. Aquí: el tope operativo de
//! registros por sentido y qué registro se espera en cada lado.

use crate::cifra::CanalNoise;
use crate::colmena::emparejar::SparkCompartido;
use crate::colmena::protocolo::MAX_REGISTROS_POR_SENTIDO;
use crate::colmena::rele::documento::{
    escribir_documento, leer_documento, DocumentoRecibido, ErrorDocumento,
};
use crate::colmena::rele::registro::{
    trocear, CodigoDeCierreRele, ErrorRegistro, MotivoDeCierre, Reensamblado, RegistroInterno,
};
use crate::colmena::rele::trama::DatosRele;
use crate::colmena::rele::ErrorRele;

/// Un fallo de registro: los topes son `demasiado_grande` y lo demás, `formato`.
fn error_de_registro(e: ErrorRegistro) -> ErrorRele {
    match e {
        ErrorRegistro::DemasiadoGrande => ErrorRele::DemasiadoGrande("registro"),
        ErrorRegistro::DocumentoDemasiadoGrande => ErrorRele::DemasiadoGrande("documento"),
        ErrorRegistro::Vacio
        | ErrorRegistro::TipoDesconocido(_)
        | ErrorRegistro::TrozoSinFin
        | ErrorRegistro::FinInvalido(_)
        | ErrorRegistro::AcuseMalFormado
        | ErrorRegistro::CierreSinCodigo
        | ErrorRegistro::CodigoDeCierreDesconocido(_)
        | ErrorRegistro::MotivoNoUtf8
        | ErrorRegistro::MotivoDemasiadoLargo
        | ErrorRegistro::DemasiadosTrozos
        | ErrorRegistro::TrozoTrasElFin
        | ErrorRegistro::ReensambladoRoto => {
            ErrorRele::Formato("registro sin la forma del contrato")
        }
    }
}

fn error_de_documento(e: ErrorDocumento) -> ErrorRele {
    match e {
        ErrorDocumento::DemasiadoGrande => ErrorRele::DemasiadoGrande("documento"),
        ErrorDocumento::NoUtf8 | ErrorDocumento::NoEsJson | ErrorDocumento::Forma => {
            ErrorRele::Formato("documento de entrega sin la forma del contrato")
        }
    }
}

/// El canal con sus contadores de registros por sentido.
pub(super) struct Transporte {
    canal: CanalNoise,
    enviados: usize,
    recibidos: usize,
}

impl Transporte {
    pub(super) fn nuevo(canal: CanalNoise) -> Transporte {
        Transporte {
            canal,
            enviados: 0,
            recibidos: 0,
        }
    }

    /// Cifra el siguiente registro de este sentido. El registro número
    /// [`MAX_REGISTROS_POR_SENTIDO`] solo puede ser un `CIERRE` (2.6): quien llega al tope manda
    /// `CIERRE(agotado)` en ese hueco y abandona.
    ///
    /// # Errors
    /// [`ErrorRele::Agotado`] si el registro no cabe; [`ErrorRele::Interno`] si no se pudo
    /// codificar o cifrar (tras eso el canal está roto).
    pub(super) fn enviar(&mut self, registro: &RegistroInterno) -> Result<DatosRele, ErrorRele> {
        let es_cierre = matches!(registro, RegistroInterno::Cierre { .. });
        let siguiente = self.enviados.saturating_add(1);
        if siguiente > MAX_REGISTROS_POR_SENTIDO
            || (siguiente == MAX_REGISTROS_POR_SENTIDO && !es_cierre)
        {
            return Err(ErrorRele::Agotado);
        }
        let claro = registro
            .codificar()
            .map_err(|_| ErrorRele::Interno("registro propio fuera del tope"))?;
        let cifrado = self
            .canal
            .cifrar(&claro)
            .map_err(|_| ErrorRele::Interno("no se pudo cifrar el registro"))?;
        self.enviados = siguiente;
        DatosRele::nuevo(cifrado).map_err(|_| ErrorRele::Interno("registro cifrado fuera del tope"))
    }

    /// `CIERRE` autenticado con ese código y sin motivo.
    ///
    /// # Errors
    /// Los de [`Transporte::enviar`]: con el canal roto no hay cierre posible.
    pub(super) fn cerrar(&mut self, codigo: CodigoDeCierreRele) -> Result<DatosRele, ErrorRele> {
        let motivo =
            MotivoDeCierre::nuevo("").map_err(|_| ErrorRele::Interno("motivo de cierre vacío"))?;
        self.enviar(&RegistroInterno::Cierre { codigo, motivo })
    }

    /// Descifra y lee el siguiente registro del otro sentido. Más de
    /// [`MAX_REGISTROS_POR_SENTIDO`] registros, o uno en el hueco del tope que no sea un `CIERRE`,
    /// es formato: el otro extremo tenía que haber cerrado.
    ///
    /// # Errors
    /// [`ErrorRele::Formato`] si no descifra (y entonces el canal queda roto) o no tiene la forma;
    /// [`ErrorRele::DemasiadoGrande`] si el registro pasa de su tope.
    pub(super) fn recibir(&mut self, datos: &DatosRele) -> Result<RegistroInterno, ErrorRele> {
        if self.recibidos >= MAX_REGISTROS_POR_SENTIDO {
            return Err(ErrorRele::Formato("más registros que el tope por sentido"));
        }
        let claro = self.canal.descifrar(datos.bytes()).map_err(|_| {
            ErrorRele::Formato("registro que no descifra (perdido, repetido o fuera de orden)")
        })?;
        self.recibidos += 1;
        let registro = RegistroInterno::decodificar(&claro).map_err(error_de_registro)?;
        if self.recibidos == MAX_REGISTROS_POR_SENTIDO
            && !matches!(registro, RegistroInterno::Cierre { .. })
        {
            return Err(ErrorRele::Formato("el registro del tope no es un cierre"));
        }
        Ok(registro)
    }

    /// Para las pruebas del tope: cuántos registros ha enviado.
    #[cfg(test)]
    pub(super) fn enviados(&self) -> usize {
        self.enviados
    }
}

/// Respondedor: el documento de entrega de `sparks`, troceado y cifrado en `salida`, en orden y
/// el último con fin. Lo cifrado antes de un fallo queda en `salida` (hay que enviarlo antes del
/// cierre: el canal ya gastó esos nonces y el cierre no descifraría sin ellos).
///
/// # Errors
/// [`ErrorRele::DemasiadoGrande`] si el documento no cabe; los de [`Transporte::enviar`].
pub(super) fn servir(
    transporte: &mut Transporte,
    sparks: &[SparkCompartido],
    salida: &mut Vec<DatosRele>,
) -> Result<(), ErrorRele> {
    let documento = escribir_documento(sparks).map_err(error_de_documento)?;
    for trozo in trocear(&documento).map_err(error_de_registro)? {
        salida.push(transporte.enviar(&trozo)?);
    }
    Ok(())
}

/// Iniciador: el canal y lo reensamblado de la entrega.
pub(super) struct Recepcion {
    pub(super) transporte: Transporte,
    /// `node_id` y dueño VERIFICADOS del carnet del respondedor.
    nodo: String,
    dueno: String,
    reensamblado: Reensamblado,
}

/// Qué pasó con un registro recibido por el iniciador.
pub(super) enum PasoDeLaRecepcion {
    /// Falta documento.
    Sigue,
    /// Documento completo y válido; `acuse` es el registro `ACUSE` ya cifrado.
    Completa {
        documento: DocumentoRecibido,
        acuse: DatosRele,
        nodo: String,
        dueno: String,
    },
    /// El respondedor cerró antes de completar.
    CierreDelPar(CodigoDeCierreRele),
}

impl Recepcion {
    pub(super) fn nueva(transporte: Transporte, nodo: String, dueno: String) -> Recepcion {
        Recepcion {
            transporte,
            nodo,
            dueno,
            reensamblado: Reensamblado::nuevo(),
        }
    }

    /// Un registro del respondedor. Nada se entrega hasta el trozo con fin y un documento válido
    /// de como mucho `MAX_DOCUMENTO` bytes (3.4).
    ///
    /// # Errors
    /// Los de [`Transporte::recibir`]; formato si llega un `ACUSE` o el documento no es válido;
    /// demasiado grande si el documento se pasa.
    pub(super) fn recibir(&mut self, datos: &DatosRele) -> Result<PasoDeLaRecepcion, ErrorRele> {
        match self.transporte.recibir(datos)? {
            RegistroInterno::Trozo { fin, bytes } => {
                match self
                    .reensamblado
                    .anadir(fin, &bytes)
                    .map_err(error_de_registro)?
                {
                    None => Ok(PasoDeLaRecepcion::Sigue),
                    Some(completo) => {
                        let documento = leer_documento(&completo).map_err(error_de_documento)?;
                        let acuse = self.transporte.enviar(&RegistroInterno::Acuse {
                            sparks_validos: documento.validos,
                        })?;
                        Ok(PasoDeLaRecepcion::Completa {
                            documento,
                            acuse,
                            nodo: std::mem::take(&mut self.nodo),
                            dueno: std::mem::take(&mut self.dueno),
                        })
                    }
                }
            }
            RegistroInterno::Acuse { .. } => {
                Err(ErrorRele::Formato("acuse recibido por el iniciador"))
            }
            RegistroInterno::Cierre { codigo, .. } => Ok(PasoDeLaRecepcion::CierreDelPar(codigo)),
        }
    }
}

/// Qué pasó con un registro recibido por el respondedor que espera el acuse.
pub(super) enum PasoDelAcuse {
    /// El iniciador acusó: Sparks válidos según él.
    Acuse(u32),
    /// El iniciador cerró sin acusar.
    CierreDelPar(CodigoDeCierreRele),
}

/// Respondedor: el registro que llega tras la entrega ha de ser el `ACUSE` o un `CIERRE`.
///
/// # Errors
/// Los de [`Transporte::recibir`]; formato si llega un `TROZO`.
pub(super) fn recibir_acuse(
    transporte: &mut Transporte,
    datos: &DatosRele,
) -> Result<PasoDelAcuse, ErrorRele> {
    match transporte.recibir(datos)? {
        RegistroInterno::Acuse { sparks_validos } => Ok(PasoDelAcuse::Acuse(sparks_validos)),
        RegistroInterno::Cierre { codigo, .. } => Ok(PasoDelAcuse::CierreDelPar(codigo)),
        RegistroInterno::Trozo { .. } => {
            Err(ErrorRele::Formato("trozo recibido por el respondedor"))
        }
    }
}
