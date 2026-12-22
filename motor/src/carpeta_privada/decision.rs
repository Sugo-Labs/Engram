//! Las reglas de la carpeta privada, sin tocar el disco: quién es de confianza, qué permisos la
//! dejan abierta y qué se hace en cada caso.

/// SYSTEM, Administradores y TrustedInstaller: ya pueden todo en el equipo, así que ser dueños de
/// la carpeta no les da nada nuevo.
#[cfg(any(windows, test))]
const DUENOS_DEL_SISTEMA: [&str; 3] = [
    "S-1-5-18",
    "S-1-5-32-544",
    "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464",
];

/// SYSTEM, Administradores, CREATOR OWNER y OWNER RIGHTS: concederles acceso no abre la carpeta.
#[cfg(any(windows, test))]
const PERMISOS_QUE_NO_ABREN: [&str; 4] = ["S-1-5-18", "S-1-5-32-544", "S-1-3-0", "S-1-3-4"];

/// Los SID de paquetes de aplicación no son otra cuenta: los lleva una aplicación del propio usuario.
#[cfg(any(windows, test))]
const PAQUETES_DE_APLICACION: &str = "S-1-15-";

/// De quién es un objeto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dueno {
    /// Del propio usuario o del sistema.
    DeConfianza,
    /// De otra cuenta que existe (su nombre o su identificador).
    OtraCuenta(String),
    /// De una cuenta que ya no existe (su identificador).
    Huerfano(String),
}

/// Quién puede entrar en un objeto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Acceso {
    /// Solo el usuario y el sistema.
    Cerrado,
    /// También otras cuentas.
    Abierto,
    /// El disco no guarda permisos: no hay nada que cerrar.
    #[cfg_attr(
        all(unix, not(test)),
        expect(dead_code, reason = "en Unix solo se sabe al intentar cerrarlo")
    )]
    SinPermisosReales,
}

/// Qué se hace con un objeto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Está bien: no se toca.
    Nada,
    /// Se quita el acceso de las demás cuentas.
    Cerrar,
    /// Se avisa de que el disco no protege nada y se sigue.
    AvisarDelDisco,
    /// Se avisa de que su dueño ya no existe y se sigue.
    AvisarDelHuerfano,
    /// Lo mismo, y además se intenta quitar el acceso de las demás cuentas.
    CerrarYAvisarDelHuerfano,
    /// No se ejecuta ni se escribe nada en ella.
    Negarse,
}

impl Decision {
    /// ¿Hay que quitar el acceso de las demás cuentas?
    pub(crate) fn cierra(self) -> bool {
        matches!(self, Decision::Cerrar | Decision::CerrarYAvisarDelHuerfano)
    }

    /// Lo que queda por hacer si la carpeta que la contiene ya no deja llegar a nadie.
    pub(crate) fn ya_cerrada(self) -> Self {
        match self {
            Decision::Cerrar => Decision::Nada,
            Decision::CerrarYAvisarDelHuerfano => Decision::AvisarDelHuerfano,
            otra => otra,
        }
    }
}

/// La decisión entera: de quién es y quién entra, qué se hace.
pub(crate) fn decidir(dueno: &Dueno, acceso: Acceso) -> Decision {
    match (acceso, dueno) {
        // En un disco sin permisos el dueño lo inventa el sistema: no dice nada de nadie.
        (Acceso::SinPermisosReales, _) => Decision::AvisarDelDisco,
        // Cerrada o no: su dueño puede volver a abrirla cuando quiera.
        (_, Dueno::OtraCuenta(_)) => Decision::Negarse,
        (Acceso::Abierto, Dueno::Huerfano(_)) => Decision::CerrarYAvisarDelHuerfano,
        (Acceso::Cerrado, Dueno::Huerfano(_)) => Decision::AvisarDelHuerfano,
        (Acceso::Abierto, Dueno::DeConfianza) => Decision::Cerrar,
        (Acceso::Cerrado, Dueno::DeConfianza) => Decision::Nada,
    }
}

