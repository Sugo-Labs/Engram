//! El REST local del demonio sobre TCP real: el orden del enrutado, la guarda de perímetro de
//! punta a punta, el panel incrustado y las rutas que traducen a lo que el demonio ya hace. El
//! demonio de pruebas vive en una carpeta temporal propia; el puerto es siempre el 0.

mod comun;

use comun::armado::Armado;
use comun::cruda::json;
use comun::herramientas::{con_variables, herramienta, UnCubo};
use comun::rest::{
    abrir_sesion, con_rest, cuerpo, enviar, http_del_estado, pedir, pedir_sin_sesion, servir,
};
use engram_motor::almacen::trafico::{apuntar, Apunte, CuentaDeTrafico};
use engram_motor::compat_js::{ahora_ms, dia_local, fecha_de_dia, ZonaHoraria};
use engram_motor::demonio::accesos::{Canje, ClaveDeAcceso};
use engram_motor::demonio::Documentos;
use engram_motor::json::Valor;
use std::sync::Arc;

fn demonio(nombre: &str) -> Armado {
    let mut a = Armado::nuevo(nombre);
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    a
}

#[test]
fn sirve_el_panel_incrustado_sin_sesion() {
    let a = demonio("rest-panel");
    let s = servir(&a);
    // El panel tiene que cargar para poder leer el vale de su URL: lo estático va sin sesión.
    let raiz = pedir_sin_sesion(&s, "GET", "/", "", None);
    assert_eq!(raiz.estado, 200);
    assert_eq!(
        raiz.cabecera("content-type"),
        Some("text/html; charset=utf-8")
    );
    assert!(!raiz.cuerpo.is_empty());
    let css = pedir_sin_sesion(&s, "GET", "/panel/panel.css", "", None);
    assert_eq!(css.estado, 200);
    for fichero in [
        "/panel/panel.js",
        "/panel/paginacion.js",
        "/panel/index.html",
    ] {
        assert_eq!(
            pedir_sin_sesion(&s, "GET", fichero, "", None).estado,
            200,
            "{fichero}"
        );
    }
    assert_eq!(
        css.cabecera("content-type"),
        Some("text/css; charset=utf-8")
    );
    assert_eq!(pedir(&s, "GET", "/panel/", "", None).estado, 404);
}

