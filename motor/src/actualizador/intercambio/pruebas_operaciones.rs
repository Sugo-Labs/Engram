//! Las operaciones públicas sobre carpetas reales: colocar conservando y desechando, volver,
//! preparar y limpiar (regla de oro, política de conservados, clases de fichero).

use super::pruebas_comunes::*;
use super::*;

const ESTRATEGIAS: [Estrategia; 2] = [Estrategia::Apartar, Estrategia::Enlazar];

fn colocar(b: &Banco, estrategia: Estrategia) -> Diario {
    let mut d = b.diario();
    let pasos = planificar_colocar(&b.bin, &d, estrategia).unwrap();
    ejecutar_o_recuperar(
        &b.testigo,
        &b.bin,
        &mut d,
        &b.ruta_diario,
        &falsa,
        estrategia,
        &pasos,
    )
    .unwrap();
    d
}

#[test]
fn colocar_conservando_deja_el_anterior_para_volver() {
    for estrategia in ESTRATEGIAS {
        let b = Banco::preparado(NUEVO, true);
        let d = colocar(&b, estrategia);
        assert_eq!(b.ejecutable().as_deref(), Some(NUEVO), "{estrategia:?}");
        let conservado = std::fs::read_to_string(b.bin.conservado(v("5.0.0"))).unwrap();
        assert_eq!(conservado, ANTERIOR, "{estrategia:?}");
        assert!(!b.bin.nuevo(v("5.1.0")).exists());
        assert_eq!(d, b.diario(), "memoria y disco iguales");
        assert_eq!(*d.fase(), Fase::Colocado(op(NUEVO)));
        assert_eq!(
            d.conservado(v("5.0.0")).map(|c| c.huella),
            Some(huella(ANTERIOR))
        );
        // El conservado previo de la misma versión no se pisó: está en la basura.
        assert!(b.hay(PREVIO), "{estrategia:?}");
    }
}

#[test]
fn colocar_no_toca_nada_si_algo_no_casa() {
    // El ejecutable no es el anotado.
    let b = Banco::preparado(NUEVO, false);
    b.poner(Fichero::Ejecutable, "exe 5.0.0 cambiado");
    let foto = b.foto();
    let r = colocar_conservando(&b.testigo, &b.bin, &mut b.diario(), &b.ruta_diario, &falsa);
    assert!(
        matches!(r, Err(ErrorIntercambio::NoCoincide { .. })),
        "{r:?}"
    );
    assert_eq!(b.foto(), foto);
    // Falta el nuevo.
    let b = Banco::preparado(NUEVO, false);
    std::fs::remove_file(b.bin.nuevo(v("5.1.0"))).unwrap();
    let foto = b.foto();
    let r = colocar_conservando(&b.testigo, &b.bin, &mut b.diario(), &b.ruta_diario, &falsa);
    assert!(
        matches!(r, Err(ErrorIntercambio::NoCoincide { .. })),
        "{r:?}"
    );
    assert_eq!(b.foto(), foto);
    // El diario no está preparando.
    let b = Banco::colocado(NUEVO, Estrategia::DE_LA_PLATAFORMA);
    let foto = b.foto();
    let r = colocar_conservando(&b.testigo, &b.bin, &mut b.diario(), &b.ruta_diario, &falsa);
    assert!(
        matches!(r, Err(ErrorIntercambio::FaseInesperada { .. })),
        "{r:?}"
    );
    assert_eq!(b.foto(), foto);
}

#[test]
fn colocar_desechando_no_conserva() {
    for estrategia in ESTRATEGIAS {
        for con_actual in [true, false] {
            let b = Banco::preparado(NUEVO, false);
            if !con_actual {
                std::fs::remove_file(b.bin.ejecutable()).unwrap();
            }
            colocar_desechando_con(&b.testigo, &b.bin, v("5.1.0"), estrategia).unwrap();
            let que = format!("{estrategia:?} actual={con_actual}");
            assert_eq!(b.ejecutable().as_deref(), Some(NUEVO), "{que}");
            assert!(!b.bin.conservado(v("5.0.0")).exists(), "{que}");
            assert!(!b.bin.nuevo(v("5.1.0")).exists(), "{que}");
            // En Windows el actual queda como basura (se borra al limpiar); en POSIX lo
            // sustituye el renombrado.
            let apartado = b.bin.ruta(Fichero::Viejo(1)).exists();
            assert_eq!(
                apartado,
                con_actual && estrategia == Estrategia::Apartar,
                "{que}"
            );
        }
    }
}

