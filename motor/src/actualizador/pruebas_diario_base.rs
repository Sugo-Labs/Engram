//! Pruebas de lo que el diario anota de la base (pieza P6): `anotar_base` y su regla, el paso de
//! lo anotado al conservado, la fase `restaurando` con sus transiciones, la forma estricta de los
//! campos nuevos y el tope al escribir.

use super::*;
use crate::almacen::pruebas_comunes::Carpeta;

fn v(t: &str) -> Version {
    Version::leer(t).unwrap()
}

fn h(byte: u8) -> Huella {
    Huella::desde_bytes([byte; 32])
}

fn op() -> Operacion {
    Operacion::nueva(v("5.0.0"), h(1), v("5.1.0"), h(2)).unwrap()
}

fn copia(c: &Carpeta) -> CopiaBase {
    CopiaBase::nueva(
        c.ruta().join("memories.db"),
        c.ruta().join("pre-5.0.0").join("memories.db"),
        h(9),
    )
    .unwrap()
}

fn restauracion(origen: Origen, paso: PasoRestauracion) -> Fase {
    Fase::Restaurando(Restauracion {
        op: op(),
        origen,
        paso,
        apartado: 0,
    })
}

/// Un diario en `colocado` cuyo conservado lleva esquema 2 y, si se pide, copia.
fn colocado(c: &Carpeta, con_copia: bool) -> (Diario, std::path::PathBuf) {
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    let (nuevo, cp) = if con_copia {
        (3, Some(copia(c)))
    } else {
        (2, None)
    };
    d.anotar_base(&ruta, 2, nuevo, cp).unwrap();
    d.anotar(&ruta, Fase::Colocando(op())).unwrap();
    d.anotar(&ruta, Fase::Colocado(op())).unwrap();
    (d, ruta)
}

#[test]
fn anotar_base_y_su_regla() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    assert_eq!(
        d.anotar_base(&ruta, 2, 2, None),
        Err(ErrorDiario::BaseFueraDePreparando)
    );
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    assert_eq!(
        d.anotar_base(&ruta, 2, 3, None),
        Err(ErrorDiario::FaltaCopiaPrevia),
        "si el esquema sube, la copia es obligatoria"
    );
    assert!(d.base().is_none());
    d.anotar_base(&ruta, 2, 2, None).unwrap();
    d.anotar_base(&ruta, 2, 3, Some(copia(&c))).unwrap();
    assert_eq!(Diario::abrir(&ruta), Lectura::Valido(d.clone()));
    d.anotar(&ruta, Fase::Colocando(op())).unwrap();
    assert!(d.base().is_some(), "sigue en colocando");
    d.anotar(&ruta, Fase::Colocado(op())).unwrap();
    assert!(d.base().is_none(), "pasa al conservado");
    let cons = d.conservado(v("5.0.0")).unwrap();
    assert_eq!(cons.esquema_max, Some(2));
    assert_eq!(cons.copia, Some(copia(&c)));
    assert_eq!(Diario::abrir(&ruta), Lectura::Valido(d));

    // Abandonar la preparación olvida lo anotado.
    let mut d = Diario::vacio();
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    d.anotar_base(&ruta, 2, 2, None).unwrap();
    d.anotar(&ruta, Fase::Reposo).unwrap();
    assert!(d.base().is_none());
}

/// Sin base no hay copia que exigir: se anota solo el esquema máximo, y solo en `preparando`.
#[test]
fn anotar_base_ausente() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    assert_eq!(
        d.anotar_base_ausente(&ruta, 2),
        Err(ErrorDiario::BaseFueraDePreparando)
    );
    d.anotar(&ruta, Fase::Preparando(op())).unwrap();
    d.anotar_base_ausente(&ruta, 2).unwrap();
    assert_eq!(
        d.base(),
        Some(&BaseDelAnterior {
            esquema_max: 2,
            copia: None
        })
    );
    assert_eq!(Diario::abrir(&ruta), Lectura::Valido(d));
}

