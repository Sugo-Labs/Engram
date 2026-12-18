// =====================================================================================
// fibra.wgsl: cada relación es una FIBRA orgánica, en una llamada instanciada por clase.
//
// Una instancia = un par. El vértice genera una cinta de triángulos sobre una Bézier cúbica
// teselada AQUÍ (sin geometría en CPU):
//   - Comba determinista: sale de los ids (hash simétrico del par), nunca de azar de sesión.
//   - Raíces: cada nodo tiene 4 (ángulo base + k*90 grados). Una fibra nace por la raíz más
//     alineada con su destino y se tuerce hacia él; las que salen de un punto hacia
//     direcciones parecidas comparten raíz y luego se separan, como ramas.
//   - Grosor: ancho al nacer y fino en el centro; borde gaussiano; luz que se SUMA.
//   - Impulsos: paquetes de luz que viajan por las fibras fuertes que tocan un nodo a plena luz
//     (proyecto encendido); dependen solo del tiempo que pone JS.
//   - Resaltado (bit 2 de `banderas`): las líneas del punto señalado, de cualquier clase, se pintan
//     otra vez con más luz y más grosor.
// =====================================================================================

// Contrato con `escena.rs` (ParGpu): 16 bytes por par.
struct Par {
  a: u32,          // índice del extremo A en `nodos`
  b: u32,          // índice del extremo B
  banderas: u32,       // bits 0-1 clase (0 parecido, 1 hermanas, 2 juntas, 3 entidad); bit 2 resaltado
  peso: f32,       // peso normalizado 0..1 dentro de su clase
};
@group(1) @binding(0) var<storage, read> pares: array<Par>;

// Segmentos de la Bézier; la tubería lo fija con FIB_SEGMENTOS_FUERTES o FIB_SEGMENTOS_ENTIDAD.
override SEG: u32;

struct VSal {
  @builtin(position) pos: vec4<f32>,
  @location(0) lado: f32,                              // distancia firmada al eje, en px
  @location(1) t: f32,                                 // posición a lo largo de la fibra 0..1
  @location(2) hc: f32,                                // semiancho del núcleo en este punto, px
  @location(3) @interpolate(flat) base: vec4<f32>,     // rgb de la clase + ganancia total
  @location(4) @interpolate(flat) col_a: vec4<f32>,    // rgb del nodo A + peso del tinte
  @location(5) @interpolate(flat) col_b: vec4<f32>,    // ídem en B
  @location(6) @interpolate(flat) pulso: vec4<f32>,    // (activo, fase, sentido*velocidad, largo en t)
  @location(7) perf: f32,                              // perfil de grosor 0..1 (1 = ancho, en los extremos)
};

fn ganancia_clase(c: u32) -> f32 {
  if (c == 0u) { return FIB_GANANCIA_PARECIDO; }
  if (c == 1u) { return FIB_GANANCIA_HERMANAS; }
  if (c == 2u) { return FIB_GANANCIA_JUNTAS; }
  return RES_GANANCIA_ENTIDAD;   // solo se usa al resaltar: la bruma lleva su propia ganancia
}

// Dirección de salida de una fibra desde un nodo: la raíz (de 4) más alineada con el destino,
// torcida hacia el destino. Ver cabecera.
fn salida(id: u32, hacia: vec2<f32>) -> vec2<f32> {
  let base = angulo_nodo(id);
  var mejor = vec2<f32>(1.0, 0.0);
  var mejor_d = -2.0;
  for (var k = 0; k < 4; k = k + 1) {
    let ang = base + f32(k) * (TAU / 4.0);
    let d = vec2<f32>(cos(ang), sin(ang));
    let s = dot(d, hacia);
    if (s > mejor_d) { mejor_d = s; mejor = d; }
  }
  return normalize(mix(mejor, hacia, FIB_SESGO_RAIZ));
}

