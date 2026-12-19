//! Dueño ÚNICO de los números del aspecto orgánico del mapa (spec, apartado 17): comba, grosor,
//! halo, cuerpos, impulsos, latido, exposición, resaltado y anillos.
//!
//! Hay UNA sola apariencia en producto: la variante C del prototipo aprobado por Javi el
//! 18/12/2026 (la sobria, con los impulsos de la exuberante, sin niebla y fondo casi negro liso),
//! con los valores retocados (impulso 2,2 y 40 px, bruma de entidad 0,015).
//!
//! Cada constante existe UNA vez, aquí. La macro `ajustes!` la declara como constante de Rust y
//! la emite en el prólogo WGSL ([`prologo_wgsl`]) que se antepone a todos los sombreadores: el
//! WGSL solo lee estos nombres y no lleva números del aspecto propios. Para afinar el aspecto se
//! toca este fichero y nada más. Una prueba comprueba que todas se usan.
//!
//! No hay colores: los manda JS (dueño: `vista/estilo.js`); ver [`crate::colores`].

/// Tipo que sabe escribirse como literal WGSL tipado.
trait LiteralWgsl: Copy {
    /// Nombre del tipo en WGSL.
    const TIPO: &'static str;
    /// Literal WGSL del valor.
    fn literal(self) -> String;
}

impl LiteralWgsl for f32 {
    const TIPO: &'static str = "f32";
    fn literal(self) -> String {
        // `Debug` de f32 siempre escribe un literal de coma flotante válido en WGSL («1.0», «0.015»).
        format!("{self:?}")
    }
}

impl LiteralWgsl for u32 {
    const TIPO: &'static str = "u32";
    fn literal(self) -> String {
        format!("{self}u")
    }
}

