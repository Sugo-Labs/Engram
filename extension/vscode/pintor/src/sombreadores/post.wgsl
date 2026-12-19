// =====================================================================================
// post.wgsl: pasadas de pantalla completa (triángulo único, sin búfer de vértices).
//
//  fs_bloom   Resplandor: desenfoque gaussiano de la escena a 1/POS_BLOOM_DIVISOR de
//             resolución (en px CSS, así su radio no cambia con la densidad del dispositivo).
//  fs_tonos   Pasada final: escena + resplandor, MAPEO DE TONOS que conserva el matiz
//             (comprime por el máximo de canal, no por canal), fondo y viñeta.
//
// Exposición: la escena se acumula en rgba16float sin límite; aquí se comprime con
// 1 - exp(-x * exposición). Al escalar los tres canales por el mismo factor, una zona densa
// saturada de cian sigue siendo cian intenso y no se quema a blanco; un asomo de blanco
// (POS_BLANCO) solo en lo más brillante da sensación de luz.
// Enlaces del grupo 1: textura A, textura B, muestreador (bloom solo usa A).
// =====================================================================================

@group(1) @binding(0) var tex_a: texture_2d<f32>;
@group(1) @binding(1) var tex_b: texture_2d<f32>;
@group(1) @binding(2) var smp: sampler;

@vertex
fn vs_pantalla(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
  // Triángulo gigante que cubre la pantalla: un vértice menos y sin costura diagonal.
  let p = vec2<f32>(f32((vi << 1u) & 2u), f32(vi & 2u));
  return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_bloom(@builtin(position) fp: vec4<f32>) -> @location(0) vec4<f32> {
  // fp está en px del objetivo reducido; el centro equivalente en px CSS de la escena es fp*divisor.
  let centro_px = fp.xy * f32(POS_BLOOM_DIVISOR);
  let radio = i32(POS_BLOOM_RADIO);
  var acc = vec3<f32>(0.0);
  var peso = 0.0;
  for (var y = -radio; y <= radio; y = y + 1) {
    for (var x = -radio; x <= radio; x = x + 1) {
      let w = exp(-f32(x * x + y * y) * POS_BLOOM_CAIDA);
      // Paso entre tomas en px CSS: el filtro bilineal promedia el entorno y cubre el hueco.
      let uv = (centro_px + vec2<f32>(f32(x), f32(y)) * POS_BLOOM_PASO_PX) / V.res;
      acc = acc + textureSampleLevel(tex_a, smp, uv, 0.0).rgb * w;
      peso = peso + w;
    }
  }
  return vec4<f32>(acc / peso, 1.0);
}

@fragment
fn fs_tonos(@builtin(position) fp: vec4<f32>) -> @location(0) vec4<f32> {
  let uv = fp.xy / vec2<f32>(textureDimensions(tex_a));
  let escena = textureLoad(tex_a, vec2<i32>(fp.xy), 0).rgb;
  let brillo = textureSampleLevel(tex_b, smp, uv, 0.0).rgb;
  let c = escena + brillo * POS_BLOOM;
  let m = max(max(c.r, c.g), c.b);
  let e = 1.0 - exp(-m * POS_EXPOSICION);
  var rgb = c * (e / max(m, 1.0e-4));
  rgb = rgb + vec3<f32>(e * e * e) * POS_BLANCO;
  // Viñeta suave: oscurece los bordes y centra la mirada.
  let q = uv - 0.5;
  let vin = 1.0 - POS_VINETA * smoothstep(POS_VINETA_DESDE, POS_VINETA_HASTA,
                                         length(q * vec2<f32>(1.0, POS_VINETA_ASPECTO)) * POS_VINETA_ESCALA);
  let fondo = P.fondo.rgb * mix(1.0, vin, POS_VINETA_FONDO);
  return vec4<f32>(min(fondo + rgb * vin, vec3<f32>(1.0)), 1.0);
}
