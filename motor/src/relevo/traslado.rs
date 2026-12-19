//! Copiar UN fichero de la instalación de Node a la de Rust sin tocar el origen y sin que el
//! destino aparezca nunca a medias o distinto del origen.
//!
//! Dos clases, porque el riesgo es distinto:
//! - [`Clase::Modelo`]: GGUF de cientos de MB. Se comprueba la cabecera, se copia a un temporal
//!   propio, se compara la huella SHA-256 del origen con la de la copia y solo entonces se renombra.
//!   Una huella que no cuadra descarta la copia: el modelo se descargará por el cauce normal
//!   (`engram preparar`). El temporal NO usa el sufijo `.parcial` de la descarga a propósito:
//!   `preparar` reanudaría por red un `.parcial` suponiendo que es un prefijo del fichero oficial,
//!   y un fichero de Node con bytes malos no lo es.
//! - [`Clase::Reservado`]: ficheros pequeños del usuario (identidad de la Colmena, anclajes). Se
//!   escriben con permisos privados por la escritura atómica del proyecto y se relee el resultado.
//!
//! Nunca se sobrescribe un destino que ya existe y difiere del origen: pudo escribirlo Rust
//! después del primer relevo y es más nuevo; se deja como está y se dice.
//!
//! Las operaciones sobre el fichero recién escrito (copiar, sincronizar, leer la huella, renombrar,
//! releer) se reintentan con tope ante un rechazo transitorio ([`crate::reintento`], el mismo dueño
//! que usa el actualizador): un antivirus que lo tiene abierto lo rechaza un instante.
//!
//! Puerta pública: [`trasladar`], [`prever`] (la misma decisión sin escribir, para el plan),
//! [`Clase`], [`Resultado`], [`Previsto`], [`Motivo`].

use super::error::ErrorRelevo;
use crate::cifra::Huella;
use crate::escritura_atomica;
use crate::lectura_acotada::leer_acotado;
use crate::reintento::con_reintento;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Magia de un GGUF.
const MAGIA_GGUF: &[u8; 4] = b"GGUF";

/// Tope de un fichero reservado: son JSON de decenas de bytes; un fichero mayor no es lo esperado
/// y lo leído de disco es entrada no fiable.
const TOPE_RESERVADO: u64 = 1024 * 1024;

/// Qué se traslada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    /// Un GGUF.
    Modelo,
    /// Un fichero pequeño y privado del usuario.
    Reservado,
}

/// Por qué no se copió algo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Motivo {
    /// El origen no existe o no es un fichero.
    OrigenAusente,
    /// El origen no es lo que dice ser (un modelo sin cabecera GGUF, un reservado enorme).
    OrigenNoValido,
    /// La copia no tiene la huella del origen: se descartó.
    HuellaDistinta,
    /// El destino ya existe y es distinto del origen: no se pisa.
    DestinoDistinto,
}

impl Motivo {
    /// Frase para el usuario.
    pub fn texto(&self) -> &'static str {
        match self {
            Self::OrigenAusente => "no existe en la instalación de Node",
            Self::OrigenNoValido => "el origen no tiene el formato esperado",
            Self::HuellaDistinta => {
                "la copia no tuvo la misma huella SHA-256 que el origen y se descartó"
            }
            Self::DestinoDistinto => "ya hay uno distinto en el destino y no se pisa",
        }
    }
}

/// Qué pasó con un fichero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    /// Copiado y verificado.
    Copiado {
        /// Tamaño en bytes.
        bytes: u64,
        /// Huella SHA-256 (la del origen y la de la copia, que coinciden).
        huella: Huella,
    },
    /// El destino ya tenía exactamente el contenido del origen (o es el mismo fichero): no se tocó.
    YaEstaba,
    /// No se copió; el destino queda como estaba.
    Descartado(Motivo),
}

/// Lo que [`trasladar`] hará con un fichero, decidido sin escribir nada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Previsto {
    /// Hay que copiarlo: el origen es válido y el destino no existe.
    Copiar,
    /// El destino ya tiene el contenido del origen (o es el mismo fichero): no se copia.
    YaEsta,
    /// No se copiará, por este motivo.
    Descartar(Motivo),
}

