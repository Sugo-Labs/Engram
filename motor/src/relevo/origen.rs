//! «¿De dónde vengo?»: dueño único de la búsqueda de la 4.x de origen cuando no la indica el
//! usuario. La usan `engram relevo`, `engram relevo --hallar` y la propuesta de `engram instalar`,
//! de modo que las tres dicen lo mismo.
//!
//! Causa raíz que lo origina: la búsqueda solo miraba `--desde`, la carpeta actual y las entradas de
//! los clientes. Tras un relevo hecho (o tras recablear los clientes a mano) ninguna de esas señales
//! apunta ya a la 4.x, y el relevo respondía «no he encontrado una instalación» aunque el destino
//! guardara su sello o la 4.x siguiera con procesos vivos; `--hallar` la «perdía» igual.
//!
//! Orden de las señales (cada una solo se consulta si las anteriores no dieron candidata, para no
//! pagar el listado de procesos, que en Windows cuesta segundos, cuando ya se sabe de dónde se viene):
//! 1. `--desde` y las señales de siempre ([`hallazgo::buscar`]): mandan.
//! 2. El sello de la instalación destino: la raíz de origen de un relevo ya hecho, si sigue en disco.
//! 3. Los procesos vivos de la 4.x ([`procesos::raices_de_la_4x`]).
//!
//! Con `--desde` no se consulta nada más: la indicada manda siempre (D-738, ver [`hallazgo`]).
//! Varias candidatas distintas en una misma señal no se resuelven aquí: quien llama las lista y pide
//! `--desde` (el relevo nunca elige a ciegas ni funde corpus).
//!
//! Puerta pública: [`buscar_el_origen`].

use super::hallazgo::{buscar, Hallazgo, Pistas};
use super::procesos::{raices_de_la_4x, Procesos};
use super::sello;
use std::path::Path;