#[test]
fn la_api_exige_una_sesion_y_la_llave_del_demonio_no_lo_es() {
    let a = demonio("rest-sesion");
    let s = servir(&a);
    let inventada = format!("Authorization: Bearer {}\r\n", "0".repeat(64));
    let otro_esquema = format!("Authorization: Basic {}\r\n", s.sesion);
    let llave = format!("Authorization: Bearer {}\r\n", a.testigo());
    let vale = a.d().estado().accesos.emitir_vale().unwrap();
    let sin_canjear = format!("Authorization: Bearer {}\r\n", vale.texto());
    let rutas: [(&str, &str, Option<&str>); 6] = [
        ("GET", "/mcp/health", None),
        ("GET", "/mcp/list_memories", None),
        ("GET", "/api/env", None),
        (
            "PUT",
            "/api/env",
            Some(r#"{"key":"ENGRAM_RERANKER","value":false}"#),
        ),
        ("POST", "/mcp/share", Some(r#"{"ids":[1]}"#)),
        ("GET", "/nada", None),
    ];
    for (metodo, ruta, cuerpo) in rutas {
        for extra in [
            "",
            inventada.as_str(),
            otro_esquema.as_str(),
            llave.as_str(),
            sin_canjear.as_str(),
        ] {
            let r = pedir_sin_sesion(&s, metodo, ruta, extra, cuerpo);
            assert_eq!(r.estado, 401, "{metodo} {ruta} con {extra:?}");
            assert_eq!(r.cabecera("content-type"), Some("application/json"));
            assert_eq!(r.cabecera("www-authenticate"), Some("Bearer"));
            assert!(r.texto().contains("engram panel"), "{}", r.texto());
            assert!(r.texto().contains("\"isError\":true"), "{}", r.texto());
            // Nada de lo mandado vuelve en la respuesta.
            for secreto in [&s.sesion, &a.testigo(), &vale.texto(), "0000000000"] {
                assert!(!r.texto().contains(secreto));
            }
        }
    }
    // Una 401 no deja rastro: el `.env` sigue sin la variable que el PUT quería escribir.
    let env = std::fs::read_to_string(a.dir.join(".env")).unwrap_or_default();
    assert!(!env.contains("ENGRAM_RERANKER"), "{env}");
    // Con una sesión abierta, la API responde.
    assert_eq!(pedir(&s, "GET", "/mcp/health", "", None).estado, 200);
    assert_eq!(pedir(&s, "GET", "/mcp/list_memories", "", None).estado, 200);
    assert_eq!(pedir(&s, "GET", "/nada", "", None).estado, 404);
    // En el registro del demonio tampoco queda nada de eso.
    for secreto in [&s.sesion, &a.testigo(), &vale.texto()] {
        assert!(!a.log().contains(secreto));
    }
}

/// Cabeceras de endurecimiento: `nosniff` en TODA respuesta (estático, API y rechazos) y
/// `no-store` solo en la API (lo estático se puede cachear: no lleva datos del corpus).
#[test]
fn las_respuestas_llevan_nosniff_y_la_api_ademas_no_store() {
    let a = demonio("rest-cabeceras");
    let s = servir(&a);
    for fichero in ["/", "/panel/panel.js", "/panel/nada-de-esto"] {
        let r = pedir_sin_sesion(&s, "GET", fichero, "", None);
        assert_eq!(
            r.cabecera("x-content-type-options"),
            Some("nosniff"),
            "{fichero}"
        );
        assert_eq!(r.cabecera("cache-control"), None, "{fichero}");
    }
    let sin_sesion = pedir_sin_sesion(&s, "GET", "/mcp/health", "", None);
    let buena = pedir(&s, "GET", "/mcp/health", "", None);
    let desconocida = pedir(&s, "GET", "/nada", "", None);
    let ajena = pedir(
        &s,
        "GET",
        "/mcp/health",
        "Origin: http://evil.example\r\n",
        None,
    );
    for (nombre, r) in [
        ("401", sin_sesion),
        ("200", buena),
        ("404", desconocida),
        ("403", ajena),
    ] {
        assert_eq!(
            r.cabecera("x-content-type-options"),
            Some("nosniff"),
            "{nombre}"
        );
        assert_eq!(r.cabecera("cache-control"), Some("no-store"), "{nombre}");
    }
}

/// Las cabeceras de aislamiento, leídas del cable: las páginas llevan su política de contenido, no
/// mandan `Referer` y no guardan relación con quien las abre; lo demás no lo puede cargar otra web.
/// Las páginas NO llevan `Cross-Origin-Resource-Policy`: el editor las enseña en un marco suyo.
#[test]
fn cada_clase_de_respuesta_lleva_sus_cabeceras_de_aislamiento() {
    const DE_PAGINA: [(&str, &str); 3] = [
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; \
             connect-src 'self'; frame-src 'self'; worker-src 'none'; base-uri 'none'; \
             form-action 'none'; frame-ancestors 'self' vscode-webview: vscode-file:",
        ),
        ("referrer-policy", "no-referrer"),
        ("cross-origin-opener-policy", "same-origin"),
    ];
    const DE_LO_DEMAS: (&str, &str) = ("cross-origin-resource-policy", "same-origin");
    let a = demonio("rest-aislamiento");
    let s = servir(&a);
    for pagina in [
        "/",
        "/panel/index.html",
        "/panel/mapa/",
        "/panel/mapa/index.html",
    ] {
        let r = pedir_sin_sesion(&s, "GET", pagina, "", None);
        assert_eq!(r.estado, 200, "{pagina}");
        for (nombre, valor) in DE_PAGINA {
            assert_eq!(r.cabecera(nombre), Some(valor), "{pagina}");
        }
        assert_eq!(r.cabecera(DE_LO_DEMAS.0), None, "{pagina}");
    }
    let ajena = "Origin: http://evil.example\r\n";
    for (ruta, extra, estado) in [
        ("/panel/panel.js", "", 200),
        ("/panel/mapa/mapa.css", "", 200),
        ("/panel/nada-de-esto", "", 404),
        ("/mcp/health", "", 200),
        ("/nada", "", 404),
        ("/mcp/health", ajena, 403),
    ] {
        let r = pedir(&s, "GET", ruta, extra, None);
        assert_eq!(r.estado, estado, "{ruta}");
        assert_eq!(r.cabecera(DE_LO_DEMAS.0), Some(DE_LO_DEMAS.1), "{ruta}");
        for (nombre, _) in DE_PAGINA {
            assert_eq!(r.cabecera(nombre), None, "{ruta}: {nombre}");
        }
    }
    let sin_sesion = pedir_sin_sesion(&s, "GET", "/mcp/health", "", None);
    assert_eq!(sin_sesion.cabecera(DE_LO_DEMAS.0), Some(DE_LO_DEMAS.1));
}

#[test]
fn el_recorrido_de_directorios_no_escapa() {
    let a = demonio("rest-traversal");
    let s = servir(&a);
    for ruta in [
        "/panel/../Cargo.toml",
        "/panel/%2e%2e/Cargo.toml",
        "/panel/..%2f..%2fCargo.toml",
        "/panel/%2e%2e%2f%2e%2e%2f.env",
        r"/panel/..\..\.env",
        "//panel/../../.env",
    ] {
        let r = pedir(&s, "GET", ruta, "", None);
        assert_eq!(r.estado, 404, "{ruta}");
        assert!(!r.texto().contains("[package]"), "{ruta}");
    }
}

#[test]
fn la_guarda_rechaza_host_y_origen_ajenos_sin_cabeceras_cors() {
    let a = demonio("rest-guarda");
    let s = servir(&a);
    let puerto = s.puerto();
    let rebinding = enviar(
        &s,
        format!("GET / HTTP/1.1\r\nHost: evil.example:{puerto}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    );
    assert_eq!(rebinding.estado, 403);
    assert!(rebinding.cabecera("access-control-allow-origin").is_none());
    assert!(rebinding.texto().contains("\"isError\":true"));

    let csrf = pedir(
        &s,
        "POST",
        "/mcp/share",
        "Origin: https://evil.example\r\n",
        Some(r#"{"ids":[1]}"#),
    );
    assert_eq!(csrf.estado, 403);
    // El preflight de una web ajena tampoco pasa: el navegador no lanza la petición real.
    let preflight = pedir(
        &s,
        "OPTIONS",
        "/mcp/share",
        "Origin: https://evil.example\r\n",
        None,
    );
    assert_eq!(preflight.estado, 403);
    // Sin Host, nunca 200.
    let sin_host = enviar(&s, b"GET / HTTP/1.1\r\nConnection: close\r\n\r\n");
    assert_ne!(sin_host.estado, 200);
}

#[test]
fn el_preflight_propio_responde_204_con_cors_reflejado() {
    let a = demonio("rest-preflight");
    let s = servir(&a);
    let origen = format!("http://localhost:{}", s.puerto());
    let r = pedir(
        &s,
        "OPTIONS",
        "/api/env",
        &format!("Origin: {origen}\r\n"),
        None,
    );
    assert_eq!(r.estado, 204);
    assert_eq!(
        r.cabecera("access-control-allow-origin"),
        Some(origen.as_str())
    );
    assert_eq!(r.cabecera("vary"), Some("Origin"));
    assert_eq!(
        r.cabecera("access-control-allow-methods"),
        Some("GET, POST, PUT, OPTIONS")
    );
    assert_eq!(
        r.cabecera("access-control-allow-headers"),
        Some("Content-Type")
    );
    assert!(r.cuerpo.is_empty());
}

#[test]
fn lo_desconocido_es_404_json_y_el_estatico_solo_va_por_get() {
    let a = demonio("rest-404");
    let s = servir(&a);
    let r = pedir(&s, "GET", "/nada", "", None);
    assert_eq!(r.estado, 404);
    assert_eq!(r.cabecera("content-type"), Some("application/json"));
    assert_eq!(
        r.texto(),
        r#"{"error":"No encontrado: GET /nada","isError":true}"#
    );
    assert_eq!(pedir(&s, "POST", "/", "", Some("{}")).estado, 404);
    assert_eq!(pedir(&s, "DELETE", "/", "", None).estado, 404);
    // `HEAD` no está soportado (como en Node): 404 y sin cuerpo.
    let head = pedir(&s, "HEAD", "/", "", None);
    assert_eq!(head.estado, 404);
    assert!(head.cuerpo.is_empty());
}

#[test]
fn compartir_y_retirar_sparks() {
    let a = demonio("rest-share");
    let mut c = a.cruda_autenticada();
    for (i, t) in ["riego por goteo", "poda de invierno"]
        .into_iter()
        .enumerate()
    {
        let args = format!(r#"{{"trigger":"{t}","lesson":"l","evidence":"e","force":true}}"#);
        let (texto, error) = herramienta(&mut c, i as f64 + 1.0, "S1", "remember", &args);
        assert!(!error, "{texto}");
    }
    let s = servir(&a);
    // 99 no existe: se pidieron 3 y solo se tocan 2.
    let r = pedir(&s, "POST", "/mcp/unshare", "", Some(r#"{"ids":[1,2,99]}"#));
    assert_eq!(r.estado, 200);
    assert_eq!(
        r.texto(),
        r#"{"success":true,"changes":2,"requested":3,"visibility":"private"}"#
    );
    let r = pedir(&s, "POST", "/mcp/share", "", Some(r#"{"ids":[1]}"#));
    assert_eq!(
        r.texto(),
        r#"{"success":true,"changes":1,"requested":1,"visibility":"team"}"#
    );
    // Lo que ve la tubería concuerda: el 1 es `team` y el 2 `private`.
    let l = c.llamar(
        10.0,
        "admin.share",
        json(r#"{"ids":[2],"visibility":"team"}"#),
    );
    assert_eq!(
        l.campo("result").and_then(|r| r.campo("changed")),
        Some(&Valor::Numero(1.0))
    );
    // Validación fail-closed compartida con la tubería.
    for (cuerpo, mensaje) in [
        (
            "{}",
            "ids debe ser un array no vacío de identificadores de Spark",
        ),
        (
            "",
            "ids debe ser un array no vacío de identificadores de Spark",
        ),
        (
            "no es json",
            "ids debe ser un array no vacío de identificadores de Spark",
        ),
        (
            r#"{"ids":["5"]}"#,
            "ids contiene un identificador inválido (5): deben ser enteros positivos",
        ),
    ] {
        let r = pedir(&s, "POST", "/mcp/share", "", Some(cuerpo));
        assert_eq!(r.estado, 400, "{cuerpo}");
        assert_eq!(
            r.texto(),
            format!(r#"{{"error":"{mensaje}","isError":true}}"#),
            "{cuerpo}"
        );
    }
}

#[test]
fn estado_del_demonio_y_salud() {
    let a = demonio("rest-estado");
    let s = servir(&a);
    let r = pedir(&s, "GET", "/api/daemon/status", "", None);
    assert_eq!(r.estado, 200);
    let v = json(&r.texto());
    let d = v.campo("daemon").unwrap();
    assert_eq!(d.campo("proto").and_then(Valor::como_numero), Some(1.0));
    assert!(d.campo("embedder").is_some());

    let r = pedir(&s, "GET", "/mcp/health", "", None);
    assert_eq!(r.estado, 200);
    let v = json(&r.texto());
    assert_eq!(v.campo("status").and_then(Valor::como_texto), Some("ok"));
    assert!(v.campo("timestamp").and_then(Valor::como_texto).is_some());
    assert!(v.campo("checks").is_none(), "el pulso no diagnostica");

    let r = pedir(&s, "GET", "/mcp/health?verbose=true", "", None);
    let v = json(&r.texto());
    assert_eq!(v.campo("status").and_then(Valor::como_texto), Some("ok"));
    assert!(v.campo("checks").and_then(Valor::como_lista).is_some());
    assert!(v.campo("summary").is_some());
    // Solo el literal `true` activa el diagnóstico.
    let r = pedir(&s, "GET", "/mcp/health?verbose=1", "", None);
    assert!(json(&r.texto()).campo("checks").is_none());
}

#[test]
fn configuracion_del_entorno() {
    let a = demonio("rest-env");
    let s = servir(&a);
    let r = pedir(&s, "GET", "/api/env", "", None);
    assert_eq!(r.estado, 200);
    let v = json(&r.texto());
    assert!(!v
        .campo("vars")
        .and_then(Valor::como_lista)
        .unwrap()
        .is_empty());
    assert!(v.campo("grupos").is_some());

    // Clave desconocida: política (400) con el estado también en el cuerpo.
    let r = pedir(
        &s,
        "PUT",
        "/api/env",
        "",
        Some(r#"{"key":"ENGRAM_NO_EXISTE","value":"1"}"#),
    );
    assert_eq!(r.estado, 400);
    let v = json(&r.texto());
    assert_eq!(v.campo("isError"), Some(&Valor::Booleano(true)));
    assert_eq!(v.campo("status").and_then(Valor::como_numero), Some(400.0));
    // Sin cuerpo: el mismo rechazo de política, no un 500.
    let r = pedir(&s, "PUT", "/api/env", "", Some(""));
    assert_eq!(r.estado, 400);
}

fn guardar_sparks(a: &Armado, textos: &[(&str, &str)]) {
    let mut c = a.cruda_autenticada();
    for (i, (trigger, topic)) in textos.iter().enumerate() {
        let args = format!(
            r#"{{"trigger":"{trigger}","lesson":"l","evidence":"e","topic":"{topic}","force":true}}"#
        );
        let (texto, error) = herramienta(&mut c, i as f64 + 1.0, "S1", "remember", &args);
        assert!(!error, "{texto}");
    }
}

#[test]
fn estadisticas_y_listado_con_filtros_y_total() {
    let a = demonio("rest-listado");
    guardar_sparks(
        &a,
        &[
            ("riego por goteo", "huerto"),
            ("poda de invierno", "huerto"),
            ("abono", "suelo"),
        ],
    );
    let s = servir(&a);

    let r = pedir(&s, "GET", "/mcp/stats", "", None);
    assert_eq!(r.estado, 200);
    let st = cuerpo(&r);
    let stats = st.campo("stats").unwrap();
    assert_eq!(
        stats.campo("total_active").and_then(Valor::como_numero),
        Some(3.0)
    );
    assert!(stats.campo("topics").is_some());

    // Compacto por defecto: ni lesson ni evidence; `total` cuenta toda la tabla.
    let l = cuerpo(&pedir(&s, "GET", "/mcp/list_memories", "", None));
    assert_eq!(l.campo("count").and_then(Valor::como_numero), Some(3.0));
    assert_eq!(l.campo("total").and_then(Valor::como_numero), Some(3.0));
    assert_eq!(l.campo("verbose"), Some(&Valor::Booleano(false)));
    let primera = &l.campo("memories").and_then(Valor::como_lista).unwrap()[0];
    assert!(primera.campo("lesson").is_none());

    // Filtros y paginación: `total` NO se ve afectado por ellos.
    let l = cuerpo(&pedir(
        &s,
        "GET",
        "/mcp/list_memories?topic=huerto&limit=1&verbose=true&type=memory&visibility=team",
        "",
        None,
    ));
    assert_eq!(l.campo("count").and_then(Valor::como_numero), Some(1.0));
    assert_eq!(l.campo("total").and_then(Valor::como_numero), Some(3.0));
    assert_eq!(l.campo("verbose"), Some(&Valor::Booleano(true)));
    assert!(l.campo("memories").and_then(Valor::como_lista).unwrap()[0]
        .campo("lesson")
        .is_some());

    // `limit` no numérico se ignora (límite por defecto) y un booleano solo vale con `true`.
    let l = cuerpo(&pedir(
        &s,
        "GET",
        "/mcp/list_memories?limit=abc&verbose=1",
        "",
        None,
    ));
    assert_eq!(l.campo("count").and_then(Valor::como_numero), Some(3.0));
    assert_eq!(l.campo("verbose"), Some(&Valor::Booleano(false)));
}

#[test]
fn preferencias_crud_con_espejo() {
    let mut a = Armado::nuevo("rest-prefs");
    let hogar = a.dir.join("hogar");
    std::fs::create_dir_all(hogar.join(".claude")).unwrap();
    let h = hogar.to_string_lossy().into_owned();
    a.config = con_variables(
        &a.config,
        &[
            ("ENGRAM_PREFS_MIRROR", "1"),
            ("ENGRAM_PREFS_MIRROR_HOME", &h),
        ],
    );
    a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    let espejo = hogar.join(".claude").join("engram-preferences.md");
    let s = servir(&a);

    // Crear, y repetir idéntica: upsert idempotente.
    let r = pedir(
        &s,
        "POST",
        "/mcp/set_preference",
        "",
        Some(r#"{"trigger":"al escribir","lesson":"en español"}"#),
    );
    assert_eq!(r.texto(), r#"{"success":true,"id":1,"created":true}"#);
    assert!(std::fs::read_to_string(&espejo)
        .unwrap()
        .contains("en español"));
    let r = pedir(
        &s,
        "POST",
        "/mcp/set_preference",
        "",
        Some(r#"{"trigger":"al escribir","lesson":"en español"}"#),
    );
    assert_eq!(r.texto(), r#"{"success":true,"id":1,"created":false}"#);

    // Lectura estructurada con fechas ISO.
    let g = cuerpo(&pedir(&s, "GET", "/mcp/get_preferences", "", None));
    let p = &g.campo("preferences").and_then(Valor::como_lista).unwrap()[0];
    assert_eq!(
        p.campo("trigger").and_then(Valor::como_texto),
        Some("al escribir")
    );
    assert!(p
        .campo("created_at_iso")
        .and_then(Valor::como_texto)
        .unwrap()
        .ends_with('Z'));

    // Editar: cambio efectivo, sin cambios y rechazos.
    let r = pedir(
        &s,
        "POST",
        "/mcp/edit_preference",
        "",
        Some(r#"{"id":1,"lesson":"siempre en español"}"#),
    );
    assert_eq!(
        r.texto(),
        r#"{"success":true,"id":1,"edited":true,"changed_fields":["lesson"],"reembedded_trigger":false}"#
    );
    assert!(std::fs::read_to_string(&espejo)
        .unwrap()
        .contains("siempre en español"));
    let r = pedir(
        &s,
        "POST",
        "/mcp/edit_preference",
        "",
        Some(r#"{"id":1,"lesson":"siempre en español"}"#),
    );
    assert_eq!(
        r.texto(),
        r#"{"success":true,"id":1,"edited":false,"changed_fields":[],"reembedded_trigger":false,"reason":"sin cambios efectivos"}"#
    );
    for (cuerpo_peticion, mensaje) in [
        (r#"{"id":1}"#, "edit: se requiere al menos trigger o lesson"),
        (
            r#"{"id":"1","lesson":"x"}"#,
            "id debe ser un entero positivo",
        ),
        (
            r#"{"id":1,"trigger":"   "}"#,
            "edit: el trigger no puede quedar vacío",
        ),
        (
            r#"{"id":99,"lesson":"x"}"#,
            "Solo se pueden editar preferencias (type=\"preference\")",
        ),
    ] {
        let r = pedir(
            &s,
            "POST",
            "/mcp/edit_preference",
            "",
            Some(cuerpo_peticion),
        );
        assert_eq!(r.estado, 400, "{cuerpo_peticion}");
        assert_eq!(
            cuerpo(&r).campo("error").and_then(Valor::como_texto),
            Some(mensaje),
            "{cuerpo_peticion}"
        );
    }

    // Validación de set_preference.
    for cuerpo_peticion in [
        r#"{"lesson":"x"}"#,
        r#"{"trigger":"  ","lesson":"x"}"#,
        "{}",
    ] {
        let r = pedir(&s, "POST", "/mcp/set_preference", "", Some(cuerpo_peticion));
        assert_eq!(r.estado, 400);
    }
    assert_eq!(
        cuerpo(&pedir(
            &s,
            "POST",
            "/mcp/set_preference",
            "",
            Some(r#"{"trigger":"a"}"#)
        ))
        .campo("error")
        .and_then(Valor::como_texto),
        Some("lesson es obligatorio (string)")
    );

    // Borrar, y lo que no es preferencia o no existe.
    let r = pedir(
        &s,
        "POST",
        "/mcp/delete_preference",
        "",
        Some(r#"{"id":1}"#),
    );
    assert_eq!(r.texto(), r#"{"success":true,"deleted":true}"#);
    assert!(!std::fs::read_to_string(&espejo)
        .unwrap()
        .contains("siempre en español"));
    let r = pedir(
        &s,
        "POST",
        "/mcp/delete_preference",
        "",
        Some(r#"{"id":1}"#),
    );
    assert_eq!(r.estado, 400);
    assert_eq!(
        cuerpo(&r).campo("error").and_then(Valor::como_texto),
        Some("Solo se pueden eliminar preferencias (type=\"preference\")")
    );

    // Criterio 11: cada escritura del panel dejó su revisión con origen `panel` (la repetida
    // idéntica y la edición sin cambios efectivos no escriben, así que no cuentan), y el borrado
    // se puede deshacer: es una operación del plan, no un borrado en silencio.
    let mut c = a.cruda_autenticada();
    let (historial, error) = herramienta(
        &mut c,
        1.0,
        "S-rest",
        "get_preferences",
        r#"{"historial":true}"#,
    );
    assert!(!error, "{historial}");
    for esperado in [
        " · panel · alta hecha a mano desde el panel",
        " · panel · retoque hecho a mano desde el panel",
        " · panel · borrado a mano desde el panel",
    ] {
        assert!(
            historial.contains(esperado),
            "falta «{esperado}» en:\n{historial}"
        );
    }
    // Las tres más la revisión 0, que guarda el estado previo con el origen del primer cambio.
    assert_eq!(historial.matches(" · panel · ").count(), 4, "{historial}");
}

#[test]
fn el_gate_de_preferencias_protege_a_los_sparks_por_rest() {
    let a = demonio("rest-prefs-gate");
    guardar_sparks(&a, &[("riego", "huerto")]);
    let s = servir(&a);
    // El id 1 es un Spark normal: el gate «solo preferencias» lo protege por REST igual que por la tubería.
    let r = pedir(
        &s,
        "POST",
        "/mcp/delete_preference",
        "",
        Some(r#"{"id":1}"#),
    );
    assert_eq!(r.estado, 400);
    assert_eq!(
        cuerpo(&pedir(&s, "GET", "/mcp/list_memories", "", None))
            .campo("total")
            .and_then(Valor::como_numero),
        Some(1.0)
    );
}

#[test]
fn estado_de_la_colmena_sin_inventar_la_identidad() {
    let a = demonio("rest-colmena-off");
    guardar_sparks(&a, &[("riego", "huerto")]);
    let s = servir(&a);
    let v = cuerpo(&pedir(&s, "GET", "/api/hive/status", "", None));
    assert_eq!(
        v.campo("estado").and_then(Valor::como_texto),
        Some("desactivada")
    );
    assert_eq!(v.campo("hive_enabled"), Some(&Valor::Booleano(false)));
    let c = v.campo("counts").unwrap();
    assert_eq!(c.campo("total").and_then(Valor::como_numero), Some(1.0));
    assert_eq!(c.campo("team").and_then(Valor::como_numero), Some(1.0));

    let mut a = Armado::nuevo("rest-colmena-on");
    a.config = con_variables(
        &a.config,
        &[
            ("ENGRAM_HIVE", "1"),
            ("ENGRAM_HIVE_PANEL_URL", "https://panel.example"),
        ],
    );
    // Raíz temporal: la identidad se busca en `<raíz>/data`, jamás en la del repositorio.
    let raiz = a.dir.clone();
    a.arrancar_con(|o| {
        o.raiz = raiz;
        o.documentos = Documentos(Arc::new(UnCubo));
    });
    let s = servir(&a);
    let v = cuerpo(&pedir(&s, "GET", "/api/hive/status", "", None));
    assert_eq!(v.campo("hive_enabled"), Some(&Valor::Booleano(true)));
    assert_eq!(
        v.campo("panel_url").and_then(Valor::como_texto),
        Some("https://panel.example")
    );
    // Sin alta (no hay fichero de identidad): se dice, con la identidad nula y sin motivo de error.
    assert_eq!(
        v.campo("estado").and_then(Valor::como_texto),
        Some("sin_alta")
    );
    assert_eq!(v.campo("identity"), Some(&Valor::Nulo));
    assert!(v.campo("identity_pending").is_none());
    assert!(v.campo("identity_error").is_none());
}

/// Los nombres de campo de un JSON, en orden y con su ruta: la forma que el panel espera.
fn forma(v: &Valor, ruta: &str, fuera: &mut Vec<String>) {
    if let Some(o) = v.como_objeto() {
        for (k, x) in o.iter() {
            let aqui = format!("{ruta}.{k}");
            fuera.push(aqui.clone());
            forma(x, &aqui, fuera);
        }
    } else if let Some(primero) = v.como_lista().and_then(<[Valor]>::first) {
        forma(primero, &format!("{ruta}[]"), fuera);
    }
}

#[test]
fn el_trafico_de_la_colmena_responde_como_el_contrato() {
    let a = demonio("rest-trafico");
    let hoy = fecha_de_dia(dia_local(ahora_ms(), ZonaHoraria::Sistema).unwrap());
    let apunte = Apunte {
        cuenta: CuentaDeTrafico::Enviadas,
        par: None,
        n: 4,
    };
    a.d()
        .estado()
        .base
        .con(|al| al.escribir(|t| apuntar(t, &hoy, std::slice::from_ref(&apunte))))
        .unwrap();
    let s = servir(&a);
    let contrato = json(include_str!("datos/trafico_para_interfaces.json"));
    for (consulta, periodo) in [
        ("", "7"),
        ("?dias=7", "7"),
        ("?dias=30", "30"),
        ("?dias=todo", "todo"),
    ] {
        let r = pedir(&s, "GET", &format!("/api/hive/trafico{consulta}"), "", None);
        assert_eq!(r.estado, 200, "{consulta}: {}", r.texto());
        let v = cuerpo(&r);
        let esperado = contrato.campo("lecturas").unwrap().campo(periodo).unwrap();
        let (mut suya, mut del_contrato) = (Vec::new(), Vec::new());
        forma(&v, "", &mut suya);
        forma(esperado, "", &mut del_contrato);
        assert_eq!(suya, del_contrato, "{consulta}");
        assert_eq!(
            v.campo("periodo").and_then(Valor::como_texto),
            Some(periodo)
        );
        assert_eq!(
            v.campo("primer_dia").and_then(Valor::como_texto),
            Some(hoy.as_str())
        );
        let enviadas = v.campo("pides").unwrap().campo("enviadas").unwrap();
        assert_eq!(enviadas.como_numero(), Some(4.0));
    }
    for malo in ["?dias=8", "?dias=", "?dias=siempre"] {
        let r = pedir(&s, "GET", &format!("/api/hive/trafico{malo}"), "", None);
        assert_eq!(r.estado, 400, "{malo}");
        assert!(
            r.texto().contains("dias debe ser 7, 30 o todo"),
            "{}",
            r.texto()
        );
    }
    let sin = pedir_sin_sesion(&s, "GET", "/api/hive/trafico", "", None);
    assert_eq!(sin.estado, 401, "{}", sin.texto());
}

#[test]
fn diagnostico_de_entorno_con_cache() {
    let a = demonio("rest-doctor");
    guardar_sparks(&a, &[("riego", "huerto")]);
    let s = servir(&a);
    let r = pedir(&s, "GET", "/api/doctor", "", None);
    assert_eq!(r.estado, 200, "{}", r.texto());
    let v = cuerpo(&r);
    assert_eq!(v.campo("cached"), Some(&Valor::Booleano(false)));
    let d = v.campo("doctor").unwrap();
    assert!(d.campo("embedding_backend").is_some());
    assert!(d.campo("gpu").is_some());
    // La cobertura sale del almacén del propio demonio: ve el Spark recién guardado.
    assert_eq!(
        d.campo("corpus_status")
            .and_then(|c| c.campo("total_memories"))
            .and_then(Valor::como_numero),
        Some(1.0)
    );
    // Segunda petición: de la caché, sin recalcular.
    let v = cuerpo(&pedir(&s, "GET", "/api/doctor", "", None));
    assert_eq!(v.campo("cached"), Some(&Valor::Booleano(true)));
}

#[test]
fn el_demonio_arranca_el_rest_y_lo_cierra_al_apagar() {
    let mut a = con_rest("rest-activo", &[]);
    let http = http_del_estado(&a);
    assert_eq!(http.campo("enabled"), Some(&Valor::Booleano(true)));
    let puerto = http.campo("port").and_then(Valor::como_numero).unwrap() as u16;
    assert!(puerto > 0);
    assert!(a.log().contains(&format!(
        "panel REST en http://127.0.0.1:{puerto}/ (ENGRAM_HTTP)"
    )));

    // Responde de verdad por ese puerto, y lo que enseña el estado concuerda con lo que sirve.
    let texto = format!(
        "GET /api/daemon/status HTTP/1.1
Host: 127.0.0.1:{puerto}
Authorization: Bearer {}
Connection: close

",
        abrir_sesion(&a.d().estado().accesos)
    );
    let mut s = std::net::TcpStream::connect(("127.0.0.1", puerto)).unwrap();
    std::io::Write::write_all(&mut s, texto.as_bytes()).unwrap();
    let mut todo = String::new();
    std::io::Read::read_to_string(&mut s, &mut todo).unwrap();
    assert!(todo.starts_with("HTTP/1.1 200"), "{todo}");
    assert!(todo.contains(&format!("\"port\":{puerto}")), "{todo}");

    a.apagar();
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", puerto)).is_err(),
        "el puerto del REST sigue abierto tras apagar"
    );
}

#[test]
fn sin_la_variable_no_hay_rest() {
    let a = demonio("rest-apagado");
    assert_eq!(
        http_del_estado(&a).campo("enabled"),
        Some(&Valor::Booleano(false))
    );
    assert!(!a.log().contains("panel REST"));
}

#[test]
fn un_rest_que_no_arranca_no_tumba_el_demonio() {
    // Puerto ocupado por otro proceso: el demonio sigue y lo dice.
    let ocupado = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let puerto = ocupado.local_addr().unwrap().port().to_string();
    let a = con_rest("rest-ocupado", &[("ENGRAM_HTTP_PORT", &puerto)]);
    assert_eq!(
        http_del_estado(&a).campo("enabled"),
        Some(&Valor::Booleano(false))
    );
    assert!(a
        .log()
        .contains("no pude arrancar el panel REST (no crítico)"));
}

#[test]
fn engram_panel_sondea_y_lanza_sobre_un_demonio_de_verdad() {
    use engram_motor::consola::panel::{ejecutar, sondear_demonio, Mundo, Sondeo};
    use std::cell::RefCell;
    use std::time::Duration;

    // Sin demonio, el sondeo de producción lo dice (y no arranca nada).
    let armado = RefCell::new(Armado::nuevo("rest-panel-orden"));
    let (bd, config) = {
        let a = armado.borrow();
        (a.bd.clone(), a.config.clone())
    };
    assert_eq!(sondear_demonio(&bd, &config), Sondeo::SinDemonio);

    // «Lanzar» arranca un demonio de pruebas con el panel activo en un puerto efímero: el mismo
    // efecto que `engram demonio` con `ENGRAM_HTTP=1`, sin procesos desligados.
    let sondear = || sondear_demonio(&bd, &config);
    let lanzar = || {
        let mut a = armado.borrow_mut();
        a.config = con_variables(
            &a.config,
            &[("ENGRAM_HTTP", "1"), ("ENGRAM_HTTP_PORT", "0")],
        );
        a.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
        Ok(())
    };
    let abiertos = RefCell::new(Vec::<String>::new());
    let abrir = |u: &str| {
        abiertos.borrow_mut().push(u.to_string());
        Ok(())
    };
    let mundo = Mundo {
        sondear: &sondear,
        lanzar: &lanzar,
        abrir: &abrir,
        directorio_actual: &|| None,
        espera_arranque: Duration::from_secs(10),
        pausa: Duration::from_millis(50),
        orden: &|resto| format!("engram {resto}"),
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let codigo = ejecutar(&[], &mundo, &mut out, &mut err);
    assert_eq!(codigo, 0, "{}", String::from_utf8_lossy(&err));

    // Lo impreso es la dirección a secas; la que se abre lleva un vale de ese demonio, que abre una
    // sesión, y no la llave.
    let puerto = match sondear_demonio(&bd, &config) {
        Sondeo::ConPanel { puerto, .. } => puerto,
        otro => panic!("{otro:?}"),
    };
    let base = format!("http://127.0.0.1:{puerto}/");
    let salida = String::from_utf8(out).unwrap();
    assert!(salida.contains(&base) && !salida.contains('#'), "{salida}");
    let abierta = abiertos.borrow().join(" ");
    let vale = abierta.strip_prefix(&format!("{base}#vale=")).unwrap();
    let llave = armado.borrow().testigo();
    assert!(!abierta.contains(&llave) && !salida.contains(&llave));
    let canje = armado
        .borrow()
        .d()
        .estado()
        .accesos
        .canjear(&ClaveDeAcceso::leer(vale).unwrap());
    assert!(matches!(canje, Ok(Canje::Abierta(_))));
    let texto = format!(
        "GET / HTTP/1.1
Host: 127.0.0.1:{puerto}
Connection: close

"
    );
    let mut s = std::net::TcpStream::connect(("127.0.0.1", puerto)).unwrap();
    std::io::Write::write_all(&mut s, texto.as_bytes()).unwrap();
    let mut respuesta = String::new();
    std::io::Read::read_to_string(&mut s, &mut respuesta).unwrap();
    assert!(respuesta.starts_with("HTTP/1.1 200"));

    // Un demonio vivo sin panel se distingue de uno con panel.
    armado.borrow_mut().apagar();
    let mut sin = Armado::nuevo("rest-panel-sin");
    sin.arrancar_con(|o| o.documentos = Documentos(Arc::new(UnCubo)));
    assert_eq!(sondear_demonio(&sin.bd, &sin.config), Sondeo::SinPanel);
}

/// Los scripts de la vista del mapa se sirven sin sesión bajo `/panel/mapa/`, con su tipo y los
/// mismos bytes que su único dueño (la carpeta de la vista de la extensión): la tabla no es una copia.
#[test]
fn la_vista_del_mapa_se_sirve_sin_sesion_con_su_tipo() {
    let a = demonio("rest-vista-mapa");
    let s = servir(&a);
    let vista = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../extension/vscode/src/grafo/vista");
    for (fichero, tipo) in [
        ("puente.js", "text/javascript; charset=utf-8"),
        ("arranque.js", "text/javascript; charset=utf-8"),
        ("mapa.css", "text/css; charset=utf-8"),
    ] {
        let r = pedir_sin_sesion(&s, "GET", &format!("/panel/mapa/{fichero}"), "", None);
        assert_eq!(r.estado, 200, "{fichero}");
        assert_eq!(r.cabecera("content-type"), Some(tipo), "{fichero}");
        assert_eq!(r.cuerpo, std::fs::read(vista.join(fichero)).unwrap());
    }
    // La página del mapa y su anfitrión web (de `web/panel/mapa`, no de la vista) también van sin
    // sesión: un marco no puede mandar cabeceras; `/panel/mapa/` sin nombre sirve la página.
    let panel_mapa = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../web/panel/mapa");
    for (ruta, origen, tipo) in [
        ("/panel/mapa/", "index.html", "text/html; charset=utf-8"),
        (
            "/panel/mapa/index.html",
            "index.html",
            "text/html; charset=utf-8",
        ),
        (
            "/panel/mapa/anfitrion-web.js",
            "anfitrion-web.js",
            "text/javascript; charset=utf-8",
        ),
    ] {
        let r = pedir_sin_sesion(&s, "GET", ruta, "", None);
        assert_eq!(r.estado, 200, "{ruta}");
        assert_eq!(r.cabecera("content-type"), Some(tipo), "{ruta}");
        assert_eq!(r.cuerpo, std::fs::read(panel_mapa.join(origen)).unwrap());
    }
}

/// El recorrido de directorios no escapa por las rutas nuevas: ni hacia fuera del panel ni hacia
/// carpetas hermanas de la vista que la tabla no incrusta.
#[test]
fn el_recorrido_de_directorios_no_escapa_por_la_vista_del_mapa() {
    let a = demonio("rest-traversal-mapa");
    let s = servir(&a);
    for ruta in [
        "/panel/mapa/../../Cargo.toml",
        "/panel/mapa/%2e%2e/%2e%2e/.env",
        "/panel/mapa/..%2f..%2fCargo.toml",
        "/panel/mapa/pintor/../../x",
        "/panel/mapa/../../extension/vscode/package.json",
        "/panel/mapa/nada.js",
        "/panel/mapa/pintor/../../../Cargo.toml",
    ] {
        let r = pedir(&s, "GET", ruta, "", None);
        assert_eq!(r.estado, 404, "{ruta}");
        assert!(!r.texto().contains("[package]"), "{ruta}");
    }
}

/// `POST /api/mapa` y `/api/mapa/entidad` exigen sesión como el resto de la API.
#[test]
fn las_rutas_del_mapa_exigen_sesion() {
    let a = demonio("rest-mapa-sesion");
    let s = servir(&a);
    for ruta in ["/api/mapa", "/api/mapa/entidad"] {
        let r = pedir_sin_sesion(&s, "POST", ruta, "", Some("{}"));
        assert_eq!(r.estado, 401, "{ruta}");
        assert_eq!(r.cabecera("www-authenticate"), Some("Bearer"), "{ruta}");
        let mala = format!("Authorization: Bearer {}\r\n", "0".repeat(64));
        assert_eq!(
            pedir_sin_sesion(&s, "POST", ruta, &mala, Some("{}")).estado,
            401
        );
    }
}

/// El resultado de un método de la tubería (`admin.*`), sin el sobre.
fn resultado_de_la_tuberia(a: &Armado, metodo: &str, params: Valor) -> Valor {
    let mut c = a.cruda_autenticada();
    let m = c.llamar(1.0, metodo, params);
    assert!(m.campo("result").is_some(), "{metodo} falló: {m:?}");
    m.campo("result").cloned().unwrap_or(Valor::Nulo)
}

/// El REST devuelve EXACTAMENTE lo que `admin.grafo` para la misma base y las mismas carpetas
/// (los dos llaman al mismo núcleo), y las carpetas mal formadas se ignoran como allí.
#[test]
fn el_mapa_por_rest_es_el_de_admin_grafo() {
    let a = demonio("rest-mapa");
    guardar_sparks(
        &a,
        &[
            ("riego por goteo", "huerto"),
            ("poda de invierno", "huerto"),
            ("abono", "suelo"),
        ],
    );
    let s = servir(&a);
    let carpeta = a.dir.to_string_lossy().replace('\\', "\\\\");
    for cuerpo_rest in [
        "{}".to_string(),
        String::new(),
        format!(r#"{{"carpetas":["{carpeta}"]}}"#),
        // Mal formadas: no es lista / elementos que no son texto. Se ignoran, no fallan.
        r#"{"carpetas":"no es lista"}"#.to_string(),
        r#"{"carpetas":[1,null,{"a":2}]}"#.to_string(),
        "esto no es json".to_string(),
    ] {
        let r = pedir(&s, "POST", "/api/mapa", "", Some(&cuerpo_rest));
        assert_eq!(r.estado, 200, "{cuerpo_rest}: {}", r.texto());
        assert_eq!(r.cabecera("content-type"), Some("application/json"));
        let rest = cuerpo(&r);
        // Un cuerpo vacío o no JSON equivale a `{}` en el REST; en la tubería, a sin parámetros.
        let params = if cuerpo_rest.starts_with('{') {
            json(&cuerpo_rest)
        } else {
            Valor::Nulo
        };
        let tuberia = resultado_de_la_tuberia(&a, "admin.grafo", params);
        assert_eq!(rest, tuberia, "{cuerpo_rest}");
        assert_eq!(
            rest.campo("nodos")
                .and_then(Valor::como_lista)
                .map(<[_]>::len),
            Some(3)
        );
    }
}

/// `POST /api/mapa/entidad`: los pares de la revisión vigente y `{"caducado": true}` para una vieja
/// o ausente, igual que `admin.grafoEntidad`.
#[test]
fn la_entidad_por_rest_es_la_de_admin_grafo_entidad() {
    let a = demonio("rest-mapa-entidad");
    guardar_sparks(&a, &[("riego por goteo", "huerto"), ("poda", "huerto")]);
    let s = servir(&a);
    let mapa = cuerpo(&pedir(&s, "POST", "/api/mapa", "", Some("{}")));
    let revision = mapa.campo("revision").and_then(Valor::como_texto).unwrap();
    let vigente = format!(r#"{{"revision":"{revision}"}}"#);
    let r = pedir(&s, "POST", "/api/mapa/entidad", "", Some(&vigente));
    assert_eq!(r.estado, 200, "{}", r.texto());
    let rest = cuerpo(&r);
    assert!(rest.campo("entidad").is_some(), "{}", r.texto());
    assert_eq!(
        rest,
        resultado_de_la_tuberia(&a, "admin.grafoEntidad", json(&vigente))
    );
    for vieja in [r#"{"revision":"vieja"}"#, "{}", r#"{"revision":7}"#] {
        let r = pedir(&s, "POST", "/api/mapa/entidad", "", Some(vieja));
        assert_eq!(r.estado, 200, "{vieja}");
        assert_eq!(cuerpo(&r).campo("caducado"), Some(&Valor::Booleano(true)));
    }
    // Solo `POST`: la lectura de la ruta no existe.
    assert_eq!(pedir(&s, "GET", "/api/mapa", "", None).estado, 404);
    assert_eq!(pedir(&s, "GET", "/api/mapa/entidad", "", None).estado, 404);
}
