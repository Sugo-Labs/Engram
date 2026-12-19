//! Dueño de las fuentes WGSL y de cómo se componen: prólogo de ajustes + `comun.wgsl` + el
//! sombreador de cada pasada. Lo usan la GPU (wasm) y la prueba que valida los sombreadores sin
//! navegador (criterio 43), así que las dos ven exactamente el mismo texto.

use crate::ajustes;
use crate::colores::MAX_COLORES;

const COMUN: &str = include_str!("sombreadores/comun.wgsl");
const FIBRA: &str = include_str!("sombreadores/fibra.wgsl");
const CUERPO: &str = include_str!("sombreadores/cuerpo.wgsl");
const ANILLO: &str = include_str!("sombreadores/anillo.wgsl");
const POST: &str = include_str!("sombreadores/post.wgsl");

/// Constante sobrescribible de `fibra.wgsl` con los segmentos de la Bézier; la fija cada tubería.
pub const CONSTANTE_SEGMENTOS: &str = "SEG";

/// Los módulos de sombreado, uno por familia de pasada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modulo {
    /// Fibras (fuertes, bruma y resaltadas): `vs_fibra` / `fs_fibra`.
    Fibra,
    /// Cuerpos de los nodos: `vs_cuerpo` / `fs_cuerpo`.
    Cuerpo,
    /// Anillos del punto señalado y sus vecinos: `vs_anillo` / `fs_anillo`.
    Anillo,
    /// Pantalla completa: `vs_pantalla` con `fs_bloom` o `fs_tonos`.
    Post,
}

impl Modulo {
    /// Todos.
    pub const TODOS: [Modulo; 4] = [Modulo::Fibra, Modulo::Cuerpo, Modulo::Anillo, Modulo::Post];

    /// Fuente WGSL completa del módulo.
    pub fn fuente(self) -> String {
        let propio = match self {
            Self::Fibra => FIBRA,
            Self::Cuerpo => CUERPO,
            Self::Anillo => ANILLO,
            Self::Post => POST,
        };
        let mut s = ajustes::prologo_wgsl();
        s.push_str(&format!("const MAX_COLORES: u32 = {MAX_COLORES}u;\n"));
        s.push_str(COMUN);
        s.push_str(propio);
        s
    }

    /// Nombre para depurar (etiqueta de wgpu).
    pub fn nombre(self) -> &'static str {
        match self {
            Self::Fibra => "fibra",
            Self::Cuerpo => "cuerpo",
            Self::Anillo => "anillo",
            Self::Post => "post",
        }
    }
}

#[cfg(test)]
// naga solo existe como dependencia de desarrollo en nativo.
#[cfg(not(target_arch = "wasm32"))]
mod pruebas {
    //! Validación de los sombreadores sin navegador, con naga (el compilador WGSL de wgpu).

    use super::*;
    use crate::colores::UniformePaleta;
    use crate::escena::{NodoGpu, ParGpu};
    use crate::vista::UniformeVista;
    use std::mem::{offset_of, size_of};

    fn validar(m: Modulo) -> naga::Module {
        let fuente = m.fuente();
        let modulo = naga::front::wgsl::parse_str(&fuente)
            .unwrap_or_else(|e| panic!("{}: {}", m.nombre(), e.emit_to_string(&fuente)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::default(),
        )
        .validate(&modulo)
        .unwrap_or_else(|e| panic!("{}: {}", m.nombre(), e.emit_to_string(&fuente)));
        modulo
    }

    #[test]
    fn todos_los_modulos_validan_y_tienen_sus_entradas() {
        let entradas: [(Modulo, &[&str]); 4] = [
            (Modulo::Fibra, &["vs_fibra", "fs_fibra"]),
            (Modulo::Cuerpo, &["vs_cuerpo", "fs_cuerpo"]),
            (Modulo::Anillo, &["vs_anillo", "fs_anillo"]),
            (Modulo::Post, &["vs_pantalla", "fs_bloom", "fs_tonos"]),
        ];
        for (m, nombres) in entradas {
            let modulo = validar(m);
            for n in nombres {
                assert!(
                    modulo.entry_points.iter().any(|e| e.name == *n),
                    "{}: falta {n}",
                    m.nombre()
                );
            }
        }
        let fibra = validar(Modulo::Fibra);
        assert!(fibra
            .overrides
            .iter()
            .any(|(_, o)| o.name.as_deref() == Some(CONSTANTE_SEGMENTOS)));
    }

    /// Miembros (nombre, desplazamiento) y tamaño de un struct WGSL según naga.
    fn diseno(modulo: &naga::Module, nombre: &str) -> (Vec<(String, u32)>, u32) {
        let mut capas = naga::proc::Layouter::default();
        capas.update(modulo.to_ctx()).unwrap();
        let (h, ty) = modulo
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some(nombre))
            .unwrap_or_else(|| panic!("sin struct {nombre}"));
        let naga::TypeInner::Struct { members, span } = &ty.inner else {
            panic!("{nombre} no es struct")
        };
        assert_eq!(capas[h].size, *span);
        (
            members
                .iter()
                .map(|m| (m.name.clone().unwrap_or_default(), m.offset))
                .collect(),
            *span,
        )
    }

