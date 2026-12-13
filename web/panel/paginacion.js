/*
 * SUGO Engram — Panel local · paginación de la tabla de Sparks (lógica PURA, sin DOM).
 * ─────────────────────────────────────────────────────────────────────────────
 * Extraída aquí para poder TESTARLA sin navegador: el recorte de la ventana de página
 * y la normalización del nº de página son aritmética pura, no tocan el DOM.
 *
 * Doble hogar SIN sintaxis de módulo: este fichero se carga como <script> PLANO en el
 * navegador (un `export`/`import` sería SyntaxError en ese contexto) y panel.js lo consume
 * por el global `EngramPaginacion`. En Node (test ESM) el mismo global recibe la API tras
 * `import` de este fichero por su efecto colateral. Un único origen para ambos = DRY.
 */

'use strict';

(function (raiz) {
    // Tamaño de página de la tabla de Sparks. Mismo valor que la paginación del árbol de la
    // extensión (4.9.2): un único PAGE_SIZE mantiene el cálculo de páginas simple y coherente.
    var PAGE_SIZE = 50;

    /**
     * Recorta un array YA FILTRADO a la ventana de la página pedida. Función PURA.
     *
     * Normaliza (clamp) el nº de página al rango [1, totalPaginas]: un cambio de filtro puede
     * encoger la lista y dejar la página vigente fuera de rango — en vez de pintar vacío, cae
     * a la última página válida. Con la lista vacía, totalPaginas es 1 (nunca 0) para que la
     * UI muestre «pág 1/1» y no «1/0».
     *
     * @param {Array} items     Colección completa YA filtrada (todas las páginas).
     * @param {number} pagina   Página solicitada (1-based; se clampa al rango válido).
     * @param {number} pageSize Tamaño de página (>0; cae a 1 si no es válido).
     * @returns {{filas: Array, pagina: number, totalPaginas: number, total: number}}
     *          `filas` = la ventana de esta página; `pagina` = la página REAL tras el clamp;
     *          `totalPaginas` y `total` (nº de resultados filtrados) para pintar «pág X/Y (N)».
     */
    function paginar(items, pagina, pageSize) {
        var lista = Array.isArray(items) ? items : [];
        var tam = (typeof pageSize === 'number' && pageSize > 0) ? Math.floor(pageSize) : 1;
        var total = lista.length;
        var totalPaginas = Math.max(1, Math.ceil(total / tam));

        var p = Math.floor(Number(pagina));
        if (!isFinite(p) || p < 1) p = 1;
        if (p > totalPaginas) p = totalPaginas;

        var inicio = (p - 1) * tam;
        return {
            filas: lista.slice(inicio, inicio + tam),
            pagina: p,
            totalPaginas: totalPaginas,
            total: total,
        };
    }

    raiz.EngramPaginacion = { PAGE_SIZE: PAGE_SIZE, paginar: paginar };
})(typeof globalThis !== 'undefined' ? globalThis : this);
