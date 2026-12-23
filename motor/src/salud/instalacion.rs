//! Comprobaciones de la INSTALACIÓN en disco: modelo de embeddings, anclajes orgánicos, genoma
//! ADN y canario de actividad. Solo miran que las cosas existan: cargar el modelo es lento y no
//! es asunto de un diagnóstico de integración.
//!
//! Cada ruta la da su dueño (`rutas::Rutas` para el modelo y el canario, `recall::anclajes` para
//! el nombre del anclaje, `adn` para el genoma): `health` no vuelve a decidir dónde vive nada.
//!
//! Puerta pública (del módulo padre): `modelo`, `anclajes`, `adn`, `canario`.

use super::informe::{Estado, Informe, Remedio};
use super::mundo::Mundo;
use crate::actualizador::diario::Apertura;
use crate::adn::{ruta_adn, Adn};
use crate::compat_js::{a_fijo_js, ms_de_instante};
use crate::instalador::datos_producto;
use crate::recall::anclajes::{anclaje_en_uso, fichero_medido, organico_activo};

/// Presencia del modelo del backend `activo`, sin cargarlo.
///
/// Divergencia con Node: la ruta del GGUF es la del dueño ([`crate::rutas::Rutas::modelo_embebedor`]:
/// `ENGRAM_QWEN_GGUF` o `<raíz>/data/models/…`). Node leía la variable tal cual y, sin ella, decía
/// «sin GGUF» aunque el fichero por defecto estuviera; pero su propio embebedor la rellenaba con
/// ese mismo defecto en el primer uso, así que el veredicto dependía de si el proceso ya había
/// embebido algo. Aquí es siempre el de después.
pub(super) fn modelo(mundo: &Mundo, activo: &str, informe: &mut Informe) {
    let usar_qwen = || Some(Remedio::usar_qwen());
    if activo == crate::recall::anclajes::BACKEND_POR_DEFECTO {
        let gguf = mundo
            .rutas()
            .modelo_embebedor(mundo.config.texto("ENGRAM_QWEN_GGUF"));
        let (estado, detalle, remedio) = match gguf.file_name().filter(|_| gguf.exists()) {
            Some(nombre) => (
                Estado::Ok,
                format!("GGUF presente ({})", nombre.to_string_lossy()),
                None,
            ),
            None => (
                Estado::Aviso,
                "sin GGUF (o ENGRAM_QWEN_GGUF sin fijar): corre engram cambiar-embebedor qwen-gguf (descarga + reindexa)".to_string(),
                usar_qwen(),
            ),
        };
        informe.anadir(
            "modelo",
            "Modelo qwen-gguf (GGUF)",
            estado,
            detalle,
            remedio,
        );
    } else {
        // Un backend distinto del de por defecto solo puede ser el clásico de Node (e5 sobre
        // `transformers`): el motor de Rust no lo ejecuta, solo carga `qwen-gguf`. Esto comprueba la
        // caché que dejó una instalación de Node y el remedio es pasar a `qwen-gguf`.
        let cache = mundo
            .raiz
            .join("node_modules")
            .join("@huggingface")
            .join("transformers")
            .join(".cache");
        let hay = cache.exists();
        informe.anadir(
            "modelo",
            "Modelo e5-large (caché)",
            if hay { Estado::Ok } else { Estado::Aviso },
            if hay {
                "caché de transformers presente".to_string()
            } else {
                "sin caché: se descarga en el primer uso (engram preparar --warmup-only)"
                    .to_string()
            },
            if hay { None } else { usar_qwen() },
        );
    }
}

/// Anclajes orgánicos: solo se exigen con el modo ENCENDIDO (sin él la escala es fija); encendido
/// y sin anclaje utilizable, el modo es un no-op silencioso.
///
/// Divergencia con Node: «utilizable» es lo que el recall USA de verdad (el medido o, si no hay, el
/// semilla que el instalador materializa), y lo dice su dueño ([`anclaje_en_uso`]). Node solo
/// miraba el medido y avisaba de «NO-OP» en una instalación limpia donde el semilla sí rige.
pub(super) fn anclajes(mundo: &Mundo, activo: &str, informe: &mut Informe) {
    if !organico_activo(&mundo.config) {
        return;
    }
    let en_uso = anclaje_en_uso(activo, &crate::rutas::datos_de(&mundo.raiz));
    let hay = en_uso.is_some();
    informe.anadir(
        "anclajes",
        "Anclajes orgánicos (ENGRAM_ORGANIC_THRESHOLDS=1)",
        if hay { Estado::Ok } else { Estado::Aviso },
        match en_uso {
            Some(nombre) => format!("{nombre} presente"),
            None => format!(
                "falta {} → organic es NO-OP (cae a defaults e5). Corre: engram medir-anclajes",
                fichero_medido(activo)
            ),
        },
        None,
    );
}

