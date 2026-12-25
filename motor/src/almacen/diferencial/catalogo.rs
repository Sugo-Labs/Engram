//! Catálogo de DIVERGENCIAS aprobadas frente a Node (especificación §9.2, aprobadas por el dueño
//! con la decisión 10) y las tablas de qué operaciones pueden ampararse en cada una.
//!
//! Regla del arnés: toda diferencia entre Node y Rust o cuadra exactamente, o la ampara UNA de
//! estas divergencias (y el informe dice cuál), o es un fallo. Aquí vive el conocimiento que el
//! comparador necesita para decidirlo, en un solo sitio: cuando un paso futuro añada una
//! operación que sufre una divergencia, se añade su nombre a la lista correspondiente y no se
//! toca el comparador.
//!
//! Cada divergencia es [`Observable::Reconocible`] (el comparador sabe verla en un resultado o
//! un estado), [`Observable::NoComparable`] (por su naturaleza no deja diferencias que comparar
//! en el arnés: se declara para que el catálogo esté completo y no «se olvide» una) o
//! [`Observable::Pendiente`] (aún no puede darse: el comparador NO la reconoce, y cualquier
//! diferencia de su clase es un fallo hasta que se active).

/// Una divergencia del catálogo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Divergencia {
    Da1,
    Da2,
    Da3,
    Da4,
    Da5,
    Da6,
    Da7,
    Da8,
    /// La parte de DA-8 que sí se aplica (5.1.0, aprobada por el dueño): las supersedidas se
    /// excluyen ANTES del corte de los `k` vecinos, no después, en las aristas semánticas, las
    /// contradicciones y la reflexión (`almacen::vivas`). El resto de DA-8 (el recall, los demás
    /// filtros antes del corte y sin topes) sigue pendiente de la paridad.
    Da8a,
    Da9,
    Da10,
    Da11,
    /// Aprobada por el dueño el 29/11/2026 (fallo F-12): la reflexión solo considera memorias con
    /// vector de trigger; Node tomaba todas las activas y fallaba con las que no lo tienen
    /// (`Lifecycle.js:316-350`).
    Da12,
    /// Aceptada por el dueño: la z-sigmoide dual del recall usa la exponencial propia
    /// (`exp_f64`, determinista) y no la de V8, porque no se adoptan más funciones de
    /// JavaScript.
    Da13,
    /// Firmada por el dueño el 20/12/2026: las pendientes (`type = 'prospective'`) no llevan vector
    /// de lesson. Node (`reembedAll`) se lo da al reindexar y la migración desde `vec0` lo copia;
    /// Rust no se lo pone ni en el alta, ni en el reindexado ni en la escritura
    /// (`modelo::lleva_vector`), el índice de lesson las deja fuera al cargar y `reparar` retira el
    /// heredado. Una pendiente es un cue: su lesson es la acción a cumplir, no conocimiento
    /// recuperable por similitud.
    Da14,
    /// No es una DA del §9.2: es lo que la migración 2 cambia por diseño (decisión 3 del dueño):
    /// `user_version` pasa de 1 a 2 y las `vec0` y sus sombras se sustituyen por las dos tablas
    /// de vectores.
    Mig2,
    /// No es una DA del §9.2: lo que la migración 3 (capas de preferencias, 5.1.0) añade por diseño:
    /// cuatro tablas y dos columnas de `memories` que Node no tiene. El estado se compara sin ellas
    /// (`estado.rs`) y el esquema, apartándolas.
    Mig3,
    /// No es una DA del §9.2: las dos tablas que añade la migración 4 (vida de los pendientes,
    /// 5.2.0) y que Node no tiene. Se apartan igual que las de la 3.
    Mig4,
    /// No es una DA del §9.2: la tabla que añade la migración 5 (tráfico de la Colmena, 5.3.0) y que
    /// Node no tiene. Se aparta igual que las de la 4.
    Mig5,
}

