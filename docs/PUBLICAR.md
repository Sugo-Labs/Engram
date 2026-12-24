# Publicar una versión de Engram

Guion del paso manual. La CI compila y deja la release como **borrador**; tú compruebas, firmas y publicas. Nada se publica solo: un cliente jamás ve una release sin su firma.

Las órdenes son para `cmd` de Windows, desde la carpeta del repositorio. Sustituye `5.0.0` por la versión que toque.

## 0. Antes de empezar

- La **clave pública real** está pegada en `motor/src/actualizador/llavero.rs` (la línea te la da `firmar_release publica < semilla.txt`). Con el llavero vacío, ninguna firma sirve.
- La versión está subida (`Cargo.toml`, sección `[workspace.package]`) y `engram --version` dirá lo mismo que la etiqueta.
- `CHANGELOG.md` tiene la sección `## [5.0.0] — <fecha>` (de ahí salen las notas de la release; sin ella la CI no crea el borrador) y el `README.md` refleja el estado real.
- No hay ninguna 4.23 que publicar antes: quien viene de una 4.x descarga el instalador de la 5.0 a mano y este le traslada las memorias (decisión D-739).
- Han pasado en tu equipo las pruebas que la CI no corre. Con los dos modelos en `data\models` y las variables `ENGRAM_PRUEBAS_*` de `.github/actions/verificar/action.yml`: `cargo test --release --no-fail-fast`, y después las lentas, `cargo test --release -p engram --test paridad_demonio --test paridad_mcp -- --ignored`.
- Todo está guardado en la rama que se publica (`master`) y subido a GitHub.

## 1. Ensayo (no publica nada)

Los nombres de remoto (`origin`) y de rama (`master`) de esta guía son los de un clon limpio del repositorio público. Si en tu copia se llaman de otra forma, sustitúyelos en cada orden `git push`, `git checkout` y `git pull`.

Sube el commit a la rama `ensayo-publicacion` (`git push origin HEAD:ensayo-publicacion`, con `--force` si ya existía de otro ensayo). Eso lanza la ejecución en la pestaña **Actions** → **Publicación**. Si el fichero ya está en la rama por defecto, también sirve **Run workflow** (`workflow_dispatch`); GitHub no lo ofrece mientras el fichero esté solo en otra rama. Compila y empaqueta las cinco plataformas y emite el manifiesto como artefactos de esa ejecución, pero **no crea ninguna release**. Si algo falla aquí, arréglalo antes de seguir. En cada máquina, el pintor con tarjeta gráfica del mapa se compila **antes** que el ejecutable (el motor lo incrusta solo si ya existe al compilarlo), y un paso comprueba sobre el ejecutable que se va a publicar que sirve `/panel/mapa/pintor/engram_pintor_bg.wasm` con `200` y `application/wasm`: si falla, esa release saldría con el mapa en 2D, así que no sigas hasta arreglarlo. La integración continua normal compila sin pintor a propósito. Mira también que el resumen de la ejecución muestre la versión, los diez activos y el SHA-256 del manifiesto.

## 2. Crear y subir la etiqueta

Esto es lo que dispara la publicación real (la etiqueta marca «este commit es la 5.0.0»):

```
git checkout master
git pull
git tag -a v5.0.0 -m "Engram 5.0.0"
git push origin v5.0.0
```

## 3. Esperar al borrador

Pestaña **Actions** → ejecución «Publicación» de la etiqueta. Cuando las tres partes (compilar, manifiesto, borrador) están en verde, en **Releases** aparece **Engram 5.0.0** marcada como *Draft* (solo la ves tú). Si la ejecución falla, ve a «Si algo sale mal».

## 4. Comprobar el manifiesto

1. Crea una carpeta vacía **dentro de tu perfil** y baja ahí `manifiesto.json` desde el borrador (pulsa sobre el fichero en la lista de activos). En la raíz del disco no: otra cuenta del equipo podría cambiar el fichero entre que lo compruebas y lo firmas. Estas órdenes son del Símbolo del sistema (`cmd`), no de PowerShell:

   ```
   mkdir "%USERPROFILE%\firma\5.0.0"
   ```
2. Calcula su SHA-256:

   ```
   certutil -hashfile "%USERPROFILE%\firma\5.0.0\manifiesto.json" SHA256
   ```
3. Compáralo con el que aparece en el **resumen de la ejecución** de la CI («SHA-256 de manifiesto.json»). Tienen que ser idénticos, carácter a carácter. Si no, **no firmes**.

## 5. Firmar (solo en tu máquina)

La semilla vive en el soporte fuera de línea (por ejemplo `E:\semilla.txt`). Nunca se escribe en una orden como texto, ni se guarda en el repositorio ni se le da a la CI.

1. Ponte en el commit de la etiqueta y compila la herramienta de firma (así firmas con el mismo código que se publicó):

   ```
   git checkout v5.0.0
   cargo build --release -p engram-motor --example firmar_release
   ```
2. Firma. La semilla entra por la entrada estándar (el `<` lee el fichero del soporte; no aparece en pantalla ni en el historial):

   ```
   target\release\examples\firmar_release.exe firmar "%USERPROFILE%\firma\5.0.0\manifiesto.json" < E:\semilla.txt
   ```

   Se crea `manifiesto.sig` en esa misma carpeta. La herramienta se niega a firmar si el manifiesto no es válido o si la clave no está en el llavero.
3. Vuelve a tu rama de trabajo: `git checkout master`.

## 6. Subir la firma y publicar

1. En el borrador (**Releases** → **Edit** sobre *Engram 5.0.0*), arrastra `manifiesto.sig` a la zona de ficheros. Debe quedar junto a `manifiesto.json` y los diez activos.
2. Marca **Set as the latest release** y pulsa **Publish release**. Desde este momento los clientes la ven.

## 7. Comprobar con un cliente real

Desde una máquina con una 4.x instalada, baja el instalador de la 5.0 de la página de versiones y ejecuta `engram instalar --en <carpeta>`: debe detectar la 4.x y ofrecer trasladar las memorias. Antes de pasar a la 5 hay que cerrar todos los clientes que usan Engram (Claude Code, Antigravity, Cursor, VS Code…): mientras sigan abiertos usan la 4.x y el traslado no empieza. La 4.x no se actualiza sola a la 5.0 con `npm run upgrade`: el paso se hace con ese instalador, y mientras tanto la 4.x sigue funcionando.

Cuando exista una 5.x posterior a la que actualizar, desde una máquina con la anterior:

```
engram actualizar --comprobar
```

Debe anunciar la versión nueva. Si todo cuadra, `engram actualizar` la instala.

## Si algo sale mal

- **La CI falla antes del borrador**: no hay nada que retirar. Arregla, guarda y repite el ensayo. Para repetir la publicación hay que mover la etiqueta (siguiente punto).
- **El borrador está mal, o hay que repetir**: mientras sea borrador, nadie lo ha visto. En GitHub, **Releases** → borrador → **Delete**; después borra la etiqueta, aquí y en GitHub:

  ```
  git tag -d v5.0.0
  git push origin --delete v5.0.0
  ```

  Arregla lo que fuera, guárdalo y vuelve al paso 1 (ensayo) y al 2 (etiqueta nueva sobre el commit bueno).
- **Las huellas del paso 4 no coinciden**: no firmes. Borra el borrador y la etiqueta como arriba y repite; algo ha tocado los ficheros entre la CI y tu descarga.
- **Ya publicaste y hay un error**: una release publicada no se «deshace» sin dejar a clientes a medias. Se corrige con una versión nueva (5.0.1) por el mismo camino.
