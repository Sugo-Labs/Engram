'use strict';
const vscode = require('vscode');
const { truncate } = require('./util');
const { contar, ficha, etiquetas, lineas, comoSeCerro, lineasDeCerrado } = require('./pendientesPlan');

// TreeDataProvider de la vista «Pendientes»: un nodo por proyecto y, al final, los cerrados. Los
// textos van como texto plano (un tooltip en Markdown interpretaría lo que traiga un título). Las
// acciones son las del menú de cada fila (ver package.json).
const ABIERTOS_HASTA = 20; // con más pendientes en total, los proyectos salen plegados

class PendientesTreeProvider {
  constructor(loader) {
    this._emitter = new vscode.EventEmitter();
    this.onDidChangeTreeData = this._emitter.event;
    this._loader = loader; // async () => respuesta de admin.pendientes | null (sin motor)
  }

  refresh() { this._emitter.fire(); }

  getTreeItem(item) { return item; }

  async getChildren(element) {
    if (element) return element._hijos || [];
    let datos;
    try {
      datos = await this._loader();
    } catch (err) {
      const it = this._hoja('No se pudieron cargar los pendientes', 'error');
      it.tooltip = err && err.message ? err.message : String(err);
      return [it];
    }
    if (!datos) return [this._hoja('Engram no está disponible', 'warning')];
    const total = datos.proyectos.reduce((n, p) => n + p.pendientes.length, 0);
    // Es solo el estado de entrada: VS Code recuerda por `id` lo que se abrió o cerró.
    const estado = total <= ABIERTOS_HASTA ? 'Expanded' : 'Collapsed';
    const nodos = datos.proyectos.map((p) => this._proyecto(p, estado));
    if (!nodos.length) nodos.push(this._hoja('No hay nada pendiente', 'check'));
    if (datos.cerrados.length) nodos.push(this._cerrados(datos.cerrados));
    return nodos;
  }

  _hoja(texto, icono) {
    const it = new vscode.TreeItem(texto, vscode.TreeItemCollapsibleState.None);
    if (icono) it.iconPath = new vscode.ThemeIcon(icono);
    return it;
  }

  // `id` estable: es por él por lo que VS Code recuerda lo que se abrió o cerró.
  _rama(rotulo, estado, id, icono, hijos) {
    const it = new vscode.TreeItem(rotulo, vscode.TreeItemCollapsibleState[estado]);
    it.id = id;
    it.iconPath = new vscode.ThemeIcon(icono);
    it._hijos = hijos;
    return it;
  }

  _detalle(textos) {
    return textos.map((t) => {
      const it = this._hoja(t);
      it.tooltip = t;
      return it;
    });
  }

  _proyecto(p, estado) {
    const it = this._rama(p.nombre || 'Sin proyecto', estado, `pend:proyecto:${p.nombre}`, 'folder',
      p.pendientes.map((x) => this._pendiente(x)));
    it.description = contar(p.pendientes.length, 'pendiente', 'pendientes');
    return it;
  }

  _pendiente(p) {
    const texto = lineas(p);
    const it = this._rama(truncate(ficha(p), 80), 'Collapsed', `pend:${p.id}`,
      p.esperando_a || p.pospuesto_hasta ? 'clock' : p.vencido ? 'alert' : 'circle-outline', this._detalle(texto));
    it.description = etiquetas(p);
    it.tooltip = [ficha(p), ...texto].join('\n');
    it.contextValue = 'engramPendiente';
    it._pendiente = p; // lo consumen las órdenes
    return it;
  }

  _cerrados(filas) {
    const hijos = filas.map((c) => {
      const texto = lineasDeCerrado(c);
      const it = this._rama(truncate(ficha(c), 80), 'Collapsed', `pend:cerrado:${c.id}`, 'pass', this._detalle(texto));
      it.description = comoSeCerro(c);
      it.tooltip = [ficha(c), ...texto].join('\n');
      it.contextValue = 'engramCerrado';
      it._pendiente = c;
      return it;
    });
    const it = this._rama('Cerrados', 'Collapsed', 'pend:cerrados', 'archive', hijos);
    it.description = `últimos ${filas.length}`;
    return it;
  }
}

module.exports = { PendientesTreeProvider };