#[test]
fn preparar_copia_al_nombre_del_nuevo() {
    let b = Banco::preparado(NUEVO, false);
    let origen = b.bin.carpeta().join("descargado.bin");
    std::fs::write(&origen, "exe 5.2.0").unwrap();
    let ruta = preparar(&b.testigo, &b.bin, &origen, v("5.2.0")).unwrap();
    assert_eq!(ruta, b.bin.nuevo(v("5.2.0")));
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "exe 5.2.0");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let modo = std::fs::metadata(&ruta).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo, 0o755);
    }
    // Un origen que no existe no deja nada a medias.
    let r = preparar(&b.testigo, &b.bin, &b.bin.carpeta().join("no"), v("5.3.0"));
    assert!(r.is_err());
    assert!(!b.bin.nuevo(v("5.3.0")).exists());
}

/// Preparar con el origen igual al destino (el nuevo ya descargado) se rechaza SIN tocarlo: la
/// copia lo truncaría y el borrado del camino de error lo eliminaría.
#[test]
fn preparar_rechaza_copiar_el_nuevo_sobre_si_mismo() {
    let b = Banco::preparado(NUEVO, false);
    let ruta = b.bin.nuevo(v("5.2.0"));
    std::fs::write(&ruta, "exe 5.2.0").unwrap();
    assert!(preparar(&b.testigo, &b.bin, &ruta, v("5.2.0")).is_err());
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "exe 5.2.0");
}

/// El nuevo ya descargado en su sitio se asienta sin copiarse sobre sí mismo (lo truncaría); sin
/// él, error sin crear nada. Y la sonda de escritura de `bin/` no deja rastro.
#[test]
fn asentar_lo_descargado_y_sondear_la_escritura() {
    let b = Banco::preparado(NUEVO, false);
    let ruta = b.bin.nuevo(v("5.2.0"));
    std::fs::write(&ruta, "exe 5.2.0").unwrap();
    assert_eq!(
        asentar_descargado(&b.testigo, &b.bin, v("5.2.0")).unwrap(),
        ruta
    );
    assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "exe 5.2.0");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let modo = std::fs::metadata(&ruta).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo, 0o755);
    }
    assert!(matches!(
        asentar_descargado(&b.testigo, &b.bin, v("5.3.0")),
        Err(ErrorIntercambio::NoCoincide { .. })
    ));
    assert!(!b.bin.nuevo(v("5.3.0")).exists());
    let antes = crate::compat_js::nombres_de_carpeta(b.bin.carpeta()).unwrap();
    b.bin.comprobar_escritura().unwrap();
    assert_eq!(
        crate::compat_js::nombres_de_carpeta(b.bin.carpeta()).unwrap(),
        antes
    );
}

#[test]
fn volver_de_la_colocada_y_a_mano() {
    for estrategia in ESTRATEGIAS {
        let b = Banco::colocado(NUEVO, estrategia);
        let mut d = b.diario();
        let pasos = planificar_volver(&b.bin, &d, Vuelta::DeLaColocada, estrategia).unwrap();
        ejecutar_o_recuperar(
            &b.testigo,
            &b.bin,
            &mut d,
            &b.ruta_diario,
            &falsa,
            estrategia,
            &pasos,
        )
        .unwrap();
        assert_eq!(b.ejecutable().as_deref(), Some(ANTERIOR), "{estrategia:?}");
        assert_eq!(*d.fase(), Fase::Reposo);
        assert!(d.conservado(v("5.0.0")).is_none());
        assert!(!b.bin.conservado(v("5.0.0")).exists());

        // A mano, días después: colocado y confirmado; se vuelve al conservado.
        let b = Banco::colocado(NUEVO, estrategia);
        let mut d = b.diario();
        d.anotar(&b.ruta_diario, Fase::Reposo).unwrap();
        let vuelta = Vuelta::AConservado {
            destino: v("5.0.0"),
            actual: v("5.1.0"),
        };
        let pasos = planificar_volver(&b.bin, &d, vuelta, estrategia).unwrap();
        ejecutar_o_recuperar(
            &b.testigo,
            &b.bin,
            &mut d,
            &b.ruta_diario,
            &falsa,
            estrategia,
            &pasos,
        )
        .unwrap();
        assert_eq!(b.ejecutable().as_deref(), Some(ANTERIOR), "{estrategia:?}");
        assert_eq!(*d.fase(), Fase::Reposo);
        // A una versión no conservada: error, nada tocado.
        let foto = b.foto();
        let otra = Vuelta::AConservado {
            destino: v("4.0.0"),
            actual: v("5.0.0"),
        };
        assert!(planificar_volver(&b.bin, &d, otra, estrategia).is_err());
        assert_eq!(b.foto(), foto);
    }
}

