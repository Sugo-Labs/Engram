//! Posiciones guardadas del mapa del corpus y su huella.
//!
//! Dueño del FORMATO, la VALIDACIÓN, la HUELLA y la lectura y escritura de la clave
//! `mapa_posiciones` de `corpus_meta` (que se toca solo a través de `almacen::meta`: aquí no hay
//! SQL). Valor guardado: `{"v":2,"huella":"<hex>","p":[[id,x,y,z],...]}`, ordenado por id y con
//! las tres coordenadas redondeadas a milésimas. Un valor de otra versión (el `v:1` del mapa
//! plano incluido) es desconocido: se descarta y el mapa se coloca en frío, sin migración.
//!
//! Por qué una sola clave y no una tabla: las posiciones son un dato derivado que se recalcula
//! entero cuando falta o no vale; así no hay migración y un motor anterior sigue abriendo la base.
//!
//! La lectura es entrada NO FIABLE (reglas B.9): tope de tamaño, versión conocida, forma exacta,
//! ids válidos y ascendentes, números finitos y acotados. Nada de eso es un error: se devuelve
//! [`PosicionesGuardadas::Descartada`] con su motivo y quien orquesta lo cuenta y coloca en frío.
//!
//! La huella resume lo que DETERMINA el mapa: los ids, el proyecto de cada nodo y los pares con su
//! peso en milésimas. La importancia y los textos cambian con el uso y no mueven el mapa, así que
//! no entran. El resumen es el SHA-256 del motor (`cifra::Huella`), el mismo de `content_hash`.
//!
//! Puerta pública: [`CLAVE`], [`redondear_milesimas`], [`NodoDeHuella`], [`ParDeHuella`],
//! [`calcular_huella`], [`Posicion`], [`PosicionesGuardadas`], [`MotivoDescarte`],
//! [`leer_posiciones`] y [`guardar_posiciones`].

use std::fmt;

use crate::almacen::id::IdMemoria;
use crate::almacen::meta;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::cifra::Huella;
use crate::error::ErrorAlmacen;
use crate::json::{self, Valor};
use crate::mapa::colocacion::Punto;

/// Clave de `corpus_meta` donde viven las posiciones.
pub const CLAVE: &str = "mapa_posiciones";

/// Versión del formato guardado. Subirla hace que un valor viejo se descarte y se coloque en frío.
/// La 2 es la del mapa en el espacio (tres coordenadas); la 1, la del plano, ya no se lee.
pub const VERSION: u32 = 2;

/// Tamaño máximo del valor leído (reglas B.9): un corpus de 20.000 nodos ocupa ~0,8 MiB, así que
/// 8 MiB cubre con holgura y corta un valor hinchado antes de parsearlo.
pub const TOPE_BYTES: usize = 8 * 1024 * 1024;

/// Valor absoluto máximo de una coordenada. La colocación acota el mapa mucho por debajo; el tope
/// existe para rechazar un valor guardado absurdo (y para que redondear a milésimas no sature).
pub const COORDENADA_MAXIMA: f64 = 1.0e6;

/// Factor de las milésimas.
const MILESIMAS: f64 = 1000.0;

/// Redondea a tres decimales. Único dueño del redondeo a milésimas: lo usan el guardado, la
/// colocación en tibio (parte de lo guardado, redondeado) y la huella de los pesos, para que las
/// tres vean exactamente los mismos números.
pub fn redondear_milesimas(x: f64) -> f64 {
    (x * MILESIMAS).round() / MILESIMAS
}

/// `x` en milésimas enteras, para la huella (un entero no tiene ambigüedad de formato).
/// Un valor no finito da 0: la huella no debe fallar, y un peso así lo trata su dueño antes.
fn milesimas(x: f64) -> i64 {
    // Saturación de `as` intencionada: `NaN` da 0 y el infinito, el extremo del rango.
    (x * MILESIMAS).round() as i64
}

/// Un nodo tal como entra en la huella.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodoDeHuella<'a> {
    /// Identificador del Spark.
    pub id: IdMemoria,
    /// Clave de casado de su proyecto, o `None` si no tiene.
    pub proyecto: Option<&'a str>,
}

/// Un par tal como entra en la huella.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParDeHuella {
    /// Extremo de id menor.
    pub a: IdMemoria,
    /// Extremo de id mayor.
    pub b: IdMemoria,
    /// Peso combinado del par; la huella lo toma en milésimas.
    pub peso: f64,
}

/// Prefijo de la entrada de la huella: versiona la codificación para que cambiarla invalide las
/// huellas viejas en vez de coincidir por casualidad.
const PREFIJO_HUELLA: &[u8] = b"engram-mapa-huella-v1";