#[test]
fn copia_con_rutas_invalidas() {
    let c = Carpeta::nueva();
    let base = c.ruta().join("memories.db");
    for (b, r) in [
        (std::path::PathBuf::from("relativa.db"), base.clone()),
        (base.clone(), std::path::PathBuf::from("relativa.db")),
        (base.clone(), base.clone()),
        (base.clone(), c.ruta().join("x".repeat(base::MAX_RUTA))),
    ] {
        assert!(
            matches!(
                CopiaBase::nueva(b.clone(), r.clone(), h(9)),
                Err(ErrorDiario::RutaInvalida { .. })
            ),
            "{b:?} {r:?}"
        );
    }
}

/// Todas las transiciones desde y hacia `restaurando`, legales e ilegales.
#[test]
fn transiciones_de_restaurando() {
    use Origen::{Colocada, Manual};
    use PasoRestauracion::{Apartar, Colocar, Copiar, Hecha};
    let c = Carpeta::nueva();

    // Sin copia anotada no se empieza.
    let (mut d, ruta) = colocado(&c, false);
    assert_eq!(
        d.anotar(&ruta, restauracion(Colocada, Copiar)),
        Err(ErrorDiario::SinCopia {
            version: v("5.0.0")
        })
    );

    let (base, ruta) = colocado(&c, true);
    let probar = |desde: &Diario, hacia: Fase| {
        let mut d = desde.clone();
        d.transitar(hacia).map(|()| d)
    };
    // Solo se empieza por `copiar` y con el origen de la fase.
    for (origen, paso) in [(Manual, Copiar), (Colocada, Apartar), (Colocada, Hecha)] {
        assert!(probar(&base, restauracion(origen, paso)).is_err());
    }
    let otra = Operacion::nueva(v("5.0.0"), h(1), v("5.2.0"), h(3)).unwrap();
    assert_eq!(
        probar(
            &base,
            Fase::Restaurando(Restauracion {
                op: otra,
                origen: Colocada,
                paso: Copiar,
                apartado: 0
            })
        ),
        Err(ErrorDiario::OperacionDistinta)
    );

    let mut d = probar(&base, restauracion(Colocada, Copiar)).unwrap();
    let pasos = [Copiar, Apartar, Colocar, Hecha];
    for (i, paso) in pasos.iter().enumerate() {
        // Ni saltos ni vueltas atrás entre pasos, ni cambiar el apartado.
        for (j, otro) in pasos.iter().enumerate() {
            let r = probar(&d, restauracion(Colocada, *otro));
            // (Repetir el mismo paso lo absorbe `anotar` antes de transitar.)
            assert_eq!(r.is_ok(), j == i + 1, "{paso:?} → {otro:?}");
        }
        let mut otro_apartado = d.fase().restauracion().copied().unwrap();
        otro_apartado.apartado = 1;
        if let Some(sig) = otro_apartado.siguiente() {
            assert!(probar(&d, Fase::Restaurando(sig)).is_err());
        }
        // Deshacer: al origen y solo antes de `hecha`; a volviendo, solo tras `hecha`.
        assert_eq!(
            probar(&d, Fase::Colocado(op())).is_ok(),
            *paso != Hecha,
            "{paso:?}"
        );
        assert!(
            probar(&d, Fase::Reposo).is_err(),
            "{paso:?}: origen colocada"
        );
        assert_eq!(
            probar(&d, Fase::Volviendo(op())).is_ok(),
            *paso == Hecha,
            "{paso:?}"
        );
        for f in [Fase::Preparando(op()), Fase::Colocando(op())] {
            assert!(probar(&d, f).is_err());
        }
        if *paso != Hecha {
            d.anotar(&ruta, restauracion(Colocada, pasos[i + 1]))
                .unwrap();
            assert_eq!(Diario::abrir(&ruta), Lectura::Valido(d.clone()));
        }
    }
    d.anotar(&ruta, Fase::Volviendo(op())).unwrap();
    d.anotar(&ruta, Fase::Reposo).unwrap();
    assert!(
        d.conservado(v("5.0.0")).is_none(),
        "vuelve a ser el ejecutable"
    );

    // Vuelta a mano desde reposo: origen manual; deshacer vuelve a reposo.
    let mut reposo = base.clone();
    reposo.transitar(Fase::Reposo).unwrap();
    assert!(probar(&reposo, restauracion(Colocada, Copiar)).is_err());
    let d = probar(&reposo, restauracion(Manual, Copiar)).unwrap();
    assert!(probar(&d, Fase::Colocado(op())).is_err());
    assert!(probar(&d, Fase::Reposo).is_ok());
    // Desde fases intermedias no se empieza a restaurar.
    for desde in [
        Fase::Preparando(op()),
        Fase::Colocando(op()),
        Fase::Volviendo(op()),
    ] {
        let mut x = base.clone();
        x.fase = desde;
        assert!(probar(&x, restauracion(Colocada, Copiar)).is_err());
    }
}

