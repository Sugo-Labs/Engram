//! Cortes de luz: la pasada se detiene justo después de CADA hito (cada efecto persistido) y una
//! segunda pasada `--recuperar` deja la instalación consistente; una tercera, `actualizar`,
//! termina el trabajo. En cada punto de corte se comprueban las invariantes:
//! - `bin/engram` existe y arranca (el usuario nunca se queda sin ejecutable);
//! - antes de confirmar, el ejecutable anterior sigue en `bin/` (nada conservado se borra antes);
//! - con el esquema subiendo, nada se coloca sin la copia previa anotada;
//! - la confirmación no llega sin la prueba (la vigilan los puertos falsos).

use super::pruebas_comunes::*;
use super::{Desenlace, Modo};
use crate::actualizador::diario::Fase;
use crate::actualizador::intercambio::pruebas_comunes::falsa;
use crate::almacen::esquema::pruebas_copia_previa::memorias;
use crate::almacen::esquema::VERSION_MAXIMA;

const SUBE: u32 = VERSION_MAXIMA + 1;

/// Número de hitos de un recorrido (se cuenta, no se transcribe: si el flujo gana un hito, las
/// pruebas lo cubren solas).
fn hitos_de(registro: &[String]) -> usize {
    registro.iter().filter(|r| r.starts_with("hito:")).count()
}

/// Invariantes en un punto de corte; `antes_de_confirmar` dice si aún no se confirmó.
fn invariantes(b: &Banco, donde: &str) {
    assert!(
        falsa(b.bin.ejecutable()).is_some(),
        "{donde}: bin/engram no existe o no arranca"
    );
    let d = b.diario();
    if matches!(d.fase(), Fase::Preparando(_) | Fase::Colocando(_)) {
        assert!(b.hay_en_bin(ANTERIOR), "{donde}: el anterior desapareció");
    }
    if let Fase::Colocado(op) = *d.fase() {
        let c = d.conservado(op.anterior()).unwrap();
        assert!(b.hay_en_bin(ANTERIOR), "{donde}: el conservado desapareció");
        assert!(c.copia.is_some(), "{donde}: colocado sin copia previa");
    }
}

#[test]
fn un_corte_tras_cada_hito_se_recupera_y_se_termina() {
    let total = {
        let b = Banco::nuevo(true);
        let mut p = b.falsos(SUBE);
        b.correr(Modo::Actualizar(None), &mut p);
        hitos_de(&p.registro)
    };
    assert_eq!(total, 14);
    for n in 1..=total {
        let b = Banco::nuevo(true);
        let mut p = b.falsos(SUBE);
        p.corte_en = Some(n);
        assert_eq!(b.correr(Modo::Actualizar(None), &mut p), Desenlace::Cortada);
        let donde = format!("corte {n} tras {:?}", p.registro.last());
        assert!(p.violaciones().is_empty(), "{donde}: {:?}", p.registro);
        invariantes(&b, &donde);

        let mut p = b.falsos(SUBE);
        let d = b.correr(Modo::Recuperar, &mut p);
        assert!(
            matches!(d, Desenlace::Recuperada | Desenlace::Actualizada { .. }),
            "{donde}: {d:?} {:?}",
            p.registro
        );
        assert!(p.violaciones().is_empty(), "{donde}: {:?}", p.registro);
        assert_eq!(b.fase(), Fase::Reposo, "{donde}");
        invariantes(&b, &donde);

        let mut p = b.falsos(SUBE);
        let d = b.correr(Modo::Actualizar(None), &mut p);
        assert!(
            matches!(d, Desenlace::Actualizada { .. } | Desenlace::AlDia(_)),
            "{donde}: {d:?} {:?}",
            p.registro
        );
        assert_eq!(b.instalado(), NUEVO, "{donde}");
        assert_eq!(b.esquema(), Some(SUBE), "{donde}");
        assert_eq!(memorias(&b.base()), MEMORIAS, "{donde}");
        let diario = b.diario();
        assert_eq!(*diario.fase(), Fase::Reposo, "{donde}");
        assert_eq!(diario.conservados().len(), 1, "{donde}");
        assert_eq!(
            std::fs::read_to_string(b.bin.conservado(v("5.0.0"))).unwrap(),
            ANTERIOR,
            "{donde}"
        );
    }
}