/// Busca la 4.x de origen con `pistas` y, si no hay candidata y el usuario no indicó ninguna, con el
/// sello de `destino` (la instalación nueva, si se conoce) y los procesos vivos de la 4.x (ver la
/// cabecera del módulo). No escribe nada.
///
/// `pistas.sello` y `pistas.procesos_vivos` los rellena esta función: lo que llegue en ellos se
/// ignora, porque su valor depende de este orden.
pub fn buscar_el_origen(
    mut pistas: Pistas,
    destino: Option<&Path>,
    procesos: &dyn Procesos,
) -> Hallazgo {
    pistas.sello = None;
    pistas.procesos_vivos = Vec::new();
    let mut hallazgo = buscar(&pistas);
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
        hallazgo = buscar(&pistas);
    }
    if !hallazgo.encontradas.is_empty() {
        return hallazgo;
    }
    // Un listado que falla no es «ninguna»: sin candidata el llamador dirá que no la encontró, y el
    // plan ya avisa por su cuenta de que no pudo listar procesos.
    pistas.procesos_vivos = procesos
        .listar()
        .map(|l| raices_de_la_4x(&l))
        .unwrap_or_default();
    if !pistas.procesos_vivos.is_empty() {
        hallazgo = buscar(&pistas);
    }
    hallazgo
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::proceso::{Proceso, ProcesoConOrden};
    use crate::relevo::hallazgo::{pruebas::fabricar, Evidencia};
    use crate::relevo::procesos::pruebas::{guion, proceso};
    use crate::relevo::sello::Sello;
    use std::cell::Cell;

    /// Procesos de juguete: lo que se les da y cuántas veces se han listado.
    struct Lista {
        procesos: Result<Vec<ProcesoConOrden>, String>,
        listados: Cell<u32>,
    }

    impl Lista {
        fn con(procesos: Vec<ProcesoConOrden>) -> Self {
            Self {
                procesos: Ok(procesos),
                listados: Cell::new(0),
            }
        }
    }

    impl Procesos for Lista {
        fn listar(&self) -> Result<Vec<ProcesoConOrden>, String> {
            self.listados.set(self.listados.get() + 1);
            self.procesos.clone()
        }
        fn terminar(&self, _: Proceso) -> bool {
            true
        }
    }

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

    /// Dos 4.x vivas y los clientes ya en la 5: el relevo las encuentra por sus procesos y, si son
    /// varias, las devuelve todas para que se pida `--desde` (no elige a ciegas).
    #[test]
    fn los_procesos_vivos_de_la_4x_son_candidatas_cuando_nada_mas_apunta_a_ella() {
        let c = Carpeta::nueva();
        let (a, b) = (c.fichero("a"), c.fichero("b"));
        fabricar(&a, "4.23.0");
        fabricar(&b, "4.22.0");
        let lista = Lista::con(vec![
            proceso(1, &["node", &guion(&a, "src/server.js")]),
            proceso(2, &["node", &guion(&a, "bin/hook-oido.js")]),
            proceso(3, &["node", &guion(&b, "bin/engramd.js")]),
            // Ni es node ni es de Engram: no cuentan.
            proceso(4, &["vim", &guion(&a, "src/server.js")]),
            proceso(5, &["node", &guion(&c.fichero("ajena"), "src/server.js")]),
        ]);
        let h = buscar_el_origen(Pistas::default(), None, &lista);
        let raices: Vec<_> = h
            .encontradas
            .iter()
            .map(|n| n.raiz().to_path_buf())
            .collect();
        assert_eq!(raices.len(), 2, "{raices:?}");
        assert!(h
            .encontradas
            .iter()
            .all(|n| n.evidencias() == [Evidencia::ProcesoVivo]));
        assert_eq!(lista.listados.get(), 1);
    }

    /// Orden de las señales: lo de siempre manda, después el sello, y los procesos solo si no hay
    /// nada más (un listado de procesos cuesta segundos en Windows).
    #[test]
    fn cada_senal_solo_se_consulta_si_las_anteriores_no_dieron_candidata() {
        let c = Carpeta::nueva();
        let (del_cliente, del_sello, vivo, destino) = (
            c.fichero("cliente"),
            c.fichero("sello"),
            c.fichero("vivo"),
            c.fichero("nueva"),
        );
        for d in [&del_cliente, &del_sello, &vivo] {
            fabricar(d, "4.23.0");
        }
        sellar(&destino, &del_sello);
        let lista = Lista::con(vec![proceso(1, &["node", &guion(&vivo, "src/server.js")])]);
        let con_cliente = Pistas {
            entradas_de_cliente: vec![del_cliente.clone()],
            ..Pistas::default()
        };
        let h = buscar_el_origen(con_cliente, Some(&destino), &lista);
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.encontradas[0].es_la_misma(&del_cliente));
        assert_eq!(
            lista.listados.get(),
            0,
            "con candidata no se listan procesos"
        );

        let h = buscar_el_origen(Pistas::default(), Some(&destino), &lista);
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.encontradas[0].es_la_misma(&del_sello));
        assert_eq!(h.encontradas[0].evidencias(), [Evidencia::SelloDelTraslado]);
        assert_eq!(lista.listados.get(), 0, "el sello basta");

        // Sin sello (o con su origen ya borrado) caen los procesos.
        std::fs::remove_dir_all(&del_sello).unwrap();
        let h = buscar_el_origen(Pistas::default(), Some(&destino), &lista);
        assert!(h.encontradas.len() == 1 && h.encontradas[0].es_la_misma(&vivo));
    }

    /// `--desde` manda: aunque no valga, no se sustituye por el sello ni por los procesos.
    #[test]
    fn con_desde_no_se_consulta_nada_mas() {
        let c = Carpeta::nueva();
        let (vivo, destino) = (c.fichero("vivo"), c.fichero("nueva"));
        fabricar(&vivo, "4.23.0");
        sellar(&destino, &vivo);
        let lista = Lista::con(vec![proceso(1, &["node", &guion(&vivo, "src/server.js")])]);
        let pistas = Pistas {
            indicada: Some(c.fichero("no-existe")),
            ..Pistas::default()
        };
        let h = buscar_el_origen(pistas, Some(&destino), &lista);
        assert!(h.encontradas.is_empty());
        assert_eq!(lista.listados.get(), 0);
    }

    /// Un listado que falla no inventa candidatas ni rompe la búsqueda.
    #[test]
    fn un_listado_que_falla_no_da_candidatas() {
        let lista = Lista {
            procesos: Err("sin permiso".into()),
            listados: Cell::new(0),
        };
        let h = buscar_el_origen(Pistas::default(), None, &lista);
        assert!(h.encontradas.is_empty());
    }
}