/// Longitud como 8 bytes: delimita cada tramo para que dos grafos distintos no den los mismos
/// bytes (p. ej. proyectos «ab»+«c» frente a «a»+«bc»).
fn longitud(datos: &mut Vec<u8>, n: usize) {
    datos.extend_from_slice(&(n as u64).to_le_bytes());
}

/// Huella de un grafo: ids de los nodos EN EL ORDEN DADO, proyecto de cada uno y pares `(a, b,
/// peso)` en el orden dado con el peso en milésimas. Quien llama pasa nodos por id y pares por
/// `(a, b)`, el orden en que los lee el almacén.
pub fn calcular_huella(nodos: &[NodoDeHuella<'_>], pares: &[ParDeHuella]) -> Huella {
    let mut datos =
        Vec::with_capacity(PREFIJO_HUELLA.len() + 16 + nodos.len() * 17 + pares.len() * 24);
    datos.extend_from_slice(PREFIJO_HUELLA);
    longitud(&mut datos, nodos.len());
    for n in nodos {
        datos.extend_from_slice(&n.id.valor().to_le_bytes());
        match n.proyecto {
            // Etiqueta aparte: «sin proyecto» y «proyecto vacío» no se confunden.
            None => datos.push(0),
            Some(p) => {
                datos.push(1);
                longitud(&mut datos, p.len());
                datos.extend_from_slice(p.as_bytes());
            }
        }
    }
    longitud(&mut datos, pares.len());
    for p in pares {
        datos.extend_from_slice(&p.a.valor().to_le_bytes());
        datos.extend_from_slice(&p.b.valor().to_le_bytes());
        datos.extend_from_slice(&milesimas(p.peso).to_le_bytes());
    }
    Huella::de_contenido(&datos)
}

/// Posición de un nodo en el mapa.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Posicion {
    /// Spark al que pertenece.
    pub id: IdMemoria,
    /// Dónde está.
    pub punto: Punto,
}

/// Por qué se descartó un valor guardado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoDescarte {
    /// Supera [`TOPE_BYTES`].
    Grande,
    /// No es JSON válido.
    Ilegible,
    /// Versión distinta de [`VERSION`].
    Version,
    /// JSON válido pero con otra forma (campos, tipos o longitudes).
    Forma,
    /// Un id no es un entero válido de memoria.
    IdInvalido,
    /// Los ids no son estrictamente ascendentes (repetido o desordenado).
    IdsNoAscendentes,
    /// Una coordenada no es finita o supera [`COORDENADA_MAXIMA`].
    Coordenada,
}

impl fmt::Display for MotivoDescarte {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Grande => "supera el tope de tamaño",
            Self::Ilegible => "no es JSON válido",
            Self::Version => "versión de formato desconocida",
            Self::Forma => "forma distinta de la esperada",
            Self::IdInvalido => "id de Spark no válido",
            Self::IdsNoAscendentes => "ids repetidos o desordenados",
            Self::Coordenada => "coordenada no finita o fuera de rango",
        })
    }
}

/// Resultado de leer la clave.
#[derive(Debug, Clone, PartialEq)]
pub enum PosicionesGuardadas {
    /// No hay valor guardado.
    Ausente,
    /// Valor que pasa toda la validación.
    Valida {
        /// Huella con la que se colocó.
        huella: Huella,
        /// Posiciones por id ascendente.
        posiciones: Vec<Posicion>,
    },
    /// Hay un valor pero no es fiable: quien orquesta lo cuenta y coloca en frío.
    Descartada(MotivoDescarte),
}

/// Lee y valida las posiciones guardadas. Un valor que no valida NO es un error.
///
/// # Errors
///
/// [`ErrorAlmacen`] solo si falla la lectura en SQLite.
pub fn leer_posiciones(l: &Lectura<'_>) -> Result<PosicionesGuardadas, ErrorAlmacen> {
    Ok(match meta::leer(l, CLAVE)? {
        None => PosicionesGuardadas::Ausente,
        Some(texto) => interpretar(&texto),
    })
}

/// Valida el texto guardado. Aparte de la lectura para que se pruebe sin base de datos.
fn interpretar(texto: &str) -> PosicionesGuardadas {
    match validar(texto) {
        Ok((huella, posiciones)) => PosicionesGuardadas::Valida { huella, posiciones },
        Err(m) => PosicionesGuardadas::Descartada(m),
    }
}

