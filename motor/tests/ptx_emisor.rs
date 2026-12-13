#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Pruebas SIN GPU del PTX que emite el motor (corren siempre, también en la integración
//! continua de los tres sistemas):
//!
//! - el emisor produce EXACTAMENTE los textos guardados en `tests/datos/ptx/` (decisión G-3):
//!   las copias hacen visible en git cada cambio del PTX y evitan que emisor y texto diverjan;
//! - el contrato numérico del texto: sin instrucciones aproximadas, sin `.ftz`, sin atómicas de
//!   reales, todo redondeo explícito, registros declarados y etiquetas coherentes, y la firma
//!   del núcleo.
//!
//! Las comprobaciones de contrato de aquí son INDEPENDIENTES de `contrato::revisar_texto` (que
//! ya aplica el emisor al construir): una regla escrita dos veces con el mismo código no
//! detectaría que la regla misma esté mal.
//!
//! Si un cambio del emisor es intencionado: `cargo run --example emitir_ptx` y revisar el diff.

use engram_motor::inferencia::dispositivo::Variante;
use engram_motor::inferencia::gpu::ptx::{self, contrato, TipoParam};
use std::path::PathBuf;

fn copia(v: Variante) -> String {
    let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/datos/ptx")
        .join(format!("{}.ptx", v.nombre()));
    std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {}: {e}; se crea con `cargo run --example emitir_ptx`",
            ruta.display()
        )
    })
}

/// Las dos variantes: todo lo que se comprueba del texto vale para las dos.
const VARIANTES: [Variante; 2] = [Variante::Tensores, Variante::Dp4a];

fn texto(v: Variante) -> String {
    ptx::modulo(v)
        .unwrap_or_else(|e| panic!("el módulo {} no se emite: {e}", v.nombre()))
        .texto
}

/// Instrucciones del cuerpo (sin comentarios, directivas, etiquetas ni llaves).
fn instrucciones(t: &str) -> Vec<&str> {
    t.lines()
        .map(str::trim)
        .filter(|l| l.ends_with(';') && !l.starts_with('.') && !l.starts_with("//"))
        .collect()
}

/// Núcleos del módulo (los mismos en las dos variantes), en el orden del texto.
const NUCLEOS: [&str; 7] = [
    "producto_q8_e0",
    "producto_q8_e1",
    "producto_q8_e2",
    "cuantizar_q8",
    "residuo_norma",
    "atencion",
    "reunir_filas",
];

/// Texto de UN núcleo: desde su `.visible .entry` hasta el siguiente o el final.
fn seccion<'a>(t: &'a str, nombre: &str) -> &'a str {
    let inicio = t
        .find(&format!(".visible .entry {nombre}("))
        .unwrap_or_else(|| panic!("falta el núcleo {nombre}"));
    let resto = &t[inicio + 1..];
    let fin = resto
        .find(".visible .entry")
        .map_or(t.len(), |f| inicio + 1 + f);
    &t[inicio..fin]
}

/// Parámetros declarados por un núcleo, tal como los escribe el texto.
fn parametros(seccion: &str) -> Vec<&str> {
    seccion
        .lines()
        .filter(|l| l.trim_start().starts_with(".param"))
        .map(|l| l.trim().trim_end_matches(','))
        .collect()
}

#[test]
fn el_emisor_produce_exactamente_las_copias_guardadas() {
    for v in VARIANTES {
        assert!(
            texto(v) == copia(v),
            "el PTX emitido difiere de tests/datos/ptx/{}.ptx; si el cambio es intencionado, \
             regenerar con `cargo run --example emitir_ptx` y revisar el diff",
            v.nombre()
        );
    }
}

#[test]
fn la_emision_es_determinista() {
    for v in VARIANTES {
        assert_eq!(texto(v), texto(v), "{}", v.nombre());
    }
}

/// N1b cambia SOLO el bucle del producto: los otros cuatro núcleos son el mismo texto, y en los
/// tres del producto la `dp4a` no tiene ningún `mma` y sí 512 `dp4a` por bloque K (64 salidas por
/// hilo x 8 palabras de 4 bytes), mientras que la de tensores no tiene ninguno.
#[test]
fn la_variante_dp4a_cambia_solo_el_bucle_del_producto() {
    let (t, d) = (texto(Variante::Tensores), texto(Variante::Dp4a));
    for nombre in ["cuantizar_q8", "residuo_norma", "atencion", "reunir_filas"] {
        assert_eq!(seccion(&t, nombre), seccion(&d, nombre), "{nombre}");
    }
    for e in ptx::Epilogo::TODOS {
        let (st, sd) = (seccion(&t, e.nombre()), seccion(&d, e.nombre()));
        assert_eq!(sd.matches("mma.sync").count(), 0, "{}", e.nombre());
        assert_eq!(st.matches("dp4a").count(), 0, "{}", e.nombre());
        assert_eq!(sd.matches("dp4a.s32.s32").count(), 512, "{}", e.nombre());
        // Los mismos parámetros; límites propios de cada bucle (`producto::limites`): dos bloques
        // por multiprocesador con tensores y sin mínimo con `dp4a`. Y la misma escritura.
        assert_eq!(parametros(st), parametros(sd), "{}", e.nombre());
        assert!(st.contains(")\n.maxntid 256, 1, 1\n.minnctapersm 2\n{\n"));
        assert!(sd.contains(")\n.maxntid 256, 1, 1\n{\n"), "{}", e.nombre());
        for escritura in ["st.global.v2.f32", "st.global.u32"] {
            assert_eq!(
                st.matches(escritura).count(),
                sd.matches(escritura).count(),
                "{}",
                e.nombre()
            );
        }
    }
}

