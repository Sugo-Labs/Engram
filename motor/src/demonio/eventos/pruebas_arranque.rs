//! El bloque de arranque contra un almacén REAL y el ADN real: qué entra bajo el tope de 9 800
//! unidades, en qué orden y qué deja como línea índice cuando una sección no cabe.
//!
//! La paridad con Node no puede cubrir esto (el oráculo apaga los avisos y no siembra pendientes
//! ni handoffs junto a los reflejos reales); aquí solo el reparto del espacio.

use super::arranque::{arrancar, Arranque};
use super::zona::zona_del_usuario;
use super::{session_start, EntornoEvento, Entrada};
use crate::almacen::memorias::{alta, NuevaMemoria};
use crate::almacen::pendientes::handoff::guardar_handoff;
use crate::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use crate::almacen::pruebas_comunes::{vector_de_semilla, Carpeta};
use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
use crate::compat_js::longitud_utf16;
use crate::config::Config;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::EntornoHerramientas;
use crate::json::leer;
use std::path::PathBuf;
use std::sync::Mutex;

const T0: i64 = 1_780_000_000_000;
const DIA_MS: i64 = 86_400_000;
const TOPE: usize = 9_800;
const AMBITO: &str = "proyecto-a";
/// Un trozo que solo aparece en el bloque de reflejos del ADN real.
const MARCA_DE_REFLEJOS: &str = "REFLEJOS DE SUGO ENGRAM";
const LINEA_DE_UN_TRASPASO_QUE_NO_CABE: &str =
    "🔄 Hay un traspaso de este proyecto que no cabe aquí → `handoff get`";

/// Una raíz con el ADN real y una base nueva, cada una en su carpeta temporal.
struct Banco {
    _carpeta: Carpeta,
    raiz: PathBuf,
    base: Mutex<Almacen>,
}

fn largo(t: &str) -> usize {
    longitud_utf16(t)
}