/// Declara cada ajuste como `pub const` y genera [`prologo_wgsl`] y [`NOMBRES`] con todos ellos.
macro_rules! ajustes {
    ($( $(#[$doc:meta])* $nombre:ident : $tipo:ty = $valor:expr ; )*) => {
        $( $(#[$doc])* pub const $nombre: $tipo = $valor; )*

        /// Nombres de todos los ajustes, en orden de declaración.
        pub const NOMBRES: &[&str] = &[$(stringify!($nombre)),*];

        /// Prólogo WGSL con todos los ajustes como constantes (`const NOMBRE: tipo = valor;`).
        /// Se antepone a cada sombreador; ver [`crate::sombreadores`].
        pub fn prologo_wgsl() -> String {
            let mut s = String::from("// Generado desde ajustes.rs: los números del aspecto se cambian allí.\n");
            $(
                s.push_str("const ");
                s.push_str(stringify!($nombre));
                s.push_str(": ");
                s.push_str(<$tipo as LiteralWgsl>::TIPO);
                s.push_str(" = ");
                s.push_str(&LiteralWgsl::literal($nombre));
                s.push_str(";\n");
            )*
            s
        }
    };
}

ajustes! {
    // ---------------------------------------------------------------- Fibras: forma
    /// Segmentos de la Bézier de las fibras fuertes: pocas y vistas de cerca.
    FIB_SEGMENTOS_FUERTES: u32 = 24;
    /// Segmentos de la bruma de entidad: muchas y tenues, 8 bastan para su curva suave.
    FIB_SEGMENTOS_ENTIDAD: u32 = 8;
    /// Comba de las fibras fuertes (desplazamiento lateral de las asas, relativo al largo).
    FIB_COMBA: f32 = 0.22;
    /// Comba de la bruma de entidad: más curva, para que se lea como tejido y no como red.
    FIB_COMBA_ENTIDAD: f32 = 0.8;
    /// Escala común de la comba sobre el largo de la fibra.
    FIB_AMPLITUD_COMBA: f32 = 0.6;
    /// Peso del asa del extremo B frente a la de A: por debajo de 1 hay más curvas en C que en S.
    FIB_CURVA_S: f32 = 0.4;
    /// Cuánto se tuerce la raíz de salida hacia el destino (0 = raíz pura, 1 = recta al destino).
    FIB_SESGO_RAIZ: f32 = 0.25;
    /// Largo de las asas de control, relativo al largo de la fibra.
    FIB_LARGO_ASA: f32 = 0.30;

    // ---------------------------------------------------------------- Fibras: grosor
    /// Semiancho del núcleo de una fibra fuerte, px CSS.
    FIB_NUCLEO_PX: f32 = 1.0;
    /// Semiancho del núcleo de la bruma de entidad, px CSS (ancha y muy tenue).
    FIB_NUCLEO_ENTIDAD_PX: f32 = 1.8;
    /// Semiancho mínimo, px CSS: por debajo la fibra parpadea al rasterizar.
    FIB_NUCLEO_MIN_PX: f32 = 0.5;
    /// Cuánto se afina la fibra hacia el centro (0 = grosor constante).
    FIB_AFINADO: f32 = 0.80;
    /// Grosor relativo en el centro de una fibra totalmente afinada.
    FIB_AFINADO_MIN: f32 = 0.22;
    /// Rapidez con la que la fibra adelgaza al alejarse de su raíz.
    FIB_AFINADO_CAIDA: f32 = 5.0;
    /// Grosor relativo de la fibra de menor peso de su clase.
    FIB_GROSOR_PESO_BASE: f32 = 0.7;
    /// Grosor que añade el peso (la de mayor peso mide base + rango).
    FIB_GROSOR_PESO_RANGO: f32 = 0.6;
    /// Margen de la cinta en semianchos de núcleo, para que el borde y el halo no se corten.
    FIB_MARGEN_NUCLEOS: f32 = 3.2;
    /// Margen fijo de la cinta, px CSS.
    FIB_MARGEN_PX: f32 = 1.0;

    // ---------------------------------------------------------------- Fibras: luz
    /// Ganancia común de las fibras fuertes.
    FIB_GANANCIA_FUERTES: f32 = 0.90;
    /// Ganancia de la clase «parecido».
    FIB_GANANCIA_PARECIDO: f32 = 1.0;
    /// Ganancia de la clase «hermanas».
    FIB_GANANCIA_HERMANAS: f32 = 0.95;
    /// Ganancia de la clase «recordados juntos».
    FIB_GANANCIA_JUNTAS: f32 = 1.0;
    /// Luz relativa de una fibra fuerte que no toca ningún nodo a plena luz.
    FIB_GANANCIA_APAGADA: f32 = 0.5;
    /// Luz relativa de la fibra de menor peso de su clase.
    FIB_GANANCIA_PESO_BASE: f32 = 0.65;
    /// Luz que añade el peso.
    FIB_GANANCIA_PESO_RANGO: f32 = 0.7;
    /// Ganancia de la bruma de entidad: muy tenue, nunca un bloque. Sin niebla debajo, a 0,03 se
    /// veía como un velo lila; por eso la mitad.
    FIB_GANANCIA_ENTIDAD: f32 = 0.015;
    /// Luz relativa de la bruma que no toca ningún nodo a plena luz.
    FIB_GANANCIA_ENTIDAD_APAGADA: f32 = 0.55;
    /// Peso del color del nodo a plena luz que asoma en el extremo de la fibra.
    FIB_TINTE: f32 = 0.25;
    /// Tramo de la fibra (desde cada extremo, 0..1) donde asoma ese color.
    FIB_TINTE_TRAMO: f32 = 0.3;
    /// Anchura del perfil gaussiano del núcleo (en semianchos al cuadrado).
    FIB_ANCHO_NUCLEO: f32 = 1.2;
    /// Anchura de la caída exponencial del halo (en semianchos).
    FIB_ANCHO_HALO: f32 = 2.4;
    /// Anchura fija del halo, px CSS.
    FIB_HALO_BASE_PX: f32 = 0.6;
    /// Luz del halo frente al núcleo.
    FIB_HALO: f32 = 0.20;
    /// Luz en el centro fino frente a la raíz gruesa (1 = igual).
    FIB_INTENSIDAD_RAIZ: f32 = 0.5;

    // ---------------------------------------------------------------- Impulsos
    /// Intensidad de los impulsos. Con 5,5 tapaba el color de los proyectos en el mapa entero.
    IMP_GANANCIA: f32 = 2.2;
    /// Velocidad media, en recorridos de fibra por segundo.
    IMP_VELOCIDAD: f32 = 0.16;
    /// Velocidad relativa de la fibra más lenta.
    IMP_VELOCIDAD_BASE: f32 = 0.6;
    /// Velocidad relativa que se reparte por par (la más rápida es base + rango).
    IMP_VELOCIDAD_RANGO: f32 = 0.8;
    /// Largo del tramo de luz, px CSS. Con 64 px tapaba el color de los proyectos.
    IMP_LARGO_PX: f32 = 40.0;
    /// Largo mínimo de fibra en pantalla para calcular el tramo, px CSS.
    IMP_LARGO_MIN_PX: f32 = 8.0;
    /// Tramo mínimo, en fracción de la fibra.
    IMP_TRAMO_MIN: f32 = 0.03;
    /// Tramo máximo, en fracción de la fibra.
    IMP_TRAMO_MAX: f32 = 0.3;
    /// Paquetes de luz por fibra, repartidos a lo largo del ciclo.
    IMP_PAQUETES: u32 = 2;
    /// Parte del halo de la fibra que también se enciende con el impulso.
    IMP_HALO: f32 = 0.6;
    /// Cuánto blanquea el impulso el color de la fibra.
    IMP_BLANQUEO: f32 = 0.12;
    /// Blanqueo máximo.
    IMP_BLANQUEO_MAX: f32 = 0.5;

    // ---------------------------------------------------------------- Latido
    /// Amplitud del latido del halo de los nodos a plena luz (fracción del radio del halo).
    LAT_AMPLITUD: f32 = 0.18;
    /// Frecuencia angular del latido, radianes por segundo.
    LAT_FRECUENCIA: f32 = 1.3;

    // ---------------------------------------------------------------- Cuerpos
    /// Radio del cuerpo de importancia 0, px CSS, a la distancia del centro de la escena (más cerca
    /// crece y más lejos mengua: ver `PROF_ESC_*`). Algo menor que en plano: en 3D hay más solape.
    CUE_RADIO_BASE_PX: f32 = 2.4;
    /// Radio que añade la importancia (cuadrática), px CSS.
    CUE_RADIO_IMPORTANCIA_PX: f32 = 4.4;
    /// Radio relativo de los nodos que no están a plena luz.
    CUE_RADIO_APAGADO: f32 = 0.72;
    /// Amplitud del contorno irregular. Sin lóbulos hacia las raíces: en 3D las fibras no nacen en
    /// direcciones de pantalla y el cuerpo se orienta siempre a la cámara.
    CUE_IRREGULARIDAD: f32 = 0.10;
    /// Margen mínimo del cuadrilátero en radios de cuerpo (el halo suele pedir más).
    CUE_MARGEN_CUERPO: f32 = 1.7;
    /// Margen fijo del cuadrilátero, px CSS.
    CUE_MARGEN_PX: f32 = 2.0;
    /// Radio del halo, en radios de cuerpo.
    CUE_HALO_RADIO: f32 = 3.0;
    /// Luz del halo.
    CUE_HALO_GANANCIA: f32 = 0.5;
    /// Caída gaussiana del halo.
    CUE_HALO_CAIDA: f32 = 0.9;
    /// Desde qué fracción del radio del halo empieza a apagarse para llegar a 0 en su borde.
    CUE_HALO_CORTE: f32 = 0.7;
    /// Ganancia del interior y del núcleo.
    CUE_NUCLEO_GANANCIA: f32 = 1.1;
    /// Brillo de la mancha del núcleo.
    CUE_NUCLEO_BRILLO: f32 = 0.9;
    /// Cuánto blanquea el núcleo el color del nodo.
    CUE_NUCLEO_BLANCO: f32 = 0.55;
    /// Desplazamiento del núcleo respecto al centro, en radios de contorno.
    CUE_NUCLEO_DESPLAZ: f32 = 0.28;
    /// Anchura del núcleo, en radios de contorno al cuadrado.
    CUE_NUCLEO_ANCHO: f32 = 0.10;
    /// Anchura fija del núcleo, px CSS al cuadrado (núcleo visible en cuerpos diminutos).
    CUE_NUCLEO_ANCHO_PX: f32 = 0.3;
    /// Curva del gradiente interior.
    CUE_INTERIOR_CURVA: f32 = 0.6;
    /// Luz del interior en el borde del cuerpo (el centro llega a 1).
    CUE_INTERIOR_BASE: f32 = 0.18;
    /// Exponente del gradiente interior.
    CUE_INTERIOR_EXPONENTE: f32 = 1.3;
    /// Membrana: empieza a encenderse a esta fracción del contorno...
    CUE_MEMBRANA_DESDE: f32 = 0.62;
    /// ...está plena aquí...
    CUE_MEMBRANA_PLENA: f32 = 0.93;
    /// ...empieza a caer aquí...
    CUE_MEMBRANA_CAE: f32 = 0.97;
    /// ...y se apaga aquí.
    CUE_MEMBRANA_HASTA: f32 = 1.08;
    /// Luz de la membrana.
    CUE_MEMBRANA_GANANCIA: f32 = 0.55;
    /// Variación de tono por id de los nodos que no están a plena luz (tejido, no gris plano).
    CUE_VARIACION_TONO: f32 = 0.3;
    /// Luz del cuerpo a luz tenue (nivel 1). Es la de los apagados del prototipo aprobado.
    CUE_GANANCIA_TENUE: f32 = 0.40;
    /// Luz del cuerpo a media luz (nivel 2): entre la tenue y la plena.
    CUE_GANANCIA_MEDIA: f32 = 0.60;
    /// Luz del cuerpo a plena luz (nivel 3).
    CUE_GANANCIA_PLENA: f32 = 1.0;
    /// Cuánto tapa un cuerpo lo que tiene detrás. Casi nada, a propósito (primera toma del 3D,
    /// revisable): sin búfer de profundidad no se puede tapar bien lo lejano, y con la luz sumándose
    /// un cuerpo no esconde las fibras ni los Sparks que quedan detrás.
    CUE_OPACIDAD: f32 = 0.065;

    // ---------------------------------------------------------------- Exposición y resplandor
    /// Exposición del mapeo de tonos: 1 - exp(-luz * exposición).
    POS_EXPOSICION: f32 = 1.15;
    /// Luz del resplandor que se suma a la escena.
    POS_BLOOM: f32 = 0.35;
    /// Divisor de resolución del resplandor (lado del objetivo = lado CSS / divisor).
    POS_BLOOM_DIVISOR: u32 = 4;
    /// Radio del núcleo del desenfoque, en tomas a cada lado.
    POS_BLOOM_RADIO: u32 = 2;
    /// Caída gaussiana de las tomas del desenfoque.
    POS_BLOOM_CAIDA: f32 = 0.28;
    /// Separación entre tomas del desenfoque, px CSS.
    POS_BLOOM_PASO_PX: f32 = 4.0;
    /// Asomo de blanco en lo más brillante.
    POS_BLANCO: f32 = 0.06;
    /// Fuerza de la viñeta.
    POS_VINETA: f32 = 0.35;
    /// Distancia al centro (normalizada) donde empieza la viñeta...
    POS_VINETA_DESDE: f32 = 0.35;
    /// ...y donde llega a su fuerza plena.
    POS_VINETA_HASTA: f32 = 0.95;
    /// Escala de la distancia al centro.
    POS_VINETA_ESCALA: f32 = 1.3;
    /// Achatamiento vertical de la viñeta.
    POS_VINETA_ASPECTO: f32 = 1.1;
    /// Cuánto oscurece la viñeta el fondo (el «oscurecimiento suave hacia los bordes»).
    POS_VINETA_FONDO: f32 = 0.8;

    // ---------------------------------------------------------------- Profundidad (cámara en 3D)
    /// Plano cercano en unidades de vista: por debajo de esta profundidad (`w` de clip) un punto se
    /// descarta (detrás de la cámara o encima de ella) y las divisiones por `w` se acotan con él.
    PROF_W_MIN: f32 = 1.0;
    /// Escala mínima del tamaño de cuerpos y grosores por distancia (lo más lejano).
    PROF_ESC_MIN: f32 = 0.40;
    /// Escala máxima del tamaño por distancia (lo más cercano).
    PROF_ESC_MAX: f32 = 2.4;
    /// Luz de lo más cercano del volumen de la escena. Mayor que 1: lo que queda delante luce más.
    PROF_ATEN_CERCA: f32 = 1.35;
    /// Luz de lo más lejano del volumen de la escena. Sin niebla de color: solo se escala la luz.
    PROF_ATEN_LEJOS: f32 = 0.30;
    /// Exponente con el que el grosor de las fibras sigue a la escala por distancia.
    FIB_EXPONENTE_PROF: f32 = 0.8;
    /// Paso (en fracción de la derivada de la curva) con el que se estima la tangente en pantalla.
    FIB_PASO_TANGENTE: f32 = 0.01;

    // ---------------------------------------------------------------- Punto señalado
    /// Luz extra de las líneas del punto señalado (multiplica la de su fibra).
    RES_GANANCIA: f32 = 2.5;
    /// Grosor extra de las líneas del punto señalado.
    RES_GROSOR: f32 = 1.4;
    /// Ganancia de clase de una línea de entidad resaltada (la bruma no tiene la suya de fibra).
    RES_GANANCIA_ENTIDAD: f32 = 0.5;
    /// Separación entre el cuerpo de un vecino y su anillo, px CSS.
    ANI_SEPARACION_PX: f32 = 1.5;
    /// Semiancho del anillo de un vecino, px CSS.
    ANI_GROSOR_PX: f32 = 0.6;
    /// Separación entre el cuerpo del punto señalado y su anillo, px CSS.
    ANI_SENALADO_SEPARACION_PX: f32 = 3.0;
    /// Semiancho del anillo del punto señalado, px CSS.
    ANI_SENALADO_GROSOR_PX: f32 = 1.0;
    /// Luz de los anillos (sobre el color neutro).
    ANI_GANANCIA: f32 = 0.9;
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_prologo_declara_cada_ajuste_una_vez() {
        let p = prologo_wgsl();
        for n in NOMBRES {
            let decl = format!("const {n}: ");
            assert_eq!(p.matches(&decl).count(), 1, "{n}");
        }
        let mut unicos = NOMBRES.to_vec();
        unicos.sort_unstable();
        unicos.dedup();
        assert_eq!(unicos.len(), NOMBRES.len(), "nombre repetido");
    }

    #[test]
    fn literales_wgsl() {
        assert_eq!(0.015f32.literal(), "0.015");
        assert_eq!(1.0f32.literal(), "1.0");
        assert_eq!(24u32.literal(), "24u");
    }

    #[test]
    fn valores_de_la_variante_aprobada() {
        // Los retoques aprobados por Javi el 18/12/2026 (spec, apartado 17).
        assert_eq!(IMP_GANANCIA, 2.2);
        assert_eq!(IMP_LARGO_PX, 40.0);
        assert_eq!(FIB_GANANCIA_ENTIDAD, 0.015);
        const _: () = assert!(
            CUE_GANANCIA_TENUE < CUE_GANANCIA_MEDIA && CUE_GANANCIA_MEDIA < CUE_GANANCIA_PLENA
        );
    }
}
