'use strict';
const vscode = require('vscode');
const { truncate } = require('./util');
const { capaDe } = require('./prefsPlan');

// TreeDataProvider de la vista "Preferencias". Lista las preferencias del usuario
// (tool get_preferences). Cada item lleva acciones inline editar/borrar (ver menus
// en package.json). Consume una función loader inyectada por la extensión para no
// acoplarse al core directamente y poder testear en aislado.
class PrefsTreeProvider {
  constructor(loader) {
    this._emitter = new vscode.EventEmitter();
    this.onDidChangeTreeData = this._emitter.event;
    this._loader = loader; // async () => array de prefs | { data } | { text }
    this._error = null;
    this._filtro = ''; // filtro de texto por trigger/lesson (B5)
  }

  refresh() { this._emitter.fire(); }

  // Filtro por trigger/lesson (case-insensitive). '' = sin filtro. Devuelve el filtro vigente.
  setFiltro(texto) { this._filtro = (texto || '').trim(); this._emitter.fire(); return this._filtro; }
  get filtro() { return this._filtro; }

  getTreeItem(item) { return item; }

  async getChildren(element) {
    if (element) return [];
    let prefs;
    try {
      prefs = await this._loader();
      this._error = null;
    } catch (err) {
      this._error = err && err.message ? err.message : String(err);
      const it = new vscode.TreeItem('Error al cargar preferencias', vscode.TreeItemCollapsibleState.None);
      it.iconPath = new vscode.ThemeIcon('error');
      it.tooltip = this._error;
      return [it];
    }

    let list = this._normalize(prefs);
    if (this._filtro) {
      const f = this._filtro.toLowerCase();
      list = list.filter((p) => `${p.trigger || ''} ${p.lesson || p._raw || ''}`.toLowerCase().includes(f));
    }
    if (!list.length) {
      const it = new vscode.TreeItem(
        this._filtro ? `Sin preferencias para «${this._filtro}»` : 'Sin preferencias',
        vscode.TreeItemCollapsibleState.None,
      );
      it.iconPath = new vscode.ThemeIcon('info');
      return [it];
    }
    return list.map((p) => this._prefNode(p));
  }

  // El tool puede devolver un array, { data: [...] } o solo texto. Normalizamos a array.
  _normalize(prefs) {
    if (!prefs) return [];
    const data = Array.isArray(prefs) ? prefs
      : Array.isArray(prefs.data) ? prefs.data
      : Array.isArray(prefs.preferences) ? prefs.preferences
      : null;
    if (data) return data;
    // Fallback: solo texto plano → un único item informativo.
    if (prefs.text) return [{ id: null, trigger: truncate(prefs.text, 80), _raw: prefs.text }];
    return [];
  }

  _prefNode(p) {
    const label = p.trigger || p.title || p.lesson || `#${p.id ?? '?'}`;
    const it = new vscode.TreeItem(truncate(label, 70), vscode.TreeItemCollapsibleState.None);
    // La capa va siempre a la vista: la base se carga en cada sesión y las demás bajo demanda.
    if (p.id != null) it.description = `#${p.id} · ${capaDe(p)}`;
    it.tooltip = new vscode.MarkdownString(
      [p.trigger ? `**${p.trigger}**` : '', `Capa: ${capaDe(p)}`, p.lesson || p._raw || ''].filter(Boolean).join('\n\n')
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
