// =====================================================================================
// fibra.wgsl: cada relación es una FIBRA orgánica, en una llamada instanciada por clase.
//
// Una instancia = un par. El vértice genera una cinta de triángulos sobre una Bézier cúbica
// teselada AQUÍ (sin geometría en CPU) en el ESPACIO; cada vértice se proyecta con la cámara y la
// cinta se ensancha en PIXELES perpendicular a la tangente de pantalla (mide lo mismo sea cual sea
// el ángulo de visión):
//   - Comba determinista: sale de los ids (dos desplazamientos independientes en dos ejes
//     perpendiculares al par), nunca de azar de sesión.
//   - Raíces: cada nodo tiene 6 (±los tres ejes de un marco aleatorio por id). Una fibra nace por
//     la raíz más alineada con su destino y se tuerce hacia él; las que salen de un punto hacia
//     direcciones parecidas comparten raíz y luego se separan, como ramas.
//   - Grosor: ancho al nacer y fino en el centro; borde gaussiano; luz que se SUMA. Grosor y luz
//     siguen a la profundidad (más finas y tenues lejos).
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
  @location(8) at: f32,                                // atenuación por profundidad (interpolada: la fibra se apaga hacia el fondo)
};

fn ganancia_clase(c: u32) -> f32 {
  if (c == 0u) { return FIB_GANANCIA_PARECIDO; }
  if (c == 1u) { return FIB_GANANCIA_HERMANAS; }
  if (c == 2u) { return FIB_GANANCIA_JUNTAS; }
  return RES_GANANCIA_ENTIDAD;   // solo se usa al resaltar: la bruma lleva su propia ganancia
}

// Una perpendicular a `d` (unitario): la de `d x h`, o, si `h` es casi paralelo a `d`, la de un eje
// que no lo es. Sin esa salida, un par cuyo azar cae en la dirección de la fibra normalizaría un
// vector nulo y daría coordenadas NaN.
fn perpendicular(d: vec3<f32>, h: vec3<f32>) -> vec3<f32> {
  var c = cross(d, h);
  if (dot(c, c) < 1.0e-6) {
    c = cross(d, select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(d.x) > 0.8));
  }
  return normalize(c);
}

// Raíz `k` (0, 1 o 2) del nodo, del marco aleatorio ortonormal (u, v, w = u x v) que sale de su
// id, con el signo que la acerca a `hacia` (así cada eje ofrece la raíz del lado del destino).
fn raiz(id: u32, k: u32, hacia: vec3<f32>) -> vec3<f32> {
  let u = dir_azar(id);
  let v = perpendicular(u, select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(u.x) > 0.8));
  let w = cross(u, v);
  var r = u;
  if (k == 1u) { r = v; } else if (k == 2u) { r = w; }
  return r * select(1.0, -1.0, dot(r, hacia) < 0.0);
}