/// Qué se hace con lo que hay dentro de una carpeta vigilada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DeDentro {
    /// Está bien, o no hay nada que hacer.
    Nada,
    /// Se quita el acceso de las demás cuentas.
    Cerrar,
    /// Es de otra cuenta y no se sigue: su dueño puede volver a abrirlo aunque se cierre, y le basta
    /// con la ruta (en Windows) o con un enlace duro (en Unix).
    Ajeno,
}

/// La decisión para lo de dentro. De un dueño que ya no existe no se dice nada, porque nadie puede usarlo.
pub(crate) fn decidir_dentro(dueno: &Dueno, acceso: Acceso) -> DeDentro {
    match (acceso, dueno) {
        (Acceso::SinPermisosReales, _) => DeDentro::Nada,
        (_, Dueno::OtraCuenta(_)) => DeDentro::Ajeno,
        (Acceso::Abierto, _) => DeDentro::Cerrar,
        (Acceso::Cerrado, _) => DeDentro::Nada,
    }
}

/// Windows: ¿es de confianza como dueño la cuenta `sid`, siendo `propio` la del proceso?
#[cfg(any(windows, test))]
pub(crate) fn sid_de_confianza(sid: &str, propio: &str) -> bool {
    sid == propio || DUENOS_DEL_SISTEMA.contains(&sid)
}

/// Windows: un permiso concedido a `sid`, ¿deja la carpeta como estaba, cerrada a otras cuentas?
#[cfg(any(windows, test))]
pub(crate) fn sid_que_no_cuenta_como_ajeno(sid: &str, propio: &str) -> bool {
    sid == propio || PERMISOS_QUE_NO_ABREN.contains(&sid) || sid.starts_with(PAQUETES_DE_APLICACION)
}

/// Windows: el sistema no encuentra el nombre de `sid`. ¿Es porque la cuenta ya no existe?
///
/// Solo se puede afirmar de una cuenta de equipo o de dominio (`S-1-5-21-`) en un equipo que se
/// sabe fuera de un dominio: dentro, la misma respuesta sale cuando el controlador no contesta, y
/// la cuenta puede estar viva. `en_dominio` es `None` si no se ha podido saber.
#[cfg(any(windows, test))]
pub(crate) fn la_cuenta_ya_no_existe(sid: &str, en_dominio: Option<bool>) -> bool {
    sid.starts_with("S-1-5-21-") && en_dominio == Some(false)
}

/// Unix: ¿es de confianza como dueño la cuenta `uid`, siendo `propio` la del proceso?
#[cfg(any(unix, test))]
pub(crate) fn uid_de_confianza(uid: u32, propio: u32) -> bool {
    uid == propio || uid == 0
}

