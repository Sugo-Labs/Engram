'use strict';
// Pruebas de la página del mapa del panel (criterio 14) y de su tema. La página no se escribe a
// mano en dos sitios sin vigilancia: su lista de scripts se cruza con SCRIPTS_VISTA, el único dueño
// del orden de carga (grafoPanel.js). Corren sin navegador.
// Ejecutar: node --test web/panel/test/*.test.js

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { RAIZ_PANEL } = require('./arnes');

const EXT = path.join(RAIZ_PANEL, '..', '..', 'extension', 'vscode');
const VISTA = path.join(EXT, 'src', 'grafo', 'vista');
const { SCRIPTS_VISTA, ESTILOS_VISTA } = require(path.join(EXT, 'src', 'grafo', 'grafoPanel'));
const pagina = fs.readFileSync(path.join(RAIZ_PANEL, 'mapa', 'index.html'), 'utf8');
const PREFIJO = '/panel/mapa/';

const scriptsDeLaPagina = () => [...pagina.matchAll(/<script\b[^>]*\bsrc="([^"]+)"[^>]*><\/script>/g)].map((m) => m[1]);

test('criterio 14: el orden de scripts de la página es el anfitrión web y luego SCRIPTS_VISTA, tal cual', () => {
  assert.deepEqual(scriptsDeLaPagina(), [PREFIJO + 'anfitrion-web.js', ...SCRIPTS_VISTA.map((s) => PREFIJO + s)]);
});

test('criterio 14: el anfitrión web va antes que puente.js (define acquireVsCodeApi, que puente.js llama al cargar)', () => {
  const s = scriptsDeLaPagina();
  assert.ok(s.indexOf(PREFIJO + 'anfitrion-web.js') < s.indexOf(PREFIJO + 'puente.js'));
});

test('criterio 14: las hojas de estilo de la página son las de la vista y su hoja cuelga del prefijo del mapa', () => {
  const hojas = [...pagina.matchAll(/<link\b[^>]*rel="stylesheet"[^>]*href="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(hojas, ESTILOS_VISTA.map((s) => PREFIJO + s));
});

test('cada fichero que enlaza la página existe en su dueño (web/panel/mapa o la carpeta de la vista)', () => {
  for (const url of [...scriptsDeLaPagina(), PREFIJO + 'mapa.css']) {
    const nombre = url.slice(PREFIJO.length);
    const propio = path.join(RAIZ_PANEL, 'mapa', nombre);
    const dePista = path.join(VISTA, nombre);
    assert.ok(fs.existsSync(propio) !== fs.existsSync(dePista), nombre + ' debe tener UN solo dueño');
  }
});

test('la página no copia nada de la vista: web/panel/mapa solo tiene lo suyo', () => {
  const propios = fs.readdirSync(path.join(RAIZ_PANEL, 'mapa')).sort();
  assert.deepEqual(propios, ['anfitrion-web.js', 'index.html']);
});

test('la política de contenido de la vista se cumple: ni scripts ni manejadores ni estilos en línea', () => {
  assert.equal(/<script(?![^>]*\bsrc=)/.test(pagina), false, 'script en línea');
  assert.equal(/\son\w+\s*=/.test(pagina), false, 'manejador en línea');
});

test('la página declara el contenedor de la vista y el tema oscuro del panel', () => {
  assert.match(pagina, /<div id="grafo"><\/div>/);
  assert.match(pagina, /<body[^>]*class="[^"]*\bengram-oscuro\b/);
});

test('tema: mapa.css tiene su dueño de la gama de líneas oscura también para la clase neutra del panel', () => {
  const css = fs.readFileSync(path.join(VISTA, 'mapa.css'), 'utf8');
  const regla = css.split('\n').find((l) => /^body\.vscode-dark\b/.test(l));
  assert.ok(regla, 'no se encontró la regla oscura');
  assert.match(regla, /body\.vscode-dark,\s*body\.engram-oscuro\s*\{/);
  // La clase de VS Code sigue definiendo exactamente lo mismo que antes: es la misma regla.
  assert.match(regla, /--engram-luz-sumada: 1/);
});

test('la página trae las variables de color que la vista espera, tomadas de la paleta del panel', () => {
  const css = fs.readFileSync(path.join(RAIZ_PANEL, 'panel.css'), 'utf8');
  const fondo = css.match(/--fondo:\s*(#[0-9a-f]{6})/i)[1];
  const texto = css.match(/--texto:\s*(#[0-9a-f]{6})/i)[1];
  assert.ok(pagina.toLowerCase().includes('--vscode-editor-background: ' + fondo.toLowerCase()), 'fondo');
  assert.ok(pagina.toLowerCase().includes('--vscode-foreground: ' + texto.toLowerCase()), 'texto');
});

test('estándares del código nuevo: sin plantillas de texto (acentos graves); sin tablas HTML en las páginas', () => {
  // Solo los ficheros NUEVOS: el panel anterior (panel.js, index.html) cita órdenes entre acentos graves en comentarios.
  for (const f of [path.join('mapa', 'anfitrion-web.js'), 'panel-mapa.js', 'panel-sesion.js', 'panel-bloqueo.js', path.join('mapa', 'index.html')]) {
    assert.equal(fs.readFileSync(path.join(RAIZ_PANEL, f), 'utf8').includes('`'), false, f + ' lleva acentos graves');
  }
  for (const f of [path.join('mapa', 'index.html'), 'index.html']) {
    assert.equal(/<table\b/i.test(fs.readFileSync(path.join(RAIZ_PANEL, f), 'utf8')), false, f + ' lleva tablas');
  }
});