fn validar(texto: &str) -> Result<(Huella, Vec<Posicion>), MotivoDescarte> {
    if texto.len() > TOPE_BYTES {
        return Err(MotivoDescarte::Grande);
    }
    let raiz = json::leer(texto).map_err(|_| MotivoDescarte::Ilegible)?;
    let objeto = raiz.como_objeto().ok_or(MotivoDescarte::Forma)?;
    // Forma exacta: ni campos de menos ni de más (un campo extra delata otro formato).
    if objeto.len() != 3 {
        return Err(MotivoDescarte::Forma);
    }
    let version = objeto
        .obtener("v")
        .and_then(Valor::como_numero)
        .ok_or(MotivoDescarte::Forma)?;
    if version != f64::from(VERSION) {
        return Err(MotivoDescarte::Version);
    }
    let huella = objeto
        .obtener("huella")
        .and_then(Valor::como_texto)
        .and_then(|t| Huella::leer(t).ok())
        .ok_or(MotivoDescarte::Forma)?;
    let lista = objeto
        .obtener("p")
        .and_then(Valor::como_lista)
        .ok_or(MotivoDescarte::Forma)?;
    let mut posiciones: Vec<Posicion> = Vec::with_capacity(lista.len());
    for entrada in lista {
        let fila = entrada.como_lista().ok_or(MotivoDescarte::Forma)?;
        let [id, x, y, z] = fila else {
            return Err(MotivoDescarte::Forma);
        };
        let numero = |v: &Valor| v.como_numero().ok_or(MotivoDescarte::Forma);
        let id = IdMemoria::desde_js(numero(id)?).map_err(|_| MotivoDescarte::IdInvalido)?;
        let punto = Punto::nuevo(numero(x)?, numero(y)?, numero(z)?);
        if !punto_valido(punto) {
            return Err(MotivoDescarte::Coordenada);
        }
        if posiciones.last().is_some_and(|p| p.id >= id) {
            return Err(MotivoDescarte::IdsNoAscendentes);
        }
        posiciones.push(Posicion { id, punto });
    }
    Ok((huella, posiciones))
}

fn punto_valido(p: Punto) -> bool {
    p.coordenadas()
        .iter()
        .all(|c| c.is_finite() && c.abs() <= COORDENADA_MAXIMA)
}