/// El genoma que inyecta el hook de arranque: la MISMA fuente que lee el hook, no una copia.
///
/// Divergencia con Node: allí un genoma ilegible tumbaba la importación del módulo y `health` ni
/// arrancaba; aquí es un fallo más del informe, con el motivo.
pub(super) fn adn(mundo: &Mundo, informe: &mut Informe) {
    match Adn::de_raiz(&mundo.raiz) {
        Ok(adn) => {
            let reflejos = adn.reflejos.len();
            let referencia = adn.referencia.len();
            let total = reflejos + referencia;
            let etiqueta = format!("Genoma ADN (recursos/adn.json v{})", adn.version);
            if let Some(s) = datos_producto::sustitucion(&mundo.raiz) {
                let remedio = Remedio::hooks();
                return informe.anadir(
                    "adn",
                    &etiqueta,
                    Estado::Aviso,
                    format!(
                        "es anterior al de este ejecutable (v{}): el agente recibe reflejos antiguos. `{}` lo sustituye y guarda copia del actual",
                        s.nueva,
                        remedio.orden_manual()
                    ),
                    Some(remedio),
                );
            }
            informe.anadir(
                "adn",
                &etiqueta,
                if total > 0 { Estado::Ok } else { Estado::Fallo },
                if total > 0 {
                    format!("{total} Sparks-gen: {reflejos} reflejos que el hook SessionStart carga en cada sesión y {referencia} de referencia, bajo demanda con get_adn")
                } else {
                    "SUGO_ENGRAM_ADN vacío en recursos/adn.json: el agente no recibirá el ADN".to_string()
                },
                None,
            );
        }
        Err(e) => informe.anadir(
            "adn",
            &format!("Genoma ADN ({})", ruta_adn(&mundo.raiz).display()),
            Estado::Fallo,
            format!("{e}: el agente no recibirá el ADN"),
            None,
        ),
    }
}

/// Canario: ¿han disparado los hooks de verdad? Lee la MISMA ruta en la que escriben los hooks y
/// el servidor (dueño: `Rutas::log_hook`). `ahora` es el instante del diagnóstico en ms.
pub(super) fn canario(mundo: &Mundo, ahora: i64, informe: &mut Informe) {
    let id = "canary";
    let etiqueta = "Canary log (actividad del hook)";
    let Some(ruta) = mundo
        .rutas()
        .log_hook(mundo.config.texto("ENGRAM_HOOK_LOG"))
    else {
        return informe.anadir(
            id,
            etiqueta,
            Estado::Aviso,
            "desactivado explícitamente (ENGRAM_HOOK_LOG=off): los gates de adn-022 y el pulse no pueden medirse".to_string(),
            None,
        );
    };
    if !ruta.exists() {
        return informe.anadir(
            id,
            etiqueta,
            Estado::Aviso,
            format!(
                "aún sin eventos ({}); el hook lo crea en el primer turno con actividad",
                ruta.display()
            ),
            None,
        );
    }
    let detalle = match std::fs::metadata(&ruta).and_then(|m| m.modified()) {
        Ok(t) => {
            let horas = (ahora as f64 - ms_de_instante(t)) / 3.6e6;
            format!("último evento hace ~{} h", a_fijo_js(horas, 1))
        }
        Err(_) => "presente".to_string(),
    };
    informe.anadir(id, etiqueta, Estado::Ok, detalle, None);
}

/// Estado del actualizador: la MISMA guarda que acata el demonio al arrancar (dueño: el diario,
/// `Apertura`), dicha con sus palabras. Solo aparece cuando niega: con el diario en paz el informe
/// es el de siempre (la lista de comprobaciones es contrato con Node y no crece sin motivo).
pub(super) fn actualizador(mundo: &Mundo, informe: &mut Informe) {
    let datos = mundo.rutas().datos();
    if let Some(aviso) = Apertura::en(&datos).aviso() {
        informe.anadir(
            "actualizador",
            "Actualizador (sustitución del ejecutable)",
            Estado::Fallo,
            aviso,
            Some(Remedio::recuperar_actualizacion()),
        );
    }
}

#[cfg(test)]
mod pruebas_actualizador {
    use super::*;
    use crate::actualizador::diario::{ruta_en, Diario, Fase, Operacion};
    use crate::actualizador::version::Version;
    use crate::cifra::Huella;
    use crate::config::Config;

