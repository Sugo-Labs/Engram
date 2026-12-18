//! «¿De dónde vengo?»: dueño único de la búsqueda de la 4.x de origen cuando no la indica el
//! usuario. La usan `engram relevo`, `engram relevo --hallar` y la propuesta de `engram instalar`,
//! de modo que las tres dicen lo mismo.
//!
//! Causa raíz que lo origina: la búsqueda solo miraba `--desde`, la carpeta actual y las entradas de
//! los clientes. Tras un relevo hecho (o tras recablear los clientes a mano) ninguna de esas señales
//! apunta ya a la 4.x, y el relevo respondía «no he encontrado una instalación» aunque el destino
//! guardara su sello; `--hallar` la «perdía» igual.
//!
//! Orden de las señales (la segunda solo se consulta si la primera no dio candidata):
//! 1. `--desde` y las señales de siempre ([`hallazgo::buscar`]): mandan.
//! 2. El sello de la instalación destino: la raíz de origen de un relevo ya hecho, si sigue en disco.
//!
//! Con `--desde` no se consulta nada más: la indicada manda siempre (D-738, ver [`hallazgo`]).
//! Varias candidatas distintas no se resuelven aquí: quien llama las lista y pide `--desde` (el
//! relevo nunca elige a ciegas ni funde corpus).
//!
//! Invariante de hermeticidad: NO se miran los procesos en marcha. Si un proceso que casualmente está
//! vivo decidiera el origen, cualquier orden lanzada sin `--desde` (también desde una prueba) podría
//! actuar sobre la instalación real de la máquina. El sello se lee del DESTINO, que es el que se
//! aísla; el origen nunca sale de lo que está vivo.
//!
//! Puerta pública: [`buscar_el_origen`].

use super::hallazgo::{buscar, Hallazgo, Pistas};
use super::sello;
use std::path::Path;

/// Busca la 4.x de origen con `pistas` y, si no hay candidata y el usuario no indicó ninguna, con el
/// sello de `destino` (la instalación nueva, si se conoce). No escribe nada.
///
/// `pistas.sello` lo rellena esta función: lo que llegue en él se ignora, porque su valor depende de
/// este orden.
pub fn buscar_el_origen(mut pistas: Pistas, destino: Option<&Path>) -> Hallazgo {
    pistas.sello = None;
    let hallazgo = buscar(&pistas);
    if !hallazgo.encontradas.is_empty() || pistas.indicada.is_some() {
        return hallazgo;
    }
    // Una raíz de sello que ya no existe no es candidata: nadie la puede repasar, y decirlo es cosa
    // del relevo (`flujo`), que conoce el sello entero.
    pistas.sello = destino
        .and_then(|d| sello::leer(d).ok().flatten())
        .map(|s| s.raiz_origen)
        .filter(|r| r.exists());
    if pistas.sello.is_some() {
        return buscar(&pistas);
    }
    hallazgo
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::relevo::hallazgo::{pruebas::fabricar, Evidencia};
    use crate::relevo::sello::Sello;

    fn sellar(destino: &Path, origen: &Path) {
        sello::escribir(
            destino,
            &Sello {
                raiz_origen: origen.to_path_buf(),
                base_origen: origen.join("data").join("memories.db"),
                copiada_ms: 1,
                foto: None,
                huella_destino: None,
            },
        )
        .unwrap();
    }

    /// Orden de las señales: lo de siempre manda y el sello solo entra si no hay nada más.
    #[test]
    fn el_sello_solo_se_consulta_si_las_senales_de_siempre_no_dieron_candidata() {
        let c = Carpeta::nueva();
        let (del_cliente, del_sello, destino) =
            (c.fichero("cliente"), c.fichero("sello"), c.fichero("nueva"));
        for d in [&del_cliente, &del_sello] {
            fabricar(d, "4.23.0");
        }
        sellar(&destino, &del_sello);
        let con_cliente = Pistas {
            entradas_de_cliente: vec![del_cliente.clone()],
            ..Pistas::default()
        };
        let h = buscar_el_origen(con_cliente, Some(&destino));
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.encontradas[0].es_la_misma(&del_cliente));

        let h = buscar_el_origen(Pistas::default(), Some(&destino));
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.encontradas[0].es_la_misma(&del_sello));
        assert_eq!(h.encontradas[0].evidencias(), [Evidencia::SelloDelTraslado]);

        // Sin destino, o con el origen del sello ya borrado, no hay candidata.
        assert!(buscar_el_origen(Pistas::default(), None)
            .encontradas
            .is_empty());
        std::fs::remove_dir_all(&del_sello).unwrap();
        assert!(buscar_el_origen(Pistas::default(), Some(&destino))
            .encontradas
            .is_empty());
    }

    /// `--desde` manda: aunque no valga, no se sustituye por el sello.
    #[test]
    fn con_desde_no_se_consulta_el_sello() {
        let c = Carpeta::nueva();
        let (origen, destino) = (c.fichero("origen"), c.fichero("nueva"));
        fabricar(&origen, "4.23.0");
        sellar(&destino, &origen);
        let pistas = Pistas {
            indicada: Some(c.fichero("no-existe")),
            ..Pistas::default()
        };
        assert!(buscar_el_origen(pistas, Some(&destino))
            .encontradas
            .is_empty());
    }
}
