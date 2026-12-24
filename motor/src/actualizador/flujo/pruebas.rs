//! Pruebas del flujo con puertos falsos sobre una instalación real en disco: el orden exacto del
//! camino feliz, cada desenlace sin tocar nada, cada fallo de la prueba del nuevo con su vuelta
//! completa, la vuelta que no se puede completar, el cerrojo, `--volver` y `--recuperar`. Cada
//! prueba dice qué regla caza.

use super::pruebas_comunes::*;
use super::{Desenlace, Modo};
use crate::actualizador::cache;
use crate::actualizador::cerrojo;
use crate::actualizador::diario::Fase;
use crate::almacen::esquema::pruebas_copia_previa::memorias;
use crate::almacen::esquema::VERSION_MAXIMA;

const SUBE: u32 = VERSION_MAXIMA + 1;

fn actualizar() -> Modo {
    Modo::Actualizar(None)
}

/// El orden entero de una actualización que sube el esquema. Caza cualquier reordenación: parar
/// después de colocar, copiar la base tarde, confirmar antes de probar, limpiar antes de
/// confirmar, lanzar `instalar` con el cerrojo tomado o antes de confirmar.
#[test]
fn orden_exacto_del_camino_feliz_con_copia_previa() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(SUBE);
    let d = b.correr(actualizar(), &mut p);
    assert_eq!(
        d,
        Desenlace::Actualizada {
            anterior: v("5.0.0"),
            nueva: v("5.1.0"),
            proto_cambia: false,
            avisos: Vec::new()
        },
        "{:?}",
        p.registro
    );
    assert_eq!(
        p.registro,
        [
            "hito:Recuperado",
            "consultar None",
            "hito:Consultado",
            "hito:Preparando",
            "bajar",
            "hito:Descargado",
            "hito:Verificado",
            "confirmar",
            "parar",
            "hito:DemonioParado",
            "hito:BaseAnotada",
            "hito:Colocado",
            "migrar",
            "hito:Migrada",
            "arrancar",
            "hito:DemonioArrancado",
            "hito:Confirmado",
            "hito:Limpiado",
            "hito:CerrojoSoltado",
            "instalar",
            "hito:Instalado",
        ]
    );
    assert_eq!(b.instalado(), NUEVO);
    assert_eq!(
        std::fs::read_to_string(b.bin.conservado(v("5.0.0"))).unwrap(),
        ANTERIOR
    );
    let diario = b.diario();
    assert_eq!(*diario.fase(), Fase::Reposo);
    let conservado = diario.conservado(v("5.0.0")).unwrap();
    assert!(
        conservado.copia.is_some(),
        "el esquema sube: copia obligatoria"
    );
    assert_eq!(conservado.esquema_max, Some(VERSION_MAXIMA));
    assert_eq!(diario.mayor_vista(), Some(v("5.1.0")));
    assert_eq!(b.esquema(), Some(SUBE));
    assert_eq!(memorias(&b.base()), MEMORIAS);
    let c = cache::leer(&b.inst().cache).unwrap();
    assert_eq!((c.actual, c.ultima), (Some(v("5.1.0")), Some(v("5.1.0"))));
    assert!(!b.bin.nuevo(v("5.1.0")).exists());
    assert_eq!(d.codigo(), 0);
}

/// Sin subir el esquema no se copia la base (y sin base no hay migración que pedir).
#[test]
fn sin_subir_el_esquema_ni_base_no_hay_copia_ni_migracion() {
    let b = Banco::nuevo(false);
    let mut p = b.falsos(VERSION_MAXIMA);
    assert!(matches!(
        b.correr(actualizar(), &mut p),
        Desenlace::Actualizada { .. }
    ));
    assert!(!p.registro.contains(&"migrar".to_string()));
    assert!(b.diario().conservado(v("5.0.0")).unwrap().copia.is_none());
}

/// Caza: instalar algo cuando la publicada no es mayor que la instalada.
#[test]
fn ya_al_dia_no_toca_nada() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(VERSION_MAXIMA);
    p.release = Some(release("5.0.0", VERSION_MAXIMA, ANTERIOR));
    assert_eq!(b.correr(actualizar(), &mut p), Desenlace::AlDia(v("5.0.0")));
    assert_eq!(p.efectos(), ["consultar None"]);
    assert_eq!(b.instalado(), ANTERIOR);
    assert_eq!(b.fase(), Fase::Reposo);
}

