//! ¿Está la base en un disco de Windows y se usa desde Linux (WSL)? Solo aparece entonces: en
//! cualquier otro caso el informe es el de siempre.
//!
//! El demonio ya se niega a abrir la que sirve el de Windows, pero las órdenes de consola escriben
//! sin pedir su cerrojo y los de SQLite no se ven entre los dos sistemas.

use super::informe::{Estado, Informe};
use super::mundo::Mundo;

/// La comprobación, si la base está en un disco de Windows.
pub(super) fn disco(mundo: &Mundo, informe: &mut Informe) {
    let Some(base) = &mundo.base_en_disco_de_windows else {
        return;
    };
    informe.anadir(
        "disco_base",
        "Disco de la base de datos",
        Estado::Aviso,
        format!(
            "{} está en un disco de Windows y este Engram corre en Linux (WSL). Si la abre también el Engram de Windows, ninguno ve lo que escribe el otro y se pueden perder memorias: úsala solo desde uno de los dos. Para tener Engram en ambos, da a este una base dentro de Linux con MCP_MEMORY_DB",
            base.display()
        ),
        None,
    );
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::path::{Path, PathBuf};

    #[test]
    fn avisa_solo_si_la_base_esta_en_un_disco_de_windows() {
        let mut mundo = Mundo::de_prueba(Path::new("base"));
        let mut informe = Informe::default();
        disco(&mundo, &mut informe);
        assert!(informe.comprobaciones.is_empty());

        mundo.base_en_disco_de_windows = Some(PathBuf::from("/mnt/c/datos/m.db"));
        disco(&mundo, &mut informe);
        let c = &informe.comprobaciones[0];
        assert_eq!(c.estado, Estado::Aviso);
        assert!(c.detalle.contains("/mnt/c/datos/m.db"), "{}", c.detalle);
    }
}