#[test]
fn volver_exige_el_conservado_intacto() {
    let b = Banco::colocado(NUEVO, Estrategia::DE_LA_PLATAFORMA);
    b.poner(Fichero::Conservado(v("5.0.0")), "exe 5.0.0 manipulado");
    let foto = b.foto();
    let r = volver(
        &b.testigo,
        &b.bin,
        &mut b.diario(),
        &b.ruta_diario,
        Vuelta::DeLaColocada,
        &falsa,
    );
    assert!(
        matches!(r, Err(ErrorIntercambio::NoCoincide { .. })),
        "{r:?}"
    );
    assert_eq!(b.foto(), foto);
}

// --- Limpieza ---------------------------------------------------------------------------------

fn basura_y_nuevos(b: &Banco) {
    b.poner(Fichero::Viejo(3), "basura");
    b.poner(Fichero::Fallida(4), "fallida");
    std::fs::write(
        b.bin.carpeta().join("engram-viejo-123-456"),
        "de la versión vieja",
    )
    .unwrap();
    std::fs::write(b.bin.carpeta().join(".engram-nuevo-1-2"), "temporal viejo").unwrap();
    std::fs::write(b.bin.carpeta().join("hook-stop.js"), "ajeno").unwrap();
}

fn limpiar_con(b: &Banco, politica: Politica) -> Limpieza {
    let mut lectura = Diario::abrir(&b.ruta_diario);
    limpiar(
        &b.testigo,
        &b.bin,
        &mut lectura,
        &b.ruta_diario,
        politica,
        &falsa,
    )
}

/// Un listado fallido no es «carpeta vacía»: queda anotado y el aviso lo dice.
#[test]
fn una_limpieza_incompleta_avisa_y_una_completa_no() {
    let ok = Limpieza::default();
    assert_eq!(ok.aviso(), None);
    let mal = Limpieza {
        pendientes: 2,
        fallo_listado: Some("denegado".into()),
        ..Limpieza::default()
    };
    let aviso = mal.aviso().unwrap();
    assert!(
        aviso.contains("denegado") && aviso.contains("2 fichero"),
        "{aviso}"
    );
}

#[test]
fn regla_de_oro_sin_ejecutable_sano_no_se_borra_nada() {
    for roto in [None, Some("roto")] {
        let b = Banco::colocado(NUEVO, Estrategia::DE_LA_PLATAFORMA);
        b.diario().anotar(&b.ruta_diario, Fase::Reposo).unwrap();
        basura_y_nuevos(&b);
        match roto {
            None => std::fs::remove_file(b.bin.ejecutable()).unwrap(),
            Some(t) => b.poner(Fichero::Ejecutable, t),
        }
        let foto = b.foto();
        let l = limpiar_con(&b, Politica::ConservarUltimos(0));
        assert_eq!(l.bloqueo, Some(Bloqueo::SinEjecutableSano));
        assert_eq!(b.foto(), foto, "{roto:?}");
    }
}

#[test]
fn borra_la_basura_y_no_lo_ajeno() {
    let b = Banco::preparado(NUEVO, false);
    b.diario().anotar(&b.ruta_diario, Fase::Reposo).unwrap();
    basura_y_nuevos(&b);
    let l = limpiar_con(&b, Politica::SoloBasura);
    assert_eq!(l.bloqueo, None);
    assert_eq!(l.borrados, 5, "{l:?}");
    let foto = b.foto();
    let nombres: Vec<&str> = foto.keys().map(String::as_str).collect();
    assert_eq!(
        nombres,
        [
            "<diario>",
            "engram-anterior-4.9.0.exe",
            "engram.exe",
            "hook-stop.js"
        ]
    );
}