/// Caza: saltarse la regla anti-retroceso, o anotar la vista ANTES de comprobarla (rebajaría la
/// mayor vista). Una versión pedida expresamente sí se instala.
#[test]
fn el_retroceso_se_rechaza_antes_de_anotar_la_vista() {
    let b = Banco::nuevo(true);
    // Una pasada ve publicada la 5.2.0 y no llega a instalarla.
    let mut p = b.falsos(VERSION_MAXIMA);
    p.release = Some(release("5.2.0", VERSION_MAXIMA, "exe 5.2.0"));
    p.fallos.push(Fallo::Bajar);
    assert!(matches!(
        b.correr(actualizar(), &mut p),
        Desenlace::SinTocar(_)
    ));
    assert_eq!(b.diario().mayor_vista(), Some(v("5.2.0")));
    // Después «la última» es la 5.1.0: repetición de una release vieja.
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(actualizar(), &mut p);
    let Desenlace::SinTocar(m) = &d else {
        panic!("{d:?}")
    };
    assert!(m.contains("anterior a otra ya vista"), "{m}");
    assert_eq!(p.efectos(), ["consultar None"]);
    assert_eq!(b.diario().mayor_vista(), Some(v("5.2.0")));
    assert_eq!(b.instalado(), ANTERIOR);
    // Pedida expresamente, se instala.
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(Modo::Actualizar(Some(v("5.1.0"))), &mut p);
    assert!(matches!(d, Desenlace::Actualizada { .. }), "{d:?}");
    assert!(p.registro.iter().any(|r| r.starts_with("consultar Some")));
}

/// Pedir una versión que no es mayor que la instalada no es una vuelta encubierta.
#[test]
fn version_pedida_no_mayor_se_rechaza() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(VERSION_MAXIMA);
    p.release = Some(release("5.0.0", VERSION_MAXIMA, ANTERIOR));
    let d = b.correr(Modo::Actualizar(Some(v("5.0.0"))), &mut p);
    let Desenlace::SinTocar(m) = &d else {
        panic!("{d:?}")
    };
    assert!(m.contains("--volver"), "{m}");
    assert_eq!(d.codigo(), 3);
}

/// Todo fallo ANTES de colocar termina con código 3, `bin/engram` intacto, el diario en reposo,
/// sin el nuevo a medias y con el demonio de vuelta si se llegó a parar.
#[test]
fn los_fallos_antes_de_colocar_no_tocan_nada() {
    for fallo in [
        Some(Fallo::Consultar),
        Some(Fallo::Bajar),
        Some(Fallo::VersionDescargada),
        Some(Fallo::PararDemonio),
        None, // el usuario no confirma
    ] {
        let b = Banco::nuevo(true);
        let mut p = b.falsos(SUBE);
        match fallo {
            Some(f) => p.fallos.push(f),
            None => p.responder = false,
        }
        let d = b.correr(actualizar(), &mut p);
        assert!(matches!(d, Desenlace::SinTocar(_)), "{fallo:?}: {d:?}");
        assert_eq!(d.codigo(), 3);
        assert_eq!(b.instalado(), ANTERIOR, "{fallo:?}");
        assert_eq!(b.fase(), Fase::Reposo, "{fallo:?}");
        assert!(!b.bin.nuevo(v("5.1.0")).exists(), "{fallo:?}");
        assert_eq!(b.esquema(), Some(VERSION_MAXIMA));
        if fallo.is_none() {
            assert!(
                !p.registro.contains(&"parar".to_string()),
                "parar sin confirmar"
            );
        }
        assert!(p.violaciones().is_empty(), "{:?}", p.registro);
    }
}

/// Caza: colocar sin copia previa cuando el esquema sube. Sin copia se abandona ANTES de tocar el
/// ejecutable y el demonio parado se vuelve a arrancar.
#[test]
fn sin_copia_previa_no_se_coloca() {
    let b = Banco::nuevo(true);
    // Un fichero donde iría la carpeta de la copia: la copia no se puede hacer.
    std::fs::write(b.datos().join("pre-5.0.0"), "estorbo").unwrap();
    let mut p = b.falsos(SUBE);
    let d = b.correr(actualizar(), &mut p);
    let Desenlace::SinTocar(m) = &d else {
        panic!("{d:?}")
    };
    assert!(m.contains("sin copia previa"), "{m}");
    assert_eq!(b.instalado(), ANTERIOR);
    assert_eq!(b.fase(), Fase::Reposo);
    assert!(!p.registro.contains(&"hito:Colocado".to_string()));
    let efectos = p.efectos();
    assert_eq!(efectos.last(), Some(&"arrancar"), "{efectos:?}");
}

