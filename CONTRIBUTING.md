# Contribuir a SUGO Engram

Gracias por el interés. SUGO Engram es **open-core**: **AGPL-3.0-or-later** para la
comunidad + **licencia comercial** para empresas (ver [LICENSE.md](LICENSE.md) y la
sección *Licencia* del [README](README.md)).

## Feedback y bugs → issues

La mejor forma de ayudar: abre un **[issue](https://github.com/Sugo-Labs/Engram/issues)**
con el bug o la idea, en lenguaje natural. Cuéntanos qué esperabas, qué pasó y, si es un
bug, cómo reproducirlo. Los arreglamos encantados.

> Si pegas un fragmento de código en un issue como sugerencia, perfecto, pero tomaremos la
> **idea** y la reescribiremos: así el modelo de doble licencia queda limpio.

## Aportar código → PR con DCO

Si quieres mandar código (un *Pull Request*), firma tus commits con el
**Developer Certificate of Origin**:

    git commit -s -m "tu mensaje"

Eso añade una línea `Signed-off-by: Tu Nombre <tu@email>` que certifica que tienes derecho
a aportar ese código bajo la licencia del proyecto. Sin ese *sign-off* no podemos integrar
el PR (lo necesitamos para poder mantener la doble licencia).

## Antes de un PR grande

Abre primero un issue para hablarlo: así no inviertes tiempo en algo que quizá encaje
distinto. Y antes de enviarlo, corre la suite:

    cargo test --workspace