/// Cortes dentro de la vuelta automática (la prueba del nuevo falla siempre): la pasada siguiente
/// la termina y la instalación queda en el anterior con la base restaurada.
#[test]
fn un_corte_en_cada_hito_de_la_vuelta_se_recupera() {
    let (primero, total) = {
        let b = Banco::nuevo(true);
        let mut p = b.falsos(SUBE);
        p.fallos.push(Fallo::ArrancarDemonio);
        assert!(matches!(
            b.correr(Modo::Actualizar(None), &mut p),
            Desenlace::Vuelta { .. }
        ));
        let hitos: Vec<&String> = p
            .registro
            .iter()
            .filter(|r| r.starts_with("hito:"))
            .collect();
        let primero = hitos
            .iter()
            .position(|h| *h == "hito:VueltaParado")
            .unwrap()
            + 1;
        (primero, hitos.len())
    };
    assert!(total > primero);
    for n in primero..=total {
        let b = Banco::nuevo(true);
        let mut p = b.falsos(SUBE);
        p.fallos.push(Fallo::ArrancarDemonio);
        p.corte_en = Some(n);
        assert_eq!(b.correr(Modo::Actualizar(None), &mut p), Desenlace::Cortada);
        let donde = format!("corte {n} tras {:?}", p.registro.last());

        let mut p = b.falsos(SUBE);
        p.fallos.push(Fallo::ArrancarDemonio);
        let d = b.correr(Modo::Recuperar, &mut p);
        assert!(
            matches!(d, Desenlace::Recuperada | Desenlace::Vuelta { .. }),
            "{donde}: {d:?} {:?}",
            p.registro
        );
        assert_eq!(b.instalado(), ANTERIOR, "{donde}");
        assert_eq!(b.fase(), Fase::Reposo, "{donde}");
        assert_eq!(b.esquema(), Some(VERSION_MAXIMA), "{donde}");
        assert_eq!(memorias(&b.base()), MEMORIAS, "{donde}");
    }
}

/// Cortes dentro de una vuelta manual confirmada: tras recuperar, o todo nuevo (base migrada) o
/// todo anterior (base restaurada), nunca una mezcla.
#[test]
fn un_corte_en_cada_hito_de_la_vuelta_manual_no_deja_mezcla() {
    let preparar = || {
        let b = Banco::nuevo(true);
        let mut p = b.falsos(SUBE);
        assert!(matches!(
            b.correr(Modo::Actualizar(None), &mut p),
            Desenlace::Actualizada { .. }
        ));
        b
    };
    let total = {
        let b = preparar();
        let mut p = b.falsos(SUBE);
        b.correr(Modo::Volver { confirmada: true }, &mut p);
        hitos_de(&p.registro)
    };
    for n in 1..=total {
        let b = preparar();
        let mut p = b.falsos(SUBE);
        p.corte_en = Some(n);
        assert_eq!(
            b.correr(Modo::Volver { confirmada: true }, &mut p),
            Desenlace::Cortada
        );
        let donde = format!("corte {n} tras {:?}", p.registro.last());
        let mut p = b.falsos(SUBE);
        let d = b.correr(Modo::Recuperar, &mut p);
        assert_eq!(d, Desenlace::Recuperada, "{donde}: {:?}", p.registro);
        let estado = (b.instalado(), b.esquema());
        assert!(
            estado == (NUEVO.to_string(), Some(SUBE))
                || estado == (ANTERIOR.to_string(), Some(VERSION_MAXIMA)),
            "{donde}: {estado:?}"
        );
        assert_eq!(memorias(&b.base()), MEMORIAS, "{donde}");
        assert_eq!(b.fase(), Fase::Reposo, "{donde}");
    }
}
