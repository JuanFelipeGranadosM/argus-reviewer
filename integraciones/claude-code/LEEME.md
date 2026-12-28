# Argus en Claude Code

Argus se engancha a Claude Code con cinco hooks (decisión D19). Todos leen el evento JSON de Claude Code
por la entrada estándar y salen siempre con código 0.

| Hook | Evento | Qué hace |
|---|---|---|
| `argus hook claude pre` | `PreToolUse` (`Write\|Edit\|MultiEdit`) | Arma el contenido que tendría el archivo y lo compara con el del disco. Si la edición introduce o empeora un problema bloqueante, la deniega. El agente recibe una línea por problema: `ARGUS-XXX-NNN ruta:línea — mensaje. Haz: corrección`. |
| `argus hook claude stop` | `Stop` | Ejecuta `argus diff` sobre los archivos que la puerta vio editar en el turno (y los que los importan), contra el commit con el que empezó el turno, o contra el árbol vacío si el repositorio aún no tenía commits. Si hay problemas bloqueantes nuevos, pide al agente que los corrija antes de terminar. Así revisa lo que el agente commiteó en el turno y los problemas que dependen de varios archivos, sin culparle de los commits del usuario, de un merge o de un pull. Sin `session_id`, revisa los cambios sin commit del repositorio de `cwd`. |
| `argus hook claude format` | `PostToolUse` (`Write\|Edit\|MultiEdit`) | Pasa por el archivo recién escrito el formateador que declara el proyecto: Prettier para JS/TS (y lo demás que Prettier sepa formatear), Ruff o Black para Python. Sin formateador declarado no hace nada. Ver [Formato](#formato). |
| `argus hook claude prompt` | `UserPromptSubmit` | Descarta lo anotado en un turno que el usuario interrumpió (no llegó a su `Stop`), para que el siguiente `Stop` no le atribuya al agente lo que el usuario commiteó entretanto. |
| `argus hook claude session` | `SessionStart` | Inyecta el mapa de `argus contexto` de la raíz, recortado a 40 líneas, y tres reglas: qué bloquea la puerta, que hay que reutilizar las funciones existentes antes de crear otras y que el código se escribe para que una persona pueda explicarlo. |

Lo que el archivo ya tenía no bloquea, igual que en `argus diff`. Tampoco bloquean:

- un lenguaje no soportado;
- un archivo excluido en `.argus.toml`;
- una edición que no aplica, porque la propia herramienta fallará.

Los imports rotos (`ARGUS-IMPORT-001/002`) no se deniegan en `pre`. El agente suele escribir el
importador antes que el módulo nuevo, y el `Stop` los revisa cuando ya está todo escrito.

## Instalación

1. Compila el binario en release, que es entre 3 y 6 veces más rápido que el de depuración (el `Stop`
   de 5 archivos pasa de unos 5 s a 1,6 s):
   - `cargo install --path . --locked` lo deja en `~/.cargo/bin`, que ya está en el `PATH`;
   - o `cargo build --release`, que lo deja en `target/release/argus(.exe)`.

   El binario de depuración (`cargo build`) solo es el plan B si la directiva de la máquina bloquea el de
   release.
2. Copia el bloque `hooks` de [`settings.ejemplo.json`](settings.ejemplo.json). Cambia `RUTA_DE_ARGUS` por
   `argus` si lo instalaste con `cargo install`: así el mismo `.claude/settings.json` sirve a todo el
   equipo. Si no, pon la ruta absoluta del binario, en Windows con `/`, por ejemplo
   `C:/Users/yo/argus/target/release/argus.exe`. Instalado con `cargo install`, recompilar no choca con
   el `argus.exe` que tenga abierto una sesión.
3. Pégalo en uno de estos archivos de ajustes:
   - **Solo un proyecto**: `.claude/settings.json` del proyecto, que se comparte con el equipo, o
     `.claude/settings.local.json`, que es personal y no se sube.
   - **Todos los proyectos**: `~/.claude/settings.json`.

   Si el archivo ya tiene `hooks`, añade cada entrada a la lista de su evento sin borrar las que ya están.
4. Abre `/hooks` en Claude Code para comprobar que aparecen los cinco.

La raíz del proyecto es la carpeta de trabajo del repositorio git que contiene el archivo. Fuera de git,
es la carpeta del archivo. La configuración se lee de `<raíz>/.argus.toml`; `argus scan` lanzado sobre
una subcarpeta busca el `.argus.toml` más cercano hasta la raíz del repositorio. Las claves que se
aceptan pero aún no tienen efecto (`[clones]`, `entrypoints`) se avisan por stderr.

Lo que git ignora (`.gitignore`) no entra en el índice ni en `scan`, y tampoco las subcarpetas con su
propio `.git`: un worktree de otra rama en `.claude/worktrees` o un repositorio anidado no son el
proyecto, y un clon contra ellos mandaría importar de otra rama. Un archivo ignorado que el agente
escribe a mano sí pasa por la puerta.

Un `.argus.toml` sin commit vale igual en `pre` y en el `Stop` mientras no cambie durante el turno. Si
cambia en el turno y afloja la puerta, el `Stop` usa la configuración del último commit y lo dice.

## Adoptarlo en un proyecto existente

No hace falta refactorizar nada antes de instalarlo. Lo que un archivo ya tenía no bloquea: la puerta
solo pide no empeorarlo («basta con no pasar de N»), y un archivo nuevo cumple todas las reglas. La
medida de referencia es la mayor entre el disco y el último commit, así que lo que el archivo baje en
un turno puede volver a subir sin pasar de como estaba.

Con `[[overrides]]` cada parte del proyecto lleva sus propios presupuestos y niveles. Cada entrada
tiene `paths` y cambia solo lo que escribe; si varias abarcan un archivo, gana la última. Un patrón
sin `/` vale para cualquier carpeta o nombre de archivo (`tests`, `*.test.ts`). Un patrón con `/` se
ancla a la raíz del proyecto (`src/nuevo/**`). Con `argus scan` sobre una subcarpeta, la raíz es esa
subcarpeta. Admiten `*`, `?` y `**`.

```toml
# Tests: funciones largas de preparación y casos repetidos a propósito.
[[overrides]]
paths = ["tests", "__tests__", "*.test.ts", "*.spec.ts", "test_*.py"]
budgets = { max_function_lines = 120 }
rules = { "ARGUS-DUP-001" = "off" }

# Registros y tablas que crecen por diseño (rutas, traducciones): avisar sin bloquear.
[[overrides]]
paths = ["src/rutas.ts", "src/i18n/**"]
rules = { "ARGUS-BLOAT-001" = "warning" }

# Los módulos nuevos, más estrictos que el resto.
[[overrides]]
paths = ["src/nuevo/**"]
budgets = { max_file_lines = 250, max_function_lines = 40 }
```

Las claves de `budgets` son las de `[budgets]`, y `rules` acepta lo mismo que `[rules]`. El agente no
puede añadir ni cambiar un override: la puerta lo trata como aflojar `.argus.toml`.

## Formato

Argus revisa la estructura (presupuestos, duplicados, imports) y no impone un estilo: espacios,
sangría, comillas y largo de línea son del formateador del proyecto (D15). `hook claude format` lo
pasa después de cada edición, así que el agente no tiene que acertar con el estilo y todo el código
queda igual, lo escriba quien lo escriba.

Solo actúa si el proyecto lo declara:

| Formateador | Se declara con | Se busca en |
|---|---|---|
| Prettier | `prettier` en `dependencies`/`devDependencies` o la clave `prettier` de un `package.json`, o un `.prettierrc*`/`prettier.config.*`, entre la carpeta del archivo y la raíz | `node_modules/prettier` en ese mismo tramo; se lanza con `node` |
| Ruff | `[tool.ruff]` en `pyproject.toml`, o `ruff.toml`/`.ruff.toml`, en la raíz | `.venv` o `venv` de la raíz y, si no, el `PATH` |
| Black | `[tool.black]` en `pyproject.toml` de la raíz (si no hay Ruff) | igual que Ruff |

- Corre con la raíz como carpeta de trabajo: usa la configuración del proyecto y respeta su
  `.prettierignore`. Con Prettier se pasa `--ignore-unknown`.
- No toca dependencias (`node_modules`, `.venv`...), salidas de compilación ni lo excluido en
  `.argus.toml`, igual que la puerta. `ARGUS_GATE=off` y `[gate] enabled = false` también lo apagan.
- Nunca bloquea ni responde al agente: si el formateador falla (un error de sintaxis, un ejecutable
  que falta), avisa por stderr y el archivo queda como se escribió.
- Ejecuta las herramientas instaladas en el propio proyecto, como haría `npm run` o `ruff` a mano.

**Al adoptarlo en un proyecto existente**, formatea primero todo el proyecto en un commit que solo
tenga formato. Si no, la primera edición de cada archivo trae el reformateo entero, y el diff deja de
mostrar el cambio real. La puerta mide la propuesta del agente antes de formatear; el `Stop` mide el
archivo ya formateado. Un formateador que parte líneas largas puede hacer que una función cercana al
presupuesto lo pase, y entonces es el `Stop` el que lo pide corregir.

## Convivencia con el harness de GO-Asset

El harness de GO-Asset (`<git common dir>/go-asset-harness/claude-hook.mjs`) también se configura en
`~/.claude/settings.json`. Tiene sus propios hooks: inicio, editar, después, bash, parar y fin. Argus no lo
sustituye ni lo modifica.

Claude Code ejecuta todos los hooks que coinciden con un evento:

- En `PreToolUse` basta con que uno deniegue para que la edición no se haga. Los motivos de cada hook
  llegan al agente.
- En `Stop` el agente sigue trabajando si cualquiera de los dos bloquea.
- En `SessionStart` el agente recibe los dos contextos.

El harness solo actúa dentro de GO-Asset. Argus actúa en cualquier proyecto Python o JS/TS.

## Desactivarlo

- **Al momento, sin tocar ajustes**: exporta `ARGUS_GATE=off` (también vale `0` o `false`) en el entorno
  donde se lanza Claude Code, o en el bloque `env` de los ajustes. Todos los hooks de Argus dejan de actuar.
- **En un proyecto**: pon en su `.argus.toml`:

  ```toml
  [gate]
  enabled = false
  ```

- **Del todo**: borra las entradas de Argus del archivo de ajustes o desactívalas en `/hooks`.

## Fallos y rendimiento

- **Fallos.** Si Argus falla (un archivo ilegible, una configuración inválida...), el hook deja pasar la
  edición y avisa por stderr. Con `[gate] fail_open = false`, `pre` la deniega y `stop` no deja terminar.
- **Caché del índice de clones.** Se guarda en el directorio de caché del usuario:
  `%LOCALAPPDATA%\argus` en Windows, o `$XDG_CACHE_HOME/argus` (`~/.cache/argus`) en el resto. Nunca se
  escribe dentro del proyecto analizado. Una entrada vale mientras el archivo conserve su tamaño y su
  fecha de modificación, y una compilación nueva de argus invalida toda la caché.
  `ARGUS_CACHE_DIR=<carpeta>` cambia la ubicación y `ARGUS_CACHE_DIR=off` la desactiva.
- **Latencia**, con la caché caliente:

  | | Release | Depuración |
  |---|---|---|
  | `pre`, GO-Asset (unos 330 archivos) | 115-150 ms | 330-360 ms |
  | `Stop`, 1 archivo editado | 0,6-0,9 s | unos 2 s |
  | `Stop`, 5 archivos editados | 1,6-1,7 s | 5-6 s |
  | `scan` de la stdlib de CPython | 1,1 s | 6,5 s |

  La primera llamada en un proyecto construye la caché: 1-2 s en la stdlib.
