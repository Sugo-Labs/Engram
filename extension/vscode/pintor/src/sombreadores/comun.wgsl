// =====================================================================================
// comun.wgsl: lo que comparten TODOS los sombreadores. Se antepone a cada uno, DETRÁS del
// prólogo que genera Rust (`ajustes.rs`): las constantes en MAYÚSCULAS (FIB_*, CUE_*, IMP_*,
// LAT_*, POS_*, RES_*, ANI_*, MAX_COLORES) vienen de ahí. Aquí no se escribe ningún número del
// aspecto: solo se leen.
//
// Convenciones:
//  - Mapa: coordenadas tal cual llegan de JS (y hacia abajo, como el lienzo 2D).
//  - Px: píxeles CSS del lienzo con origen arriba a la izquierda. Toda la geometría y todos los
//    tamaños en px se expresan en px CSS; el rasterizador trabaja a la densidad real del
//    dispositivo, así un grosor de 1 px se ve igual a cualquier densidad.
//  - Color «visual» (sin gamma): se suma en un objetivo de alto rango (rgba16float) y solo la
//    pasada final lo comprime.
// =====================================================================================

// Contrato con `vista.rs` (UniformeVista) y `colores.rs` (UniformePaleta); una prueba compara
// estos diseños con los de Rust campo a campo.
struct Vista {
  res: vec2<f32>,       // tamaño del lienzo en px CSS
  desplaz: vec2<f32>,   // px = mapa * escala + desplaz
  escala: f32,          // px CSS por unidad de mapa
  zf: f32,              // factor de tamaño con la ampliación (crece más lento que la escala)
  tiempo: f32,          // segundos que pone JS (mismo tiempo, mismo dibujo)
  relleno: f32,
};

struct Paleta {
  clases: array<vec4<f32>, 4>,                // parecido, hermanas, juntas, entidad
  fondo: vec4<f32>,
  neutro: vec4<f32>,                          // anillos del punto señalado y sus vecinos
  colores: array<vec4<f32>, MAX_COLORES>,     // colores de nodo (índice por nodo)
};

// Contrato con `escena.rs` (NodoGpu): 16 bytes por nodo.
struct Nodo {
  pos: vec2<f32>,
  importancia: f32,
  id: u32,              // id real del Spark: semilla del azar determinista
};

@group(0) @binding(0) var<uniform> V: Vista;
@group(0) @binding(1) var<uniform> P: Paleta;
@group(0) @binding(2) var<storage, read> nodos: array<Nodo>;
// Estado por nodo (escena.rs, `estado_gpu`): bits 0-1 nivel de luz (1, 2, 3); bits 8-15 índice de
// color. Va aparte de la geometría para que encender un proyecto solo reescriba este búfer.
@group(0) @binding(3) var<storage, read> estado: array<u32>;

const TAU: f32 = 6.2831853;

// --- Estado de un nodo --------------------------------------------------------------
fn luz(i: u32) -> u32 { return estado[i] & 3u; }
// A plena luz = de un proyecto encendido (lo decide luces.js; aquí solo se lee el nivel).
fn vivo(i: u32) -> bool { return luz(i) == 3u; }
fn color_nodo(i: u32) -> vec3<f32> {
  return P.colores[min((estado[i] >> 8u) & 255u, MAX_COLORES - 1u)].rgb;
}

// --- Azar determinista ----------------------------------------------------------------
// PCG de una palabra: mismo id => mismo valor en cualquier sesión y plataforma (criterio 39).
fn pcg(v: u32) -> u32 {
  let s = v * 747796405u + 2891336453u;
  let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
  return (w >> 22u) ^ w;
}
fn h01(v: u32) -> f32 { return f32(pcg(v)) / 4294967296.0; }
// Hash simétrico de un par de ids (el mismo par da la misma comba aunque se invierta).
fn h_par(a: u32, b: u32, sal: u32) -> f32 {
  return h01((min(a, b) * 73856093u) ^ (max(a, b) * 19349663u) ^ (sal * 83492791u));
}
// Ángulo base de las raíces de un nodo. Lo usan fibras Y cuerpos: así los lóbulos del cuerpo
// apuntan a donde nacen sus fibras (una sola regla, un solo dueño).
fn angulo_nodo(id: u32) -> f32 { return h01(id * 2654435761u + 17u) * TAU; }

// --- Transformaciones -----------------------------------------------------------------
fn a_px(m: vec2<f32>) -> vec2<f32> { return m * V.escala + V.desplaz; }
fn a_clip(p: vec2<f32>) -> vec2<f32> {
  return vec2<f32>(p.x / V.res.x * 2.0 - 1.0, 1.0 - p.y / V.res.y * 2.0);
}

// Radio del cuerpo en px. Lo usan cuerpos y anillos (el anillo rodea al cuerpo).
fn radio_cuerpo(importancia: f32, es_vivo: bool) -> f32 {
  let r = (CUE_RADIO_BASE_PX + CUE_RADIO_IMPORTANCIA_PX * importancia * importancia) * V.zf;
  // Los que no están a plena luz son más pequeños: tejido, no protagonistas.
  return r * select(CUE_RADIO_APAGADO, 1.0, es_vivo);
}
