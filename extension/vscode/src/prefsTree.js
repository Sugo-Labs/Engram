'use strict';
const vscode = require('vscode');
const { truncate } = require('./util');
const { agruparPorCapa, titulo, resumen, freno, abiertaDeEntrada } = require('./prefsCapas');

// TreeDataProvider de la vista "Preferencias". Lista las preferencias del usuario
// (admin.snapshot) en un nodo plegable por capa. Cada item lleva acciones inline editar/borrar (ver menus
// en package.json). Consume una función loader inyectada por la extensión para no
// acoplarse al core directamente y poder testear en aislado.
class PrefsTreeProvider {
  constructor(loader) {
    this._emitter = new vscode.EventEmitter();
    this.onDidChangeTreeData = this._emitter.event;
    this._loader = loader; // async () => { preferencias, capas } | null (sin motor)
    this._error = null;
    this._filtro = ''; // filtro de texto por trigger/lesson (B5)
  }

  refresh() { this._emitter.fire(); }

  // Filtro por trigger/lesson (case-insensitive). '' = sin filtro. Devuelve el filtro vigente.
  setFiltro(texto) { this._filtro = (texto || '').trim(); this._emitter.fire(); return this._filtro; }
  get filtro() { return this._filtro; }

  getTreeItem(item) { return item; }

  async getChildren(element) {
    if (element) return element._hijos || [];
    let datos;
    try {
      datos = await this._loader();
      this._error = null;
    } catch (err) {
      this._error = err && err.message ? err.message : String(err);
      const it = new vscode.TreeItem('Error al cargar preferencias', vscode.TreeItemCollapsibleState.None);
      it.iconPath = new vscode.ThemeIcon('error');
      it.tooltip = this._error;
      return [it];
    }

    let grupos = datos ? agruparPorCapa(this._filtrar(datos.preferencias || []), datos.capas) : [];
    // Filtrando solo interesan las capas que tienen algo que enseñar.
    if (this._filtro) grupos = grupos.filter((g) => g.preferencias.length);
    if (!grupos.length) {
      const it = new vscode.TreeItem(
        this._filtro ? `Sin preferencias para «${this._filtro}»` : 'Sin preferencias',
        vscode.TreeItemCollapsibleState.None,
      );
      it.iconPath = new vscode.ThemeIcon('info');
      return [it];
    }
    return grupos.map((g) => this._capaNode(g));
  }

  _filtrar(prefs) {
    if (!this._filtro) return prefs;
    const f = this._filtro.toLowerCase();
    return prefs.filter((p) => `${p.trigger || ''} ${p.lesson || ''}`.toLowerCase().includes(f));
  }

  _capaNode(grupo) {
    const hijos = grupo.preferencias.map((p) => this._prefNode(p));
    if (grupo.ficheros.length) hijos.unshift(this._frenoNode(grupo));
    const { Collapsed, Expanded, None } = vscode.TreeItemCollapsibleState;
    // Filtrando, abiertas: cerradas esconderían lo que se busca.
    const inicial = this._filtro || abiertaDeEntrada(grupo) ? Expanded : Collapsed;
    const it = new vscode.TreeItem(titulo(grupo), hijos.length ? inicial : None);
    // VS Code guarda por `id` lo que el usuario abrió o cerró. El filtro usa otros para que abrir
    // los resultados no toque ese estado.
    it.id = this._filtro ? `filtro:${this._filtro}:${grupo.nombre}` : `capa:${grupo.nombre}`;
    it.description = resumen(grupo);
    it.tooltip = [`${titulo(grupo)} · ${resumen(grupo)}`, freno(grupo)].filter(Boolean).join('\n');
    it.iconPath = new vscode.ThemeIcon('layers');
    it._hijos = hijos;
    return it;
  }

  _frenoNode(grupo) {
    const it = new vscode.TreeItem(`Freno: ${grupo.ficheros.join(', ')}`, vscode.TreeItemCollapsibleState.None);
    it.tooltip = freno(grupo);
    it.iconPath = new vscode.ThemeIcon('lock');
    return it;
  }

  _prefNode(p) {
    const label = p.trigger || p.title || p.lesson || `#${p.id ?? '?'}`;
    const it = new vscode.TreeItem(truncate(label, 70), vscode.TreeItemCollapsibleState.None);
    if (p.id != null) it.description = `#${p.id}`;
    it.tooltip = new vscode.MarkdownString(
      [p.trigger ? `**${p.trigger}**` : '', p.lesson || ''].filter(Boolean).join('\n\n')
    );
    it.iconPath = new vscode.ThemeIcon('settings');
    it.contextValue = 'engramPref';
    it._pref = p; // lo consumen los comandos prefEditar / prefBorrar
    // Click en la fila → abre el editor legible (F2) enfocado en esta preferencia.
    it.command = { command: 'sugoEngram.prefsEditor', title: 'Editar preferencias…', arguments: [{ _pref: p }] };
    return it;
  }
}

module.exports = { PrefsTreeProvider };
