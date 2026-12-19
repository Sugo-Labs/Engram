// =====================================================================================
// comun.wgsl: lo que comparten TODOS los sombreadores. Se antepone a cada uno, DETRÁS del
// prólogo que genera Rust (`ajustes.rs`): las constantes en MAYÚSCULAS (FIB_*, CUE_*, IMP_*,
// LAT_*, POS_*, PROF_*, RES_*, ANI_*, MAX_COLORES) vienen de ahí. Aquí no se escribe ningún número
// del aspecto: solo se leen.
//
// Convenciones:
//  - Mundo: coordenadas del mapa en 3D tal cual llegan de JS. La cámara (órbita, giro, zoom,
//    desplazamiento) vive en JS (`vista/camara.js`) y aquí solo llega su matriz vista-proyección.
//  - Px: píxeles CSS del lienzo con origen arriba a la izquierda. Toda la geometría y todos los
//    tamaños en px se expresan en px CSS; el rasterizador trabaja a la densidad real del
//    dispositivo, así un grosor de 1 px se ve igual a cualquier densidad.
//  - Color «visual» (sin gamma): se suma en un objetivo de alto rango (rgba16float) y solo la
//    pasada final lo comprime.
//  - Profundidad: no hay búfer de profundidad (todo se SUMA, así que el orden no importa). Lo
//    lejano se ve más pequeño (perspectiva + `esc_d`) y más tenue (`atenua`), sin niebla de color:
//    solo se escala la luz.
// =====================================================================================

// Contrato con `vista.rs` (UniformeVista) y `colores.rs` (UniformePaleta); una prueba compara
// estos diseños con los de Rust campo a campo.
struct Vista {
  vp: mat4x4<f32>,      // matriz vista-proyección (columnas), la de camara.js
  res: vec2<f32>,       // tamaño del lienzo en px CSS
  tiempo: f32,          // segundos que pone JS (mismo tiempo, mismo dibujo)
  dist: f32,            // distancia de la cámara al centro de la escena: referencia de profundidad
  radio: f32,           // radio de la escena: ancho del volumen sobre el que se reparte la luz
  relleno0: f32,        // relleno hasta múltiplo de 16 bytes (un array de f32 en uniforme sería de 16 en 16)
  relleno1: f32,
  relleno2: f32,
};

struct Paleta {
  clases: array<vec4<f32>, 4>,                // parecido, hermanas, juntas, entidad
  fondo: vec4<f32>,
  neutro: vec4<f32>,                          // anillos del punto señalado y sus vecinos
  colores: array<vec4<f32>, MAX_COLORES>,     // colores de nodo (índice por nodo)
};

// Contrato con `escena.rs` (NodoGpu): 20 bytes por nodo, todo escalar para no pagar el relleno
// que exigiría un `vec3` (alineado a 16).
struct Nodo {
  x: f32,
  y: f32,
  z: f32,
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
// Fuera de pantalla: un vértice aquí da una primitiva degenerada o fuera del recorte (descarta lo
// que queda detrás de la cámara).
const FUERA = vec4<f32>(4.0, 4.0, 0.5, 1.0);

fn pos_de(n: Nodo) -> vec3<f32> { return vec3<f32>(n.x, n.y, n.z); }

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
// Dirección unitaria aleatoria (uniforme en la esfera) y determinista a partir de un entero. De
// ella salen el marco de raíces de cada nodo y el plano de la comba de cada par.
fn dir_azar(s: u32) -> vec3<f32> {
  let z = h01(s * 2654435761u + 101u) * 2.0 - 1.0;
  let f = h01(s * 2246822519u + 7u) * TAU;
  let r = sqrt(max(0.0, 1.0 - z * z));
  return vec3<f32>(r * cos(f), r * sin(f), z);
}

// --- Cámara ---------------------------------------------------------------------------
// Punto del mundo a clip. `w` es la profundidad de vista (distancia a lo largo del eje de la cámara).
fn proyectar(p: vec3<f32>) -> vec4<f32> { return V.vp * vec4<f32>(p, 1.0); }
// Píxel CSS (origen arriba a la izquierda) de un punto en clip. `w` se acota con PROF_W_MIN para
// que un punto casi en el plano de la cámara no dispare las coordenadas.
fn clip_a_px(c: vec4<f32>) -> vec2<f32> {
  let n = c.xy / max(c.w, PROF_W_MIN);
  return vec2<f32>((n.x * 0.5 + 0.5) * V.res.x, (0.5 - n.y * 0.5) * V.res.y);
}
fn px_a_clip(p: vec2<f32>) -> vec4<f32> {
  return vec4<f32>(p.x / V.res.x * 2.0 - 1.0, 1.0 - p.y / V.res.y * 2.0, 0.5, 1.0);
}

// --- Profundidad (la misma regla, copiada a propósito, en `vista/camara.js` para el 2D y el toque) ---
// Escala de tamaño: 1 en el centro de la escena, mayor delante, menor detrás.
fn esc_d(w: f32) -> f32 { return clamp(V.dist / max(w, PROF_W_MIN), PROF_ESC_MIN, PROF_ESC_MAX); }
// Posición en el volumen de la escena: 0 en lo más cercano, 1 en lo más lejano.
fn prof(w: f32) -> f32 {
  return clamp((w - (V.dist - V.radio)) / (2.0 * V.radio), 0.0, 1.0);
}
// Atenuación de la luz por profundidad: más luz delante, menos detrás, sin tocar el color.
fn atenua(w: f32) -> f32 { return mix(PROF_ATEN_CERCA, PROF_ATEN_LEJOS, smoothstep(0.0, 1.0, prof(w))); }

// Radio del cuerpo en px a la profundidad `w`. Lo usan cuerpos y anillos (el anillo rodea al cuerpo).
fn radio_cuerpo(importancia: f32, es_vivo: bool, w: f32) -> f32 {
  let r = (CUE_RADIO_BASE_PX + CUE_RADIO_IMPORTANCIA_PX * importancia * importancia) * esc_d(w);
  // Los que no están a plena luz son más pequeños: tejido, no protagonistas.
  return r * select(CUE_RADIO_APAGADO, 1.0, es_vivo);
}
