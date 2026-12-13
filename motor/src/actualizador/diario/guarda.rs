//! La regla «¿se puede abrir la base ahora?» con un solo dueño: el diario del actualizador, que es
//! quien sabe en qué punto de una sustitución está la instalación.
//!
//! Por qué existe: entre «colocando» y «volviendo» el ejecutable, la base o ambos pueden estar
//! mezclados (un binario nuevo sobre una base sin migrar, o a medio restaurar). Un demonio que
//! abriera entonces escribiría sobre una base que `engram actualizar --recuperar` está a punto de
//! sustituir o de reanudar. Quien arranca el demonio la consulta ANTES de abrir el almacén y la
//! salud (`verificar`, `health`, `doctor`) la consulta para decirlo con las mismas palabras:
//! ninguno repite el `match` de las fases.
//!
//! Tabla ([`Apertura::de_fase`], `match` exhaustivo: una fase nueva no compila sin decidirla):
//! - `reposo` y diario ausente: se abre.
//! - `preparando`: se abre. `bin/` y la base no se han tocado (el nuevo se descarga aparte y la
//!   copia previa se hace con el demonio parado); negarse bloquearía los hooks durante toda la
//!   descarga y una pasada cortada dejaría la instalación sin demonio hasta recuperar.
//! - `colocado`: se abre. El nuevo ya está en su sitio y la base migrada; la prueba que lanza el
//!   propio flujo necesita arrancar el demonio del nuevo y una pasada cortada en este punto es
//!   consistente (nuevo + base migrada), no una mezcla.
//! - `colocando`, `restaurando`, `volviendo`: se niega. Son las fases en las que `bin/` o la
//!   base pueden estar a medias.
//! - diario ilegible: se niega. «No sé» no autoriza a escribir sobre la base (regla de la
//!   recuperación); `--recuperar` lo aparta sin borrarlo (si `bin/engram` arranca) o da el paso
//!   manual exacto.
//!
//! Puerta pública: [`Apertura`], [`Motivo`], [`Consulta`].

use super::{ruta_en, Diario, Fase, Lectura};
use std::path::Path;

/// Orden que arregla una instalación a medias. Un solo texto para todos los avisos.
const ORDEN_DE_RECUPERACION: &str = "engram actualizar --recuperar";

/// Por qué no se abre la base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Motivo {
    /// Una sustitución quedó a medias en esta fase (su nombre en el diario).
    ASuMedias(&'static str),
    /// El diario existe y no se entiende (el texto del error de lectura).
    DiarioIlegible(String),
}

/// Veredicto de «¿se puede abrir la base ahora?».
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Apertura {
    /// Se puede abrir.
    Permitida,
    /// No se debe abrir; el motivo dice por qué.
    Negada(Motivo),
}

impl Apertura {
    /// El veredicto que corresponde a una fase del diario (pura; ver la tabla del módulo).
    pub fn de_fase(fase: &Fase) -> Apertura {
        match fase {
            Fase::Reposo | Fase::Preparando(_) | Fase::Colocado(_) => Apertura::Permitida,
            Fase::Colocando(_) | Fase::Restaurando(_) | Fase::Volviendo(_) => {
                Apertura::Negada(Motivo::ASuMedias(fase.nombre()))
            }
        }
    }

    /// El veredicto de lo leído del disco (pura): ausente es reposo; ilegible, negada.
    pub fn de_lectura(lectura: &Lectura) -> Apertura {
        match lectura {
            Lectura::Ausente => Apertura::Permitida,
            Lectura::Valido(d) => Apertura::de_fase(d.fase()),
            Lectura::Ilegible(e) => Apertura::Negada(Motivo::DiarioIlegible(e.to_string())),
        }
    }

    /// Lee el diario de la carpeta de datos `datos` y da su veredicto. Una lectura por llamada:
    /// el diario es diminuto y el estado puede cambiar entre dos preguntas.
    pub fn en(datos: &Path) -> Apertura {
        Apertura::de_lectura(&Diario::abrir(&ruta_en(datos)))
    }

    /// El aviso de una apertura negada (`None` si se permite): una línea con el motivo y la orden
    /// que lo arregla. Único texto del veredicto, para que arranque y salud no puedan discrepar.
    pub fn aviso(&self) -> Option<String> {
        match self {
            Apertura::Permitida => None,
            Apertura::Negada(Motivo::ASuMedias(fase)) => Some(format!(
                "la última actualización quedó a medias (fase «{fase}»): ejecuta `{ORDEN_DE_RECUPERACION}`"
            )),
            Apertura::Negada(Motivo::DiarioIlegible(error)) => Some(format!(
                "hay una actualización interrumpida (el diario del actualizador no se puede leer: {error}): ejecuta `{ORDEN_DE_RECUPERACION}`, que lo aparta sin borrarlo"
            )),
        }
    }
}

/// Nombre de fase de un diario ausente (la instalación nunca ha sido tocada): el de reposo.
const FASE_AUSENTE: &str = "reposo";
/// Nombre de fase de un diario que no se entiende: no hay fase que nombrar.
const FASE_ILEGIBLE: &str = "ilegible";

/// El veredicto de apertura junto al nombre de la fase que lo explica, de UNA sola lectura del
/// diario. Existe para quien necesita decir ambas cosas (`engram actualizar --diario`): leerlas
/// por separado (`Apertura::en` y luego otra lectura para la fase) podría ver dos estados si el
/// actualizador avanza entre ambas, y el aviso no casaría con la fase. El dueño del texto de la
/// fase sigue siendo [`Fase::nombre`]; aquí solo se añaden los dos casos sin fase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consulta {
    /// Si se puede abrir la base.
    pub apertura: Apertura,
    /// La fase del diario (`reposo` si no hay diario, `ilegible` si no se entiende).
    pub fase: &'static str,
}