/// Guarda las posiciones (redondeadas a milésimas) con su huella, dentro de la transacción dada.
/// Las posiciones deben venir por id estrictamente ascendente: es lo que [`leer_posiciones`]
/// exige, y un valor que no se pudiera volver a leer sería un guardado inútil.
///
/// # Errors
///
/// [`ErrorAlmacen::Regla`] sin escribir nada si alguna coordenada no es finita o supera
/// [`COORDENADA_MAXIMA`], si los ids no son ascendentes o si el valor superaría [`TOPE_BYTES`];
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn guardar_posiciones(
    t: &mut Transaccion<'_>,
    huella: &Huella,
    posiciones: &[Posicion],
) -> Result<(), ErrorAlmacen> {
    let regla = |mensaje: String| ErrorAlmacen::Regla { mensaje };
    let mut filas = Vec::with_capacity(posiciones.len());
    let mut previo: Option<IdMemoria> = None;
    for p in posiciones {
        if !punto_valido(p.punto) {
            return Err(regla(format!(
                "mapa: la posición del Spark {} no es finita o está fuera de rango",
                p.id
            )));
        }
        if previo.is_some_and(|q| q >= p.id) {
            return Err(regla(
                "mapa: las posiciones deben ir por id estrictamente ascendente".to_owned(),
            ));
        }
        previo = Some(p.id);
        let mut fila = vec![p.id.a_json()];
        fila.extend(
            p.punto
                .coordenadas()
                .map(|c| Valor::Numero(redondear_milesimas(c))),
        );
        filas.push(Valor::Lista(fila));
    }
    let valor = json::objeto([
        ("v", Valor::Numero(f64::from(VERSION))),
        ("huella", Valor::Texto(huella.to_string())),
        ("p", Valor::Lista(filas)),
    ]);
    let texto = json::escribir(&valor).map_err(|e| regla(format!("mapa: {e}")))?;
    if texto.len() > TOPE_BYTES {
        return Err(regla(format!(
            "mapa: las posiciones ocupan {} bytes y el tope es {TOPE_BYTES}",
            texto.len()
        )));
    }
    meta::fijar(t, CLAVE, &texto)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::almacen::pruebas_dominio::abrir;

    fn id(n: i64) -> IdMemoria {
        IdMemoria::nuevo(n).unwrap()
    }

    fn pos(n: i64, x: f64, y: f64, z: f64) -> Posicion {
        Posicion {
            id: id(n),
            punto: Punto::nuevo(x, y, z),
        }
    }

    fn huella_de_prueba() -> Huella {
        Huella::de_contenido(b"prueba")
    }

    fn valor_con(huella: &str, p: &str) -> String {
        format!("{{\"v\":2,\"huella\":\"{huella}\",\"p\":{p}}}")
    }

    #[test]
    fn criterio_13_guardar_y_leer_devuelve_lo_mismo_redondeado() {
        let c = Carpeta::nueva();
        let mut a = abrir(&c);
        let h = huella_de_prueba();
        let entrada = [
            pos(2, 1.23456, -7.8901, 55.5555),
            pos(9, 0.0004, 123.4999, -0.0006),
        ];
        a.escribir(|t| guardar_posiciones(t, &h, &entrada)).unwrap();
        let texto = a.leer(|l| meta::leer(l, CLAVE)).unwrap().unwrap();
        assert!(texto.contains("\"v\":2"), "{texto}");
        let leido = a.leer(leer_posiciones).unwrap();
        assert_eq!(
            leido,
            PosicionesGuardadas::Valida {
                huella: h,
                posiciones: vec![pos(2, 1.235, -7.89, 55.556), pos(9, 0.0, 123.5, -0.001)],
            }
        );
        assert_eq!(redondear_milesimas(1.23456), 1.235);
    }

    #[test]
    fn criterio_46_un_valor_del_mapa_plano_es_version_desconocida() {
        // El formato `v:1` (dos coordenadas por nodo) que guardaba el mapa plano: se descarta por
        // versión, no se interpreta ni se migra.
        let h = huella_de_prueba().to_string();
        let plano = format!("{{\"v\":1,\"huella\":\"{h}\",\"p\":[[1,2.5,-3.25],[4,0,1]]}}");
        assert_eq!(
            interpretar(&plano),
            PosicionesGuardadas::Descartada(MotivoDescarte::Version)
        );
    }

    #[test]
    fn sin_valor_no_hay_posiciones() {
        let c = Carpeta::nueva();
        let mut a = abrir(&c);
        assert_eq!(
            a.leer(leer_posiciones).unwrap(),
            PosicionesGuardadas::Ausente
        );
    }

    #[test]
    fn guardar_no_finito_falla_sin_escribir() {
        let c = Carpeta::nueva();
        let mut a = abrir(&c);
        let h = huella_de_prueba();
        for malo in [f64::NAN, f64::INFINITY, 2.0e6] {
            for punto in [(malo, 1.0, 1.0), (1.0, malo, 1.0), (1.0, 1.0, malo)] {
                let malo_ahi = pos(2, punto.0, punto.1, punto.2);
                let r =
                    a.escribir(|t| guardar_posiciones(t, &h, &[pos(1, 0.0, 0.0, 0.0), malo_ahi]));
                assert!(matches!(r, Err(ErrorAlmacen::Regla { .. })), "{punto:?}");
            }
        }
        let r = a.escribir(|t| {
            guardar_posiciones(t, &h, &[pos(3, 0.0, 0.0, 0.0), pos(3, 1.0, 1.0, 1.0)])
        });
        assert!(r.is_err());
        assert_eq!(
            a.leer(leer_posiciones).unwrap(),
            PosicionesGuardadas::Ausente
        );
    }

    #[test]
    fn un_valor_no_fiable_se_descarta_con_su_motivo() {
        let h = huella_de_prueba().to_string();
        let caso = |texto: &str| match interpretar(texto) {
            PosicionesGuardadas::Descartada(m) => m,
            otro => panic!("debía descartarse: {otro:?}"),
        };
        assert_eq!(caso("{no es json"), MotivoDescarte::Ilegible);
        assert_eq!(caso("[1,2,3]"), MotivoDescarte::Forma);
        assert_eq!(caso("{\"v\":1}"), MotivoDescarte::Forma);
        assert_eq!(
            caso(&format!("{{\"v\":2,\"huella\":\"{h}\",\"p\":[],\"x\":1}}")),
            MotivoDescarte::Forma
        );
        for v in [0, 1, 3, 99] {
            assert_eq!(
                caso(&format!("{{\"v\":{v},\"huella\":\"{h}\",\"p\":[]}}")),
                MotivoDescarte::Version
            );
        }
        assert_eq!(caso(&valor_con("ABC", "[]")), MotivoDescarte::Forma);
        assert_eq!(caso(&valor_con(&h, "{}")), MotivoDescarte::Forma);
        assert_eq!(caso(&valor_con(&h, "[[1,2]]")), MotivoDescarte::Forma);
        // Tres números por fila son el formato plano: con `v:2` es forma equivocada.
        assert_eq!(caso(&valor_con(&h, "[[1,2,3]]")), MotivoDescarte::Forma);
        assert_eq!(caso(&valor_con(&h, "[[1,2,3,4,5]]")), MotivoDescarte::Forma);
        assert_eq!(
            caso(&valor_con(&h, "[[1,2,\"a\",3]]")),
            MotivoDescarte::Forma
        );
        assert_eq!(
            caso(&valor_con(&h, "[[0,1,1,1]]")),
            MotivoDescarte::IdInvalido
        );
        assert_eq!(
            caso(&valor_con(&h, "[[1.5,1,1,1]]")),
            MotivoDescarte::IdInvalido
        );
        assert_eq!(
            caso(&valor_con(&h, "[[3,1,1,1],[3,2,2,2]]")),
            MotivoDescarte::IdsNoAscendentes
        );
        assert_eq!(
            caso(&valor_con(&h, "[[4,1,1,1],[3,2,2,2]]")),
            MotivoDescarte::IdsNoAscendentes
        );
        for malo in [
            "[[1,1e999,1,1]]",
            "[[1,1,5e9,1]]",
            "[[1,1,1,-1e999]]",
            "[[1,1,1,5e9]]",
        ] {
            assert_eq!(
                caso(&valor_con(&h, malo)),
                MotivoDescarte::Coordenada,
                "{malo}"
            );
        }
        let enorme = valor_con(&h, &format!("[{}]", " ".repeat(TOPE_BYTES)));
        assert_eq!(caso(&enorme), MotivoDescarte::Grande);
    }

    #[test]
    fn un_valor_corrupto_en_la_base_se_descarta_sin_error() {
        let c = Carpeta::nueva();
        let mut a = abrir(&c);
        a.escribir(|t| meta::fijar(t, CLAVE, "basura")).unwrap();
        assert_eq!(
            a.leer(leer_posiciones).unwrap(),
            PosicionesGuardadas::Descartada(MotivoDescarte::Ilegible)
        );
    }

    fn nodos() -> Vec<NodoDeHuella<'static>> {
        vec![
            NodoDeHuella {
                id: id(1),
                proyecto: Some("alfa"),
            },
            NodoDeHuella {
                id: id(2),
                proyecto: None,
            },
            NodoDeHuella {
                id: id(3),
                proyecto: Some("beta"),
            },
        ]
    }

    fn pares() -> Vec<ParDeHuella> {
        vec![
            ParDeHuella {
                a: id(1),
                b: id(2),
                peso: 0.5,
            },
            ParDeHuella {
                a: id(2),
                b: id(3),
                peso: 0.9,
            },
        ]
    }

    #[test]
    fn la_huella_depende_de_nodos_proyectos_y_pares() {
        let base = calcular_huella(&nodos(), &pares());
        assert_eq!(base, calcular_huella(&nodos(), &pares()));

        // Un peso que no cambia en milésimas no mueve la huella; uno que sí, la mueve.
        let mut p = pares();
        p[0].peso = 0.5004;
        assert_eq!(calcular_huella(&nodos(), &p), base);
        p[0].peso = 0.501;
        assert_ne!(calcular_huella(&nodos(), &p), base);

        let mut p = pares();
        p.pop();
        assert_ne!(calcular_huella(&nodos(), &p), base);
        let mut p = pares();
        p[1].b = id(4);
        assert_ne!(calcular_huella(&nodos(), &p), base);

        let mut n = nodos();
        n.pop();
        assert_ne!(calcular_huella(&n, &pares()), base);
        let mut n = nodos();
        n.push(NodoDeHuella {
            id: id(4),
            proyecto: None,
        });
        assert_ne!(calcular_huella(&n, &pares()), base);

        let mut n = nodos();
        n[1].proyecto = Some("alfa");
        assert_ne!(calcular_huella(&n, &pares()), base);
        let mut n = nodos();
        n[1].proyecto = Some("");
        assert_ne!(calcular_huella(&n, &pares()), base);
    }

    #[test]
    fn la_huella_no_confunde_proyectos_que_suman_lo_mismo() {
        let n = |a, b| {
            vec![
                NodoDeHuella {
                    id: id(1),
                    proyecto: Some(a),
                },
                NodoDeHuella {
                    id: id(2),
                    proyecto: Some(b),
                },
            ]
        };
        assert_ne!(
            calcular_huella(&n("ab", "c"), &[]),
            calcular_huella(&n("a", "bc"), &[])
        );
    }
}