#[test]
fn forma_estricta_de_lo_nuevo() {
    let c = Carpeta::nueva();
    let (mut d, ruta) = colocado(&c, true);
    d.anotar(
        &ruta,
        restauracion(Origen::Colocada, PasoRestauracion::Copiar),
    )
    .unwrap();
    let texto = d.a_texto().unwrap();
    assert_eq!(Diario::leer(texto.as_bytes()).unwrap(), d, "ida y vuelta");
    type Esperado = fn(&ErrorDiario) -> bool;
    let casos: [(String, Esperado); 6] = [
        (texto.replace("\"restaurando\"", "\"colocado\""), |e| {
            matches!(
                e,
                ErrorDiario::CampoFueraDeFase {
                    campo: "restauracion"
                }
            )
        }),
        (
            texto.replace("\"paso\": \"copiar\"", "\"paso\": \"saltar\""),
            |e| matches!(e, ErrorDiario::FaseDesconocida { .. }),
        ),
        (
            texto.replace("\"origen\": \"colocada\"", "\"origen\": \"x\""),
            |e| matches!(e, ErrorDiario::FaseDesconocida { .. }),
        ),
        (texto.replace("\"apartado\": 0", "\"apartado\": -1"), |e| {
            matches!(e, ErrorDiario::Campo(ErrorCampo::FueraDeRango { .. }))
        }),
        (
            texto.replacen(
                &format!("\"ruta\": {}", json_texto(copia(&c).copia())),
                "\"ruta\": \"relativa.db\"",
                1,
            ),
            |e| matches!(e, ErrorDiario::RutaInvalida { .. }),
        ),
        (
            texto.replace(
                "\"base\": null",
                "\"base\": {\"esquema_max\": 2, \"copia\": null}",
            ),
            |e| matches!(e, ErrorDiario::CampoFueraDeFase { campo: "base" }),
        ),
    ];
    for (t, esperado) in casos {
        assert_ne!(t, texto, "el caso debía cambiar el texto");
        let e = Diario::leer(t.as_bytes()).unwrap_err();
        assert!(esperado(&e), "{e:?}\n{t}");
    }
    // `restaurando` sin el campo.
    let sin = texto.replacen("\"restauracion\": {", "\"restauracion\": null, \"x\": {", 1);
    assert!(Diario::leer(sin.as_bytes()).is_err());
}

/// Una ruta como texto JSON, con sus escapes (las de Windows llevan `\`).
fn json_texto(ruta: &std::path::Path) -> String {
    crate::json::escribir_sangrado(&crate::json::Valor::Texto(
        ruta.to_string_lossy().into_owned(),
    ))
    .unwrap()
}

/// Un diario que no cabría en el tope no se escribe (no se podría volver a leer).
#[test]
fn no_escribe_un_diario_mayor_que_el_tope() {
    let c = Carpeta::nueva();
    let ruta = ruta_en(c.ruta());
    let mut d = Diario::vacio();
    let largo = "y".repeat(base::MAX_RUTA - c.ruta().as_os_str().len() - 32);
    for i in 0..MAX_CONSERVADOS {
        let dir = c.ruta().join(format!("{i}"));
        d.conservados.push(Conservado {
            version: Version::nueva(4, 0, i as u32),
            huella: h(5),
            esquema_max: Some(2),
            copia: Some(
                CopiaBase::nueva(dir.join(&largo), dir.join(format!("{largo}.c")), h(6)).unwrap(),
            ),
        });
    }
    assert_eq!(d.a_texto(), Err(ErrorDiario::DemasiadoGrande));
    assert!(d.guardar(&ruta).is_err());
    assert_eq!(Diario::abrir(&ruta), Lectura::Ausente);
}