/// Decide qué hará [`trasladar`] con `origen` y `destino`, solo leyendo.
///
/// Es el ÚNICO dueño de la regla «¿hay que copiarlo?»: el plan del relevo lo anuncia con ella y
/// [`trasladar`] la aplica, así que lo anunciado y lo hecho no pueden separarse (antes el plan
/// decía «Copiar el modelo…» aunque el traslado fuese a dejarlo como estaba).
///
/// # Errors
/// [`ErrorRelevo::Io`] si no se puede leer un fichero que hay que comparar.
pub fn prever(origen: &Path, destino: &Path, clase: Clase) -> Result<Previsto, ErrorRelevo> {
    if !origen.is_file() {
        return Ok(Previsto::Descartar(Motivo::OrigenAusente));
    }
    // Modelo compartido por ruta del `.env` fuera de la instalación: origen y destino son el mismo
    // fichero y copiarlo sobre sí mismo lo truncaría.
    if let (Ok(a), Ok(b)) = (origen.canonicalize(), destino.canonicalize()) {
        if a == b {
            return Ok(Previsto::YaEsta);
        }
    }
    match clase {
        Clase::Modelo => prever_modelo(origen, destino),
        Clase::Reservado => prever_reservado(origen, destino),
    }
}

/// Traslada `origen` a `destino`.
///
/// # Errors
/// [`ErrorRelevo::Io`] si falla una operación de disco (el temporal se borra y el destino no
/// cambia). Que el origen falte o no sea válido NO es un error: es un [`Resultado::Descartado`].
pub fn trasladar(origen: &Path, destino: &Path, clase: Clase) -> Result<Resultado, ErrorRelevo> {
    trasladar_con(origen, destino, clase, &|de, a| std::fs::copy(de, a))
}

/// Copia de bytes de un fichero (como `std::fs::copy`); es la costura por la que las pruebas
/// inyectan una copia corrupta sin necesitar un disco que falle.
type Copia<'a> = &'a dyn Fn(&Path, &Path) -> std::io::Result<u64>;

fn trasladar_con(
    origen: &Path,
    destino: &Path,
    clase: Clase,
    copia: Copia<'_>,
) -> Result<Resultado, ErrorRelevo> {
    match prever(origen, destino, clase)? {
        Previsto::YaEsta => Ok(Resultado::YaEstaba),
        Previsto::Descartar(motivo) => Ok(Resultado::Descartado(motivo)),
        Previsto::Copiar => match clase {
            Clase::Modelo => copiar_modelo(origen, destino, copia),
            Clase::Reservado => copiar_reservado(origen, destino),
        },
    }
}

/// Cierto si los cuatro primeros bytes de `ruta` son la magia de un GGUF.
fn es_gguf(ruta: &Path) -> bool {
    let mut cabecera = [0u8; 4];
    std::fs::File::open(ruta)
        .and_then(|mut f| f.read_exact(&mut cabecera))
        .is_ok()
        && &cabecera == MAGIA_GGUF
}

/// Temporal propio junto al destino (mismo volumen: el renombrado final solo es atómico dentro de
/// uno).
fn temporal(destino: &Path) -> PathBuf {
    let mut nombre = destino.as_os_str().to_owned();
    nombre.push(".relevo-tmp");
    PathBuf::from(nombre)
}

fn huella_de(ruta: &Path) -> Result<Huella, ErrorRelevo> {
    con_reintento(|| Huella::de_fichero(ruta))
        .map_err(|e| ErrorRelevo::io("no se pudo leer", ruta, &e))
}

fn prever_modelo(origen: &Path, destino: &Path) -> Result<Previsto, ErrorRelevo> {
    if !es_gguf(origen) {
        return Ok(Previsto::Descartar(Motivo::OrigenNoValido));
    }
    // La huella del origen solo se calcula aquí si hay algo con lo que compararla: sin destino, la
    // copia la calcula una sola vez (un GGUF son cientos de MB).
    if !destino.is_file() {
        return Ok(Previsto::Copiar);
    }
    Ok(if huella_de(destino)? == huella_de(origen)? {
        Previsto::YaEsta
    } else {
        Previsto::Descartar(Motivo::DestinoDistinto)
    })
}