impl Banco {
    fn nuevo() -> Banco {
        let carpeta = Carpeta::nueva();
        let raiz = carpeta.fichero("raiz");
        std::fs::create_dir_all(raiz.join("recursos")).unwrap();
        std::fs::create_dir_all(raiz.join("data")).unwrap();
        // Como la deja el instalador: abierta, su aviso ocuparía el hueco que miden estas pruebas.
        #[cfg(unix)]
        for cerrada in [raiz.clone(), raiz.join("data")] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(cerrada, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let adn_real = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../recursos/adn.json");
        std::fs::copy(adn_real, raiz.join("recursos/adn.json")).unwrap();
        let (almacen, _) = Almacen::abrir(Opciones {
            ruta: carpeta.fichero("arranque.db"),
            perfil: PERFIL_POR_DEFECTO,
            estricto: false,
            sincronizacion: Sincronizacion::Normal,
            modo: ModoAlmacen::Demonio,
            reloj: || T0,
        })
        .unwrap();
        Banco {
            _carpeta: carpeta,
            raiz,
            base: Mutex::new(almacen),
        }
    }

    /// Un banco cuyo ADN lleva un reflejo de relleno que deja unos `libre` caracteres bajo el tope
    /// tras los reflejos y el puntero: así una sección que no cabe se ejercita sin depender de
    /// cuánto crezca el ADN real.
    fn con_hueco(libre: usize) -> Banco {
        let banco = Banco::nuevo();
        let adn = banco.raiz.join("recursos/adn.json");
        let original = std::fs::read_to_string(&adn).unwrap();
        let con_relleno = |n: usize| {
            let fila = format!(
                r#""reflejos": [{{"id":"adn-900","trigger":"Relleno","lesson":"{}","adn_version":"1.28","topic":"prueba","evidence":"prueba"}},"#,
                "x".repeat(n)
            );
            std::fs::write(&adn, original.replacen(r#""reflejos": ["#, &fila, 1)).unwrap();
            TOPE - largo(&banco.arranque("startup", T0, &[]))
        };
        // El hueco baja una unidad por cada carácter de relleno: con una medida basta.
        let con_uno = con_relleno(1);
        let obtenido = con_relleno(1 + con_uno - libre);
        assert_eq!(
            obtenido, libre,
            "el relleno no estrecha el hueco como se espera"
        );
        banco
    }

    /// El aviso del traspaso de marca: el proyecto aún registra la clave MCP vieja.
    fn con_aviso_de_traspaso(self) -> Banco {
        std::fs::write(
            self.raiz.join(".mcp.json"),
            r#"{"mcpServers":{"miura-recall":{}}}"#,
        )
        .unwrap();
        self
    }

    /// Una versión nueva en la caché local: el aviso de versión, que no toca la red.
    fn con_aviso_de_version(self) -> Banco {
        std::fs::write(
            self.raiz.join("data/update-check.json"),
            r#"{"checked_at":1,"current":"4.22.1","latest":"v999.0.0","error":null}"#,
        )
        .unwrap();
        self
    }

    fn pendiente(&self, trigger: &str, lesson: &str, ambito: Option<&str>) {
        let vector = vector_de_semilla(trigger.len() as i64, PERFIL_POR_DEFECTO.dimension);
        self.base
            .lock()
            .unwrap()
            .escribir(|t| {
                insertar_pendiente(
                    t,
                    &NuevaPendiente {
                        trigger,
                        lesson: Some(lesson),
                        cue_kind: "event",
                        project_scope: ambito,
                        vector: &vector,
                        ..NuevaPendiente::default()
                    },
                )
            })
            .unwrap();
    }

    fn handoff(&self, resumen: &str, detalle: &str, ambito: Option<&str>) {
        self.base
            .lock()
            .unwrap()
            .escribir(|t| guardar_handoff(t, resumen, Some(detalle), ambito))
            .unwrap();
    }

    fn memoria(&self, trigger: &str, lesson: &str, topic: &str) {
        let m = NuevaMemoria {
            trigger: trigger.into(),
            lesson: lesson.into(),
            topic: Some(topic.into()),
            vector: vector_de_semilla(trigger.len() as i64, PERFIL_POR_DEFECTO.dimension),
            ..NuevaMemoria::default()
        };
        self.base.lock().unwrap().escribir(|t| alta(t, &m)).unwrap();
    }

    /// El bloque que inyecta `session_start` con `source`, a `ahora` ms y con la config extra.
    fn arranque(&self, source: &str, ahora: i64, extra: &[(&str, &str)]) -> String {
        let p = leer(&format!(
            r#"{{"source":"{source}","session_id":"sesion-de-prueba"}}"#
        ))
        .unwrap();
        self.en_evento(ahora, extra, |e| {
            session_start(
                e,
                &Entrada {
                    payload: Some(&p),
                    client_id: Some("claude-code"),
                    ..Entrada::default()
                },
            )
        })
    }

    /// El bloque del carril sin tope, con las preferencias en línea al final.
    fn arranque_en_linea(&self) -> String {
        self.en_evento(T0, &[], |e| {
            let a = Arranque {
                prefs_inline: true,
                ..Arranque::de_turno("sesion-en-linea".to_string())
            };
            arrancar(e, &a).texto
        })
    }

    fn en_evento<T>(
        &self,
        ahora: i64,
        extra: &[(&str, &str)],
        con: impl FnOnce(&EntornoEvento<'_, Mutex<Almacen>>) -> T,
    ) -> T {
        let mut pares = vec![("ENGRAM_PROJECT_SCOPE", AMBITO)];
        pares.extend_from_slice(extra);
        let config = Config::desde_pares(pares);
        let herramientas = EntornoHerramientas::nuevo(&config, None, None);
        let e = EntornoEvento::nuevo(
            &self.base,
            &herramientas,
            &config,
            &self.raiz,
            &self.raiz,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            ahora,
            zona_del_usuario(&config, ahora),
        );
        con(&e)
    }
}

/// Una pendiente propia de unos 450 caracteres (trigger y detalle distintos).
fn pendiente_de_relleno(b: &Banco, i: usize) {
    b.pendiente(
        &format!("Pendiente número {i}: revisar el reparto del arranque del proyecto"),
        &format!(
            "Detalle de la pendiente {i}: {}",
            "texto de relleno ".repeat(20)
        ),
        Some(AMBITO),
    );
}

#[test]
fn con_reflejos_y_avisos_las_pendientes_propias_entran_y_el_total_cabe() {
    let b = Banco::nuevo()
        .con_aviso_de_version()
        .con_aviso_de_traspaso();
    for i in 0..3 {
        pendiente_de_relleno(&b, i);
    }
    let t = b.arranque("startup", T0, &[]);
    assert!(t.contains(MARCA_DE_REFLEJOS), "faltan los reflejos");
    // Con los reflejos del ADN real y los dos avisos caben enteras dos; la tercera se cuenta.
    for i in 0..2 {
        assert!(t.contains(&format!("Pendiente número {i}")), "{t}");
    }
    assert!(t.contains("+1 pendientes más"), "{t}");
    assert!(largo(&t) <= TOPE, "el bloque mide {}", largo(&t));
}

/// El aviso de seguridad no compite por el hueco: con las pendientes llenando el bloque sigue
/// entrando, y con la carpeta cerrada no cambia ni un carácter.
#[cfg(unix)]
#[test]
fn la_carpeta_abierta_llega_aunque_las_pendientes_llenen_el_bloque() {
    use std::os::unix::fs::PermissionsExt;
    let b = Banco::nuevo();
    for i in 0..3 {
        pendiente_de_relleno(&b, i);
    }
    let datos = b.raiz.join("data");
    let poner = |modo: u32| {
        std::fs::set_permissions(&datos, std::fs::Permissions::from_mode(modo)).unwrap();
    };
    let cerrada = b.arranque("startup", T0, &[]);
    assert!(!cerrada.contains("🔒"), "{cerrada}");

    poner(0o755);
    let abierta = b.arranque("startup", T0, &[]);
    assert!(
        abierta.contains("la carpeta está abierta a otras cuentas")
            && abierta.contains(&*datos.to_string_lossy())
            && abierta.contains("`engram instalar --apply`"),
        "{abierta}"
    );
    assert!(largo(&abierta) <= TOPE, "mide {}", largo(&abierta));
    for interruptor in [
        "ENGRAM_DISABLE_UPDATE_CHECK",
        "ENGRAM_DISABLE_STARTUP_NOTICES",
    ] {
        let callada = b.arranque("startup", T0, &[(interruptor, "1")]);
        assert_eq!(callada, cerrada, "{interruptor}");
    }

    poner(0o700);
    assert_eq!(b.arranque("startup", T0, &[]), cerrada);
}

#[test]
fn las_pendientes_propias_que_no_caben_dejan_su_linea_indice() {
    let b = Banco::con_hueco(200);
    for i in 0..4 {
        pendiente_de_relleno(&b, i);
    }
    let t = b.arranque("startup", T0, &[]);
    assert!(
        t.contains("📋 4 pendientes en este proyecto → `pending list`"),
        "{t}"
    );
    assert!(!t.contains("Pendiente número"), "{t}");
    assert!(largo(&t) <= TOPE);
}

#[test]
fn una_sola_pendiente_que_no_cabe_se_dice_en_singular() {
    let b = Banco::con_hueco(200);
    pendiente_de_relleno(&b, 0);
    let t = b.arranque("startup", T0, &[]);
    assert!(
        t.contains("📋 1 pendiente en este proyecto → `pending list`"),
        "{t}"
    );
}

#[test]
fn si_ni_la_linea_indice_cabe_no_sale_nada() {
    let b = Banco::con_hueco(20);
    pendiente_de_relleno(&b, 0);
    let t = b.arranque("startup", T0, &[]);
    assert!(!t.contains("📋"), "{t}");
    assert!(largo(&t) <= TOPE);
}

#[test]
fn el_handoff_propio_sale_y_el_de_otro_ambito_no_se_confunde_con_el() {
    let b = Banco::nuevo();
    b.handoff(
        "Retomar la migración del espejo",
        "Quedan dos pasos.",
        Some(AMBITO),
    );
    b.handoff(
        "Cosa de otro proyecto",
        "Detalle ajeno.",
        Some("proyecto-b"),
    );
    let t = b.arranque("startup", T0, &[]);
    assert!(t.contains("Retomar la migración del espejo"), "{t}");
    assert!(!t.contains("Sin traspaso en este proyecto"), "{t}");
    assert!(!t.contains("Cosa de otro proyecto"), "{t}");
}

#[test]
fn sin_handoff_propio_una_linea_nombra_los_vivos_de_otros_ambitos() {
    let b = Banco::nuevo();
    for nombre in ["uno", "dos", "tres", "cuatro", "cinco"] {
        b.handoff("Trabajo a medias", "d", Some(nombre));
    }
    let t = b.arranque("startup", T0, &[]);
    assert!(
        t.contains("🔄 Sin traspaso en este proyecto · 5 vivos en otros: ")
            && t.contains(" y 2 más → `handoff get` con `project_scope`"),
        "{t}"
    );
    // Se nombran tres y el resto se cuenta: «uno» a «tres» pueden salir en cualquier orden de
    // actualización, pero nunca más de tres nombres.
    let linea = t.lines().find(|l| l.contains("Sin traspaso")).unwrap();
    let nombres = linea
        .split("otros: ")
        .nth(1)
        .unwrap()
        .split(" y 2 más")
        .next()
        .unwrap();
    assert_eq!(nombres.split(", ").count(), 3, "{linea}");
}

#[test]
fn un_unico_handoff_ajeno_se_dice_en_singular() {
    let b = Banco::nuevo();
    b.handoff("Trabajo a medias", "d", Some("proyecto-b"));
    let t = b.arranque("startup", T0, &[]);
    assert!(
        t.contains("🔄 Sin traspaso en este proyecto · 1 vivo en otros: proyecto-b → `handoff get` con `project_scope`"),
        "{t}"
    );
}

#[test]
fn los_handoffs_caducados_no_cuentan_ni_como_propios_ni_como_ajenos() {
    let b = Banco::nuevo();
    b.handoff("Trabajo propio viejo", "d", Some(AMBITO));
    b.handoff("Trabajo ajeno viejo", "d", Some("proyecto-b"));
    // El plazo por defecto es de 14 días: 15 después, los dos están caducados.
    let t = b.arranque("startup", T0 + 15 * DIA_MS, &[]);
    assert!(!t.contains("Trabajo propio viejo"), "{t}");
    assert!(!t.contains("🔄"), "{t}");
}

#[test]
fn un_handoff_propio_que_no_cabe_deja_su_linea_indice() {
    let b = Banco::con_hueco(300);
    b.handoff(&"r".repeat(140), &"d".repeat(1_000), Some(AMBITO));
    let t = b.arranque("startup", T0, &[]);
    assert!(t.contains(LINEA_DE_UN_TRASPASO_QUE_NO_CABE), "{t}");
    assert!(!t.contains("Handoff de la sesión anterior"), "{t}");
    assert!(largo(&t) <= TOPE);
}

#[test]
fn un_handoff_propio_que_cabe_sale_entero_sin_linea_indice() {
    let b = Banco::nuevo();
    b.handoff("Handoff que cabe", "Detalle corto.", Some(AMBITO));
    let t = b.arranque("startup", T0, &[]);
    assert!(t.contains("Handoff de la sesión anterior"), "{t}");
    assert!(!t.contains(LINEA_DE_UN_TRASPASO_QUE_NO_CABE), "{t}");
}

#[test]
fn al_reanudar_no_hay_reflejos_pero_si_puntero_pendientes_y_handoff() {
    let b = Banco::nuevo();
    b.pendiente(
        "Pendiente de reanudar",
        "Detalle de reanudar.",
        Some(AMBITO),
    );
    b.handoff("Handoff de reanudar", "Detalle del handoff.", Some(AMBITO));
    let t = b.arranque("resume", T0, &[]);
    assert!(!t.contains(MARCA_DE_REFLEJOS), "{t}");
    assert!(
        t.starts_with("## 📂 Preferencias y ADN de referencia"),
        "{t}"
    );
    assert!(t.contains("Pendiente de reanudar"), "{t}");
    assert!(t.contains("Handoff de reanudar"), "{t}");
}

#[test]
fn al_iniciar_y_al_compactar_el_bloque_lleva_reflejos() {
    for source in ["startup", "compact"] {
        let t = Banco::nuevo().arranque(source, T0, &[]);
        assert!(t.contains(MARCA_DE_REFLEJOS), "{source}");
    }
}

#[test]
fn la_cabecera_de_depuracion_dice_si_hay_reflejos() {
    let cabecera = |source: &str| {
        let t = Banco::nuevo().arranque(source, T0, &[("ENGRAM_DEBUG_CONNECTION", "1")]);
        t.lines().next().unwrap().to_string()
    };
    assert!(cabecera("startup").contains("reflejos+prefs"));
    let reanudada = cabecera("resume");
    assert!(
        reanudada.contains("+prefs") && !reanudada.contains("reflejos"),
        "{reanudada}"
    );
}

#[test]
fn entre_los_reflejos_y_el_puntero_hay_un_solo_separador() {
    let t = Banco::nuevo().arranque("startup", T0, &[]);
    let i = t.find("## 📂 Preferencias").unwrap();
    let previo = &t[..i];
    assert_eq!(previo.matches("\n---\n").count(), 1, "{previo:?}");
    assert!(previo.ends_with("---\n\n"), "{previo:?}");
}

#[test]
fn el_arranque_no_lleva_los_avisos_de_mantenimiento_del_corpus() {
    let b = Banco::nuevo();
    b.memoria("Plantillas de la web A", "Regla uno.", "plantillas-sugo-ia");
    b.memoria(
        "Plantillas de la web B",
        "Regla dos.",
        "plantillas-sugo-ias",
    );
    b.memoria(
        "Revisar la release",
        "PENDIENTE de publicar la versión nueva.",
        "otro-tema",
    );
    let t = b.arranque("startup", T0, &[]);
    assert!(!t.contains("candidatos a fusión"), "{t}");
    assert!(!t.contains("memoria mal guardada"), "{t}");
}

#[test]
fn el_aviso_que_no_cabe_se_omite_entero() {
    let b = Banco::con_hueco(300)
        .con_aviso_de_version()
        .con_aviso_de_traspaso();
    b.pendiente("Pendiente corta", "Detalle corto.", Some(AMBITO));
    let t = b.arranque("startup", T0, &[]);
    assert!(t.contains("Pendiente corta"), "{t}");
    // Cada aviso mide más de 400: ninguno cabe en el hueco que dejan las pendientes.
    assert!(!t.contains("actualización disponible"), "{t}");
    assert!(!t.contains("Miura Recall"), "{t}");
    assert!(largo(&t) <= TOPE);
}

#[test]
fn con_hueco_para_uno_solo_entra_el_primero_que_cabe_y_el_otro_se_omite() {
    // 600 libres tras las pendientes: cabe un aviso (unos 480) pero no los dos.
    let b = Banco::con_hueco(600)
        .con_aviso_de_version()
        .con_aviso_de_traspaso();
    let t = b.arranque("startup", T0, &[]);
    let (traspaso, version) = (
        t.contains("Miura Recall"),
        t.contains("actualización disponible"),
    );
    assert!(traspaso ^ version, "debía entrar exactamente uno: {t}");
    assert!(largo(&t) <= TOPE);
}

#[test]
fn el_orden_es_reflejos_puntero_pendientes_handoff_avisos() {
    let b = Banco::nuevo().con_aviso_de_version();
    b.pendiente("Pendiente corta", "Detalle corto.", Some(AMBITO));
    b.handoff("Handoff corto", "Detalle corto.", Some(AMBITO));
    let t = b.arranque("startup", T0, &[]);
    let pos = |trozo: &str| {
        t.find(trozo)
            .unwrap_or_else(|| panic!("falta «{trozo}»: {t}"))
    };
    let orden = [
        pos(MARCA_DE_REFLEJOS),
        pos("## 📂 Preferencias"),
        pos("Pendiente corta"),
        pos("Handoff corto"),
        pos("actualización disponible"),
    ];
    assert!(orden.windows(2).all(|w| w[0] < w[1]), "{orden:?}");
}

/// Con la línea anterior llena, Markdown convierte un `---` en subrayado de encabezado.
#[test]
fn ninguna_raya_del_bloque_va_pegada_a_la_linea_anterior() {
    let b = Banco::nuevo()
        .con_aviso_de_version()
        .con_aviso_de_traspaso();
    b.pendiente("Pendiente de la raya", "detalle", Some(AMBITO));
    b.handoff("Handoff de la raya", "detalle", Some(AMBITO));
    for t in [b.arranque("startup", T0, &[]), b.arranque_en_linea()] {
        let lineas: Vec<&str> = t.lines().collect();
        for par in lineas.windows(2) {
            assert!(
                par[1] != "---" || par[0].is_empty(),
                "{:?} en:\n{t}",
                par[0]
            );
        }
        assert!(!t.contains("\n\n\n"), "{t}");
    }
}
