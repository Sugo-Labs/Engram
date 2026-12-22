'use strict';
// Lo puro de la vista «Pendientes» (sin `vscode`): qué se enseña de cada uno y qué se manda a la
// herramienta `pending`. Qué está vencido, pospuesto o en espera lo dice el demonio. El Panel local
// lleva lo suyo (web/panel/panel-pendientes.js): son programas distintos.

/** Con qué se cierra desde la extensión y quién firma. */
const PRUEBA = 'Lo cerró el usuario en VS Code';
const QUIEN = 'usuario';

const conFirma = (args) => ({ ...args, generated_by_client: QUIEN });

const argsHecho = (id) => conFirma({ op: 'done', id, proof: PRUEBA });
const argsPosponer = (id, hasta) => conFirma({ op: 'snooze', id, until: hasta });
const argsDescartar = (id) => conFirma({ op: 'cancel', id, proof: PRUEBA });
const argsReabrir = (id) => conFirma({ op: 'reopen', id });

/** Principio (hora local) del día que cae `dias` y `meses` después del de `ahora`. */
function dentroDe(ahora, dias, meses) {
  const d = new Date(ahora);
  d.setHours(0, 0, 0, 0);
  // Sin el recorte al último día, un mes después del 31 de enero caería en marzo.
  const dia = d.getDate();
  d.setDate(1);
  d.setMonth(d.getMonth() + meses);
  const ultimo = new Date(d.getFullYear(), d.getMonth() + 1, 0).getDate();
  d.setDate(Math.min(dia, ultimo) + dias);
  return d.getTime();
}

/** Los plazos de un clic; «Elegir fecha…» va aparte, sin `hasta`. */
function plazos(ahora) {
  return [
    { label: 'Mañana', hasta: dentroDe(ahora, 1, 0) },
    { label: 'Una semana', hasta: dentroDe(ahora, 7, 0) },
    { label: 'Un mes', hasta: dentroDe(ahora, 0, 1) },
    { label: 'Elegir fecha…', hasta: null },
  ];
}

/** `AAAA-MM-DD` en hora local, o null si no es una fecha que exista. */
function diaElegido(texto) {
  const m = /^\s*(\d{4})-(\d{2})-(\d{2})\s*$/.exec(texto || '');
  if (!m) return null;
  const [anio, mes, dia] = [Number(m[1]), Number(m[2]) - 1, Number(m[3])];
  const d = new Date(anio, mes, dia);
  return d.getFullYear() === anio && d.getMonth() === mes && d.getDate() === dia ? d.getTime() : null;
}

const fecha = (ms) => new Date(ms).toLocaleDateString('es-ES');
const contar = (n, uno, varios) => `${n} ${n === 1 ? uno : varios}`;
const ficha = (p) => `#${p.id} · ${p.titulo}`;
/** Quién firma, dicho a la persona que mira: «usuario» es ella. */
const firma = (quien) => (quien === QUIEN ? 'ti' : quien);

/**
 * El motivo de un rechazo, dicho a la persona: sin la orden delante (`pending reopen: `), y el de
 * reabrir uno que ya no está cerrado, que está escrito para el modelo, con sus palabras.
 */
function motivo(texto) {
  const m = String(texto).replace(/^pending [a-z]+: /, '');
  return /no está entre los cerrados/.test(m)
    ? 'Ese pendiente ya no está entre los cerrados: puede que ya se haya reabierto. Actualiza la lista.'
    : m;
}

/** Lo que se ve de un vistazo junto al título. */
function etiquetas(p) {
  const e = [];
  if (p.vencido) e.push(`vencido el ${fecha(p.vence)}`);
  if (p.espera === 'usuario') e.push('espera tu respuesta');
  if (p.pospuesto_hasta) e.push(`pospuesto hasta el ${fecha(p.pospuesto_hasta)}`);
  if (p.esperando_a) e.push(`después del #${p.esperando_a.id}`);
  if (p.condicion) e.push('con condición');
  return e.join(' · ');
}

/** El texto completo de un pendiente, una línea por dato. */
function lineas(p) {
  const l = [p.detalle || p.titulo];
  if (p.condicion) l.push(`Cuando: ${p.condicion}`);
  if (p.esperando_a) l.push(`Espera a #${p.esperando_a.id}${p.esperando_a.titulo ? ` · ${p.esperando_a.titulo}` : ''}`);
  if (p.vence && !p.vencido) l.push(`Vence el ${fecha(p.vence)}`);
  let origen = `Apuntado el ${fecha(p.creado)}${p.apuntado_por ? ` por ${firma(p.apuntado_por)}` : ''}`;
  if (p.cambiado > p.creado) origen += ` · cambiado el ${fecha(p.cambiado)}`;
  l.push(origen);
  if (p.origen) l.push(`Carpeta: ${p.origen}`);
  if (p.veces_dicho) l.push(`Se te ha dicho ${contar(p.veces_dicho, 'vez', 'veces')}`);
  return l;
}

/** Cómo, cuándo y quién cerró. */
function comoSeCerro(c) {
  return `${c.como === 'descartado' ? 'Descartado' : 'Hecho'} el ${fecha(c.cerrado_en)}`
    + `${c.cerrado_por ? ` por ${firma(c.cerrado_por)}` : ''}${c.proyecto ? ` · ${c.proyecto}` : ''}`;
}

function lineasDeCerrado(c) {
  const l = c.detalle ? [c.detalle] : [];
  l.push(comoSeCerro(c));
  if (c.prueba) l.push(`${c.como === 'descartado' ? 'Motivo' : 'Prueba'}: ${c.prueba}`);
  return l;
}

module.exports = {
  argsHecho, argsPosponer, argsDescartar, argsReabrir, plazos, dentroDe, diaElegido,
  contar, ficha, motivo, etiquetas, lineas, comoSeCerro, lineasDeCerrado,
};