fn copiar_modelo(
    origen: &Path,
    destino: &Path,
    copia: Copia<'_>,
) -> Result<Resultado, ErrorRelevo> {
    let del_origen = huella_de(origen)?;
    if let Some(carpeta) = destino.parent() {
        std::fs::create_dir_all(carpeta)
            .map_err(|e| ErrorRelevo::io("no se pudo crear", carpeta, &e))?;
    }
    let tmp = temporal(destino);
    // Un temporal de un relevo cortado no se reaprovecha: se rehace entero.
    let _ = std::fs::remove_file(&tmp);
    // Copia, sincronización, huella y renombrado reintentan ante un «acceso denegado» transitorio
    // ([`crate::reintento`]): un antivirus que tiene abierto el temporal recién escrito lo rechaza un
    // instante, y sin reintento ese choque tiraba el traslado de un modelo ya copiado.
    let copiado = con_reintento(|| {
        let bytes = copia(origen, &tmp)?;
        escritura_atomica::sincronizar_fichero(&tmp)?;
        Ok(bytes)
    })
    .map_err(|e| ErrorRelevo::io("no se pudo copiar a", &tmp, &e));
    let bytes = match copiado {
        Ok(b) => b,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    };
    // La huella se compara contra la que tenía el origen ANTES de copiar: si el origen cambió a
    // mitad (o la copia se corrompió) no coinciden y la copia no entra.
    let de_la_copia = huella_de(&tmp);
    if de_la_copia.as_ref().ok() != Some(&del_origen) {
        let _ = std::fs::remove_file(&tmp);
        return de_la_copia.map(|_| Resultado::Descartado(Motivo::HuellaDistinta));
    }
    if let Err(e) = con_reintento(|| escritura_atomica::renombrar_duradero(&tmp, destino)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(ErrorRelevo::io("no se pudo colocar", destino, &e));
    }
    Ok(Resultado::Copiado {
        bytes,
        huella: del_origen,
    })
}

/// Único dueño de «leer el origen de un reservado»: `None` si supera el tope (no es lo esperado y
/// no se carga entero), `Some` con su contenido si no. Lo comparten la previsión y la copia para que
/// lo anunciado y lo hecho no puedan discrepar en qué origen vale.
fn leer_origen_reservado(origen: &Path) -> Result<Option<Vec<u8>>, ErrorRelevo> {
    match leer_acotado(origen, TOPE_RESERVADO) {
        Ok(c) => Ok(Some(c)),
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Ok(None),
        Err(e) => Err(ErrorRelevo::io("no se pudo leer", origen, &e)),
    }
}

fn prever_reservado(origen: &Path, destino: &Path) -> Result<Previsto, ErrorRelevo> {
    let Some(contenido) = leer_origen_reservado(origen)? else {
        return Ok(Previsto::Descartar(Motivo::OrigenNoValido));
    };
    if !destino.is_file() {
        return Ok(Previsto::Copiar);
    }
    // Un destino por encima del tope no puede ser igual al origen (que cabe): es distinto, y no se
    // carga entero para decirlo.
    Ok(match leer_acotado(destino, TOPE_RESERVADO) {
        Ok(actual) if actual == contenido => Previsto::YaEsta,
        Ok(_) => Previsto::Descartar(Motivo::DestinoDistinto),
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => {
            Previsto::Descartar(Motivo::DestinoDistinto)
        }
        Err(e) => return Err(ErrorRelevo::io("no se pudo leer", destino, &e)),
    })
}

