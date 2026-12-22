//! Lo que un hook le cuenta al demonio sobre los pendientes: que se ha guardado un commit y qué se ha
//! hecho en el turno que acaba. Lo escribe el proceso del hook y lo lee el demonio, que pueden ser de
//! versiones distintas mientras se actualiza: los nombres viven solo aquí y todo lo que llega se
//! valida y se acota.
//!
//! Puerta pública: [`CommitGuardado`], [`TurnoAcabado`], [`EVENTO_TRAS_COMMIT`],
//! [`EVENTO_CIERRE_TURNO`], [`CAMPO_SIN_PERSONA`], [`ids_nombrados`] y [`TEXTO_COMPARABLE`].

use crate::almacen::IdMemoria;
use crate::compat_js::{cortar_utf16, longitud_utf16};
use crate::json::{objeto, Valor};

/// Evento del demonio tras guardar un commit.
pub const EVENTO_TRAS_COMMIT: &str = "tras-commit";
/// Evento del demonio al acabar un turno.
pub const EVENTO_CIERRE_TURNO: &str = "cierre-turno";
/// Campo con el que un cliente avisa de que en la conversación no hay nadie a quien decirle nada.
pub const CAMPO_SIN_PERSONA: &str = "engram_sin_persona";

/// Lo que se compara por parecido, en unidades UTF-16: más no aporta y tarda en embeberse.
pub const TEXTO_COMPARABLE: usize = 1_500;
/// Commits e identificadores que se admiten de un turno: de sobra para uno real.
const MAX_ELEMENTOS: usize = 200;

/// Un commit recién guardado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitGuardado {
    /// Su mensaje, recortado a [`TEXTO_COMPARABLE`].
    pub mensaje: String,
    /// Lo guardó un subagente.
    pub en_subagente: bool,
}

/// Lo que se hizo en un turno.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnoAcabado {
    /// Los `#id` que nombra la prosa del asistente en TODO el turno.
    pub nombrados: Vec<IdMemoria>,
    /// El final de esa prosa.
    pub final_de_la_prosa: String,
    /// Mensajes de los commits del turno.
    pub commits: Vec<String>,
    /// Usó alguna herramienta que no es de solo lectura.
    pub hizo_algo: bool,
    /// Pendientes que ya cambió o cerró él mismo.
    pub tocados: Vec<IdMemoria>,
    /// Cuándo empezó (ms epoch), si se sabe.
    pub empezo: Option<i64>,
}