impl Consulta {
    /// La consulta que corresponde a lo leído del disco (pura).
    pub fn de_lectura(lectura: &Lectura) -> Consulta {
        let fase = match lectura {
            Lectura::Ausente => FASE_AUSENTE,
            Lectura::Valido(d) => d.fase().nombre(),
            Lectura::Ilegible(_) => FASE_ILEGIBLE,
        };
        Consulta {
            apertura: Apertura::de_lectura(lectura),
            fase,
        }
    }

    /// Lee el diario de la carpeta de datos `datos` (una lectura) y da la consulta.
    pub fn en(datos: &Path) -> Consulta {
        Consulta::de_lectura(&Diario::abrir(&ruta_en(datos)))
    }
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;
    use crate::actualizador::diario::{Operacion, Origen, PasoRestauracion, Restauracion};
    use crate::actualizador::version::Version;
    use crate::cifra::Huella;

    fn op() -> Operacion {
        let v = |t: &str| Version::leer(t).unwrap();
        let h = |b: u8| Huella::desde_bytes([b; 32]);
        Operacion::nueva(v("5.0.0"), h(1), v("5.1.0"), h(2)).unwrap()
    }

    /// Una fase de cada tipo con el veredicto que fija la tabla del módulo (la reutilizan las
    /// pruebas de `engram actualizar --diario`: una sola tabla de casos).
    pub(crate) fn tabla() -> Vec<(Fase, bool)> {
        let restauracion = Restauracion {
            op: op(),
            origen: Origen::Colocada,
            paso: PasoRestauracion::Apartar,
            apartado: 0,
        };
        vec![
            (Fase::Reposo, true),
            (Fase::Preparando(op()), true),
            (Fase::Colocado(op()), true),
            (Fase::Colocando(op()), false),
            (Fase::Restaurando(restauracion), false),
            (Fase::Volviendo(op()), false),
        ]
    }

    /// Lo que se leería del disco con un diario válido en la fase `fase`. El campo es privado del
    /// diario pero este módulo es su hijo: evita recorrer transiciones legales que aquí no se prueban.
    pub(crate) fn lectura_en(fase: Fase) -> Lectura {
        let mut d = Diario::vacio();
        d.fase = fase;
        Lectura::Valido(d)
    }

    #[test]
    fn tabla_exhaustiva_por_fase() {
        for (fase, abre) in tabla() {
            let veredicto = Apertura::de_fase(&fase);
            assert_eq!(
                veredicto == Apertura::Permitida,
                abre,
                "fase {}",
                fase.nombre()
            );
            // El aviso existe exactamente cuando se niega y nombra la orden y la fase.
            match (abre, veredicto.aviso()) {
                (true, None) => {}
                (false, Some(texto)) => {
                    assert!(texto.contains("engram actualizar --recuperar"), "{texto}");
                    assert!(texto.contains(fase.nombre()), "{texto}");
                }
                (abre, aviso) => panic!("fase {}: abre={abre} aviso={aviso:?}", fase.nombre()),
            }
        }
    }

    #[test]
    fn ausente_se_abre_e_ilegible_se_niega() {
        assert_eq!(Apertura::de_lectura(&Lectura::Ausente), Apertura::Permitida);
        let ilegible = Diario::leer(b"no es un diario").unwrap_err();
        let veredicto = Apertura::de_lectura(&Lectura::Ilegible(ilegible));
        assert!(matches!(
            veredicto,
            Apertura::Negada(Motivo::DiarioIlegible(_))
        ));
        let aviso = veredicto.aviso().unwrap();
        assert!(aviso.contains("engram actualizar --recuperar"), "{aviso}");
    }

    #[test]
    fn en_lee_el_diario_de_la_carpeta_de_datos() {
        let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let datos = carpeta.ruta();
        assert_eq!(Apertura::en(datos), Apertura::Permitida);
        for (fase, abre) in tabla() {
            // El campo es privado del diario, pero este módulo es su hijo: fija la fase directa
            // en lugar de recorrer las transiciones legales (que no es lo que se prueba aquí).
            let mut d = Diario::vacio();
            d.fase = fase;
            d.guardar(&ruta_en(datos)).unwrap();
            assert_eq!(
                Apertura::en(datos) == Apertura::Permitida,
                abre,
                "fase {}",
                fase.nombre()
            );
        }
        std::fs::write(ruta_en(datos), b"{ roto").unwrap();
        assert!(matches!(Apertura::en(datos), Apertura::Negada(_)));
    }

    #[test]
    fn consulta_da_la_fase_de_cada_caso_con_el_mismo_veredicto() {
        let carpeta = crate::almacen::pruebas_comunes::Carpeta::nueva();
        let datos = carpeta.ruta();
        let ausente = Consulta::en(datos);
        assert_eq!(
            (ausente.apertura, ausente.fase),
            (Apertura::Permitida, "reposo")
        );
        for (fase, abre) in tabla() {
            let nombre = fase.nombre();
            let mut d = Diario::vacio();
            d.fase = fase;
            d.guardar(&ruta_en(datos)).unwrap();
            let c = Consulta::en(datos);
            assert_eq!(c.fase, nombre);
            assert_eq!(c.apertura == Apertura::Permitida, abre, "fase {nombre}");
        }
        std::fs::write(ruta_en(datos), b"{ roto").unwrap();
        let c = Consulta::en(datos);
        assert_eq!(c.fase, "ilegible");
        assert!(matches!(
            c.apertura,
            Apertura::Negada(Motivo::DiarioIlegible(_))
        ));
    }
}
