'use strict';
// Helpers puros, sin dependencias de vscode ni del core: fáciles de testear en aislado
// y reutilizables por trees y webviews. Responsabilidad única: formateo/saneado.

// Escapa HTML para inyectar contenido de Sparks en webviews sin abrir XSS.
// (El contenido viene del corpus del usuario, pero SIEMPRE se escapa por disciplina.)
function escapeHtml(value) {
  return String(value == null ? '' : value)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

// Trunca a n chars con elipsis: los labels de los trees no deben desbordar la vista.
function truncate(text, n = 60) {
  const s = String(text == null ? '' : text).replace(/\s+/g, ' ').trim();
  return s.length > n ? s.slice(0, n - 1) + '…' : s;
}

// Los timestamps internos son ms epoch (ver CLAUDE.md §6). Render legible local.
function fmtDate(ms) {
  if (ms == null || ms === '') return '';
  const n = typeof ms === 'number' ? ms : Number(ms);
  if (!Number.isFinite(n)) return String(ms);
  const d = new Date(n);
  if (Number.isNaN(d.getTime())) return String(ms);
  const p = (x) => String(x).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ` +
         `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

// uptime_ms → "2h 13m" legible para el tooltip del daemon.
function fmtUptime(ms) {
  const n = Number(ms);
  if (!Number.isFinite(n) || n < 0) return '—';
  const s = Math.floor(n / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  if (h) return `${h}h ${m}m`;
  if (m) return `${m}m ${sec}s`;
  return `${sec}s`;
}

// Edad de una foto de datos (ms transcurridos) → "12s" / "4min" / "2h".
// PORQUÉ existe: el árbol lateral pinta INFORMES CONGELADOS (el health se mide en
// activación, comandos y al recuperar el foco, no en cada tick del polling). Una foto
// SIN fecha se lee como estado presente — caso real 28-07-2026: el árbol decía «OK con
// 1 aviso (espejo de preferencias)» mientras el panel central, que re-mide en vivo,
// decía «TODO EN VERDE»: la MISMA línea de health.js medida en momentos distintos.
// Mostrar la edad convierte esa discrepancia en información en vez de contradicción.
// Escala gruesa a propósito (una foto no necesita precisión de reloj): segundos hasta
// el minuto, minutos hasta la hora, horas a partir de ahí (36h antes que "1,5 días":
// menos unidades = menos ambigüedad al leer de un vistazo).
function fmtEdad(ms) {
  // Guarda explícita de nulo (como fmtDate): Number(null) es 0, así que sin ella una
  // foto INEXISTENTE se anunciaría como «medido hace 0s» — la mentira que este helper
  // existe para evitar. Ausencia de sello ⇒ «—», nunca una edad inventada.
  if (ms == null || ms === '') return '—';
  const n = Number(ms);
  if (!Number.isFinite(n) || n < 0) return '—';
  if (n < 60_000) return `${Math.floor(n / 1000)}s`;
  if (n < 3_600_000) return `${Math.floor(n / 60_000)}min`;
  return `${Math.floor(n / 3_600_000)}h`;
}

// Formatea un entero con separador de miles (elegancia del statusbar, B7).
// Locale es-ES → "1.234"; tolera no-números devolviendo '?'.
function fmtMiles(n) {
  const v = Number(n);
  if (!Number.isFinite(v)) return '?';
  return Math.round(v).toLocaleString('es-ES');
}

// Compara dos versiones SemVer "X.Y.Z" (helper propio, sin deps — B6). Ignora
// pre-release/build: solo el trío numérico. Devuelve <0, 0 o >0 (a<b, a==b, a>b).
function compararSemver(a, b) {
  const parse = (v) => String(v || '').split('.').map((x) => parseInt(x, 10) || 0);
  const pa = parse(a);
  const pb = parse(b);
  for (let i = 0; i < 3; i++) {
    const d = (pa[i] || 0) - (pb[i] || 0);
    if (d !== 0) return d < 0 ? -1 : 1;
  }
  return 0;
}

// Bytes → tamaño legible ("610 MB", "1,2 GB") para el tooltip del GGUF del embebedor.
// Base 1024 (MiB reales), locale es-ES; null/no-número → '—'.
function fmtBytes(n) {
  const v = Number(n);
  if (n == null || !Number.isFinite(v) || v < 0) return '—';
  if (v < 1024) return `${v} B`;
  const u = ['KB', 'MB', 'GB', 'TB'];
  let x = v / 1024;
  let i = 0;
  while (x >= 1024 && i < u.length - 1) { x /= 1024; i++; }
  return `${x.toLocaleString('es-ES', { maximumFractionDigits: 1 })} ${u[i]}`;
}

module.exports = { escapeHtml, truncate, fmtDate, fmtUptime, fmtEdad, fmtMiles, fmtBytes, compararSemver };