/// Si el arnés puede ver una divergencia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Observable {
    /// El comparador la reconoce.
    Reconocible,
    /// No deja ninguna diferencia comparable; el texto dice por qué.
    NoComparable(&'static str),
    /// Todavía no puede darse; el texto dice cuándo se activa.
    Pendiente(&'static str),
}

impl Divergencia {
    /// Todas, en orden del catálogo.
    pub(super) const TODAS: [Divergencia; 19] = [
        Divergencia::Da1,
        Divergencia::Da2,
        Divergencia::Da3,
        Divergencia::Da4,
        Divergencia::Da5,
        Divergencia::Da6,
        Divergencia::Da7,
        Divergencia::Da8,
        Divergencia::Da8a,
        Divergencia::Da9,
        Divergencia::Da10,
        Divergencia::Da11,
        Divergencia::Da12,
        Divergencia::Da13,
        Divergencia::Da14,
        Divergencia::Mig2,
        Divergencia::Mig3,
        Divergencia::Mig4,
        Divergencia::Mig5,
    ];

    /// Identificador del §9.2.
    pub(super) fn id(self) -> &'static str {
        match self {
            Divergencia::Da1 => "DA-1",
            Divergencia::Da2 => "DA-2",
            Divergencia::Da3 => "DA-3",
            Divergencia::Da4 => "DA-4",
            Divergencia::Da5 => "DA-5",
            Divergencia::Da6 => "DA-6",
            Divergencia::Da7 => "DA-7",
            Divergencia::Da8 => "DA-8",
            Divergencia::Da8a => "DA-8a",
            Divergencia::Da9 => "DA-9",
            Divergencia::Da10 => "DA-10",
            Divergencia::Da11 => "DA-11",
            Divergencia::Da12 => "DA-12",
            Divergencia::Da13 => "DA-13",
            Divergencia::Da14 => "DA-14",
            Divergencia::Mig2 => "MIG-2",
            Divergencia::Mig3 => "MIG-3",
            Divergencia::Mig4 => "MIG-4",
            Divergencia::Mig5 => "MIG-5",
        }
    }

    /// Qué dice la divergencia, en una línea.
    pub(super) fn resumen(self) -> &'static str {
        match self {
            Divergencia::Da1 => "empates exactos de distancia ordenados por id ascendente",
            Divergencia::Da2 => "similitudes con el f32 exacto en vez de los 6 decimales de vec_to_json; se comprueba EMULANDO ese redondeo, sin cota (da2.rs)",
            Divergencia::Da3 => "borrar una memoria borra su vector de lesson; la migración descarta los huérfanos (F-1); ampara también el recuento de cobertura_leccion y, de forma estricta, los vecinos de lesson",
            Divergencia::Da4 => "atomicidad: ante un fallo no queda nada a medias (F-2 a F-5)",
            Divergencia::Da5 => "vectores validados al escribir (F-7)",
            Divergencia::Da6 => "cambiar el vector de una memoria embebible sin vector lo crea (F-6)",
            Divergencia::Da7 => "las transacciones de escritura empiezan con IMMEDIATE",
            Divergencia::Da8 => "filtrar antes de buscar vecinos y sin topes (tras la paridad)",
            Divergencia::Da8a => "las memorias supersedidas se descartan antes del corte de los k vecinos y cada memoria recibe sus vecinas vivas completas (5.1.0; aristas semánticas, contradicciones y reflexión; el resto de DA-8, el recall incluido, sigue pendiente)",
            Divergencia::Da9 => "arreglos de datos una vez (migración) y no en cada apertura (F-8)",
            Divergencia::Da10 => "se niega a abrir un fichero ajeno o de esquema futuro",
            Divergencia::Da11 => "disparador de FTS5 limitado a trigger y lesson (opcional, decisión 11)",
            Divergencia::Da12 => "la reflexión solo considera memorias con vector de trigger; Node tomaba todas las activas y fallaba con las que no lo tienen (F-12, aprobada el 29/11/2026)",
            Divergencia::Da13 => "z-sigmoide dual del recall con la exponencial propia: cota medida de 4 ulp en la puntuación y el mismo orden final (D-88, aceptada el 05/12/2026)",
            Divergencia::Da14 => "las pendientes no llevan vector de lesson: Node se lo da al reindexar y la migración desde vec0 lo copia; Rust no se lo pone, el índice lo deja fuera y reparar retira el heredado (firmada el 20/12/2026)",
            Divergencia::Mig2 => "migración 2: user_version 2 y tablas de vectores propias en lugar de las vec0",
            Divergencia::Mig3 => "migración 3: tablas de capas y marcas de hook, y las columnas capa y orden de memories, que Node no tiene",
            Divergencia::Mig4 => "migración 4: tablas del estado de los pendientes y de los cerrados, que Node no tiene",
            Divergencia::Mig5 => "migración 5: tabla del tráfico de la Colmena, que Node no tiene",
        }
    }

    /// Si el comparador puede verla.
    pub(super) fn observable(self) -> Observable {
        match self {
            Divergencia::Da1
            | Divergencia::Da2
            | Divergencia::Da3
            | Divergencia::Da4
            | Divergencia::Da5
            | Divergencia::Da6
            | Divergencia::Da8a
            | Divergencia::Da12
            | Divergencia::Mig2
            | Divergencia::Mig3
            | Divergencia::Mig4
            | Divergencia::Mig5 => Observable::Reconocible,
            Divergencia::Da7 => Observable::NoComparable(
                "sin efecto visible: solo cambia el momento en que se toma el cerrojo de escritura",
            ),
            Divergencia::Da8 => Observable::Pendiente(
                "se activa tras la paridad (decisión 7): mientras Rust reproduzca los topes de Node, cualquier diferencia de vecinos o de recall es un fallo",
            ),
            Divergencia::Da9 => Observable::NoComparable(
                "los arreglos de datos son idempotentes: la base de Node ya los lleva y Rust los aplica una vez al migrar; no deja diferencias",
            ),
            Divergencia::Da10 => Observable::NoComparable(
                "es una negativa a abrir, no un resultado: la cubren las pruebas del esquema (fichero ajeno y esquema futuro)",
            ),
            Divergencia::Da11 => Observable::NoComparable(
                "no adoptada (decisión 11 a): el disparador de FTS5 queda como el de Node",
            ),
            Divergencia::Da14 => Observable::NoComparable(
                "ninguna operación de la diferencial devuelve un resultado distinto por esta regla: la cubren las pruebas propias de almacen::pruebas_sin_lesson, las del oráculo vec0 (almacen/pruebas.rs, que filtran el esperado con lleva_vector) y las del doctor",
            ),
            Divergencia::Da13 => Observable::NoComparable(
                "no pasa por el almacén: la exige motor/tests/recall_puntuacion_diferencial.rs (bits iguales salvo la puntuación con z-sigmoide, que admite como mucho 4 ulp, y orden final idéntico en los 216 recalls)",
            ),
        }
    }
}