#[test]
fn preparando_respeta_el_nuevo_y_a_medias_no_se_limpia() {
    let b = Banco::preparado(NUEVO, false);
    basura_y_nuevos(&b);
    limpiar_con(&b, Politica::ConservarUltimos(1));
    assert!(b.bin.nuevo(v("5.1.0")).exists(), "el trabajo en curso");
    assert!(!b.bin.ruta(Fichero::Viejo(3)).exists(), "la basura sí");

    let b = Banco::preparado(NUEVO, false);
    let mut d = b.diario();
    let pasos = planificar_colocar(&b.bin, &d, Estrategia::Enlazar).unwrap();
    ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &pasos[..2]).unwrap();
    basura_y_nuevos(&b);
    let foto = b.foto();
    let l = limpiar_con(&b, Politica::ConservarUltimos(1));
    assert_eq!(l.bloqueo, Some(Bloqueo::OperacionAMedias));
    assert_eq!(b.foto(), foto);
}

#[test]
fn diario_ilegible_bloquea() {
    let b = Banco::preparado(NUEVO, false);
    basura_y_nuevos(&b);
    std::fs::write(&b.ruta_diario, "basura").unwrap();
    let foto = b.foto();
    let l = limpiar_con(&b, Politica::ConservarUltimos(1));
    assert_eq!(l.bloqueo, Some(Bloqueo::DiarioIlegible));
    assert_eq!(b.foto(), foto);
}

#[test]
fn politica_de_conservados() {
    // Tres actualizaciones confirmadas: 5.0.0 → 5.1.0 → 5.2.0 → 5.3.0.
    let b = Banco::preparado(NUEVO, false);
    let mut d = b.diario();
    let pasos = planificar_colocar(&b.bin, &d, Estrategia::Apartar).unwrap();
    ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &pasos).unwrap();
    d.anotar(&b.ruta_diario, Fase::Reposo).unwrap();
    for (de, a) in [("5.1.0", "5.2.0"), ("5.2.0", "5.3.0")] {
        let (cde, ca) = (format!("exe {de}"), format!("exe {a}"));
        b.poner(Fichero::Nuevo(v(a)), &ca);
        let op = Operacion::nueva(v(de), huella(&cde), v(a), huella(&ca)).unwrap();
        d.anotar(&b.ruta_diario, Fase::Preparando(op)).unwrap();
        let pasos = planificar_colocar(&b.bin, &d, Estrategia::Apartar).unwrap();
        ejecutar(&b.bin, Some((&mut d, &b.ruta_diario)), &pasos).unwrap();
        // Con la colocación sin confirmar no se poda nada, ni con política 0.
        let l = limpiar_con(&b, Politica::ConservarUltimos(0));
        assert_eq!(l.borrados, 0);
        assert_eq!(b.diario().conservados().len(), d.conservados().len());
        d.anotar(&b.ruta_diario, Fase::Reposo).unwrap();
    }
    let versiones = |d: &Diario| {
        let mut v: Vec<String> = d
            .conservados()
            .iter()
            .map(|c| c.version.to_string())
            .collect();
        v.sort();
        v
    };
    assert_eq!(versiones(&d), ["5.0.0", "5.1.0", "5.2.0"]);
    // Un conservado anotado cuyo fichero desapareció no cuenta: se retira sin más.
    std::fs::remove_file(b.bin.conservado(v("5.2.0"))).unwrap();
    let l = limpiar_con(&b, Politica::ConservarUltimos(1));
    assert_eq!(l.fallo_diario, None);
    assert_eq!(
        versiones(&b.diario()),
        ["5.1.0"],
        "se guarda el más alto que existe"
    );
    assert!(b.bin.conservado(v("5.1.0")).exists());
    assert!(!b.bin.conservado(v("5.0.0")).exists());
    // El desconocido (no anotado) sigue.
    assert!(b.hay(DESCONOCIDO));
    // Con SoloBasura no se toca ninguno.
    let l = limpiar_con(&b, Politica::SoloBasura);
    assert_eq!(l.borrados, 0);
    assert!(b.bin.conservado(v("5.1.0")).exists());
}

#[test]
fn enlazar_un_paso_ya_hecho_no_falla() {
    let b = Banco::preparado(NUEVO, false);
    let paso = Paso::Enlazar {
        de: Fichero::Ejecutable,
        a: Fichero::Conservado(v("5.0.0")),
        huella: huella(ANTERIOR),
    };
    ejecutar(&b.bin, None, &[paso]).unwrap();
    // Repetir el mismo plan (recuperación tras un corte) deja lo mismo, sin `AlreadyExists`.
    ejecutar(&b.bin, None, &[paso]).unwrap();
    assert!(b.hay(ANTERIOR));
}