fn copiar_reservado(origen: &Path, destino: &Path) -> Result<Resultado, ErrorRelevo> {
    let Some(contenido) = leer_origen_reservado(origen)? else {
        return Ok(Resultado::Descartado(Motivo::OrigenNoValido));
    };
    if let Some(carpeta) = destino.parent() {
        std::fs::create_dir_all(carpeta)
            .map_err(|e| ErrorRelevo::io("no se pudo crear", carpeta, &e))?;
    }
    con_reintento(|| escritura_atomica::escribir_privado(destino, &contenido))
        .map_err(|e| ErrorRelevo::io("no se pudo escribir", destino, &e))?;
    // Relectura: lo escrito es lo leído.
    let escrito = match con_reintento(|| leer_acotado(destino, TOPE_RESERVADO)) {
        Ok(b) => Some(b),
        // Lo escrito por encima del tope no es lo leído: misma salida que una huella distinta.
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => None,
        Err(e) => return Err(ErrorRelevo::io("no se pudo leer", destino, &e)),
    };
    if escrito.as_deref() != Some(contenido.as_slice()) {
        let _ = std::fs::remove_file(destino);
        return Ok(Resultado::Descartado(Motivo::HuellaDistinta));
    }
    Ok(Resultado::Copiado {
        bytes: u64::try_from(contenido.len()).unwrap_or(u64::MAX),
        huella: Huella::de_contenido(&contenido),
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    fn gguf(ruta: &Path, relleno: u8) {
        let mut b = MAGIA_GGUF.to_vec();
        b.extend(std::iter::repeat_n(relleno, 10_000));
        std::fs::write(ruta, b).unwrap();
    }

    #[test]
    fn un_modelo_se_copia_con_su_huella_y_el_origen_no_cambia() {
        let c = Carpeta::nueva();
        let (o, d) = (c.fichero("o.gguf"), c.fichero("sub").join("d.gguf"));
        gguf(&o, 7);
        let antes = std::fs::read(&o).unwrap();
        let r = trasladar(&o, &d, Clase::Modelo).unwrap();
        assert!(
            matches!(r, Resultado::Copiado { bytes: 10_004, .. }),
            "{r:?}"
        );
        assert_eq!(std::fs::read(&d).unwrap(), antes);
        assert_eq!(std::fs::read(&o).unwrap(), antes);
        assert!(!temporal(&d).exists());
        // Repetir: idempotente.
        assert_eq!(
            trasladar(&o, &d, Clase::Modelo).unwrap(),
            Resultado::YaEstaba
        );
    }

    #[test]
    fn una_copia_con_otra_huella_se_descarta_sin_dejar_ni_temporal_ni_destino() {
        let c = Carpeta::nueva();
        let (o, d) = (c.fichero("o.gguf"), c.fichero("d.gguf"));
        gguf(&o, 5);
        // Copia que corrompe un byte: la huella del origen ya no casa con la de la copia.
        let corrupta = |de: &Path, a: &Path| {
            let mut b = std::fs::read(de)?;
            if let Some(ultimo) = b.last_mut() {
                *ultimo ^= 0xFF;
            }
            std::fs::write(a, &b)?;
            Ok(b.len() as u64)
        };
        assert_eq!(
            trasladar_con(&o, &d, Clase::Modelo, &corrupta).unwrap(),
            Resultado::Descartado(Motivo::HuellaDistinta)
        );
        assert!(!d.exists() && !temporal(&d).exists());
        // Un fallo de la copia es un error de disco y tampoco deja nada.
        let falla = |_: &Path, a: &Path| {
            std::fs::write(a, b"a medias")?;
            Err(std::io::Error::other("disco lleno"))
        };
        assert!(matches!(
            trasladar_con(&o, &d, Clase::Modelo, &falla),
            Err(ErrorRelevo::Io { .. })
        ));
        assert!(!d.exists() && !temporal(&d).exists());
    }

    /// Un antivirus que tiene abierto el fichero recién copiado lo hace fallar un instante con
    /// «acceso denegado»: la copia se reintenta (con tope) y el traslado sigue. Un error definitivo
    /// no se reintenta, y un rechazo que no cede acaba en el error de siempre, sin dejar nada.
    #[test]
    fn una_copia_rechazada_un_instante_por_el_antivirus_se_reintenta_con_tope() {
        use std::cell::Cell;
        let c = Carpeta::nueva();
        let (o, d) = (c.fichero("o.gguf"), c.fichero("d.gguf"));
        gguf(&o, 9);
        let intentos = Cell::new(0u32);
        let retenido_dos_veces = |de: &Path, a: &Path| {
            intentos.set(intentos.get() + 1);
            if intentos.get() <= 2 {
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            std::fs::copy(de, a)
        };
        assert!(matches!(
            trasladar_con(&o, &d, Clase::Modelo, &retenido_dos_veces).unwrap(),
            Resultado::Copiado { .. }
        ));
        assert_eq!(intentos.get(), 3);
        assert_eq!(std::fs::read(&d).unwrap(), std::fs::read(&o).unwrap());
        assert!(!temporal(&d).exists());

        // Un rechazo que no cede se rinde tras el tope y no deja ni destino ni temporal.
        std::fs::remove_file(&d).unwrap();
        intentos.set(0);
        let siempre = |_: &Path, _: &Path| {
            intentos.set(intentos.get() + 1);
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        };
        assert!(matches!(
            trasladar_con(&o, &d, Clase::Modelo, &siempre),
            Err(ErrorRelevo::Io { .. })
        ));
        assert!(
            intentos.get() > 1 && intentos.get() <= 8,
            "{}",
            intentos.get()
        );
        assert!(!d.exists() && !temporal(&d).exists());
        // Un error definitivo (disco lleno, no encontrado…) se intenta una sola vez.
        intentos.set(0);
        let definitivo = |_: &Path, _: &Path| {
            intentos.set(intentos.get() + 1);
            Err(std::io::Error::other("disco lleno"))
        };
        assert!(trasladar_con(&o, &d, Clase::Modelo, &definitivo).is_err());
        assert_eq!(intentos.get(), 1);
    }

    #[test]
    fn un_destino_distinto_no_se_pisa_y_un_origen_sin_cabecera_o_ausente_se_descarta() {
        let c = Carpeta::nueva();
        let (o, d) = (c.fichero("o.gguf"), c.fichero("d.gguf"));
        gguf(&o, 1);
        std::fs::write(&d, b"otro contenido mas nuevo").unwrap();
        assert_eq!(
            trasladar(&o, &d, Clase::Modelo).unwrap(),
            Resultado::Descartado(Motivo::DestinoDistinto)
        );
        assert_eq!(std::fs::read(&d).unwrap(), b"otro contenido mas nuevo");

        let falso = c.fichero("falso.gguf");
        std::fs::write(&falso, b"no soy un modelo").unwrap();
        let nuevo = c.fichero("nuevo.gguf");
        assert_eq!(
            trasladar(&falso, &nuevo, Clase::Modelo).unwrap(),
            Resultado::Descartado(Motivo::OrigenNoValido)
        );
        assert!(!nuevo.exists());
        assert_eq!(
            trasladar(&c.fichero("no-esta"), &nuevo, Clase::Modelo).unwrap(),
            Resultado::Descartado(Motivo::OrigenAusente)
        );
    }

    #[test]
    fn prever_coincide_con_lo_que_trasladar_hace_y_no_escribe() {
        let c = Carpeta::nueva();
        let (o, d) = (c.fichero("o.gguf"), c.fichero("d.gguf"));
        gguf(&o, 2);
        assert_eq!(prever(&o, &d, Clase::Modelo).unwrap(), Previsto::Copiar);
        assert!(!d.exists());
        trasladar(&o, &d, Clase::Modelo).unwrap();
        assert_eq!(prever(&o, &d, Clase::Modelo).unwrap(), Previsto::YaEsta);
        std::fs::write(&d, b"otro").unwrap();
        assert_eq!(
            prever(&o, &d, Clase::Modelo).unwrap(),
            Previsto::Descartar(Motivo::DestinoDistinto)
        );
    }

    #[test]
    fn el_mismo_fichero_como_origen_y_destino_no_se_trunca() {
        let c = Carpeta::nueva();
        let o = c.fichero("o.gguf");
        gguf(&o, 3);
        let antes = std::fs::read(&o).unwrap();
        assert_eq!(
            trasladar(&o, &o, Clase::Modelo).unwrap(),
            Resultado::YaEstaba
        );
        assert_eq!(std::fs::read(&o).unwrap(), antes);
    }

    #[test]
    fn un_temporal_de_un_relevo_cortado_se_rehace() {
        let c = Carpeta::nueva();
        let (o, d) = (c.fichero("o.gguf"), c.fichero("d.gguf"));
        gguf(&o, 9);
        std::fs::write(temporal(&d), b"a medias").unwrap();
        assert!(matches!(
            trasladar(&o, &d, Clase::Modelo).unwrap(),
            Resultado::Copiado { .. }
        ));
        assert_eq!(std::fs::read(&d).unwrap(), std::fs::read(&o).unwrap());
        assert!(!temporal(&d).exists());
    }

    #[test]
    fn un_reservado_se_copia_no_se_pisa_y_un_enorme_se_descarta() {
        let c = Carpeta::nueva();
        let (o, d) = (c.fichero("id.json"), c.fichero("data").join("id.json"));
        std::fs::write(&o, b"{\"id\":1}").unwrap();
        assert!(matches!(
            trasladar(&o, &d, Clase::Reservado).unwrap(),
            Resultado::Copiado { bytes: 8, .. }
        ));
        assert_eq!(std::fs::read(&d).unwrap(), b"{\"id\":1}");
        assert_eq!(
            trasladar(&o, &d, Clase::Reservado).unwrap(),
            Resultado::YaEstaba
        );
        std::fs::write(&o, b"{\"id\":2}").unwrap();
        assert_eq!(
            trasladar(&o, &d, Clase::Reservado).unwrap(),
            Resultado::Descartado(Motivo::DestinoDistinto)
        );
        let grande = c.fichero("grande.json");
        std::fs::write(&grande, vec![b'x'; 1024 * 1024 + 1]).unwrap();
        assert_eq!(
            trasladar(&grande, &c.fichero("g2.json"), Clase::Reservado).unwrap(),
            Resultado::Descartado(Motivo::OrigenNoValido)
        );
    }
}