/// Cada fallo de la prueba del nuevo vuelve ENTERO: ejecutable anterior, base restaurada si se
/// migró, demonio arrancado, diario en reposo; código 1.
#[test]
fn cada_prueba_fallida_vuelve_entera_con_codigo_1() {
    for fallo in [
        Fallo::ColocadoNoArranca,
        Fallo::Migrar,
        Fallo::ArrancarDemonio,
        Fallo::DemonioOtraVersion,
    ] {
        let b = Banco::nuevo(true);
        let mut p = b.falsos(SUBE);
        p.fallos.push(fallo);
        let d = b.correr(actualizar(), &mut p);
        assert!(matches!(d, Desenlace::Vuelta { .. }), "{fallo:?}: {d:?}");
        assert_eq!(d.codigo(), 1);
        assert_eq!(b.instalado(), ANTERIOR, "{fallo:?}");
        assert_eq!(b.fase(), Fase::Reposo, "{fallo:?}");
        assert_eq!(b.esquema(), Some(VERSION_MAXIMA), "{fallo:?}");
        assert_eq!(memorias(&b.base()), MEMORIAS, "{fallo:?}");
        assert!(!p.registro.contains(&"hito:Confirmado".to_string()));
        assert!(p.registro.contains(&"hito:Vuelto".to_string()));
        let efectos = p.efectos();
        assert_eq!(efectos.last(), Some(&"arrancar"), "{fallo:?}: {efectos:?}");
        assert!(!p.registro.contains(&"instalar".to_string()));
        assert!(p.violaciones().is_empty(), "{:?}", p.registro);
    }
}

/// La vuelta que no puede completarse (base migrada sin copia verificada) da código 2 con la
/// orden manual exacta, y deja el nuevo en su sitio (no se vuelve a ciegas).
#[test]
fn la_vuelta_que_no_se_completa_da_2_con_la_orden() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(SUBE);
    p.fallos
        .extend([Fallo::MigrarYPerderCopia, Fallo::ArrancarDemonio]);
    let d = b.correr(actualizar(), &mut p);
    let Desenlace::Manual { motivo, orden } = &d else {
        panic!("{d:?}")
    };
    assert!(motivo.contains("copia previa verificada"), "{motivo}");
    assert!(orden.contains("actualizar --recuperar"), "{orden}");
    assert_eq!(d.codigo(), 2);
    assert_eq!(b.instalado(), NUEVO);
}

/// `instalar --apply` que falla es un aviso: la versión nueva ya está probada y confirmada.
#[test]
fn instalar_fallido_es_un_aviso() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(VERSION_MAXIMA);
    p.fallos.push(Fallo::Instalar);
    let d = b.correr(actualizar(), &mut p);
    let Desenlace::Actualizada { avisos, .. } = &d else {
        panic!("{d:?}")
    };
    // La raíz de la prueba no está en el PATH: la orden sale con la ruta completa.
    assert!(
        avisos[0].contains("instalar --apply") && !avisos[0].contains("`engram instalar"),
        "{avisos:?}"
    );
    assert_eq!(d.codigo(), 0);
}

/// Una segunda pasada a la vez se rechaza en el acto, sin efectos.
#[test]
fn una_segunda_pasada_a_la_vez_la_rechaza_el_cerrojo() {
    let b = Banco::nuevo(true);
    let _otra = cerrojo::tomar(&b.datos()).unwrap();
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(actualizar(), &mut p);
    let Desenlace::SinTocar(m) = &d else {
        panic!("{d:?}")
    };
    assert!(m.contains("en curso"), "{m}");
    assert!(p.registro.is_empty());
}