    #[test]
    fn los_disenos_de_memoria_casan_con_rust() {
        let fibra = validar(Modulo::Fibra);
        let o = |v: usize| v as u32;
        type Caso = (&'static str, Vec<(&'static str, u32)>, usize);
        let casos: [Caso; 4] = [
            (
                "Vista",
                vec![
                    ("vp", o(offset_of!(UniformeVista, vp))),
                    ("res", o(offset_of!(UniformeVista, res))),
                    ("tiempo", o(offset_of!(UniformeVista, tiempo))),
                    ("dist", o(offset_of!(UniformeVista, dist))),
                    ("radio", o(offset_of!(UniformeVista, radio))),
                    ("relleno0", o(offset_of!(UniformeVista, relleno0))),
                    ("relleno1", o(offset_of!(UniformeVista, relleno1))),
                    ("relleno2", o(offset_of!(UniformeVista, relleno2))),
                ],
                size_of::<UniformeVista>(),
            ),
            (
                "Paleta",
                vec![
                    ("clases", o(offset_of!(UniformePaleta, clases))),
                    ("fondo", o(offset_of!(UniformePaleta, fondo))),
                    ("neutro", o(offset_of!(UniformePaleta, neutro))),
                    ("colores", o(offset_of!(UniformePaleta, colores))),
                ],
                size_of::<UniformePaleta>(),
            ),
            (
                "Nodo",
                vec![
                    // El sombreador declara x, y, z sueltos; en Rust son los tres de `pos`.
                    ("x", o(offset_of!(NodoGpu, pos))),
                    ("y", o(offset_of!(NodoGpu, pos) + 4)),
                    ("z", o(offset_of!(NodoGpu, pos) + 8)),
                    ("importancia", o(offset_of!(NodoGpu, importancia))),
                    ("id", o(offset_of!(NodoGpu, id))),
                ],
                size_of::<NodoGpu>(),
            ),
            (
                "Par",
                vec![
                    ("a", o(offset_of!(ParGpu, a))),
                    ("b", o(offset_of!(ParGpu, b))),
                    ("banderas", o(offset_of!(ParGpu, banderas))),
                    ("peso", o(offset_of!(ParGpu, peso))),
                ],
                size_of::<ParGpu>(),
            ),
        ];
        for (nombre, rust, tam) in casos {
            let (wgsl, span) = diseno(&fibra, nombre);
            let rust: Vec<(String, u32)> =
                rust.into_iter().map(|(n, d)| (n.to_owned(), d)).collect();
            assert_eq!(wgsl, rust, "{nombre}");
            assert_eq!(span as usize, tam, "{nombre}");
        }
    }

    #[test]
    fn todos_los_ajustes_se_usan() {
        // Los que solo usa Rust (teselado por tubería).
        const SOLO_RUST: [&str; 2] = ["FIB_SEGMENTOS_FUERTES", "FIB_SEGMENTOS_ENTIDAD"];
        // Solo código: un nombre citado en un comentario no cuenta como uso.
        let wgsl: String = [COMUN, FIBRA, CUERPO, ANILLO, POST]
            .iter()
            .flat_map(|f| f.lines())
            .map(|l| l.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        for n in ajustes::NOMBRES {
            let usado = wgsl.contains(n);
            assert_eq!(
                usado,
                !SOLO_RUST.contains(n),
                "{n}: usado en WGSL = {usado}"
            );
        }
    }

    #[test]
    fn los_sombreadores_no_traen_numeros_de_aspecto_propios() {
        // Regla del apartado 17: los números del aspecto viven en ajustes.rs. Se vigilan los
        // literales con decimales fuera de los permitidos (estructurales: medios, unos, ceros,
        // constantes del hash y de 2π, épsilon, los pesos fijos de la forma del contorno y el umbral 0,8
        // con que se elige un eje no paralelo a un vector unitario).
        const PERMITIDOS: [&str; 18] = [
            "6.0",
            "0.0",
            "1.0",
            "2.0",
            "3.0",
            "4.0",
            "5.0",
            "0.5",
            "0.8",
            "0.3",
            "0.2",
            "-1.0",
            "-2.0",
            "1.0e-3",
            "1.0e-6",
            "1.0e-4",
            "6.2831853",
            "4294967296.0",
        ];
        for (nombre, fuente) in [
            ("comun", COMUN),
            ("fibra", FIBRA),
            ("cuerpo", CUERPO),
            ("anillo", ANILLO),
            ("post", POST),
        ] {
            for linea in fuente.lines().map(|l| l.split("//").next().unwrap_or("")) {
                for token in
                    linea.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'e' || c == '-'))
                {
                    let t = token.trim_start_matches('-');
                    let numero =
                        t.contains('.') && t.chars().next().is_some_and(|c| c.is_ascii_digit());
                    let t_con_signo = token;
                    assert!(
                        !numero || PERMITIDOS.contains(&t) || PERMITIDOS.contains(&t_con_signo),
                        "{nombre}: número de aspecto «{token}» en «{}»",
                        linea.trim()
                    );
                }
            }
        }
    }
}