    /// La salud dice lo mismo que la guarda: nada con el diario en paz, un fallo con la orden
    /// cuando niega (si repitiera su propio `match`, esta prueba no lo ataría a la guarda).
    #[test]
    fn la_salud_repite_el_veredicto_de_la_guarda() {
        let raiz = std::env::temp_dir().join(format!("engram-salud-act-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(raiz.join("data")).unwrap();
        let mundo = Mundo::del_proceso(
            Config::desde_pares::<_, &str, &str>([]),
            raiz.clone(),
            &raiz.join("data").join("m.db"),
        );
        let mut en_paz = Informe::default();
        actualizador(&mundo, &mut en_paz);
        assert!(en_paz.comprobaciones.is_empty());

        let v = |t: &str| Version::leer(t).unwrap();
        let op = Operacion::nueva(
            v("5.0.0"),
            Huella::desde_bytes([1; 32]),
            v("5.1.0"),
            Huella::desde_bytes([2; 32]),
        )
        .unwrap();
        let ruta = ruta_en(&raiz.join("data"));
        let mut d = Diario::vacio();
        d.anotar(&ruta, Fase::Preparando(op)).unwrap();
        d.anotar_base_ausente(&ruta, 2).unwrap();
        d.anotar(&ruta, Fase::Colocando(op)).unwrap();
        let mut a_medias = Informe::default();
        actualizador(&mundo, &mut a_medias);
        assert!(!a_medias.ok());
        let c = &a_medias.comprobaciones[0];
        assert!(
            c.detalle.contains("engram actualizar --recuperar"),
            "{}",
            c.detalle
        );
        // El botón lleva la misma orden que el aviso, pero estructurada (sin shell).
        assert_eq!(c.remedio, Some(Remedio::recuperar_actualizacion()));
        let _ = std::fs::remove_dir_all(raiz);
    }
}

#[cfg(test)]
mod pruebas_adn {
    use super::*;
    use crate::config::Config;

    #[test]
    fn un_genoma_anterior_al_del_ejecutable_avisa_con_su_remedio() {
        let raiz = std::env::temp_dir().join(format!("engram-salud-adn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(raiz.join("recursos")).unwrap();
        let mundo = Mundo::del_proceso(
            Config::desde_pares::<_, &str, &str>([]),
            raiz.clone(),
            &raiz.join("data").join("m.db"),
        );
        let genoma = r#"{"version":"1.9","referencia":[{"id":"a","trigger":"t","lesson":"l"}],"reflejos":[]}"#;
        std::fs::write(ruta_adn(&raiz), genoma).unwrap();
        let mut viejo = Informe::default();
        adn(&mundo, &mut viejo);
        let c = &viejo.comprobaciones[0];
        assert_eq!(c.estado, Estado::Aviso);
        assert!(
            c.detalle.contains("engram instalar --apply"),
            "{}",
            c.detalle
        );
        assert_eq!(c.remedio, Some(Remedio::hooks()));
        std::fs::write(ruta_adn(&raiz), genoma.replace("1.9", "999")).unwrap();
        let mut nuevo = Informe::default();
        adn(&mundo, &mut nuevo);
        assert_eq!(nuevo.comprobaciones[0].estado, Estado::Ok);
        let _ = std::fs::remove_dir_all(raiz);
    }
}

#[cfg(test)]
mod pruebas_anclajes {
    use super::*;
    use crate::config::Config;

    const ANCLAJE: &str = r#"{"A1_ruido":{"mean":0.3,"p10":0.1,"p50":0.3,"p90":0.5,"p95":0.55,"p99":0.6},
        "A2_relevante":{"mean":0.6,"p10":0.4,"p50":0.6,"p90":0.7,"p95":0.75,"p99":0.8}}"#;

    /// Con el semilla y sin medido el recall SÍ aplica los umbrales orgánicos: la salud no debe
    /// avisar de «NO-OP». Sin ninguno de los dos, el aviso se mantiene.
    #[test]
    fn el_semilla_sin_medido_cuenta_como_anclaje() {
        let raiz = std::env::temp_dir().join(format!("engram-salud-anc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(raiz.join("data")).unwrap();
        let mundo = Mundo::del_proceso(
            Config::desde_pares([("ENGRAM_ORGANIC_THRESHOLDS", "1")]),
            raiz.clone(),
            &raiz.join("data").join("m.db"),
        );
        let mut sin = Informe::default();
        anclajes(&mundo, "qwen-gguf", &mut sin);
        assert_eq!(sin.comprobaciones[0].estado, Estado::Aviso);
        std::fs::write(
            raiz.join("data").join("anchors-qwen-gguf.default.json"),
            ANCLAJE,
        )
        .unwrap();
        let mut con = Informe::default();
        anclajes(&mundo, "qwen-gguf", &mut con);
        let c = &con.comprobaciones[0];
        assert_eq!(c.estado, Estado::Ok);
        assert!(
            c.detalle.contains("anchors-qwen-gguf.default.json"),
            "{}",
            c.detalle
        );
        let _ = std::fs::remove_dir_all(raiz);
    }
}
