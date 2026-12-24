---
name: engram-limpia
description: "Limpia a fondo los pendientes de Engram: busca pruebas de cuáles están hechos, desfasados o repetidos, cierra los que las tienen y pone al día el resto. Con las preferencias solo propone. Úsala cuando el usuario pida limpiar o repasar todos los pendientes, nunca por iniciativa propia."
argument-hint: "[este proyecto | todos | preferencias]"
---

# /engram-limpia: limpiar pendientes y preferencias

Al acabar, la lista de pendientes solo dice lo que de verdad falta por hacer. Sirve para cualquier modelo con las herramientas de Engram. Los pendientes son del equipo y los cierras tú con pruebas; las preferencias son del usuario y solo las cambia él.

Para el repaso corto de diez en diez no hace falta esto: usa `pending review`.

## Reglas que no se rompen

1. **Sin prueba no se cierra.** Vale un commit, un fichero que has abierto, una versión publicada o algo que dijo el usuario. No vale que el texto del pendiente diga «hecho», ni que lo diga un ayudante.
2. **En la duda, se queda abierto.** Dejar uno de más cuesta poco; cerrar uno sin hacer es perderlo.
3. **Lo que tiene que probar, decidir o dar por bueno el usuario no lo cierras por él**, aunque el código ya esté.
4. **Solo se mira.** No hagas el trabajo pendiente ni toques el código, la configuración o los datos de ningún proyecto: aquí solo cambia la lista. Si ves un arreglo fácil, dilo en el resumen.
5. **No toques lo que otra sesión tiene a medias ahora**: los pendientes que cita un traspaso de hoy, o los que hablan de ficheros con cambios de hoy sin guardar que no son tuyos. Deja esos como están y dilo. Los demás del mismo proyecto sí se repasan.
6. **Respeta lo que el usuario tiene vedado**: carpetas que no se miran, ficheros con contraseñas o claves. Pásaselo también a los ayudantes.

## Paso 1. Acordar el alcance

Mira cuántos hay con `pending list` y `all: true`. Si el usuario no dijo qué limpiar, dile el total y los proyectos con más pendientes, y haz una sola pregunta: ¿solo este proyecto o todos? Si vas a usar ayudantes, di cuántos. Con su respuesta sigues hasta el final sin volver a preguntar por cada pendiente.

Si pidió solo las preferencias, ve al paso 5.

## Paso 2. Agrupar

1. Lee el detalle con `pending list` y `project_scope`, un proyecto cada vez: con `all: true` solo salen los títulos.
2. Haz un grupo por cada repositorio o carpeta donde estén las pruebas, aunque dentro haya varios programas y los pendientes lleven nombres de proyecto distintos. Los repetidos se buscan en todo el grupo.
3. Apunta para el resumen los nombres que son **el mismo programa**: el que tenía antes de cambiar de nombre, el de la carpeta que lo contiene, el de una copia de trabajo. Dos programas distintos del mismo repositorio no son un nombre repetido.
4. Si la carpeta de un grupo no está en este equipo, sus pendientes quedan «sin comprobar».

## Paso 3. Buscar las pruebas

Hasta 25 pendientes, hazlo tú. Con más, si tu programa permite lanzar ayudantes, usa uno por cada 25 aproximadamente, repartidos por grupo y a la vez. Que sean de un modelo medio: los más ligeros buscan poco y no encuentran las pruebas. Si no se puede, ve por tandas de 25.

A cada ayudante dale la lista (número, título, detalle y carpeta), este paso entero y estas órdenes: solo leer; no llamar a `pending`; no abrir programas ni compilar; por cada pendiente, un veredicto y su prueba en una línea.

**Cómo buscar**, por cada pendiente:
1. Di en una frase qué se vería si ya estuviera hecho.
2. Búscalo en el código de hoy (`git grep`) con dos o tres palabras distintas: lo que vería el usuario, el nombre de la función, la carpeta de pruebas, los documentos. Si el programa ha cambiado de nombre (se ve en la historia), usa el antiguo y el actual.
3. Búscalo en la historia (`git log --grep`, `git log -S`), a partir de la fecha del pendiente si la sabes.
4. No encontrarlo a la primera no prueba que falte: cambia de palabras antes de decidir.