@vertex
fn vs_fibra(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VSal {
  let par = pares[ii];
  let na = nodos[par.a];
  let nb = nodos[par.b];
  let clase = par.banderas & 3u;
  let resaltada = (par.banderas & 4u) != 0u;
  let es_entidad = clase == 3u;
  // La bruma de entidad es lo que se pinta tenue; resaltada, una línea de entidad se pinta como fibra.
  let es_bruma = es_entidad && !resaltada;
  let viva_a = vivo(par.a);
  let viva_b = vivo(par.b);

  // ---- Geometría: Bézier cúbica con comba por par ----
  let dv = nb.pos - na.pos;
  let largo = max(length(dv), 1.0e-3);
  let dir = dv / largo;
  let nrm = vec2<f32>(-dir.y, dir.x);
  let comba = select(FIB_COMBA, FIB_COMBA_ENTIDAD, es_entidad) * FIB_AMPLITUD_COMBA;
  let hp1 = h_par(na.id, nb.id, 1u) - 0.5;
  let hp2 = h_par(na.id, nb.id, 2u) - 0.5;
  let da = salida(na.id, dir);
  let db = salida(nb.id, -dir);
  let lc = FIB_LARGO_ASA * largo;
  // Dos desplazamientos independientes en las asas: a veces curva en C, a veces en S.
  let p0 = na.pos;
  let p3 = nb.pos;
  let p1 = na.pos + da * lc + nrm * (hp1 * comba * largo);
  let p2 = nb.pos + db * lc + nrm * (hp2 * comba * largo * FIB_CURVA_S);

  let s = vi / 2u;
  let lado_sgn = select(-1.0, 1.0, (vi & 1u) == 1u);
  let t = f32(s) / f32(SEG);
  let u = 1.0 - t;
  let punto = u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3;
  let der = 3.0 * u * u * (p1 - p0) + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (p3 - p2);
  let tg = normalize(der + vec2<f32>(1.0e-6, 0.0));
  let nm = vec2<f32>(-tg.y, tg.x);

  // ---- Ancho en px: ancho al nacer, fino en el centro ----
  let wn = par.peso;
  let nucleo = select(FIB_NUCLEO_PX, FIB_NUCLEO_ENTIDAD_PX, es_bruma) * select(1.0, RES_GROSOR, resaltada);
  // Perfil de dendrita: gruesa en la raíz y afinándose rápido (caída exponencial desde cada extremo).
  let dext = min(t, 1.0 - t) * 2.0;                       // 0 en los extremos, 1 en el centro
  let perfil = mix(1.0, FIB_AFINADO_MIN + (1.0 - FIB_AFINADO_MIN) * exp(-dext * FIB_AFINADO_CAIDA), FIB_AFINADO);
  let hc = max(nucleo * perfil * (FIB_GROSOR_PESO_BASE + FIB_GROSOR_PESO_RANGO * wn) * sqrt(V.zf), FIB_NUCLEO_MIN_PX);
  // Margen para que el borde gaussiano y el halo no se corten contra el cuadrilátero.
  let hw = hc * FIB_MARGEN_NUCLEOS + FIB_MARGEN_PX;
  let px = a_px(punto) + nm * (lado_sgn * hw);

  // ---- Ganancia: clase, contacto con un proyecto encendido y peso ----
  let encendida = f32(viva_a || viva_b);
  var gan: f32;
  if (es_bruma) {
    gan = FIB_GANANCIA_ENTIDAD * mix(FIB_GANANCIA_ENTIDAD_APAGADA, 1.0, encendida);
  } else {
    gan = FIB_GANANCIA_FUERTES * ganancia_clase(clase) * mix(FIB_GANANCIA_APAGADA, 1.0, encendida)
        * (FIB_GANANCIA_PESO_BASE + FIB_GANANCIA_PESO_RANGO * wn) * select(1.0, RES_GANANCIA, resaltada);
  }

  var o: VSal;
  o.pos = vec4<f32>(a_clip(px), 0.0, 1.0);
  o.lado = lado_sgn * hw;
  o.t = t;
  o.hc = hc;
  o.base = vec4<f32>(P.clases[clase].rgb, gan);
  // Tinte de extremos: el color del nodo a plena luz asoma solo cerca del cuerpo y contenido,
  // para que la fibra siga leyéndose como de su clase.
  o.col_a = vec4<f32>(color_nodo(par.a), select(0.0, FIB_TINTE, viva_a));
  o.col_b = vec4<f32>(color_nodo(par.b), select(0.0, FIB_TINTE, viva_b));
  // Impulsos: solo clases fuertes que tocan un proyecto encendido. Sentido y fase salen del hash
  // del par: reparto estable, sin sincronías molestas.
  let activo = select(0.0, 1.0, (!es_entidad) && (viva_a || viva_b) && (IMP_GANANCIA > 0.0));
  let sentido = select(-1.0, 1.0, h_par(na.id, nb.id, 3u) > 0.5);
  let largo_px = max(largo * V.escala, IMP_LARGO_MIN_PX);
  o.pulso = vec4<f32>(activo, h_par(na.id, nb.id, 4u),
                      sentido * IMP_VELOCIDAD * (IMP_VELOCIDAD_BASE + IMP_VELOCIDAD_RANGO * h_par(na.id, nb.id, 5u)),
                      clamp(IMP_LARGO_PX / largo_px, IMP_TRAMO_MIN, IMP_TRAMO_MAX));
  o.perf = perfil;
  return o;
}

@fragment
fn fs_fibra(i: VSal) -> @location(0) vec4<f32> {
  let d = abs(i.lado);
  // Núcleo gaussiano + halo exponencial: el halo es la «luz que se suma» alrededor de la fibra.
  let nucleo = exp(-(d * d) / (i.hc * i.hc * FIB_ANCHO_NUCLEO));
  let halo = exp(-d / (i.hc * FIB_ANCHO_HALO + FIB_HALO_BASE_PX)) * FIB_HALO;
  // Más luz donde la fibra es gruesa (cerca de los cuerpos) que en su centro fino.
  let intensidad = FIB_INTENSIDAD_RAIZ + (1.0 - FIB_INTENSIDAD_RAIZ) * i.perf;
  var lum = (nucleo + halo) * i.base.a * intensidad;

  // Color: el de la clase, con un asomo del color del nodo en los dos extremos.
  var col = i.base.rgb;
  col = mix(col, i.col_a.rgb, i.col_a.a * (1.0 - smoothstep(0.0, FIB_TINTE_TRAMO, i.t)));
  col = mix(col, i.col_b.rgb, i.col_b.a * smoothstep(1.0 - FIB_TINTE_TRAMO, 1.0, i.t));

  // Impulsos: IMP_PAQUETES paquetes por fibra, repartidos a lo largo del ciclo. fract() envuelve.
  if (i.pulso.x > 0.5) {
    var p = 0.0;
    for (var k = 0u; k < IMP_PAQUETES; k = k + 1u) {
      let pos = fract(i.pulso.y + f32(k) / f32(IMP_PAQUETES) + V.tiempo * i.pulso.z);
      let dt = (i.t - pos) / i.pulso.w;
      p = p + exp(-dt * dt);
    }
    // El impulso ensancha y blanquea un poco el núcleo: se ve como una chispa que avanza.
    let chispa = p * IMP_GANANCIA * (nucleo + IMP_HALO * halo);
    col = mix(col, vec3<f32>(1.0), clamp(chispa * IMP_BLANQUEO, 0.0, IMP_BLANQUEO_MAX));
    lum = lum + chispa;
  }
  return vec4<f32>(col * lum, 1.0);
}
