//! El traspaso contra un almacén real y el ADN real: cuándo llega, cuántas veces y cuánto ocupa.

use super::arranque::TOPE_DE_SALIDA;
use super::pendientes::pruebas::{Banco, PIE, T0, TITULAR};
use super::zona::{linea_de_hora, zona_del_usuario, ZonaDelUsuario};
use crate::almacen::pendientes::handoff::{guardar_handoff, limpiar_handoff, DETALLE_MAX};
use crate::almacen::pendientes::TRIGGER_MAX;
use crate::compat_js::longitud_utf16;
use crate::config::Config;
use crate::formato::agenda::{LINEA_DE_TRASPASO_QUE_NO_CABE, TOPE_DEL_BLOQUE};
use crate::hooks::genoma::{ruta_genoma, Genoma};

const DIA: i64 = 86_400_000;
const MENSAJE: &str = "Vamos a mirar el catálogo de productos";
const ENCABEZADO: &str = "## 🔄 Handoff de la sesión anterior";

impl Banco {
    /// Con el ADN real el arranque ocupa lo de verdad: un traspaso de tamaño máximo no cabe.
    fn con_adn() -> Banco {
        let b = Banco::nuevo();
        b.copiar_adn();
        b
    }

    fn traspaso(&self, resumen: &str, relleno: char) -> String {
        let detalle = relleno.to_string().repeat(DETALLE_MAX);
        self.base
            .lock()
            .unwrap()
            .escribir(|t| guardar_handoff(t, resumen, Some(&detalle), Some("web")))
            .unwrap();
        format!("{ENCABEZADO}\n\n🎯 {resumen}\n\n{detalle}\n\n*al retomar")
    }

    fn sin_traspaso(&self) {
        self.base
            .lock()
            .unwrap()
            .escribir(|t| limpiar_handoff(t, Some("web")))
            .unwrap();
    }
}

fn anuncio(resumen: &str) -> String {
    format!("🔄 Traspaso de la sesión anterior: «{resumen}» · entero con el próximo mensaje del usuario (o `handoff get`)")
}

#[test]
fn si_no_cabe_se_anuncia_y_llega_entero_una_vez_con_el_siguiente_mensaje() {
    for origen in ["startup", "clear", "compact", "fork"] {
        let b = Banco::con_adn();
        let entero = b.traspaso("Migrar el espejo", 'd');
        let arranque = b.empezar(T0, origen);
        assert!(
            arranque.contains(&anuncio("Migrar el espejo")) && !arranque.contains(ENCABEZADO),
            "{origen}: {arranque}"
        );
        let saludo = b.mensaje(T0 + 1, "hola");
        assert!(saludo.starts_with(&entero), "{origen}: {saludo}");
        for (i, otro) in ["hola", MENSAJE].into_iter().enumerate() {
            let t = b.mensaje(T0 + 2 + i as i64, otro);
            assert!(!t.contains("🔄"), "{origen}: {t}");
        }
    }
}

#[test]
fn si_cabe_en_el_arranque_no_se_repite_con_el_mensaje() {
    let b = Banco::con_adn();
    b.empezar(T0, "startup");
    b.mensaje(T0 + 1, MENSAJE);
    let entero = b.traspaso("Migrar el espejo", 'd');
    // Al reanudar no van los reflejos: hay sitio.
    let arranque = b.empezar(T0 + 2, "resume");
    assert!(arranque.contains(&entero), "{arranque}");
    assert!(!b.mensaje(T0 + 3, MENSAJE).contains("🔄"));
}

#[test]
fn va_antes_de_los_pendientes_y_no_depende_de_que_se_digan() {
    let programa = (Some("sdk-cli"), vec![]);
    let apagados = (Some("cli"), vec![("ENGRAM_PENDIENTES_DISABLE", "1")]);
    let normal = (Some("cli"), vec![]);
    for (i, (superficie, config)) in [normal, programa, apagados].into_iter().enumerate() {
        let b = Banco::con_adn();
        b.apuntar(PIE, |_| {});
        let entero = b.traspaso("Migrar el espejo", 'd');
        b.empezar(T0, "startup");
        let t = b.mensaje_de(T0 + 1, MENSAJE, superficie, "", &config);
        let donde = t.find(&entero).unwrap_or_else(|| panic!("{i}: {t}"));
        assert_eq!(t.find(TITULAR).is_some_and(|p| p > donde), i == 0, "{t}");
        assert_eq!(t.contains('📋'), i == 0, "{t}");
    }
}

#[test]
fn un_turno_que_escribe_el_cliente_no_lo_gasta() {
    let b = Banco::con_adn();
    let entero = b.traspaso("Migrar el espejo", 'd');
    b.empezar(T0, "startup");
    let aviso = b.mensaje(T0 + 1, "<task-notification>\nacabó la tarea");
    assert!(!aviso.contains("🔄"), "{aviso}");
    assert!(b.mensaje(T0 + 2, MENSAJE).contains(&entero));
}