/// Mnemónico de una instrucción, sin la guarda (`@%p3 `) ni los operandos.
fn mnemonico(l: &str) -> &str {
    let sin_guarda = if l.starts_with('@') {
        l.split_once(' ').unwrap().1
    } else {
        l
    };
    sin_guarda.split(' ').next().unwrap()
}

#[test]
fn ninguna_instruccion_aproximada_ni_ftz_ni_atomica_de_reales() {
    let t: String = VARIANTES.into_iter().map(texto).collect();
    for l in instrucciones(&t) {
        let partes: Vec<&str> = mnemonico(l).split('.').collect();
        for malo in ["approx", "full", "ftz"] {
            assert!(!partes.contains(&malo), "`.{malo}` en `{l}`");
        }
        // Se mira el código de operación y no el texto suelto: `st.shared` contiene `red.`.
        for op in [
            "ex2", "lg2", "rsqrt", "sin", "cos", "tanh", "rcp", "atom", "red",
        ] {
            assert_ne!(partes[0], op, "`{op}` en `{l}`");
        }
    }
}

/// Cuenta las operaciones de reales y las conversiones con real de un trozo de texto, y exige el
/// modo explícito: `.rn` en las operaciones; en las conversiones, un modo de redondeo salvo al
/// ensanchar un real (f16 a f32, f32 a f64), que es exacto y PTX no lo admite.
fn redondeos(t: &str) -> (usize, usize) {
    let (mut aritmeticas, mut conversiones) = (0, 0);
    for l in instrucciones(t) {
        let partes: Vec<&str> = mnemonico(l).split('.').collect();
        let es_real = |p: &str| matches!(p, "f32" | "f64" | "f16");
        let real = partes.iter().any(|p| es_real(p));
        if real && matches!(partes[0], "add" | "sub" | "mul" | "fma" | "div" | "sqrt") {
            aritmeticas += 1;
            assert!(partes.contains(&"rn"), "sin .rn: `{l}`");
        }
        if partes[0] == "cvt" && real {
            conversiones += 1;
            let (destino, origen) = (partes[partes.len() - 2], partes[partes.len() - 1]);
            let ensancha = matches!((destino, origen), ("f32", "f16") | ("f64", "f32"));
            let modo = partes.iter().any(|p| {
                matches!(
                    *p,
                    "rn" | "rz" | "rm" | "rp" | "rni" | "rzi" | "rmi" | "rpi"
                )
            });
            assert!(ensancha || modo, "conversión sin modo: `{l}`");
        }
    }
    (aritmeticas, conversiones)
}

#[test]
fn todo_redondeo_es_explicito() {
    for v in VARIANTES {
        redondeos_del_modulo(&texto(v));
    }
}

