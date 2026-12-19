// =====================================================================================
// cuerpo.wgsl: cada Spark es un CUERPO BLANDO, no un disco.
//
// Una instancia = un nodo, como IMPOSTOR orientado a la cámara: el centro se proyecta con la
// cámara y el cuadrilátero se extiende en PIXELES, con el radio escalado por la distancia
// (`esc_d`) y la luz por la profundidad (`atenua`). Todo se dibuja en el fragmento a partir de la
// distancia polar al centro:
//   - Contorno irregular: radio(ángulo) = 1 + ruido angular (suma de senos con fase por id).
//   - Núcleo: mancha brillante desplazada del centro (determinista por id), gradiente interior
//     y un aro de membrana.
//   - Halo: caída gaussiana en torno al contorno. Los de un proyecto encendido «laten»: el
//     radio del halo respira con fase repartida por id para que no latan todos a la vez.
//   - Mezcla premultiplicada: rgb va sumado; el alfa (CUE_OPACIDAD, casi 0) apenas tapa lo de
//     debajo: sin búfer de profundidad no se puede tapar bien lo lejano, así que se suma luz.
//   - A plena luz: vivos y de su color. El resto, tenue, con la ganancia de su nivel de luz.
// =====================================================================================

struct VSal {
  @builtin(position) pos: vec4<f32>,
  @location(0) p: vec2<f32>,                          // desplazamiento al centro, px
  @location(1) @interpolate(flat) radio: f32,         // radio base del cuerpo, px
  @location(2) @interpolate(flat) id: u32,
  @location(3) @interpolate(flat) vivo: u32,
  @location(4) @interpolate(flat) halo_r: f32,        // radio del halo en radios de cuerpo (con latido)
  @location(5) @interpolate(flat) color: vec4<f32>,   // rgb del nodo + ganancia de su nivel de luz
};

fn ganancia_luz(l: u32) -> f32 {
  if (l == 3u) { return CUE_GANANCIA_PLENA; }
  if (l == 2u) { return CUE_GANANCIA_MEDIA; }
  return CUE_GANANCIA_TENUE;
}

@vertex
fn vs_cuerpo(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VSal {
  var q = array<vec2<f32>, 6>(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, -1.0), vec2(1.0, 1.0), vec2(-1.0, 1.0));
  let c = q[vi];
  let n = nodos[ii];
  let es_vivo = vivo(ii);
  let clip = proyectar(pos_de(n));
  var o: VSal;
  // Detrás de la cámara (o encima): el cuerpo no se pinta.
  if (clip.w < PROF_W_MIN) { o.pos = FUERA; return o; }
  let r = radio_cuerpo(n.importancia, es_vivo, clip.w);
  let latido = 1.0 + select(0.0, LAT_AMPLITUD, es_vivo) * sin(V.tiempo * LAT_FRECUENCIA + h01(n.id * 31u + 5u) * TAU);
  let hr = CUE_HALO_RADIO * latido;
  let medio = r * max(hr, CUE_MARGEN_CUERPO) + CUE_MARGEN_PX;
  o.p = c * medio;
  o.pos = px_a_clip(clip_a_px(clip) + o.p);
  o.radio = r;
  o.id = n.id;
  o.vivo = select(0u, 1u, es_vivo);
  o.halo_r = hr;
  o.color = vec4<f32>(color_nodo(ii), ganancia_luz(luz(ii)) * atenua(clip.w));
  return o;
}

@fragment
fn fs_cuerpo(i: VSal) -> @location(0) vec4<f32> {
  let r = length(i.p);
  let a = atan2(i.p.y, i.p.x);
  let h = h01(i.id * 7919u + 3u);
  let es_vivo = i.vivo == 1u;

  // ---- Contorno irregular determinista ----
  // Tres armónicos de pesos fijos (suman 1): la FORMA del ruido; su amplitud es CUE_IRREGULARIDAD.
  let f1 = h01(i.id * 13u + 1u) * TAU;
  let f2 = h01(i.id * 13u + 2u) * TAU;
  let f3 = h01(i.id * 13u + 3u) * TAU;
  let ruido = sin(2.0 * a + f1) * 0.5 + sin(3.0 * a + f2) * 0.3 + sin(5.0 * a + f3) * 0.2;
  let rc = i.radio * (1.0 + CUE_IRREGULARIDAD * ruido);
  let rho = r / max(rc, 0.5);

  // ---- Cuerpo ----
  let aa = 1.0 / max(rc, 1.0);
  let cuerpo = 1.0 - smoothstep(1.0 - aa, 1.0 + aa, rho);
  let interior = pow(clamp(1.0 - rho, 0.0, 1.0), CUE_INTERIOR_CURVA);
  let off = vec2<f32>(cos(h * TAU), sin(h * TAU)) * CUE_NUCLEO_DESPLAZ * rc;
  let dn = i.p - off;
  let nucleo = exp(-dot(dn, dn) / (CUE_NUCLEO_ANCHO * rc * rc + CUE_NUCLEO_ANCHO_PX));
  let membrana = smoothstep(CUE_MEMBRANA_DESDE, CUE_MEMBRANA_PLENA, rho)
               * (1.0 - smoothstep(CUE_MEMBRANA_CAE, CUE_MEMBRANA_HASTA, rho));

  var col = i.color.rgb;
  // Tejido de fondo: pequeña variación de tono por id para que no sea un gris plano.
  if (!es_vivo) { col = col * (1.0 - CUE_VARIACION_TONO * 0.5 + CUE_VARIACION_TONO * h01(i.id * 5u + 11u)); }

  let nuc_col = mix(col, vec3<f32>(1.0), CUE_NUCLEO_BLANCO);
  let cuerpo_rgb = col * (CUE_INTERIOR_BASE + (1.0 - CUE_INTERIOR_BASE) * pow(interior, CUE_INTERIOR_EXPONENTE)) * CUE_NUCLEO_GANANCIA
                 + col * membrana * CUE_MEMBRANA_GANANCIA
                 + nuc_col * nucleo * CUE_NUCLEO_BRILLO * CUE_NUCLEO_GANANCIA;

  // ---- Halo: sigue el contorno; se atenúa a 0 antes del borde del cuadrilátero ----
  let corte = 1.0 - smoothstep(i.halo_r * CUE_HALO_CORTE, i.halo_r, rho);
  let halo = exp(-rho * rho * CUE_HALO_CAIDA) * corte * CUE_HALO_GANANCIA;

  let rgb = (cuerpo_rgb * cuerpo + col * halo) * i.color.a;
  let alfa = cuerpo * CUE_OPACIDAD;
  return vec4<f32>(rgb, alfa);
}