/// Caza: una vuelta manual que restaura la copia (perdiendo datos) sin confirmación expresa. Sin
/// confirmar no se para nada; confirmada, restaura y vuelve.
#[test]
fn volver_a_mano_exige_confirmar_si_hay_que_restaurar() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(SUBE);
    assert!(matches!(
        b.correr(actualizar(), &mut p),
        Desenlace::Actualizada { .. }
    ));
    let mut p = b.falsos(SUBE);
    let d = b.correr(Modo::Volver { confirmada: false }, &mut p);
    let Desenlace::SinTocar(m) = &d else {
        panic!("{d:?}")
    };
    assert!(m.contains("confirmarlo"), "{m}");
    assert!(!p.registro.contains(&"parar".to_string()));
    assert_eq!(b.instalado(), NUEVO);
    assert_eq!(b.esquema(), Some(SUBE));

    let mut p = b.falsos(SUBE);
    let d = b.correr(Modo::Volver { confirmada: true }, &mut p);
    assert_eq!(
        d,
        Desenlace::VueltaManual {
            desde: v("5.1.0"),
            a: v("5.0.0"),
            avisos: Vec::new()
        },
        "{:?}",
        p.registro
    );
    assert_eq!(b.instalado(), ANTERIOR);
    assert_eq!(b.esquema(), Some(VERSION_MAXIMA));
    assert_eq!(memorias(&b.base()), MEMORIAS);
    assert_eq!(b.fase(), Fase::Reposo);
}

/// Sin migración de por medio, volver a mano no pide confirmación de restaurar.
#[test]
fn volver_a_mano_sin_migracion() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(VERSION_MAXIMA);
    assert!(matches!(
        b.correr(actualizar(), &mut p),
        Desenlace::Actualizada { .. }
    ));
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(Modo::Volver { confirmada: false }, &mut p);
    assert!(matches!(d, Desenlace::VueltaManual { .. }), "{d:?}");
    assert_eq!(b.instalado(), ANTERIOR);
    // Ya no hay nada conservado más allá del 5.1.0 retirado: otra vuelta no tiene adónde ir.
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(Modo::Volver { confirmada: false }, &mut p);
    assert!(matches!(d, Desenlace::SinTocar(_)), "{d:?}");
}

/// `--recuperar` lanzado desde el conservado cuando falta `bin/engram` (corte a mitad de colocar):
/// devuelve el anterior. Y actualizar desde un ejecutable que no es el instalado se niega.
#[test]
fn recuperar_desde_el_conservado_sin_bin_engram() {
    let b = Banco::nuevo(true);
    let mut p = b.falsos(SUBE);
    // Corte justo tras anotar la base: el nuevo está en bin/ y el diario en `preparando`.
    p.corte_en = Some(7);
    assert_eq!(b.correr(actualizar(), &mut p), Desenlace::Cortada);
    assert_eq!(
        p.registro.last().map(String::as_str),
        Some("hito:BaseAnotada")
    );
    // Lo que deja un corte a mitad de colocar en Windows: `colocando` anotado y el anterior ya
    // apartado como conservado, sin `bin/engram`.
    let mut d = b.diario();
    let Fase::Preparando(op) = *d.fase() else {
        panic!("{:?}", d.fase())
    };
    let ruta = crate::actualizador::diario::ruta_en(&b.datos());
    d.anotar(&ruta, Fase::Colocando(op)).unwrap();
    std::fs::rename(b.bin.ejecutable(), b.bin.conservado(v("5.0.0"))).unwrap();

    let mut inst = b.inst();
    inst.en_marcha = b.bin.conservado(v("5.0.0"));
    let mut p = b.falsos(SUBE);
    assert!(matches!(
        super::ejecutar(&inst, actualizar(), &mut p),
        Desenlace::SinTocar(_)
    ));
    let mut p = b.falsos(SUBE);
    let d = super::ejecutar(&inst, Modo::Recuperar, &mut p);
    assert_eq!(d, Desenlace::Recuperada, "{:?}", p.registro);
    assert_eq!(b.instalado(), ANTERIOR);
    assert_eq!(b.fase(), Fase::Reposo);
    assert!(
        !b.bin.nuevo(v("5.1.0")).exists(),
        "el nuevo abandonado es basura"
    );
}

/// Un ejecutable que no es el instalado (otra ruta y otro contenido) no actualiza.
#[test]
fn actualizar_exige_ser_el_instalado() {
    let b = Banco::nuevo(true);
    let otro = b.bin.carpeta().join("copia-engram.exe");
    std::fs::write(&otro, "exe 4.0.0").unwrap();
    let mut inst = b.inst();
    inst.en_marcha = otro.clone();
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = super::ejecutar(&inst, actualizar(), &mut p);
    assert!(
        matches!(&d, Desenlace::SinTocar(m) if m.contains("no es el instalado")),
        "{d:?}"
    );
    // Con el mismo contenido sí (otra ruta al mismo ejecutable).
    std::fs::write(&otro, ANTERIOR).unwrap();
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = super::ejecutar(&inst, actualizar(), &mut p);
    assert!(matches!(d, Desenlace::Actualizada { .. }), "{d:?}");
}