#[test]
fn llega_el_vigente_y_el_que_ya_no_esta_se_olvida() {
    let b = Banco::con_adn();
    b.traspaso("El de antes", 'a');
    b.empezar(T0, "startup");
    let nuevo = b.traspaso("El de ahora", 'n');
    let t = b.mensaje(T0 + 1, MENSAJE);
    assert!(t.contains(&nuevo) && !t.contains("El de antes"), "{t}");

    b.empezar(T0 + 2, "startup");
    b.sin_traspaso();
    assert!(!b.mensaje(T0 + 3, MENSAJE).contains("🔄"));
    b.traspaso("Otro que nadie anunció", 'o');
    assert!(!b.mensaje(T0 + 4, MENSAJE).contains("🔄"), "queda la marca");

    b.empezar(T0 + 5, "startup");
    assert!(!b.mensaje(T0 + 15 * DIA, MENSAJE).contains("🔄"), "caducó");
}

#[test]
fn la_marca_de_un_arranque_no_sobrevive_al_siguiente() {
    for origen in ["startup", "clear", "compact", "resume"] {
        let b = Banco::con_adn();
        b.traspaso("El de antes", 'a');
        b.empezar(T0, "startup");
        b.sin_traspaso();
        b.empezar(T0 + 1, origen);
        b.traspaso("Otro que nadie anunció", 'o');
        assert!(!b.mensaje(T0 + 2, MENSAJE).contains("🔄"), "{origen}");
    }
}

#[test]
fn llega_el_del_proyecto_anunciado_aunque_la_sesion_cambie_de_carpeta() {
    let mut b = Banco::con_adn();
    let entero = b.traspaso("Migrar el espejo", 'd');
    b.empezar(T0, "startup");
    b.web = b.raiz.join("data").to_string_lossy().into_owned();
    assert!(b.mensaje(T0 + 1, MENSAJE).contains(&entero));
}

#[test]
fn si_el_arranque_viaja_en_el_mismo_mensaje_espera_al_siguiente() {
    let b = Banco::con_adn();
    let entero = b.traspaso("Migrar el espejo", 'd');
    let primero = b.mensaje(T0, MENSAJE);
    assert!(
        primero.contains(&anuncio("Migrar el espejo")) && !primero.contains(ENCABEZADO),
        "{primero}"
    );
    assert!(longitud_utf16(&primero) <= TOPE_DE_SALIDA);
    assert!(b.mensaje(T0 + 1, MENSAJE).contains(&entero));
}

/// Todas las sesiones sin nombre comparten el de por defecto: no se promete lo que otra se llevaría.
#[test]
fn sin_saber_que_sesion_es_no_se_promete() {
    let b = Banco::con_adn();
    b.traspaso("Migrar el espejo", 'd');
    for sesion in ["default", "claude-code-default"] {
        let arranque = b.empezar_en(sesion, T0, "startup");
        assert!(
            arranque.contains(LINEA_DE_TRASPASO_QUE_NO_CABE),
            "{arranque}"
        );
    }
}

/// Hora, toque del genoma, traspaso de tamaño máximo y la lista más larga, en el mismo mensaje.
#[test]
fn el_peor_mensaje_cabe_bajo_el_tope_del_cliente() {
    let b = Banco::con_adn();
    let largo: &str = "l".repeat(500).leak();
    for i in 0..60 {
        let titulo = format!("{i:03}{}", "t".repeat(TRIGGER_MAX - 3));
        b.apuntar(&titulo, |n| n.lesson = Some(largo));
    }
    let entero = b.traspaso(&"r".repeat(150), 'd');
    b.empezar(T0, "startup");
    let t = b.mensaje(T0 + 1, MENSAJE);
    let genoma = Genoma::cargar(&ruta_genoma(&b.raiz)).unwrap();
    let toques: Vec<&str> = genoma
        .de_evento("UserPromptSubmit")
        .map(|r| r.tap.as_str())
        .collect();
    let toque = toques.join("\n");
    assert!(!toque.is_empty() && t.contains(&toque), "{t}");
    assert!(t.contains(&entero) && t.contains(TITULAR), "{t}");
    assert!(longitud_utf16(&t) <= TOPE_DE_SALIDA);

    // Y con cada parte en su máximo, aunque no coincidan en un mensaje real.
    let zona = ZonaDelUsuario {
        nombre: "America/Argentina/ComodRivadavia".into(),
        zona: zona_del_usuario(&Config::default(), T0).zona,
    };
    let hora = (0..7)
        .map(|d| longitud_utf16(&linea_de_hora(&zona, T0 + d * DIA)))
        .max()
        .unwrap();
    let cierre = "`handoff clear` (o písalo con el siguiente `handoff set`)*";
    let traspaso = longitud_utf16(&entero) + longitud_utf16(cierre) + " el trabajo: ".len();
    let total = hora + 1 + longitud_utf16(&toque) + 2 + traspaso + 2 + TOPE_DEL_BLOQUE;
    eprintln!(
        "PEOR CASO: hora {hora}, toque {}, traspaso {traspaso}, pendientes {TOPE_DEL_BLOQUE}, total {total}; medido {}",
        longitud_utf16(&toque),
        longitud_utf16(&t)
    );
    assert!(total <= TOPE_DE_SALIDA, "{total}");
}