| Veredicto | Cuándo |
|---|---|
| hecho | Todo lo que pide está en la rama principal, publicado o hecho |
| desfasado | Aquello de lo que habla ya no existe, o una decisión posterior lo anuló |
| repetido | Al cerrar otro pendiente abierto, este también quedaría resuelto (di cuál) |
| cambiado | Falta algo, pero el texto ya no es verdad: una parte está hecha o ha cambiado de sitio o de nombre (di qué falta) |
| vivo | Has mirado, sigue sin hacer y el texto dice justo lo que falta. También las ideas y decisiones que nadie ha tomado |
| sin comprobar | No has encontrado prueba de que esté ni de que falte (di qué has buscado) |

Trampas:
- Un commit que nombra el tema no prueba que esté todo. Lee qué pide el pendiente y búscalo en el código de hoy.
- El fichero o el commit que cita puede no existir porque se movió o se rehízo la historia. Busca por lo que hace.
- Lo que está en una rama sin juntar no está hecho.

## Paso 4. Comprobar y cerrar

Esto lo haces tú, no los ayudantes. Abre la prueba de cada «hecho», «desfasado» y «repetido» antes de cerrarlo; si no te convence, no lo cierres. Los «sin comprobar» búscalos tú una vez más.

| Veredicto | Qué haces con `pending` |
|---|---|
| hecho | `done`, con la prueba en `proof` |
| desfasado | `cancel`, con el motivo en `proof` |
| repetido | Se queda el más completo: pásale con `edit` lo que le falte. El otro, `cancel` con «repetido de #N» en `proof` |
| cambiado | `edit` de `action` (el título) y `detail`, para que digan solo lo que falta |
| vivo | `edit` solo con `id`: queda anotado que hoy se ha comprobado |
| sin comprobar | Nada: se deja como está y se dice en el resumen |

Caben 150 caracteres en `action`, 500 en `detail` y 300 en `proof`.

De paso, en los que siguen abiertos: `waits_for: "user"` si el siguiente paso es del usuario, `after` si va detrás de otro y `when` si espera a que ocurra algo. Si lo que esperaba ya ocurrió, dilo en el resumen.

Si tu programa permite varias llamadas a la vez, mándalas juntas. Un cierre equivocado se deshace con `reopen`.

## Paso 5. Preferencias (solo si el usuario las pidió)

Lee todas las capas con `get_preferences`, `capa` y `repaso: true`, empezando por `base`, que trae la lista de las demás. Busca:
- reglas que ya no dicen la verdad: nombran algo que no existe o cuentan que un programa hace algo que ya no hace. Compruébalo en el código y en los cambios recientes, no basta con que el fichero exista;
- dos reglas que se contradicen;
- dos reglas que dicen lo mismo;
- reglas de un solo tema que están en la base, si su capa se cargaría siempre que hicieran falta.

Lo que solo sospeches, sepáralo de lo comprobado.

**No cambies ninguna.** Di cuántas has encontrado y cuéntale solo la más importante: qué dice, qué falla y qué propones. Primero las que pueden causar daño (seguridad, datos, dinero), luego las falsas y al final las repetidas. Espera su respuesta antes de pasar a la siguiente. Si dice que sí, prepara el cambio con `set_preference`: le enseñará el antes y el después, y solo se guarda cuando lo confirme.

## Paso 6. Contarlo

Un resumen corto, en este orden (si solo eran preferencias, basta el paso 5):
1. Cuántos había y cuántos quedan.
2. Los cerrados, uno por línea: número, título y prueba en pocas palabras.
3. Los que han quedado sin comprobar o sin mirar, y por qué. Si lo has comprobado leyendo el código, sin abrir los programas, dilo.
4. Los nombres distintos que son el mismo programa, y los arreglos fáciles que hayas visto.
5. Cuántos esperan al usuario y **solo la primera decisión**, bien explicada. Las demás, de una en una después.

Unir los nombres de un mismo programa lo decide el usuario: pregúntaselo como las demás decisiones, diciendo qué nombre se quedaría. Con su sí, `engram almacen proyectos --unir <viejo> <nuevo>` dice qué cambiaría y, si añades `--aplicar`, lo cambia. Se deshace con `--separar <viejo>`.

No apuntes pendientes nuevos por lo que encuentres, salvo que sea un fallo real que nadie tenga apuntado.