/// Operaciones cuyo resultado es una lista de vecinos `[[id, bits_de_la_distancia], ...]`: sobre
/// ellas actúa DA-1 (los empates exactos salen por id ascendente en Rust y por hueco en Node).
pub(super) const OPS_VECINOS: &[&str] = &["vecinos", "vecinos_de"];

/// Operación a la que se aplica DA-12 (reflexión solo con candidatas con vector): solo se ampara cuando Node falla con `MENSAJE_SIN_VECTOR` (de `almacen::ciclo`) exacto y la base
/// tiene alguna memoria activa sin vector de trigger.
pub(super) const OP_REFLEXION: &str = "reflexion";

/// Operación de las contradicciones: sobre ella actúa DA-8a (las supersedidas no ocupan puestos del
/// corte de los `k` vecinos globales).
pub(super) const OP_CONTRADICCIONES: &str = "contradicciones";

/// Operaciones cuyo RESULTADO cuenta los vectores de lesson: en Node la cuenta incluye los
/// huérfanos que deja su `deleteMemory` (F-1) y Rust no los tiene (DA-3, alcance ampliado el
/// 29/11/2026 por el dueño: es la misma divergencia vista en el resultado de una operación).
pub(super) const OPS_CUENTAN_LESSON: &[&str] = &["cobertura_leccion"];

/// Operaciones que Node ejecuta en VARIAS transacciones (F-2 a F-5) y Rust en una (DA-4): si
/// fallan, Node deja medio hecho lo que Rust no deja.
pub(super) const OPS_ATOMICAS: &[&str] = &[
    "aristas_semanticas",
    "olvidar_arbol",
    "pendiente_cambio",
    "recordar",
];

/// Operaciones que escriben un vector y que Rust valida (DA-5): dimensión, valores finitos,
/// norma mayor que cero y tipo embebible.
pub(super) const OPS_CON_VECTOR: &[&str] = &[
    "alta",
    "cambio",
    "vector_leccion",
    "vector_faltante",
    "pendiente_alta",
    "recordar",
];

/// Valor del campo `tipo` del error que devuelve Rust cuando rechaza un vector (DA-5).
pub(super) const TIPO_VECTOR_INVALIDO: &str = "vector_invalido";