impl CommitGuardado {
    /// Los campos que viajan.
    pub fn campos(&self) -> [(&'static str, Valor); 2] {
        [
            ("mensaje", Valor::Texto(comienzo(&self.mensaje).to_string())),
            ("en_subagente", Valor::Booleano(self.en_subagente)),
        ]
    }

    /// Lo que llega en `payload`. `None` sin mensaje: no hay nada que comparar.
    pub fn leer(payload: &Valor) -> Option<Self> {
        let mensaje = comienzo(payload.campo("mensaje")?.como_texto()?.trim());
        (!mensaje.is_empty()).then(|| CommitGuardado {
            mensaje: mensaje.to_string(),
            en_subagente: verdadero(payload, "en_subagente"),
        })
    }
}

impl TurnoAcabado {
    /// Los campos que viajan.
    pub fn campos(&self) -> [(&'static str, Valor); 6] {
        [
            ("nombrados", de_ids(&self.nombrados)),
            (
                "final_de_la_prosa",
                Valor::Texto(final_de(&self.final_de_la_prosa).to_string()),
            ),
            (
                "commits",
                Valor::Lista(
                    self.commits
                        .iter()
                        .take(MAX_ELEMENTOS)
                        .map(|c| Valor::Texto(comienzo(c).to_string()))
                        .collect(),
                ),
            ),
            ("hizo_algo", Valor::Booleano(self.hizo_algo)),
            ("tocados", de_ids(&self.tocados)),
            (
                "empezo",
                self.empezo
                    .map_or(Valor::Nulo, |ms| Valor::Numero(ms as f64)),
            ),
        ]
    }

    /// Lo que llega en `payload`; un campo ausente o de otro tipo queda vacío.
    pub fn leer(payload: &Valor) -> Self {
        let texto = |campo: &str| {
            payload
                .campo(campo)
                .and_then(Valor::como_texto)
                .unwrap_or_default()
        };
        TurnoAcabado {
            nombrados: a_ids(payload.campo("nombrados")),
            final_de_la_prosa: final_de(texto("final_de_la_prosa")).to_string(),
            commits: payload
                .campo("commits")
                .and_then(Valor::como_lista)
                .unwrap_or_default()
                .iter()
                .take(MAX_ELEMENTOS)
                .filter_map(Valor::como_texto)
                .map(|c| comienzo(c).to_string())
                .collect(),
            hizo_algo: verdadero(payload, "hizo_algo"),
            tocados: a_ids(payload.campo("tocados")),
            empezo: payload
                .campo("empezo")
                .and_then(Valor::como_numero)
                .filter(|n| crate::compat_js::es_entero_js(*n) && n.abs() < 1e16)
                .map(|n| n as i64),
        }
    }
}

fn verdadero(payload: &Valor, campo: &str) -> bool {
    payload.campo(campo) == Some(&Valor::Booleano(true))
}

fn de_ids(ids: &[IdMemoria]) -> Valor {
    Valor::Lista(
        ids.iter()
            .take(MAX_ELEMENTOS)
            .map(|id| Valor::Numero(id.valor() as f64))
            .collect(),
    )
}

fn a_ids(lista: Option<&Valor>) -> Vec<IdMemoria> {
    lista
        .and_then(Valor::como_lista)
        .unwrap_or_default()
        .iter()
        .take(MAX_ELEMENTOS)
        .filter_map(Valor::como_numero)
        .filter_map(|n| IdMemoria::desde_js(n).ok())
        .collect()
}

/// El principio de un texto, hasta lo que se compara.
pub(crate) fn comienzo(texto: &str) -> &str {
    cortar_utf16(texto, 0, TEXTO_COMPARABLE)
}

/// El final de un texto, hasta lo que se compara.
fn final_de(texto: &str) -> &str {
    let largo = longitud_utf16(texto);
    cortar_utf16(texto, largo.saturating_sub(TEXTO_COMPARABLE), largo)
}

/// Los `#id` que nombra un texto, sin repetir y en su orden.
pub fn ids_nombrados(texto: &str) -> Vec<IdMemoria> {
    let mut ids = Vec::new();
    for trozo in texto.split('#').skip(1) {
        let cifras = trozo.len() - trozo.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let sigue = trozo[cifras..].chars().next();
        // `#3b82f6` es un color, no un pendiente.
        if sigue.is_some_and(char::is_alphanumeric) {
            continue;
        }
        let id = trozo[..cifras]
            .parse()
            .ok()
            .and_then(|n| IdMemoria::nuevo(n).ok());
        if let Some(id) = id.filter(|id| !ids.contains(id)) {
            ids.push(id);
        }
    }
    ids
}

/// El `payload` de un aviso: quién lo manda (sesión y carpeta) y sus campos.
pub fn payload<const N: usize>(
    sesion: Option<&Valor>,
    carpeta: Option<&str>,
    campos: [(&'static str, Valor); N],
) -> Valor {
    let Valor::Objeto(mut o) = objeto(campos) else {
        return Valor::Nulo;
    };
    if let Some(s) = sesion {
        o.insertar("session_id", s.clone());
    }
    if let Some(c) = carpeta {
        o.insertar("cwd", Valor::Texto(c.to_string()));
    }
    Valor::Objeto(o)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::id::idm;
    use crate::json::{escribir, leer};

    #[test]
    fn los_nombres_de_los_campos_son_estos() {
        let commit = CommitGuardado {
            mensaje: "Arregla el pie".into(),
            en_subagente: true,
        };
        let sesion = Valor::Texto("s1".into());
        let enviado = payload(Some(&sesion), Some("C:\\web"), commit.campos());
        assert_eq!(
            escribir(&enviado).unwrap(),
            r#"{"mensaje":"Arregla el pie","en_subagente":true,"session_id":"s1","cwd":"C:\\web"}"#
        );
        assert_eq!(CommitGuardado::leer(&enviado), Some(commit));

        let turno = TurnoAcabado {
            nombrados: vec![idm(3)],
            final_de_la_prosa: "Hecho #3".into(),
            commits: vec!["Uno".into()],
            hizo_algo: true,
            tocados: vec![idm(4)],
            empezo: Some(1_780_000_000_000),
        };
        let enviado = payload(None, None, turno.campos());
        assert_eq!(
            escribir(&enviado).unwrap(),
            r#"{"nombrados":[3],"final_de_la_prosa":"Hecho #3","commits":["Uno"],"hizo_algo":true,"tocados":[4],"empezo":1780000000000}"#
        );
        assert_eq!(TurnoAcabado::leer(&enviado), turno);
    }

    #[test]
    fn lo_que_no_es_del_tipo_esperado_no_cuenta() {
        let basura = leer(
            r#"{"nombrados":[0,-1,1.5,"2",7],"final_de_la_prosa":5,"commits":"x","hizo_algo":"true","empezo":1e300}"#,
        )
        .unwrap();
        let esperado = TurnoAcabado {
            nombrados: vec![idm(7)],
            ..TurnoAcabado::default()
        };
        assert_eq!(TurnoAcabado::leer(&basura), esperado);
        for malo in ["{}", r#"{"mensaje":"  "}"#, r#"{"mensaje":3}"#] {
            assert_eq!(CommitGuardado::leer(&leer(malo).unwrap()), None, "{malo}");
        }
    }

    #[test]
    fn se_compara_el_principio_del_commit_y_el_final_de_la_prosa() {
        let largo = format!("A{}Z", "·".repeat(TEXTO_COMPARABLE));
        assert!(comienzo(&largo).starts_with('A') && !comienzo(&largo).ends_with('Z'));
        assert!(final_de(&largo).ends_with('Z') && !final_de(&largo).starts_with('A'));
        assert_eq!(final_de("corto"), "corto");
    }

    #[test]
    fn se_reconocen_los_ids_y_no_los_colores() {
        let texto = "Cierro #12, #7 y #12. Color #3b82f6, #0, título # 5 y (#99)";
        assert_eq!(ids_nombrados(texto), [idm(12), idm(7), idm(99)]);
    }
}
