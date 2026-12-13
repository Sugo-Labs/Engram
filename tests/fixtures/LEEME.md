# Banco de evaluación sintético (v1)

Los ficheros de esta carpeta son inventados: ninguna memoria procede de una instalación real.

- `banco-sintetico.json`: la fuente legible, un array de memorias en el formato semilla de `engram importar`. Es el único dueño del contenido; la base se deriva de él.
- `eval-corpus.db`: la base congelada, derivada de la fuente. Los ids son la posición en el array (1 a N), y `golden-set.json` apunta a ellos.
- `golden-set.json`: las consultas con su verdad terreno.
- `golden-baseline*.json`: la línea base de cada modo, congelada contra esa base.

## Regenerar

Hace falta el GGUF del embebedor (el de `data/models`). Todo con el ejecutable de Rust y una base de trabajo aparte (`MCP_MEMORY_DB`), para no tocar ninguna instalación:

```
export MCP_MEMORY_DB=/ruta/de/trabajo/mem.db
engram preparar                      # crea la base vacía
engram importar --desde-json tests/fixtures/banco-sintetico.json --apply
engram evaluar --snapshot-corpus     # congela la base en tests/fixtures/eval-corpus.db
unset MCP_MEMORY_DB
for m in pure hook dual rrf banded whiten; do engram evaluar --golden v1 --mode $m --update-baseline; done
```

Si se añade o reordena una memoria, los ids de `golden-set.json` cambian con ella: añade siempre al final.