/// Las cuentas de [`todo_redondeo_es_explicito`] para un módulo: son las mismas en las dos
/// variantes, porque la `dp4a` solo cambia cómo se obtiene el entero de cada bloque.
fn redondeos_del_modulo(t: &str) {
    redondeos(t);
    // Producto: en el cuerpo del bucle, 64 conversiones, 64 productos de escalas y 64 fma; en el
    // epílogo, 64 sumas del sesgo. Cuantizar: dos divisiones y un producto; tres conversiones (a
    // entero al par, a f16 y vuelta). Norma: 32 sumas del residuo y 32 en f64 (pasada 1), 32
    // restas, 32 cuadrados y 32 sumas en f64 (pasada 2), media, varianza, eps, raíz y escala (5) y
    // cuatro por valor de salida; 64 ensanches a f64 y cuatro conversiones (media, varianza y el
    // ancho en f32 y en f64). Atención: por clave, 64 fma del producto escalar, 7 sumas de la
    // reducción, la escala, dos restas, 18 de la réplica en f64 de la exponencial (3 conversiones)
    // y 33 de su vía rápida en f32, 64 productos del reescalado, 64 fma del acumulador y 2 de la suma; dos veces (con y sin emulación, que añade
    // 128 + 128 idas y vueltas por f16); al final una división y 64 productos; 64 + 32 ensanches de
    // f16 (consulta y teselas). Fijar la cuenta descarta que el filtro no vea nada.
    assert_eq!(redondeos(seccion(t, "producto_q8_e0")), (64 * 3, 64));
    // E1 y E2: el mismo cuerpo y 64 conversiones a f16 más (índice de la GELU o la salida). E1
    // cuantiza además cada una de sus 8 filas (un bloque Q8_0 por cuarteto): dos divisiones y 8
    // productos; 8 conversiones a entero al par y la ida y vuelta por f16 de la escala.
    assert_eq!(
        redondeos(seccion(t, "producto_q8_e1")),
        (64 * 3 + 8 * 10, 128 + 8 * 10)
    );
    assert_eq!(redondeos(seccion(t, "producto_q8_e2")), (64 * 3, 128));
    // Reunir filas copia bits: ninguna cuenta.
    assert_eq!(redondeos(seccion(t, "reunir_filas")), (0, 0));
    assert_eq!(redondeos(seccion(t, "cuantizar_q8")), (3, 3));
    assert_eq!(redondeos(seccion(t, "residuo_norma")), (169, 68));
    assert_eq!(
        redondeos(seccion(t, "atencion")),
        (2 * (222 + 33) + 65, 2 * 3 + 256 + 96)
    );
    // Las dos sumas de la fila (valores y cuadrados) van en doble precisión: 32 + 32 por tesela.
    assert_eq!(
        seccion(t, "residuo_norma").matches("add.rn.f64").count(),
        64
    );
}

#[test]
fn las_constantes_reales_son_hexadecimales() {
    let t: String = VARIANTES.into_iter().map(texto).collect();
    for l in instrucciones(&t) {
        let (prefijo, cifras) = if l.starts_with("mov.f32") {
            ("0f", 8)
        } else if l.starts_with("mov.f64") {
            ("0d", 16)
        } else {
            continue;
        };
        let c = l.rsplit(", ").next().unwrap().trim_end_matches(';');
        // Una copia entre registros también es un `mov` de reales: solo se miran inmediatos.
        if c.starts_with('%') {
            continue;
        }
        assert!(
            c.starts_with(prefijo)
                && c.len() == 2 + cifras
                && u64::from_str_radix(&c[2..], 16).is_ok(),
            "constante no hexadecimal en `{l}`"
        );
    }
}

#[test]
fn registros_declarados_y_etiquetas_coherentes() {
    for v in VARIANTES {
        etiquetas_del_modulo(&texto(v));
    }
}

fn etiquetas_del_modulo(t: &str) {
    assert_eq!(contrato::revisar_texto(t), Vec::<String>::new());
    // Y, a mano: en cada núcleo, cada etiqueta definida se usa y se define una sola vez.
    for (nombre, cuantas) in NUCLEOS.into_iter().zip([2, 2, 2, 1, 5, 16, 2]) {
        let s = seccion(t, nombre);
        let definidas: Vec<&str> = s
            .lines()
            .filter(|l| l.starts_with("$L_") && l.ends_with(':'))
            .map(|l| l.trim_end_matches(':'))
            .collect();
        assert_eq!(definidas.len(), cuantas, "{nombre}");
        for e in &definidas {
            assert!(
                s.contains(&format!("bra {e};")),
                "{nombre}: etiqueta sin salto: {e}"
            );
        }
    }
}

#[test]
fn las_firmas_son_las_que_declara_el_texto() {
    // El anfitrión no distingue variantes: las firmas son idénticas.
    assert_eq!(
        ptx::modulo(Variante::Tensores).unwrap().firmas,
        ptx::modulo(Variante::Dp4a).unwrap().firmas
    );
    for v in VARIANTES {
        firmas_del_modulo(&texto(v), ptx::modulo(v).unwrap().firmas);
    }
}