/// Pone un diario ilegible en la instalación y devuelve su ruta.
fn diario_ilegible(b: &Banco) -> std::path::PathBuf {
    let ruta = crate::actualizador::diario::ruta_en(&b.datos());
    std::fs::write(&ruta, b"{\"fase\":\"basura\"").unwrap();
    ruta
}

/// Causa raíz: con el diario ilegible `--recuperar` devolvía la orden `--recuperar` (circular) y no
/// había salida. Con `bin/engram` sano ahora aparta el diario sin borrarlo y deja el reposo.
#[test]
fn recuperar_aparta_el_diario_ilegible_si_bin_engram_arranca() {
    let b = Banco::nuevo(true);
    let ruta = diario_ilegible(&b);
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(Modo::Recuperar, &mut p);
    let Desenlace::RecuperadaSinDiario { diario } = &d else {
        panic!("{d:?}")
    };
    assert_eq!(std::fs::read(diario).unwrap(), b"{\"fase\":\"basura\"");
    assert!(!ruta.exists(), "el diario ilegible ya no está en su sitio");
    assert_eq!(b.fase(), Fase::Reposo);
    assert_eq!(b.instalado(), ANTERIOR);
    assert_eq!(d.codigo(), 0);
    assert_eq!(
        crate::actualizador::diario::Apertura::en(&b.datos()),
        crate::actualizador::diario::Apertura::Permitida
    );
}

/// Sin `bin/engram` sano no se aparta nada; con un conservado que arranca, el paso manual es
/// copiarlo y NO la orden `--recuperar` (que volvería a fallar igual).
#[test]
fn recuperar_con_diario_ilegible_y_bin_roto_da_el_paso_manual_desde_el_conservado() {
    let b = Banco::nuevo(true);
    let ruta = diario_ilegible(&b);
    std::fs::write(b.bin.ejecutable(), "no arranca").unwrap();
    std::fs::write(b.bin.conservado(v("5.0.0")), ANTERIOR).unwrap();
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(Modo::Recuperar, &mut p);
    let Desenlace::Manual { motivo, orden } = &d else {
        panic!("{d:?}")
    };
    assert!(ruta.exists(), "no se retira nada sin ejecutable sano");
    assert!(orden.contains("engram-anterior-5.0.0"), "{orden}");
    assert!(!orden.contains("actualizar --recuperar"), "{orden}");
    assert!(motivo.contains("bin/engram no arranca"), "{motivo}");
    assert_eq!(d.codigo(), 2);
}

/// Ni `bin/engram` ni conservado: el paso manual es reinstalar, también sin consejo circular.
#[test]
fn recuperar_con_diario_ilegible_sin_ningun_ejecutable_manda_a_reinstalar() {
    let b = Banco::nuevo(true);
    let ruta = diario_ilegible(&b);
    std::fs::remove_file(b.bin.ejecutable()).unwrap();
    let mut inst = b.inst();
    // Corre desde una copia fuera de `bin/engram`, como un conservado lanzado a mano.
    let otro = b.bin.conservado(v("4.0.0"));
    std::fs::write(&otro, "exe 4.0.0").unwrap();
    inst.en_marcha = otro.clone();
    std::fs::remove_file(&otro).unwrap();
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = super::ejecutar(&inst, Modo::Recuperar, &mut p);
    let Desenlace::Manual { orden, .. } = &d else {
        panic!("{d:?}")
    };
    assert!(ruta.exists());
    assert!(orden.contains("instalar --en"), "{orden}");
    assert!(!orden.contains("actualizar --recuperar"), "{orden}");
}

/// Actualizar con el diario ilegible no lo toca: manda a `--recuperar`, que ahora sí actúa.
#[test]
fn actualizar_con_diario_ilegible_manda_a_recuperar_sin_tocarlo() {
    let b = Banco::nuevo(true);
    let ruta = diario_ilegible(&b);
    let mut p = b.falsos(VERSION_MAXIMA);
    let d = b.correr(actualizar(), &mut p);
    let Desenlace::Manual { orden, .. } = &d else {
        panic!("{d:?}")
    };
    assert!(orden.ends_with("actualizar --recuperar"), "{orden}");
    assert!(ruta.exists());
}