// Dirección de salida de una fibra desde un nodo: la raíz (de 6) más alineada con el destino,
// torcida hacia el destino. Ver cabecera.
fn salida(id: u32, hacia: vec3<f32>) -> vec3<f32> {
  var mejor = raiz(id, 0u, hacia);
  var mejor_d = dot(mejor, hacia);
  for (var k = 1u; k < 3u; k = k + 1u) {
    let r = raiz(id, k, hacia);
    let d = dot(r, hacia);
    if (d > mejor_d) { mejor_d = d; mejor = r; }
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

  // ---- Geometría: Bézier cúbica 3D con comba por par ----
  let pa3 = pos_de(na);
  let pb3 = pos_de(nb);
  let dv = pb3 - pa3;
  let largo = max(length(dv), 1.0e-3);
  // Dos nodos en el mismo punto no tienen dirección: se toma una cualquiera en vez de NaN.
  let dir = select(vec3<f32>(1.0, 0.0, 0.0), dv / largo, length(dv) > 1.0e-3);
  let hv = dir_azar(min(na.id, nb.id) * 31u + max(na.id, nb.id));
  let n1 = perpendicular(dir, hv);
  let n2 = cross(dir, n1);
  let comba = select(FIB_COMBA, FIB_COMBA_ENTIDAD, es_entidad) * FIB_AMPLITUD_COMBA * largo;
  let hp1 = h_par(na.id, nb.id, 1u) - 0.5;
  let hp2 = h_par(na.id, nb.id, 2u) - 0.5;
  let hp3 = h_par(na.id, nb.id, 6u) - 0.5;
  let hp4 = h_par(na.id, nb.id, 7u) - 0.5;
  let da = salida(na.id, dir);
  let db = salida(nb.id, -dir);
  let lc = FIB_LARGO_ASA * largo;
  // Dos desplazamientos independientes en las asas: a veces curva en C, a veces en S.
  let p0 = pa3;
  let p3 = pb3;
  let p1 = pa3 + da * lc + (n1 * hp1 + n2 * hp3) * comba;
  let p2 = pb3 + db * lc + (n1 * hp2 + n2 * hp4) * (comba * FIB_CURVA_S);

  let s = vi / 2u;
  let lado_sgn = select(-1.0, 1.0, (vi & 1u) == 1u);
  let t = f32(s) / f32(SEG);
  let u = 1.0 - t;
  let punto = u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3;
  let der = 3.0 * u * u * (p1 - p0) + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (p3 - p2);

  var o: VSal;
  let c = proyectar(punto);
  // Detrás de la cámara (o encima): este vértice sale del recorte.
  if (c.w < PROF_W_MIN) { o.pos = FUERA; return o; }
  let px = clip_a_px(c);
  // Tangente en pantalla: se proyecta un paso pequeño a lo largo de la derivada en el espacio.
  var tg = clip_a_px(proyectar(punto + der * FIB_PASO_TANGENTE)) - px;
  tg = select(vec2<f32>(1.0, 0.0), normalize(tg), length(tg) > 1.0e-4);
  let nm = vec2<f32>(-tg.y, tg.x);

  // ---- Ancho en px: ancho al nacer, fino en el centro; sigue a la profundidad ----
  let wn = par.peso;
  let nucleo = select(FIB_NUCLEO_PX, FIB_NUCLEO_ENTIDAD_PX, es_bruma) * select(1.0, RES_GROSOR, resaltada);
  // Perfil de dendrita: gruesa en la raíz y afinándose rápido (caída exponencial desde cada extremo).
  let dext = min(t, 1.0 - t) * 2.0;                       // 0 en los extremos, 1 en el centro
  let perfil = mix(1.0, FIB_AFINADO_MIN + (1.0 - FIB_AFINADO_MIN) * exp(-dext * FIB_AFINADO_CAIDA), FIB_AFINADO);
  let hc = max(nucleo * perfil * (FIB_GROSOR_PESO_BASE + FIB_GROSOR_PESO_RANGO * wn) * pow(esc_d(c.w), FIB_EXPONENTE_PROF), FIB_NUCLEO_MIN_PX);
  // Margen para que el borde gaussiano y el halo no se corten contra el cuadrilátero.
  let hw = hc * FIB_MARGEN_NUCLEOS + FIB_MARGEN_PX;

  // ---- Ganancia: clase, contacto con un proyecto encendido y peso ----
  let encendida = f32(viva_a || viva_b);
  var gan: f32;
  if (es_bruma) {
    gan = FIB_GANANCIA_ENTIDAD * mix(FIB_GANANCIA_ENTIDAD_APAGADA, 1.0, encendida);
  } else {
    gan = FIB_GANANCIA_FUERTES * ganancia_clase(clase) * mix(FIB_GANANCIA_APAGADA, 1.0, encendida)
        * (FIB_GANANCIA_PESO_BASE + FIB_GANANCIA_PESO_RANGO * wn) * select(1.0, RES_GANANCIA, resaltada);
  }

  o.pos = px_a_clip(px + nm * (lado_sgn * hw));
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
  let largo_px = max(length(clip_a_px(proyectar(pa3)) - clip_a_px(proyectar(pb3))), IMP_LARGO_MIN_PX);
  o.pulso = vec4<f32>(activo, h_par(na.id, nb.id, 4u),
                      sentido * IMP_VELOCIDAD * (IMP_VELOCIDAD_BASE + IMP_VELOCIDAD_RANGO * h_par(na.id, nb.id, 5u)),
                      clamp(IMP_LARGO_PX / largo_px, IMP_TRAMO_MIN, IMP_TRAMO_MAX));
  o.perf = perfil;
  o.at = atenua(c.w);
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
  var lum = (nucleo + halo) * i.base.a * i.at * intensidad;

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
    let chispa = p * IMP_GANANCIA * (nucleo + IMP_HALO * halo) * i.at;
    col = mix(col, vec3<f32>(1.0), clamp(chispa * IMP_BLANQUEO, 0.0, IMP_BLANQUEO_MAX));
    lum = lum + chispa;
  }
  return vec4<f32>(col * lum, 1.0);
}
