// =====================================================================================
// anillo.wgsl: anillos sobre el punto señalado y sus vecinos (spec, apartado 10,
// «Interacción»), para que se vean aunque estén a luz tenue. Mismo papel que los anillos del
// pintor 2D, con el color neutro que manda JS. La instancia 0 es el punto señalado (anillo más
// grueso y separado); el resto, sus vecinos.
// =====================================================================================

// Índices de nodo: [señalado, vecino, vecino, ...] (escena.rs, `Senalado`).
@group(1) @binding(0) var<storage, read> anillos: array<u32>;

struct VSal {
  @builtin(position) pos: vec4<f32>,
  @location(0) p: vec2<f32>,                         // desplazamiento al centro, px
  @location(1) @interpolate(flat) radio: f32,        // radio del anillo, px
  @location(2) @interpolate(flat) grosor: f32,       // semiancho del trazo, px
};

@vertex
fn vs_anillo(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VSal {
  var q = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
  let idx = anillos[ii];
  let n = nodos[idx];
  var o: VSal;
  let clip = proyectar(pos_de(n));
  if (clip.w < PROF_W_MIN) { o.pos = FUERA; return o; }
  let es_senalado = ii == 0u;
  let separacion = select(ANI_SEPARACION_PX, ANI_SENALADO_SEPARACION_PX, es_senalado);
  let grosor = select(ANI_GROSOR_PX, ANI_SENALADO_GROSOR_PX, es_senalado);
  let radio = radio_cuerpo(n.importancia, vivo(idx), clip.w) + separacion;
  let medio = radio + grosor * 3.0 + 1.0;
  o.p = q[vi] * medio;
  o.pos = px_a_clip(clip_a_px(clip) + o.p);
  o.radio = radio;
  o.grosor = grosor;
  return o;
}

@fragment
fn fs_anillo(i: VSal) -> @location(0) vec4<f32> {
  let d = (length(i.p) - i.radio) / i.grosor;
  let trazo = exp(-d * d);
  return vec4<f32>(P.neutro.rgb * trazo * ANI_GANANCIA, 1.0);
}