/// Unix: ¿deja `modo` fuera al grupo y a los demás?
#[cfg(any(unix, test))]
pub(crate) fn modo_cerrado(modo: u32) -> bool {
    modo & 0o077 == 0
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const YO: &str = "S-1-5-21-1-2-3-1001";
    const OTRO: &str = "S-1-5-21-1-2-3-1002";

    #[test]
    fn la_tabla_entera_de_dueno_y_acceso() {
        use Acceso::{Abierto, Cerrado, SinPermisosReales};
        let mio = Dueno::DeConfianza;
        let ajeno = Dueno::OtraCuenta("EQUIPO\\eva".to_string());
        let huerfano = Dueno::Huerfano(OTRO.to_string());
        let casos = [
            (&mio, Cerrado, Decision::Nada),
            (&mio, Abierto, Decision::Cerrar),
            (&mio, SinPermisosReales, Decision::AvisarDelDisco),
            (&ajeno, Cerrado, Decision::Negarse),
            (&ajeno, Abierto, Decision::Negarse),
            (&ajeno, SinPermisosReales, Decision::AvisarDelDisco),
            (&huerfano, Cerrado, Decision::AvisarDelHuerfano),
            (&huerfano, Abierto, Decision::CerrarYAvisarDelHuerfano),
            (&huerfano, SinPermisosReales, Decision::AvisarDelDisco),
        ];
        for (dueno, acceso, esperada) in casos {
            assert_eq!(decidir(dueno, acceso), esperada, "{dueno:?} {acceso:?}");
        }
        for (dueno, acceso, esperada) in [
            (&mio, Cerrado, DeDentro::Nada),
            (&mio, Abierto, DeDentro::Cerrar),
            (&mio, SinPermisosReales, DeDentro::Nada),
            (&ajeno, Cerrado, DeDentro::Ajeno),
            (&ajeno, Abierto, DeDentro::Ajeno),
            (&ajeno, SinPermisosReales, DeDentro::Nada),
            (&huerfano, Cerrado, DeDentro::Nada),
            (&huerfano, Abierto, DeDentro::Cerrar),
            (&huerfano, SinPermisosReales, DeDentro::Nada),
        ] {
            assert_eq!(
                decidir_dentro(dueno, acceso),
                esperada,
                "{dueno:?} {acceso:?}"
            );
        }
    }

    #[test]
    fn quien_es_de_confianza_como_dueno_en_windows() {
        for sid in [YO, "S-1-5-18", "S-1-5-32-544", DUENOS_DEL_SISTEMA[2]] {
            assert!(sid_de_confianza(sid, YO), "{sid}");
        }
        // Todos, Usuarios, Usuarios autenticados, otra cuenta y otro servicio.
        for sid in [
            "S-1-1-0",
            "S-1-5-32-545",
            "S-1-5-11",
            OTRO,
            "S-1-5-80-1-2-3-4-5",
        ] {
            assert!(!sid_de_confianza(sid, YO), "{sid}");
        }
    }

    #[test]
    fn una_cuenta_sin_nombre_solo_se_da_por_borrada_si_no_puede_ser_del_dominio() {
        assert!(la_cuenta_ya_no_existe(OTRO, Some(false)));
        for en_dominio in [Some(true), None] {
            assert!(!la_cuenta_ya_no_existe(OTRO, en_dominio), "{en_dominio:?}");
        }
        // De la nube, de un servicio y de un grupo del sistema.
        for sid in ["S-1-12-1-1-2-3-4", "S-1-5-80-1-2-3-4-5", "S-1-5-32-999"] {
            assert!(!la_cuenta_ya_no_existe(sid, Some(false)), "{sid}");
        }
    }

    #[test]
    fn que_permisos_no_abren_la_carpeta_en_windows() {
        for sid in [
            YO,
            "S-1-5-18",
            "S-1-5-32-544",
            "S-1-3-0",
            "S-1-3-4",
            "S-1-15-2-1",
            "S-1-15-3-1024-1",
        ] {
            assert!(sid_que_no_cuenta_como_ajeno(sid, YO), "{sid}");
        }
        for sid in [
            "S-1-1-0",
            "S-1-5-32-545",
            "S-1-5-11",
            OTRO,
            "S-1-5-32-546",
            "S-1-5-4",
        ] {
            assert!(!sid_que_no_cuenta_como_ajeno(sid, YO), "{sid}");
        }
    }

    #[test]
    fn duenos_y_modos_de_unix() {
        assert!(uid_de_confianza(1000, 1000) && uid_de_confianza(0, 1000));
        assert!(!uid_de_confianza(1001, 1000) && !uid_de_confianza(1000, 0));
        assert!(modo_cerrado(0o40700) && modo_cerrado(0o100600));
        for abierto in [0o755, 0o710, 0o701, 0o640, 0o604, 0o770] {
            assert!(!modo_cerrado(abierto), "{abierto:o}");
        }
    }
}