fn firmas_del_modulo(t: &str, firmas: Vec<ptx::Firma>) {
    let nombres: Vec<&str> = firmas.iter().map(|f| f.nombre.as_str()).collect();
    assert_eq!(nombres, NUCLEOS);
    for f in &firmas {
        let desde_firma: Vec<String> = f
            .parametros
            .iter()
            .map(|(nombre, tipo)| {
                let tipo = match tipo {
                    TipoParam::U64 => "u64",
                    TipoParam::U32 => "u32",
                };
                format!(".param .{tipo} {}_{nombre}", f.nombre)
            })
            .collect();
        assert_eq!(
            desde_firma,
            parametros(seccion(t, &f.nombre)),
            "{}",
            f.nombre
        );
    }
    assert_eq!(
        parametros(seccion(t, "cuantizar_q8")),
        [
            ".param .u64 cuantizar_q8_entrada",
            ".param .u64 cuantizar_q8_enteros",
            ".param .u64 cuantizar_q8_escalas",
            ".param .u32 cuantizar_q8_filas",
            ".param .u32 cuantizar_q8_bloques",
            ".param .u32 cuantizar_q8_zancada",
        ]
    );
    assert!(seccion(t, "cuantizar_q8").contains(")\n.maxntid 256, 1, 1\n{\n"));
    assert_eq!(
        parametros(seccion(t, "residuo_norma")),
        [
            ".param .u64 residuo_norma_x",
            ".param .u64 residuo_norma_residuo",
            ".param .u64 residuo_norma_peso",
            ".param .u64 residuo_norma_sesgo",
            ".param .u32 residuo_norma_filas",
            ".param .u32 residuo_norma_ancho",
            ".param .u32 residuo_norma_eps_bits",
            ".param .u32 residuo_norma_con_residuo",
        ]
    );
    assert!(seccion(t, "residuo_norma").contains(")\n.maxntid 128, 1, 1\n{\n"));
    assert_eq!(
        parametros(seccion(t, "atencion")),
        [
            ".param .u64 atencion_qkv",
            ".param .u64 atencion_parejas",
            ".param .u64 atencion_salida",
            ".param .u64 atencion_tabla_exp",
            ".param .u32 atencion_cabezas",
        ]
    );
    assert!(seccion(t, "atencion").contains(")\n.maxntid 128, 1, 1\n{\n"));
    assert_eq!(
        parametros(seccion(t, "reunir_filas")),
        [
            ".param .u64 reunir_filas_origen",
            ".param .u64 reunir_filas_filas",
            ".param .u64 reunir_filas_destino",
            ".param .u32 reunir_filas_ancho",
        ]
    );
    // Los tres epílogos comparten firma; E1 añade al final la tabla de la GELU y las escalas Q8_0
    // de su salida.
    let e0 = parametros(seccion(t, "producto_q8_e0"));
    let con_nombre =
        |e: &str| -> Vec<String> { e0.iter().map(|p| p.replace("producto_q8_e0", e)).collect() };
    assert_eq!(
        parametros(seccion(t, "producto_q8_e2")),
        con_nombre("producto_q8_e2")
    );
    let mut e1 = con_nombre("producto_q8_e1");
    e1.push(".param .u64 producto_q8_e1_tabla_gelu".to_string());
    e1.push(".param .u64 producto_q8_e1_esc_salida".to_string());
    assert_eq!(parametros(seccion(t, "producto_q8_e1")), e1);
}

#[test]
fn firma_y_cabecera_del_nucleo() {
    assert!(texto(Variante::Dp4a).contains(".version 7.0\n.target sm_61\n.address_size 64\n"));
    let todo = texto(Variante::Tensores);
    let t = seccion(&todo, "producto_q8_e0");
    assert!(todo.contains(".version 7.0\n.target sm_80\n.address_size 64\n"));
    assert!(t.contains(".visible .entry producto_q8_e0(\n"));
    assert!(t.contains(")\n.maxntid 256, 1, 1\n.minnctapersm 2\n{\n"));
    let params = parametros(t);
    assert_eq!(
        params,
        [
            ".param .u64 producto_q8_e0_act",
            ".param .u64 producto_q8_e0_esc_act",
            ".param .u64 producto_q8_e0_pesos",
            ".param .u64 producto_q8_e0_esc_pesos",
            ".param .u64 producto_q8_e0_sesgo",
            ".param .u64 producto_q8_e0_salida",
            ".param .u32 producto_q8_e0_m",
            ".param .u32 producto_q8_e0_n",
            ".param .u32 producto_q8_e0_k",
        ]
    );
    // La firma que recibe el anfitrión es la misma lista: `las_firmas_son_las_que_declara_el_texto`.
    // 16 `mma` por bloque K (4 fragmentos de A x 4 de B), con la forma y los tipos del contrato.
    assert_eq!(
        t.matches("mma.sync.aligned.m16n8k32.row.col.s32.s8.s8.s32")
            .count(),
        16
    );
    // Escritura de cada epílogo: 32 pares de columnas por hilo, f32 en E0, dos enteros Q8_0 en
    // 16 bits en E1, una palabra con dos f16 en E2; E1 escribe además la escala de cada una de
    // sus 8 filas (solo el primer carril del cuarteto).
    for (nombre, escritura) in [
        ("producto_q8_e0", "st.global.v2.f32"),
        ("producto_q8_e1", "st.global.u16"),
        ("producto_q8_e2", "st.global.u32"),
    ] {
        assert_eq!(
            seccion(&todo, nombre).matches(escritura).count(),
            32,
            "{nombre}"
        );
    }
    assert_eq!(
        seccion(&todo, "producto_q8_e1")
            .matches("st.global.f32")
            .count(),
        8
    );
}
