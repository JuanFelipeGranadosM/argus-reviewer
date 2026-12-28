# Decisiones sobre la especificación v1.0

Ajustes acordados sobre `Argus-Reviewer-Arquitectura-y-Plan-Agente.docx`. Si este archivo contradice el .docx,
manda este archivo.

## D1 — Los módulos grandes nacen divididos
El presupuesto de 350 líneas por `.rs` es incompatible con un único `parser/javascript.rs` o `lexer/python.rs`.
Cada lexer y parser es un directorio con submódulos (`lexer/python/{mod,strings,numbers,punct}.rs`,
`parser/javascript/{expr,stmt,types,jsx}.rs`, ...). La sección 03 se lee con esa granularidad.

## D2 — Clones: hash exacto en v1, similitud después
BLAKE3 sobre el subárbol normalizado solo detecta clones Tipo-1 y Tipo-2 (idénticos tras renombrar). Un
porcentaje de similitud (`similarity_threshold`, "duplica al 98%") exige otra técnica (winnowing o MinHash sobre
k-gramas de nodos). En la Fase 4 se implementa el hash exacto; la similitud aproximada queda como ampliación de
esa fase y `similarity_threshold` se ignora hasta entonces.

## D3 — Contrato de diagnósticos desde el principio
La integración con harness de agentes es el objetivo del proyecto. El modelo `Diagnostic` y la salida
`--format agent` se definen pronto y crecen con cada fase, en lugar de llegar en la Fase 6. Así `argus scan`
es usable desde un harness con las reglas que ya existan.

## D4 — Criterio realista de la Fase 1
"Round-trip byte a byte" lo garantiza el diseño (tokens contiguos + CST que conserva trivia), no la cobertura de
la gramática. La Fase 1 se acepta cuando:
- el round-trip pasa sobre fixtures y sobre la stdlib de Python completa (y un corpus TS real);
- el lexer no produce errores sobre código válido de esos corpus;
- el parser cubre la gramática común y marca con nodos `Error` lo que no reconoce, sin entrar en pánico ni bucles.

## D5 — Refactors destructivos en `--dry-run` por defecto
`argus clean` y `argus split` muestran el diff (`similar`) y solo escriben con `--apply`.

## D6 — Categoría extra de comentario: `Marker`
Además de Doc, Directive, License y Narrative, los comentarios `TODO`/`FIXME`/`HACK`/`XXX`/`NOTE` se clasifican
como `Marker`. `argus clean` nunca los borra: son deuda registrada, no ruido.

## D7 — Toolchain GNU en Windows
La máquina de desarrollo no tiene MSVC Build Tools; se usa `x86_64-pc-windows-gnu`. Ninguna decisión del
código puede depender del target.

## D8 — Las exclusiones del usuario se suman a las básicas
`node_modules`, `venv`, `dist`, `build`, `__pycache__`, `target` y las entradas ocultas se excluyen siempre.
`[general].exclude` añade patrones en lugar de reemplazar la lista. Si se reemplazara, un `.argus.toml` con
`exclude = ["pkg"]` haría que se analizara `node_modules`, y en un harness eso es una trampa silenciosa.

## D9 — `comment-soup` mide comentarios cortos y aislados, no todos los narrativos
Contar todos los comentarios narrativos marcaba el 10 % de la stdlib de CPython (347 archivos), escrita por
personas. Solo cuentan los comentarios narrativos de 6 palabras o menos que no forman bloque con la línea
anterior o la siguiente, ya sean comentarios en línea propia (explicaciones del porqué) o al final de línea
(anotaciones de tablas). Con eso, la stdlib baja a 6 archivos, todos tablas generadas. La sopa ligera (ratio
bajo 0,25) no se marca: decidir qué comentario sobra es tarea de `argus clean` (Fase 5).

## D10 — Identificadores Unicode como superconjunto
Sin tablas Unicode (`unicode-ident` no está entre las dependencias permitidas), el lexer trata como parte de un
identificador cualquier carácter no ASCII que no sea espacio. El código Python válido nunca da error (marcas
combinantes, selectores de variante, `℘`, letras matemáticas). A cambio, un identificador inválido como `€` no
se detecta en el lexer: argus no es un compilador y prioriza no dar falsos positivos sobre código válido.

## D11 — Lexer JS/TS con heurísticas de contexto, sin parser
Sin gramática no se sabe si `/` abre una regex ni si `<` abre JSX. Se decide por el token significativo
anterior, como los escáneres clásicos de JS:
- `/` abre una regex salvo tras algo que cierra una expresión (identificador, literal, `)`, `]`, `}`, `++`,
  `this`, ...). Excepciones: una palabra reservada tras `.` es un nombre de propiedad (`x.default / 2`); la `)`
  de `if`/`while`/`for`/`with` abre una sentencia (`if (x) /re/.test(y)`); un `!` tras una expresión es la
  aserción no nula de TypeScript (`alto! / 12`); `yield` y `await` van seguidos de una expresión.
- `<` abre JSX solo donde cabe una expresión y fuera de `.ts`/`.mts`/`.cts`. En `.tsx` se reconocen las listas
  de parámetros de tipo (`<T,>`, `<T extends U>`, `<T = V>`) para no confundirlas con etiquetas.
- Los `>` se emiten sueltos: en `Array<Array<T>>` cada uno cierra un nivel de genéricos, y el parser recompone
  `>>`, `>=` o `>>>=` cuando no hay trivia entre ellos.
- Las plantillas se emiten por tramos (`TemplateHead`/`Middle`/`Tail`) y el código de sus `${...}` se lexea
  como código normal, con una pila de contextos que también gobierna las llaves de JSX.

Queda ambigua la `}` de bloque seguida de `/` (`}\n/re/.test(x)`): se trata como división, que es lo habitual
tras un objeto literal. Validado con `scripts/oracle_typescript.mjs` (comentarios, regex, plantillas y JsxText
contra el parser de TypeScript) sobre GO-Asset y su `node_modules`: 24.119 archivos con 0 discrepancias, y
round-trip sin errores sobre 49.100 archivos (624 MB, incluidos los worktrees).

## D12 — Los archivos minificados o generados no se auditan
Un bundle copiado a `assets/` (p. ej. por Capacitor) no lo escribió una persona ni un agente; marcarlo como
`file-too-long` es ruido. Si un archivo de 4 KiB o más tiene una media de más de 300 bytes por línea (el código
escrito a mano ronda los 30-40), se omite y se cuenta en `summary.files_generated`. En la stdlib de CPython solo
omite dos tablas generadas de `site-packages`.

## D13 — Esqueleto estructural antes que la gramática completa
El objetivo de Argus es que el agente no tenga que leer el proyecto: reciba diagnósticos compactos y no
gaste ventana de contexto ni cuota. Por eso las reglas por función no esperan al parser completo. Una primera
capa (`src/structure/`) reconoce sobre los tokens las funciones (nombre, parámetros, anotaciones, cuerpo,
complejidad), los bloques que capturan errores, `eval`/`exec`/`new Function` y el `any` de TypeScript. El
parser CST la sustituirá por dentro sin cambiar las reglas. El reconocimiento es conservador: ante una forma
que no entiende, no inventa una función.
- **Longitud de función en líneas propias.** Las líneas interiores de las funciones anidadas no cuentan para
  la que las contiene. Contar todo marcaba cada `describe(...)` de los tests de GO-Asset (100 hallazgos, 26
  de ellos callbacks de prueba). Con líneas propias quedan 45, todos funciones que conviene dividir.
- **Complejidad ciclomática**: 1 más cada `if`, bucle, `case`, `catch`/`except`, `&&`/`||`/`??` (también
  `and`/`or`) y ternario propios. Los de las funciones anidadas van a la anidada.
- **Captura vacía**: en JS/TS, `catch {}` y `.catch(() => {})` sin nada dentro; un comentario cuenta como
  explicación. En Python solo se marca el `except:` o `except Exception:` cuyo cuerpo es `pass`/`...` sin
  comentario: ignorar una excepción concreta (`except ImportError: pass`) es una decisión, no un descuido.
- **`any` explícito** solo en posición de tipo (`: any`, `as any`, `<any>`, `| any`, `= any`, `=> any`); un
  nombre `any` no se marca. Un diagnóstico por archivo con todas las líneas, para no inflar el JSON.
- **Anotaciones de Python** (aviso, un diagnóstico por archivo): solo funciones públicas no anidadas, sin
  `self`/`cls`, sin las pruebas `test*` y sin exigir retorno a `__init__`. La stdlib de CPython no sirve de
  referencia de falsos positivos para esta regla: no se anota por diseño (los tipos están en typeshed).

## D14 — Modo incremental: `argus diff` lista solo lo que el cambio introduce o empeora
Auditar el proyecto entero en cada turno devuelve al agente cientos de problemas que no causó y hace crecer
el informe con el repositorio. `argus diff [ruta] [--base REV]` analiza solo los archivos distintos desde el
ancestro común de `REV` (por defecto `HEAD`) y `HEAD`: el árbol de trabajo, el índice y los archivos nuevos
sin seguimiento que no ignora `.gitignore`. Con `--base main` cubre todos los commits de la rama.
- **Base**: cada archivo cambiado se analiza también en su versión base (`git cat-file --batch`, un solo
  proceso para todos), con la misma ruta y configuración. Las líneas tocadas salen de `git diff -U0 -M`.
- **Emparejamiento**: por regla y mensaje con los números sustituidos (las líneas se desplazan); las reglas
  de un diagnóstico por archivo (BLOAT-001, SOUP-001, TYPE-002, TYPE-003) solo por regla.
- **Nuevo o empeorado**: un diagnóstico fuera de las líneas tocadas siempre es previo. Uno tocado es nuevo
  salvo que tenga pareja en la base con una métrica (líneas, parámetros, complejidad, usos) igual o mayor:
  alargar una función que ya era larga se informa; tocarla sin empeorarla, no.
- **Resumen**: `summary.incremental` (`base`, `base_commit`, `files_changed`, `preexisting_issues`). Los
  previos se cuentan pero no se listan. Fuera de un repositorio git es un fallo de la herramienta (código 2).
- **Coste**: en GO-Asset, 83 archivos cambiados frente a `HEAD` dan 39 diagnósticos (21 KB) en lugar de los
  del proyecto entero, en 0,75 s con el binario de depuración (225 ms de ellos son de git).

## D15 — Tres niveles: contratos, avisos y sugerencias, y cada proyecto ajusta los suyos
No todas las formas de programar son iguales, y las guías se contradicen entre sí: la de Google para
TypeScript prohíbe `export default` y los campos `#private`, y Next.js exige `export default` en sus páginas.
PEP 8 admite `mixedCase` donde ya domina y dice que la consistencia dentro de un proyecto (y aún más dentro
de un módulo) importa más que la guía. Un arnés que impusiera una sola escuela marcaría en masa código
correcto. Por eso cada regla está en uno de tres niveles:
- **Contrato (`error`, bloquea)**: defectos objetivos en los que coinciden PEP 8, el manual de TypeScript y
  la guía de Google: presupuestos de tamaño y complejidad, capturas vacías, `eval`, `any`, `debugger`.
- **Aviso (`warning`)**: casi siempre un error, aunque a veces es deliberado: `== None`, `==` laxo (salvo
  `== null`, que las guías admiten para `null` y `undefined` a la vez), `var`, funciones públicas sin anotar.
- **Sugerencia (`suggestion`, nunca bloquea)**: cuestiones de estilo con varias escuelas válidas. No imponen
  una convención: piden la del propio código. `ARGUS-STYLE-001` deduce la convención de nombres de cada
  archivo (al menos 5 funciones y un 80 % en `snake_case` o `camelCase`) y señala las que se desvían, que
  es justo el error típico de un agente: escribir en su estilo por defecto y no en el del proyecto. Una sola
  palabra, `PascalCase` (clases, componentes de React) y nombres de framework (`setUp`) no cuentan.

Cada equipo ajusta los niveles en `.argus.toml`: `[rules]` apaga, suaviza o endurece cualquier regla por su
ID (un ID inexistente es un error de configuración), y `[style]` fija la convención de nombres del proyecto
(`snake_case`, `camelCase`, `auto` u `off`), que entonces se exige en todos los archivos, también en los
nuevos.

En `--format agent` las sugerencias llegan con `severity: "suggestion"` y se cuentan en
`summary.suggestions`; `warnings` cuenta solo los avisos. Validación:
- Stdlib de CPython (3544 archivos): `== None` en 27 archivos, casi todos paquetes de terceros. `lambda`
  asignada en 56. STYLE-001 en 73 (un 2 %), todos mezclas reales, como los alias `camelCase` de
  `threading` o de `bs4`.
- GO-Asset: ningún hallazgo nuevo; es TypeScript estricto y consistente.

## D16 — Sugerencias que traen la solución escrita: bucles acumuladores
Una sugerencia que solo dice "esto se podría escribir mejor" obliga al agente a releer el código y a
decidir, que es lo que Argus quiere ahorrarle. `ARGUS-STYLE-002` reconoce el bucle que solo llena una
colección recién creada y entrega la expresión equivalente ya escrita, con las líneas que sustituye:
`r = [x * 2 for x in xs]` (también conjuntos, diccionarios y la copia `list(xs)`) o
`const r = xs.filter((x) => x).map((x) => f(x));`. El agente la aplica en un turno.

Solo se sugiere cuando la reescritura conserva el comportamiento:
- La colección se crea vacía (`[]`, `{}`, `set()`, `list()`, `dict()`) justo antes del bucle, y el cuerpo
  es una única inserción (`append`, `add`, `d[k] = v`, `push` de un solo argumento), como mucho bajo un
  `if` sin `else`. No puede haber `continue` ni más sentencias, ni un `for ... else`.
- Nada de lo que se evalúa nombra la colección (`r.append(len(r))`) ni usa `await` o `yield`.
- Python: la variable del bucle no se lee después (sobrevive a un `for` pero no a una comprensión), ni la
  condición ni el valor usan `locals()`, `vars()` o `super()`, y el bucle no está en el cuerpo de una
  clase, donde una comprensión no ve los atributos.
- El resultado cabe en una línea: 88 caracteres en Python, 100 en JS/TS. Si no cabe, el bucle es más claro.

Si el bucle tenía comentarios, la instrucción pide conservarlos. En JS/TS, si no se sabe que el origen es un
array (`Object.entries(...)`, `Array.from(...)`), avisa de que `map` y `filter` necesitan uno. Validación:
- Stdlib de CPython: 128 sugerencias en 84 archivos; todas las revisadas son reescrituras correctas.
- GO-Asset: ninguna, y es correcto. Sus bucles con `[]` previo usan `continue`, varias sentencias o
  `await`, o leen la colección.

## D17 — CST plano en arena y parsers con recuperación de errores
El árbol (`src/cst/`) es una arena plana: los nodos en un `Vec`, los hijos de cada nodo en un tramo
contiguo de otro `Vec` y los tokens del lexer con su posición absoluta. Se recorre con cursores prestados
(`Node<'a>`), sin `Rc`/`RefCell` (regla 2). Del diseño red-green de la especificación se queda la parte
"green" inmutable; no se comparten subárboles porque aún no hay reparseo incremental, y los nodos no guardan
a su padre: quien necesita subir lleva la pila del recorrido.

- **Sin pérdida por construcción.** El parser solo ve los tokens significativos y emite eventos
  (`Start`/`Token`/`Finish`); el builder recoloca la trivia y cuelga de la raíz todo lo que el parser no
  consumió. El round-trip no depende de que la gramática sea correcta.
- **Siempre termina.** Cada lectura de token gasta un paso de un presupuesto de 64 por token; agotado, el
  parser ve el final del archivo. Las listas tienen guardas de progreso.
- **Recuperación.** Lo que no se reconoce queda en un nodo `Error` con su `ParseError`. Antes de parsear se
  emparejan `()`, `[]` y `{}`: un error dentro de un grupo salta hasta su cierre y no contamina lo de fuera.
- **Python** cubre la gramática de 3.14 (`match`, `type`, `except*`, `with` entre paréntesis, ...).
- **JS/TS** cubre ES2024, TypeScript 5 y JSX. Las palabras contextuales (`let`, `async`, `of`, `type`,
  `declare`, ...) se deciden por posición, y los `>` sueltos del lexer se recomponen en `>>`, `>=` o `>>>=`
  cuando no hay trivia entre ellos. Las flechas se reconocen por el token tras el paréntesis de cierre o, con
  tipos (`(a: T): R =>`, `<T>(a) =>`), con un intento especulativo que se deshace si no sigue `=>`. Lo mismo
  vale para `f<T>(x)` y `f<T>`, con la regla de TypeScript sobre lo que puede seguir a los argumentos de tipo.
  Los patrones de desestructuración se parsean como literales de objeto y de array, que los cubren.
- **No valida semántica.** Acepta algo de código inválido (`await` fuera de `async`, patrones imposibles):
  Argus audita código que ya compila, y esas comprobaciones son de la Fase 2.

Las reglas siguen leyendo el esqueleto (D13). Pasan al CST en la Fase 2, cuando la arena semántica
(ámbitos y símbolos) se construya sobre él. Validación (debug, `tests/cst_tests.rs`, todo con round-trip byte a byte):

| Corpus | Archivos | Tamaño | Con errores |
|---|---|---|---|
| Stdlib de CPython 3.14 | 3554 | 52 MB | 1: `olefile2.py`, que es Python 2 |
| GO-Asset sin `node_modules` | 689 | 21 MB | 0 |
| `node_modules` de GO-Asset | 26398 | 323 MB | 2: `syntax-error*.mjs` de pino y thread-stream, inválidos a propósito |

## D18 — Binder sobre el CST y reglas de código muerto e imports rotos (Fase 2)
El binder (`src/binder/`) recorre el CST y llena la arena semántica (`src/arena/semantic.rs`). Guarda
ámbitos, símbolos, referencias de lectura y escritura, e imports. Todo va con índices `u32`, y cada archivo
ocupa tramos contiguos de cada tabla.

- **Dos tiempos.** El recorrido solo anota declaraciones y usos. Al terminar se crean los símbolos y se
  resuelven los usos, así que el orden del texto no importa: el hoisting de `var` y `function` sale gratis,
  igual que el de un global de Python definido más abajo.
- **Python.** Aplica LEGB: toda escritura liga el nombre en su ámbito, salvo con `global` o `nonlocal`. Los
  ámbitos de clase no se ven desde lo que anidan, y los parámetros de tipo de PEP 695 tienen su propio ámbito.
  El morsa (`:=`) liga fuera de la comprensión. Los nombres de `__all__` cuentan como uso, y `del x` también,
  como en pyflakes. Los f-strings son un solo token, así que el binder busca los nombres en sus campos
  `{expr}`.
- **JS/TS.** `let`, `const` y `class` son de bloque; `var` y `function` se izan. La desestructuración, ES
  modules, `require()` e `import()` con ruta literal están cubiertos. En los tipos, todo identificador que no
  va tras un `.` cuenta como lectura: sobreaproxima, que es lo seguro para detectar código muerto.
- **Exportaciones.** En Python, lo que exporta un archivo son todos los nombres de módulo. En JS/TS, las
  declaraciones marcadas, las listas y `default`.
  - Python se vuelve opaco con `__getattr__` de módulo, `import *` o `globals()`.
  - JS/TS se vuelve opaco con `export *`, `export =`, CommonJS o un archivo sin exportaciones.
  - Opaco significa que no se puede afirmar que falte un nombre.

Resolución de imports (`src/modules/`):

- **Solo los relativos.** Los paquetes instalados y los alias de `paths` dependen del entorno y no se
  comprueban.
- **Python.** Sigue el orden de CPython: paquete con `__init__`, `.py`, `.pyi`, extensión nativa y, por
  último, paquete de espacio de nombres.
- **JS/TS.** Sigue a Node, TypeScript y los bundlers: el archivo tal cual, extensiones añadidas, `.js`→`.ts`,
  `index.*` y `package.json`. Lo que no es código (CSS, JSON, imágenes) solo tiene que existir.
- **Imports dentro de un `try`.** No se comprueban: suelen ser opcionales a propósito.
- **Lectura perezosa.** Las exportaciones de cada destino se leen bajo demanda, una vez por análisis. `diff`
  comprueba la base y la versión actual contra el disco actual.

Reglas, cada una con un diagnóstico por archivo y métrica = sitios:

- **`ARGUS-IMPORT-001` `unresolved-import` (error).** Ruta relativa que no lleva a ningún archivo.
- **`ARGUS-IMPORT-002` `missing-export` (error).** Nombre que el módulo no exporta. En un paquete de Python
  también vale un submódulo, y los atributos implícitos (`__doc__`, ...) siempre existen.
- **`ARGUS-DEAD-001` `unused-import` (aviso).** Import que nada lee.
  - Se descartan los `__init__.py`, los `import x as x`, los dunders, los imports en el cuerpo de una
    clase (son atributos) y los que llevan `# noqa`.
  - También los nombres que aparecen en cadenas o comentarios (anotaciones diferidas, JSDoc) y los que
    coinciden con un parámetro (fixtures de pytest).
  - Un import de módulo de Python que otro archivo del proyecto importa de este se reexporta, y no se marca.
    Ese índice inverso se construye la primera vez que hace falta.
- **`ARGUS-DEAD-002` `unused-variable` (aviso).** Declaración local que se escribe y nunca se lee.
  - En Python, las variables de función. En JS/TS, las variables, funciones, clases y tipos de función y
    bloque, más los de módulo si el archivo es un módulo (un script comparte su ámbito con la página).
  - Se descartan los desempaquetados, los destinos de `for` y `with`, los hermanos de `...resto`, los
    nombres con `_` inicial y lo exportado o ambiental.

Con errores de sintaxis, en los `.d.ts` o si el archivo usa `locals()`, `vars()`, `eval` o `exec`, las
reglas de código muerto no emiten nada.

Validación (debug, `ARGUS_SCAN_DIR=<carpeta> cargo test --test semantic_tests corpus -- --ignored --nocapture`):

| Corpus | Archivos | DEAD-001 | DEAD-002 | IMPORT-001/002 |
|---|---|---|---|---|
| Stdlib de CPython 3.14 con `site-packages` | 3544 | 127 | 116 | 0 / 1 |
| GO-Asset sin `node_modules` | 324 | 5 | 4 | 0 / 0 |

- En la stdlib, todas las muestras revisadas son reales, lo mismo que marcaría pyflakes. El IMPORT-002 es un
  fallo de verdad: `tqdm/_utils.py` importa de `.utils` tres funciones que ya no existen.
- En GO-Asset, los 9 avisos son correctos.

Los primeros falsos positivos de la stdlib llevaron a seis descartes:

- los imports en el cuerpo de una clase;
- `del x` como uso;
- los dunders;
- el paquete antes que un `.pyi` homónimo;
- el `# noqa`;
- el índice inverso de reexportaciones.

## D19 — Argus como puerta previa a la escritura
Revisar al final del turno (`argus diff`) llega tarde: el agente ya escribió la función de 120 líneas o la
copia de una que existía, y deshacerlo cuesta otro turno. La puerta actúa antes. Un hook `PreToolUse` de
Claude Code (`Write`, `Edit`, `MultiEdit`) le pasa a Argus el contenido completo propuesto, Argus lo compara
con el archivo del disco y, si la edición introduce o empeora un problema de nivel contrato, la escritura se
deniega y el agente recibe la corrección escrita (`agent_action.instruction`).

- **Contrato** (`src/gate/`): `check(root, config, &Proposal { path, content }) -> Verdict { report, blocked,
  preexisting }`. `apply_edit`/`apply_edits` reproducen la semántica del `Edit` de Claude Code (el texto a
  sustituir debe aparecer y, sin `replace_all`, una sola vez) para que el hook reconstruya el contenido.
- **CLI**: `argus check <ruta> [--root DIR] [--format human|agent]` lee la propuesta por stdin. Sale con 0 si
  se permite, 1 si se deniega y 2 si falla la herramienta. En `--format agent` el resumen añade el campo
  opcional `summary.gate { path, blocked, preexisting_issues }`.
- **Qué bloquea**: solo los diagnósticos de nivel contrato (`error`) nuevos o empeorados. Ambas versiones se
  analizan con la misma ruta, configuración e índices, y se emparejan como en `argus diff` (D14,
  `scan/baseline.rs`). Las líneas tocadas salen de un Myers propio (`gate/lines.rs`).
- **Qué no bloquea**: lo que ya existía y no empeora (se cuenta en `preexisting_issues`), los avisos y las
  sugerencias, los lenguajes no soportados o desactivados, los archivos excluidos u ocultos, los generados y
  todo si `[gate] enabled = false`.
- **Fail-open por defecto** (`[gate] fail_open = true`): si Argus falla (código 2), el hook deja pasar la
  edición. Una herramienta de calidad no debe impedir trabajar por un fallo propio.
- **Clones adelantados de la Fase 4** (D2, solo el hash exacto). `ARGUS-DUP-001` (`duplicate-function`,
  contrato) usa una huella FNV-1a de los tokens de cada función. En la huella se quitan las trivias, los
  literales se reducen a su clase y los nombres que liga la propia función se renombran. Los atributos y
  los nombres libres se conservan: dos cuerpos que llaman a funciones distintas no son clones.
  - Umbral: 40 tokens y 5 líneas.
  - En la puerta, la propuesta se compara con el índice del proyecto sin contar la versión indexada del
    propio archivo. Así, una función nueva que copia otra, de otro archivo o del mismo, sale como nueva.
  - La instrucción dice qué borrar y qué reutilizar.
  - La similitud aproximada sigue pendiente (D2).
- **Contexto al empezar la sesión**: `argus contexto <ruta>` da un mapa compacto, acotado por
  `--max-lines`. Incluye presupuestos, funciones con sus excesos y auxiliares exportadas para reutilizar.
  Usa los mismos umbrales que `scan`.

Repetición sobre la historia real (`node scripts/replay_gate.mjs target/debug/argus.exe <repo> --commits 10`).
Cada archivo de cada commit se evalúa contra el árbol del padre. En GO-Asset salieron 160 ediciones: 68
permitidas, 92 bloqueadas, ningún fallo y ninguna incoherencia. La latencia en debug fue de p50 776 ms y
p95 849 ms.

Por regla:

| Regla | Ediciones |
|---|---|
| IMPORT-001 | 44 |
| BLOAT-004 | 40 |
| BLOAT-002 | 27 |
| BLOAT-001 | 20 |
| IMPORT-002 | 19 |
| DUP-001 | 5 |
| BLOAT-003 | 1 |

Hay dos límites conocidos, los dos de ediciones que abarcan varios archivos:

- **Imports**: todos los IMPORT-001/002 apuntan a archivos que el mismo commit añade o modifica. Repetir
  archivo a archivo contra el padre los hace aparecer, y un agente que escriba el importador antes que el
  módulo también se encontraría la denegación. Eso impone un orden (primero lo importado), no un falso
  positivo del analizador.
- **Movimientos**: de los 5 DUP-001, 3 son copias reales (`nivelDelMes`, `SobrePequeno` y una variante de
  `pedirCodigo` que solo cambia literales). Los otros 2 son funciones que el commit movía a un archivo
  nuevo mientras la original seguía en el disco.

El hook debe resolver los dos casos, por ejemplo evaluando esas reglas al cerrar el turno (`Stop`) en lugar
de en cada escritura.

### Endurecimiento de la puerta (ronda 1 de revisión)
Una revisión adversarial (seguridad, QA, falsos positivos de DUP, rendimiento) cambió estos criterios:

- **Reconstrucción de `Edit`**: si el archivo usa CRLF, el texto actual, el buscado y el nuevo se pasan a LF,
  se sustituye y se restaura CRLF, como hace Claude Code. Si no aparece literal, se reintenta tratando las
  comillas tipográficas (‘’“”) como rectas. Una edición que no se puede reconstruir ya no pasa en silencio:
  sale como fallo de la herramienta (`fail_open`) con un aviso.
- **Emparejamiento con la base** (`scan/baseline.rs`): un diagnóstico propuesto solo casa con uno previo de la
  misma clave si su métrica no crece y sus elementos (`Diagnostic::items`, nombres citados, campo interno que
  no sale en el JSON) son un subconjunto de los previos. Así, cambiar qué función está duplicada o qué import
  está roto cuenta como nuevo aunque la cuenta no cambie. Un renombrado (mismo mensaje salvo los nombres entre
  comillas invertidas y misma métrica) no bloquea, salvo en las reglas por archivo. Cuando un problema previo
  empeora, el mensaje dice «Ya existía con N y esta edición lo empeora a M» y la instrucción pide no pasar de N.
- **Errores de sintaxis**: además de los del lexer, el primer error de recuperación del parser se emite como
  `ARGUS-SYNTAX-001` («Error de sintaxis: …»), en una línea dentro del archivo.
- **Profundidad**: el parser corta el anidamiento a 400 niveles con un nodo `Error` que consume el grupo, y el
  binario trabaja en un hilo con pila de 256 MiB. 5000 niveles de paréntesis, genéricos o JSX ya no tumban
  el proceso (antes un desbordamiento de pila salía con código distinto de 2 y saltaba el fail-open).
- **`.argus.toml`**: una edición que afloja la configuración (desactivar la puerta o activar `fail_open`,
  subir presupuestos, quitar lenguajes, añadir exclusiones, bajar el nivel de una regla, apagar tipado o
  seguridad) o la deja inválida se deniega en `PreToolUse`. El `Stop` usa la configuración del árbol de
  trabajo solo si no afloja la de `HEAD`; si la afloja o no se puede leer, usa la de `HEAD` (o la de serie) y
  lo avisa.
- **Generados**: `looks_generated` exige al menos 4 KiB y que la mitad de las líneas no vacías pasen de 300
  bytes o que queden 3 líneas cortas o menos: un archivo normal con una línea larga ya no se salta la puerta.
  Las propuestas de más de 2 MiB se tratan como generadas. DUP no indexa `.pyi` ni archivos con marca de
  generado (`@generated`, `do not edit`, `generated by`..., sin distinguir mayúsculas) en los primeros 600 bytes. Riesgo asumido: un
  agente podría añadir esa marca para esquivar DUP; solo afecta a DUP y queda a la vista en el diff.
- **Clones**: una función que lee nombres definidos en el nivel superior de su módulo (`bound`) solo es clon de
  otra del mismo archivo: dos módulos con su propia tabla `_codecs` no se duplican. Dos funciones anónimas nunca
  se emparejan entre sí. Como original se elige, por este orden, el código propio frente al vendorizado
  (`vendor/`, `third_party/`...), la función con nombre, la exportada y la ruta y línea menores. Si el original
  es anónimo, la instrucción pide extraerlo a una función con nombre; si está en otra app o servicio de un
  monorepo, moverlo a un paquete compartido. Las unidades por archivo tienen un presupuesto proporcional a sus
  tokens (antes, las funciones anidadas hacían el índice cuadrático). La caché pasa a `argus-clones 2`, ignora
  un `ARGUS_CACHE_DIR` relativo y borra las de raíces sin usar en 30 días.
- **Exclusiones de serie**: `site-packages` y las carpetas con `pyvenv.cfg`. Una subcarpeta ilegible se salta
  en lugar de abortar el análisis, y las extensiones se comparan sin distinguir mayúsculas.
- **Fuera de git**: la raíz es la carpeta con un marcador de proyecto (`pyproject.toml`, `package.json`...) y,
  sin ninguno, la del archivo, con un máximo de 2000 archivos indexados. La sesión no recibe mapa sin git ni
  marcador. En un repositorio sin commits, `argus diff`/`Stop` comparan contra el árbol vacío.
- **Hooks**: un error de argumentos en una invocación de hook sale con 0 (no bloquea por un fallo propio), un
  evento mal formado se deniega solo si el proyecto tiene `fail_open = false`, y la escritura a una salida
  cerrada ya no hace fallar el proceso.

Quedan fuera de esta ronda, porque cambian el diseño:

- la base entre archivos para los movimientos (que una función movida no cuente como copia mientras la
  original sigue en el disco) y el orden de las ediciones de un movimiento;
- encadenar una reducción contra `HEAD`;
- rehacer la instrucción de DUP por archivo con solo los elementos nuevos;
- una huella solo del cuerpo para flechas y métodos;
- un hash de contenido en la caché;
- cualificar los métodos con su clase en los mensajes;
- la causa del coste superlineal en propuestas enormes, que de momento queda acotado por el límite de 2 MiB.

### Endurecimiento de la puerta (ronda 2 de revisión)
La segunda ronda (revisores, QA y validadores sobre repositorios reales) cambió estos criterios:

- **Previos sin pareja** (`scan/baseline.rs`): un diagnóstico fuera de las líneas tocadas ya no es previo
  por no haberse tocado. Solo lo es si tiene pareja en la base con su clave y sus elementos. Sin pareja es
  nuevo: un cambio lejano puede crearlo. Pasa al descomentar una función larga, al dejar un grupo sin
  cerrar (el `SYNTAX-001` cae donde el parser nota el cierre que falta) o al convertir una función de arriba
  en copia de otra de abajo del mismo archivo. Vale igual para la puerta, `argus diff` y el `Stop`.
- **Renombrar y mejorar**: un problema renombrado casa con el previo si su métrica no crece. Renombrar y
  acortar una función larga, o quitarle un parámetro, ya no se deniega.
- **Clones ligados a su módulo**: la restricción de `bound` solo se aplica a dos funciones con el mismo
  nombre en archivos distintos, la implementación de un mismo protocolo en cada módulo (`getregentry`
  con el `Codec` de cada `encodings/*.py`). Una copia que trae sus propias constantes o auxiliares cambia
  de nombre y vuelve a ser `DUP-001`. En la stdlib no cambia ningún diagnóstico.
- **Huella de Python**: se quitan el docstring inicial y las anotaciones de la cabecera (parámetros y
  `->`). Documentar o anotar una copia ya no la esconde. Las variantes Tipo-3 (un valor por defecto, una
  envoltura) siguen fuera (D2), igual que las anotaciones de TS.
- **Tests de pytest**: dos `test*` de un `.py` que solo cambian literales son casos de la misma prueba y no
  se emparejan, porque sus parámetros serían fixtures. Una copia exacta de un test sí es `DUP-001`.
- **Marcas de generado**: «generated by/from» ya no cuenta. Cuentan `@generated`, «auto-generated»,
  «automatically generated», «code/file generated by» y «this file was/is generated». «do not edit» y
  «do not modify» solo cuentan al final de su línea o seguidos de «this file», «manually», «by hand»...:
  «Do not edit without updating the tests» es un comentario corriente.
- **`looks_generated`**: mide las líneas sin sangría y sin contar las que solo son comentario. Un bloque
  `/* … */` solo cuenta como comentario si se cierra en la misma línea, para no saltarse la licencia de un
  bundle. Rellenar con comentarios largos o anidar 2000 niveles ya no hace pasar un archivo por generado.
- **Propuestas de más de 2 MiB**: si no parecen generadas, se cuentan sus líneas y se emite `BLOAT-001`
  sin el análisis completo.
- **Movimientos entre archivos**: los `BLOAT-002/003/004` de una función cuya huella estaba en `HEAD` en
  un archivo modificado, renombrado o borrado se cuentan como previos (`gate/moves.rs`). La pista del hook
  dice el orden: primero se borra del original y después se escribe en el destino. Mientras la original
  siga en el disco, la copia es `DUP-001`.
- **Importadores en `argus diff` y el `Stop`** (`scan/dependents.rs`): se reanalizan los archivos sin
  cambios que nombran un módulo modificado, renombrado o borrado. Se listan sus `IMPORT-001/002` que el
  cambio explica: un import de un módulo que ya no existe, o un nombre que la versión base del módulo sí
  exportaba. Un renombrado sin cambios de contenido ya cuenta como cambio.
- **Fuera de git**: el recorrido va en anchura y se detiene al reunir 2000 archivos, 8 KiB de código por
  archivo pedido (16 MiB) o 20 entradas visitadas por archivo pedido. No entran archivos de más de 2 MiB.
  Una carpeta personal como raíz pasa de 70 s a unos 6 s en debug.
- **Windows y git en `PreToolUse`**:
  - `.argus.toml` se reconoce sin distinguir mayúsculas en Windows y macOS.
  - A los componentes nuevos de una ruta se les quitan los puntos y espacios finales, como hace Win32:
    `nuevo.py.` se analiza como `nuevo.py`.
  - Se deniega escribir un `.git` o cualquier cosa dentro de uno.
  - Solo es raíz un `.git` válido: una carpeta con `HEAD`, o un archivo `gitdir:` que apunta a una.
  - Un `.git` creado desde la terminal sigue fuera del alcance del hook.
- **`using`/`await using`** (TS 5.2, ES2026) se parsean como declaraciones, también en la cabecera de un
  `for`.

### Endurecimiento de la puerta (ronda 3 de revisión)
La tercera ronda cambió estos criterios:

- **Identidad de un `DUP-001`**: sus elementos son las huellas de los cuerpos repetidos, no «ruta#nombre
  del original». Renombrar la original de un duplicado previo, o cambiar el orden de las dos copias, deja
  el mismo problema y no bloquea. Copiar otro cuerpo, o añadir una tercera copia, sigue siendo nuevo.
- **`argus diff` entre archivos que cambian a la vez**: entre dos archivos cambiados, el original es el de
  mejor rango, como en `argus scan`, y no cada uno el del otro. Con dos archivos nuevos que traen la misma
  función sale un solo `DUP-001`, el mismo que da `scan`.
- **Firmas en varias líneas**: `BLOAT-003` cubre de la cabecera al cierre de los parámetros. Añadir un
  parámetro en su propia línea (Black, Prettier) toca el diagnóstico y empeorarlo bloquea. Además, un
  diagnóstico no tocado de una regla que no es por archivo solo es previo si su métrica no creció.
- **Movimientos** (`scan/moves.rs`, para la puerta, `argus diff` y el `Stop`): solo es previo el exceso de
  una función que estaba en la base en otro archivo, ya no está en ese archivo en el disco y no ocupa más
  líneas que allí. Crecer una función larga del propio archivo tras cualquier otra edición ya no se
  excusa. Copiarla sin borrar la original tampoco. Mover una función larga a un módulo nuevo, como pide
  `BLOAT-001`, ya pasa el `Stop`. Fuera de git no hay base: el hook lo dice al denegar.
- **Clones que se traen su contexto**: dos funciones con el mismo nombre y el mismo cuerpo en archivos
  distintos que usan definiciones de su módulo solo quedan fuera si lo que usan es distinto. Se compara la
  huella de las sentencias de nivel superior que alcanzan (`clones/context.rs`). Copiar la función con
  sus auxiliares, clases o constantes tal cual es `DUP-001`. Los `encodings/cp*.py` siguen fuera porque
  sus tablas difieren. En la stdlib no cambia ningún `DUP-001`.
- **Tipo-2 en Python**: un local anotado (`salida: list[str] = []`) y las capturas de un `case` se
  α-renombran. Las anotaciones del cuerpo siguen en la huella: declarar otro tipo es otro código.
- **Tipo-2 en JS/TS**: de la cabecera se quitan los genéricos y las anotaciones de los parámetros y del
  retorno. Una copia tipada, con otra grafía del tipo o sin tipar coincide con la original. La forma
  tampoco cuenta: `function f(...) {`, un método `f(...) {` y una flecha `(...) => {` quedan en
  `(params) { cuerpo }`. En GO-Asset no cambia ningún `DUP-001`.
- **Renombrar y acortar**: solo casa con el previo un diagnóstico que la edición no reescribe en más de la
  mitad de sus líneas. Una función larga nueva ya no ocupa el hueco de otra que se acortó.
- **`TYPE-002`**: cada `any` se identifica por el nombre que lo precede (`x` en `x: any`). Quitarlo de una
  función y ponerlo en otra es nuevo, como ya pasaba con `DUP-001` e `IMPORT`.
- **Métodos duplicados**: si el original es un método, la instrucción pide extraer el cuerpo común a una
  función del módulo, una clase base o un mixin. Si solo la copia es un método, pide llamar a la función
  original desde él. Un método no se importa.
- **Flujos NTFS**: en Windows, `archivo::$DATA` se trata como `archivo` (es lo que se escribe) antes de
  decidir el lenguaje y de aplicar los guardianes de `.argus.toml` y `.git`. Cualquier otro flujo
  (`a.py:oculto`, `carpeta::$INDEX_ALLOCATION`) se deniega en `PreToolUse`. `argus check` lo rechaza como
  error de la herramienta.
- **JSX**: un elemento como valor de atributo (`<a b=<span /> />`) se lexea como elemento.

### Endurecimiento de la puerta (ronda 4 de revisión)
La cuarta ronda cambió estos criterios:

- **Original entre archivos que cambian a la vez**: en `argus diff` y el `Stop`, el índice sabe qué huellas
  tenía cada archivo cambiado en la base (`CloneIndex::mark_changed`). El original de una copia es la
  unidad que ya estaba en la base. Si estaban las dos o ninguna, gana la de mejor rango, como antes. Copiar
  una función a un archivo nuevo es `DUP-001` aunque el archivo de la original tenga otros cambios sin
  commit. Antes, la copia quedaba como original y el diagnóstico caía, como previo, sobre la función vieja.
- **Renombrados en el emparejamiento con la base** (`scan/baseline/`):
  - Un problema sin pareja solo hereda el de otra función si esa función ya no existe en la versión nueva.
    Acortar una función larga y alargar otra en el mismo `MultiEdit` es un `BLOAT-002` nuevo.
  - Lo reescrito se mide sobre la función que contiene el diagnóstico, no sobre sus líneas. Renombrar una
    función de firma en una línea con `BLOAT-003` previo ya no se deniega.
- **`SEC-001` y `SEC-002`** se identifican por la función que los contiene (`<módulo>` fuera de toda
  función). Pasar un `eval` o una captura vacía a otra función en la misma edición es nuevo. Renombrar la
  función que lo contiene sigue siendo previo.
- **Forma de una unidad** (`Unit::shape`): es la huella Tipo-2 con las funciones y constantes del módulo
  α-renombradas (las clases no), más la definición normalizada de cada una en su orden. Se indexa aparte
  de la huella y solo casa entre unidades que usan su módulo con el mismo contexto. El contexto
  (`clones/context.rs`) compara cada sentencia normalizada: sin docstring ni anotaciones de cabecera, con
  locales y auxiliares α-renombrados y con el texto de sus literales. Por eso no esconden una copia
  retocar, documentar, anotar o renombrar la auxiliar o la constante que se trae, ni renombrar a la vez
  función y auxiliar. Cambiarle un literal a la auxiliar sí la hace otro protocolo, como antes. Los
  elementos de un `DUP-001` pasan a ser formas, así que renombrar la auxiliar de unos duplicados previos
  no bloquea. `exact` pasa a ser la huella de los literales. La caché pasa a `argus-clones 3`.
- **Normalizaciones Tipo-2**:
  - En JS/TS, `(x) =>` y `x =>` son la misma flecha.
  - En Python, un método que no usa su `self` o `cls` pierde ese parámetro en la huella: una función del
    módulo copiada como método es `DUP-001`, con la instrucción de llamar a la original.
  - `round(v, ndigits=2)` frente a `round(v, 2)` sigue fuera: es Tipo-3 (D2).
- **`async function`** en JS/TS ya no se toma por un método. El lexer emite `async` como identificador.
- **Marcas de generado**: cuentan por línea de la cabecera, sin marcas de comentario ni comillas. Valen
  `@generated` en cualquier sitio, una línea que empieza por «auto-generated», «generated by/from»,
  «code generated»... o por «this file …» con «generated», «do not edit/modify» solo o seguido de «this
  file», «by hand»..., y un aviso de no editar en una línea que dice «generated». La misma frase a mitad
  de una docstring o un comentario es prosa y no apaga `DUP-001`.
- **`looks_generated`**: una línea larga que solo es una cadena, sola o asignada a un nombre o una clave
  (`PROMPT = "..."`), no cuenta como larga. Las líneas de un bundle que empiezan por el `` ` `` que cierra
  una plantilla sí cuentan. (La ronda 5 rehízo el criterio: ver abajo.)
- **Qué revisa la puerta**: aplica las exclusiones del proyecto y salta las dependencias y cachés
  (`node_modules`, `venv`, `.venv`, `site-packages`, `__pycache__`, `.tox`, `.cache`...) y `dist/`,
  `build/` y `target/` en la raíz. Revisa las carpetas ocultas (`.github/scripts`) y las de código con
  nombre de salida (`src/build`). `argus scan` y `argus diff` mantienen sus exclusiones.
- **Fuera de git**: la raíz es el ancestro más lejano con marcador sin llegar a la carpeta personal. Un
  marcador escrito en una subcarpeta ya no la mueve. Se protege cualquier `.argus.toml`, no solo el de
  la raíz.
- **Pista de movimiento**: solo se añade si algún `DUP-001` cita un original de otro archivo.

En la stdlib, `DUP-001` sigue en 43 archivos. Solo cambia `idlelib/configdialog.py`, que suma
`save_new_key_set` como copia de `save_new` salvo literales: el método no usa `self`. En GO-Asset no
cambia ningún diagnóstico (3 `DUP-001`).

### Endurecimiento de la puerta (ronda 5 de revisión)
La quinta ronda cambió estos criterios:

- **`Stop` frente al commit con el que empezó el turno** (`hooks/turn.rs`, `hooks/stop.rs`): la puerta
  anota, por sesión y carpeta, cada repositorio que ve con su `HEAD` de ese momento (fuera del proyecto,
  en la caché o en la carpeta temporal). El `Stop` hace `argus diff` de cada uno contra ese commit, así
  que un `IMPORT-001/002` aplazado al `Stop` no se escapa porque el agente haga commit en el turno. Si el
  commit anotado ya no existe, contra `HEAD`. También revisa el repositorio de `cwd` contra `HEAD` y los
  editados fuera de la carpeta de la sesión. La configuración de referencia es la de ese commit. Sin
  `session_id` se comporta como antes.
- **Fuera de git**, la raíz es el ancestro más cercano con `.argus.toml`; si no hay, el más lejano con
  marcador, como en la ronda 4.
- **`looks_generated`** (`scan/generated.rs`, sustituye el umbral de D12) solo cuenta líneas de código:
  no las que caen enteras en un comentario de bloque, una plantilla de varias líneas o una cadena triple.
  Una línea larga que solo enumera datos (cadenas, números, literales, una fila de una tabla) no cuenta
  como larga. Es generado si la mitad de sus líneas de código son largas, si fuera de ellas quedan como
  mucho 3, o si hay al menos 3 largas con el 95 % de los bytes de código (un bundle con GLSL en
  plantillas o una licencia a mitad de archivo).
- **Identidad de métodos**: `BLOAT-002/003/004`, `SEC-001` y `SEC-002` citan `Clase.método` (la clase
  más interna). Un método no hereda el problema de su homónimo de otra clase.
- **Renombrar la función de un `SEC-001/002`** con su parámetro es previo aunque la función se reescriba:
  la regla ya se identifica por la función que lo contiene.
- **Funciones anónimas** (`scan/baseline/anonymous.rs`): se emparejan con su versión previa por la línea
  alineada con un diff de líneas (`gate::lines::align`), no por orden. Alargar una flecha anónima es
  empeorarla aunque otra se acorte.
- **`DUP-001`**: sus elementos son la huella del cuerpo sin las definiciones de las auxiliares
  (`Unit::body`); retocar una auxiliar no vuelve nuevo un duplicado previo. La caché pasa a
  `argus-clones 4`. En la huella no se renombran los nombres de argumento con nombre (`f(x=1)`) ni las
  claves de objeto (`{a: 1}`, y `{a}` cuenta como `{a: a}`), y los campos de una f-string entran en ella.
- **Movimientos** (`scan/moves.rs`): además de `BLOAT-002/003/004`, conservan `SEC-001/002`, `TYPE-002` e
  `IDIOM-004`. La función movida se reconoce por su texto o por su nombre, y puede ocupar menos líneas que
  en la base. Una función solo se ha ido del origen si no queda allí su texto ni una función con su
  nombre y al menos la mitad de sus líneas: retocar el original no hace que la copia cuente como movida.
  Limitación conocida: una función movida a dos destinos cuenta como movida en ambos.
- **Renombrados fuera del índice** (`scan/renames.rs`): un archivo nuevo sin seguimiento se empareja
  con el borrado más parecido del mismo lenguaje (al menos la mitad de las líneas en común), en
  `argus diff` y en la puerta. Sus problemas previos siguen siendo previos.
- **`SYNTAX-001`** del parser lleva como métrica cuántas líneas tienen un error: romper otra zona de un
  archivo que ya tenía uno es nuevo.
- **Rutas con espacios**: se quita el tabulador que git añade tras ellas en las cabeceras del diff.
- **`from . import mod`**: renombrar o borrar el submódulo rompe al importador (`IMPORT-001`).

En la stdlib, `DUP-001` pasa de 43 a 42 archivos y ningún archivo cuenta como generado. Cae
`asyncio/locks.py` (el `__repr__` de `Semaphore` cita `self._value` en una f-string y el de `Condition` no), y en
`tkinter/__init__.py` deja de contar `PhotoImage.subsample` como copia de `zoom` (cambia el argumento con
nombre). En GO-Asset, `DUP-001` pasa de 3 a 2: cae `entrarConCodigo` en `apps/movil/src/datos/fuente.ts`,
que manda otras claves que `entrarConContrasena`. Los bundles `maplibre-gl-*.js` y `lottie_light-*.js` de
`assets/` pasan a generados (1843 diagnósticos menos). El resto de diagnósticos no cambia.

### Principio de la ronda 6: identidad generosa, excusa estricta
La sexta ronda sustituye los parches de las anteriores (la excusa «cae dentro de lo movido», la lista
`MOVABLE`, `baseline/edited.rs` y `baseline/anonymous.rs`) por una regla única para la puerta,
`argus diff` y el `Stop` (`scan/baseline/`, `scan/moves.rs`, `scan/history.rs`):

- **Identidad generosa** (`baseline/identity.rs`): cada función nueva corresponde, una a una, a la de la
  base con el mismo nombre cualificado; si no, a la que quedó entera sin tocar en su sitio, a la del mismo
  texto normalizado (sin nombre ni sangría: movida dentro del archivo, sangrada, renombrada, anónima), a la
  del mismo nombre sin la clase (de método a función o al revés), a la que conserva la mayoría de sus
  líneas o a la que ocupaba su sitio (reescrita en el lugar de otra). Si no hay ninguna en su archivo, a la
  función de la revisión que se fue de otro archivo con su texto o su nombre (`moves::Origins`). Un
  renombrado `.js`→`.ts` (o `.jsx`→`.tsx`) es el mismo archivo (`renames::family`).
- **Excusa estricta** (`baseline/pool.rs`): un diagnóstico es previo solo si la entidad que le corresponde
  (la función más interna que lo contiene, el nivel del módulo o, en las reglas por archivo, el archivo)
  tenía en la base un diagnóstico de la misma regla con una métrica igual o mayor (y, por archivo, con sus
  elementos). Sin entidad correspondiente, es nuevo. Así un error de identidad solo puede excusar lo que
  la base ya tenía: borrar una función limpia no deja entrar un `eval` en su homónima de otro archivo, ni
  borrar una con `eval` deja entrar otro en una función nueva. `TYPE-002` se cuenta sitio a sitio en la
  función de cada uno y `SYNTAX-001` en la función que contiene el error.
- **`DUP-001`** es previo si la base ya tenía un par de clones entre las funciones que corresponden a la
  copia y al original, aunque su huella cambiara (un renombrado global de las dos copias), mirado en la
  base del archivo o en la revisión (`Elsewhere::had_pair`). Una función nunca es par de sí misma.
- **Turno** (`hooks/turn.rs`, `hooks/stop.rs`): el estado se indexa solo por `session_id`, en la carpeta
  temporal. El `Stop` revisa solo los archivos que la puerta vio editar en el turno (y sus importadores,
  para `IMPORT-001/002`) contra el commit con el que empezó el turno, o contra el árbol vacío si el
  repositorio no tenía commits, y con el alcance de la puerta (`walk::excluded_for_gate`): entran
  `.github/` y los `build/` anidados. Los commits del usuario, los merges y los pulls de archivos que el
  agente no editó no son suyos. Sin `session_id`, revisa los cambios sin commit del repositorio de `cwd`.
- **Turno interrumpido**: el estado de un turno que no llegó a su `Stop` no se reutiliza. Se borra al
  llegar un prompt nuevo (`argus hook claude prompt`, evento `UserPromptSubmit`), además de en el `Stop`
  que deja terminar y al empezar o reanudar la sesión (no en una compactación). Se eligió
  `UserPromptSubmit` porque es el único evento que marca el inicio de un turno; fecharlo por tiempo
  fallaría con turnos largos. Lo que el agente commiteó en un turno interrumpido queda sin revisar por el
  `Stop` (la puerta sí lo vio al escribirlo).
- **Generados**, conservador: solo excluye el código minificado, medido en líneas de código sin cadenas ni
  comentarios. Una línea larga cuenta si su código pasa de 300 bytes, no es una lista de datos y apenas
  tiene espacios prescindibles (junto a un signo, como `, ` o ` = `: menos del 2 %). Un icono en base64
  pasado a una llamada, un SVG en JSX, un comentario final largo, un objeto i18n o un mapa escrito a mano
  ya no hacen pasar por generado un archivo. Las marcas de cabecera siguen sacando el archivo solo del
  índice de clones.
- **Huella de f-strings**: los tokens de los campos (operadores, palabras clave, llamadas, subíndices,
  conversiones) entran en la huella como fuera de ella, y el texto exacto es el f-string sin las
  expresiones: `{count}` y `{not count}` no son clones, y renombrar un local no da «salvo literales».
- **`SEC-002`** cubre `window`/`globalThis`/`self`/`global.eval(...)`, `(0, eval)(...)`, `Function(...)` sin
  `new`, `builtins.eval`/`__builtins__.exec` y guardar `eval` en otro nombre (`g = eval`). El método `eval`
  de otro objeto (`model.eval()`) sigue sin serlo.
- **Clases**: no hace falta tratar aparte una clave `class:` de un objeto JS: aunque cambie el nombre
  cualificado de la función siguiente, la identidad la encuentra por su nombre simple o su texto.

En la stdlib nada cambia (719 archivos, 42 con `DUP-001`, 2403 diagnósticos). En GO-Asset pasan a
analizarse dos archivos que contaban como generados sin serlo por su código: `apps/movil/src/components/solar.tsx`
(iconos en JSX, cuyos bytes son atributos) y el chunk de Vite `correo-*.js` (una animación en un
`JSON.parse('...')`); ninguno da diagnósticos. Aparece un `SEC-002` real,
`Function('return ' + geoTxt[1])()` en `prototipos/catastro/descargar-catastro.mjs`. Quedan 327 analizados, 7
generados y 2 `DUP-001`.

### Formato tras cada edición (`hook claude format`)

La puerta revisa la estructura, no el estilo (D15). El estilo es del formateador que el proyecto ya
declara (Prettier, Ruff o Black). `argus hook claude format` lo pasa en `PostToolUse` por el archivo
recién escrito, con la raíz como carpeta de trabajo y el mismo alcance que la puerta. Sin formateador
declarado no hace nada, y un fallo solo se avisa por stderr.

No hay regla de largo de línea: la decide el formateador del proyecto. Para el agente importa menos
por legibilidad que por coste: una línea de 400 caracteres obliga a reenviar entera cada
`old_string` que la toca. Al adoptar un formateador en un proyecto existente se formatea todo en un
commit aparte, para que el primer diff de cada archivo no mezcle el reformateo con el cambio.

### Evaluación como producto: alcance, configuración y medidas que no castigan valores

Cinco evaluaciones (calibración contra GO-SUPPLY, GO-Asset y la stdlib, mensajes, instalación,
rendimiento y una sesión real escribiendo módulos nuevos) buscaron lo que frena adoptar Argus en un
proyecto existente sin refactorizarlo. Esta tanda corrige lo que daba veredictos falsos o
contradictorios:

- **Alcance del recorrido.** Lo que git ignora no se recorre (`git ls-files --others --ignored
  --exclude-standard --directory`, sin crates nuevas), salvo que lo ignorado sea la propia carpeta
  pedida. Tampoco se entra en subcarpetas con su propio `.git`: un worktree de otra rama en
  `.claude/worktrees` daba un DUP-001 que mandaba importar de esa rama.
- **JSX genérico.** `<Lista<Fila> />` como hijo de otro elemento daba SYNTAX-001. Tras el nombre de la
  etiqueta, un `<` abre sus argumentos de tipo hasta su `>`.
- **La misma configuración en `pre` y en el `Stop`.** El turno guarda la huella del `.argus.toml` al
  empezar. Si no cambió, el `Stop` usa la del árbol de trabajo aunque no tenga commit, que es la que
  usó la puerta; si cambió en el turno y afloja, usa la del commit y lo dice en el motivo.
- **Configuración.** `argus scan` y `diff` buscan el `.argus.toml` más cercano hasta la raíz del
  repositorio. Un lenguaje desconocido en `languages` es un error (dejaba la puerta muda), `[rules]`
  acepta el nombre corto de la regla y sugiere el ID más parecido, y lo que se acepta sin efecto
  (`[clones]`, `entrypoints`) se avisa por stderr.
- **Complejidad (amplía D15).** Un `??` o `||` (en Python, `or`) seguido de un literal que cierra la
  expresión es un valor por defecto, como `?.` o un parámetro con valor por defecto, y no suma: `r.a ??
  ''`. El mensaje de BLOAT-004 desglosa lo que contó (`1 + 12 ternarios`) y las líneas con más ramas, y
  en un componente React pide subcomponentes en lugar de retornos tempranos.
- **Parámetros.** BLOAT-003 no se emite para una función anónima pasada directamente como argumento de
  una llamada (`s.replace(re, (m, a, b, …) => …)`): sus parámetros los fija la API. El `this:` de
  TypeScript no cuenta, igual que `self` en Python.

Efecto en los corpus, sin ningún diagnóstico nuevo: GO-SUPPLY pasa de 423 a 401 bloqueantes, GO-Asset
de 222 a 209 y la stdlib solo cambia en BLOAT-004 (522 a 519). Quedan para otra tanda, porque cambian
la magnitud de una regla o necesitan diseño: contar líneas de código en lugar de físicas en
BLOAT-001/002, `[[overrides]]` por ruta, la base máxima entre el disco y el inicio del turno, y las
instrucciones de DUP-001 según dónde está el original.

### Segunda tanda: medir código, ajustes por ruta e instrucciones que se pueden seguir

- **Líneas de código en BLOAT-001/002.** Las líneas físicas castigaban documentar: una función con un
  buen docstring o comentarios de invariantes pasaba el presupuesto antes que otra sin ellos. Ahora
  cuentan solo las líneas con algún token que no sea trivia, y no cuentan las de un docstring (en
  Python, una sentencia que es solo una cadena) ni, en el archivo, las de imports y reexportaciones
  (`import … from`, `export … from`). La función sigue sin contar sus funciones anidadas.
- **Presupuestos recalibrados.** Con la medida nueva, 400/65 dejaba pasar más que antes. Se eligieron
  320 para el archivo y 60 para la función porque marcan en JS/TS casi lo mismo que la medida anterior:
  GO-SUPPLY pasa de 85 a 87 funciones y de 41 a 45 archivos, y GO-Asset de 47 a 47 y de 17 a 19. Lo
  que aparece de nuevo está justo en el límite (321-355 líneas, 61-63). En la stdlib, que documenta
  mucho, las funciones marcadas bajan de 338 a 172 y los archivos de 212 a 179: eran docstrings. Coincide
  con la regla de 60 líneas de este repositorio.
- **`[[overrides]]`.** Presupuestos y niveles de regla por ruta, en `scan`, `diff` y la puerta. Un patrón
  sin `/` vale para cualquier componente de la ruta y uno con `/` se ancla a la raíz. Si varias
  entradas abarcan un archivo, gana la última, como en `.gitignore`. Para la puerta, añadir o cambiar
  un override es aflojar la configuración.
- **La base de la puerta es la mayor entre el disco y el commit.** Un archivo que en el turno bajó de
  330 a 328 líneas (se borraron dos comentarios) no podía volver a 330 para añadir un import, aunque
  el `Stop` no vería nada que empeore frente al commit. Ahora lo nuevo frente al disco se compara
  también con el último commit, y solo bloquea lo que es nuevo frente a los dos.
- **DUP-001 dice cómo reutilizar.** Si el original está en un archivo de tests, se pide moverlo a un
  módulo de apoyo, porque el código de producción no importa de un test. Si es de JS/TS y su
  definición no lleva `export`, se pide exportarlo, o sacarlo al módulo si está dentro de otra función.
  El código fuera de los tests tiene preferencia como original sobre el de los tests.
- **Imports rotos con «¿quisiste decir?».** Para IMPORT-001 se busca un archivo o carpeta vecina de
  nombre parecido (`./utils/fomat` → `./utils/format`). Para IMPORT-002, un nombre parecido entre lo
  que el módulo exporta. Solo se propone si es el único a la menor distancia y la distancia es una
  errata creíble para la longitud del nombre: ninguna letra hasta 3, una hasta 6 y dos desde 7. El
  cambio de dos letras vecinas cuenta como una y las mayúsculas no cuentan. La propuesta va en la
  instrucción y no en los elementos del diagnóstico, que siguen sirviendo para emparejar con la base.

Efecto en los corpus frente a la primera tanda: GO-SUPPLY pasa de 401 a 405 bloqueantes, GO-Asset de
209 a 212 y la stdlib de 1563 a 1364. Todo lo nuevo es BLOAT-001/002 en el límite. Nueve DUP-001 de
GO-SUPPLY piden ahora exportar el original.

### Funciones homónimas en un mismo archivo

Solo la clase cualifica el nombre de una función, así que un archivo puede tener muchas homónimas: el
`handleSubmit` de cada componente o el `cell` de cada columna. La identidad de la ronda 6 emparejaba cada una
con la homónima más pequeña de la base, y al tocar cualquier otra línea sus problemas previos salían como
nuevos (BLOAT-002/004 y, con las parejas cambiadas, DUP-001).

- **Entre homónimas decide el contenido**: primero el mismo texto o la mayoría de las líneas sin tocar,
  después alguna línea conservada y, sin otra pista, el orden en el archivo (`Pairs::homonyms`).
- **Reparto global**: las parejas se asignan de mayor a menor puntuación entre todas las funciones, no
  función a función, para que una no se quede con la que corresponde mejor a otra posterior.

La excusa no cambia: sigue exigiendo la misma regla con una métrica igual o mayor en la función de la base. En
JFLEETPRO, tres rangos de commits pasan de 3, 6 y 12 problemas nuevos a 0, 1 y 7, sin ninguno añadido.

## D20 — Binarios de Windows compilados en la CI y firmados con SignPath
Smart App Control bloquea ejecutables sin firma ni reputación, y el veredicto va por archivo: una copia
idéntica de un `argus.exe` que funciona puede quedar bloqueada. Firmar el binario que se distribuye es la salida
compatible con esa protección. No resuelve la compilación local (`rustc`, `rustfmt` y los tests siguen sin firma).

- **Sin crates ni `build.rs`.** Los metadatos de versión que exige SignPath salen de
  `empaquetado/windows/argus.rc`, compilado con el `rc.exe` del SDK solo en `release.yml` y enlazado con
  `cargo rustc -- -C link-arg`. La compilación normal no cambia.
- **Una sola fuente de versión.** La etiqueta, el recurso y la política de SignPath usan la de `Cargo.toml`; si
  la etiqueta no coincide, la release falla.
- **Firma opcional, nunca a medias.** Sin `SIGNPATH_ORGANIZATION_ID` sale un zip marcado `sin-firma`; si la
  firma está configurada y falla, no se publica nada. La release se crea siempre como borrador.
- **Acción fijada por commit.** El paso que recibe el token de firma no sigue una etiqueta móvil.

## D21 — Consola de progreso en stderr
`scan` y `diff` tardan varios segundos en un proyecto grande y no decían nada hasta el final.

- **El análisis no dibuja.** Solo actualiza contadores (`progress::Progress`); un hilo aparte los lee cada 100 ms
  (`console::Live`). El informe y su orden no dependen de que alguien mire.
- **Solo stderr.** stdout, y con él el JSON del contrato, es idéntico byte a byte con cualquier `--progress`.
  Los hooks y `check` no muestran progreso.
- **Tres modos sin crates nuevas**: panel ANSI, una línea reescrita con `\r` si la terminal de Windows no se
  identifica (activar ANSI allí exige `unsafe`) y una línea por etapa si no hay terminal.
- **Dibujo en ASCII**, para que quede alineado con cualquier tipografía. Una auditoría de menos de 250 ms no llega
  a dibujar el panel: solo parpadearía.

## D22 — `argus watch`: el `diff` en tiempo real
La puerta solo ve lo que escribe el agente. Lo que edita una persona no lo revisaba nadie hasta lanzar un comando.

- **Repite `argus diff`**, sin reglas ni criterio propios: lo que muestra es lo mismo que diría el comando.
- **Sondeo de fechas, sin crates ni git.** Arrancar git en cada vuelta cuesta unos 450 ms en Windows. Se miran la
  fecha y el tamaño de los archivos, las carpetas, el `.argus.toml` y el `HEAD`. Cada 15 vueltas se recorre todo,
  porque un archivo en una carpeta que no tenía código no cambia ninguna fecha conocida.
- **Un commit no resuelve problemas.** Si cambia la base, lo que desaparece ya no está pendiente, pero no se anuncia
  como resuelto.
- **Un fallo no lo cierra**, salvo en la primera revisión: puede ser un `.argus.toml` a medio escribir.
- **Usa la caché de clones** en disco, como la puerta.

## D23 — Código que una persona pueda explicar
Quien usa un agente tiene que exponer y defender después lo que el agente escribió. El código que cumple
los presupuestos puede seguir siendo difícil de explicar: `if` en pirámide, atajos comprimidos en una línea
y comentarios que repiten el código. Cuatro sugerencias lo señalan, todas sobre el CST (D17) y solo en
archivos sin errores de sintaxis:
- `ARGUS-STYLE-003`: un `if` que solo elige entre `true` y `false`. La sustitución conserva el valor: si la
  condición puede no ser booleana, la envuelve en `Boolean(...)` o `bool(...)`. En Python una comparación se
  da por booleana. Se calla con comentarios dentro, si no cabe en una línea y en el último `if` de una serie
  de salidas tempranas, que sigue el patrón de los anteriores.
- `ARGUS-STYLE-004`: tres o más `if` anidados. Un nivel cuenta solo si invertirlo no cambia nada: su `else`
  es una única salida, o no tiene `else` y nada se ejecuta después en la función o en la vuelta del bucle.
  `a < b` se niega como `!(a < b)`, no como `a >= b`, por `NaN`.
- `ARGUS-STYLE-005`: líneas que juntan demasiados pasos. Solo cuenta lo que comparte línea: el mismo
  ternario anidado repartido en varias se lee paso a paso.
- `ARGUS-SOUP-002`: empieza por un verbo que la línea ya expresa y todas sus demás palabras están en ella.
  Una palabra de más lo salva. `SOUP-001` mide la proporción del archivo; esta señala cada comentario.

No hay regla contra nombres genéricos (`data`, `item`): a menudo son correctos. Tampoco se ha retirado
`STYLE-002`: lo que propone tiene como mucho dos callbacks; quien prefiera el bucle la apaga en `[rules]`.

Las sugerencias no llegan al agente por la puerta, que solo habla de lo que bloquea. Por eso el hook
`session` le pide escribir así desde el principio, y un proyecto puede exigirlo con
`"ARGUS-STYLE-005" = "error"`: la deuda previa no bloquea (D14).

Validación (sitios marcados):

| Código | Archivos | STYLE-003 | STYLE-004 | STYLE-005 | SOUP-002 |
|---|---|---|---|---|---|
| Stdlib de CPython 3.14 | 719 | 12 | 7 | 10 | 20 |
| ESLint, Express y PostCSS (`lib`) | 446 | 7 | 5 | 0 | 11 |
| Ghost 3.40 (`core`, 2020) | 794 | 6 | 2 | 2 | 9 |
| proshop_mern (2020) | 61 | 0 | 0 | 0 | 0 |
| JFLEETPRO | 2181 | 1 | 4 | 1126 | 24 |
| GO-Asset | 323 | 0 | 0 | 925 | 0 |

Líneas densas por cada mil líneas de código: proshop_mern 0; Ghost 0,04; JFLEETPRO 2,4; GO-Asset 24,4.

## D24 — La historia del código va en el commit
Un comentario que cuenta cómo era antes el código obliga a explicar dos versiones: la que se lee y otra que
ya no existe. `ARGUS-SOUP-003` (sugerencia) lo señala. No pide borrar el comentario entero: pide dejar lo que
explica el código de ahora y, si el pasado encierra una advertencia, escribirla en presente («No hacer X:
provoca Y»), porque esa advertencia sí ayuda a quien venga después.

Solo se marcan frases sin otra lectura:
- «Antes» o «que antes» seguido de un verbo en pasado. `Antes de guardar` y `Antes se valida` son orden de
  ejecución, no historia.
- «Se quitó», «Se eliminó», «Se corrigió»... al empezar una frase.
- Un traslado con su ruta: `Extraído de routes/variables.js`, `moved to src/index.css`.
- En inglés, `this used to` y `Previously,`.

Quedan fuera a propósito «ya no», «no longer» y «se movió» (también describen lo que pasa al ejecutar) y las
decisiones con autor y fecha, como `(usuario, 2026-11-27: ...)`: dan el motivo del código. Tampoco se leen
las docstrings de Python.

Validación (frases marcadas): stdlib de CPython 7 en 719 archivos; ESLint, Express y PostCSS 1 en 446;
Ghost 1 en 794; GO-Asset 3 en 323; JFLEETPRO 328 en 2181. Leídas en contexto 45 al azar de JFLEETPRO y
todas las de CPython y GO-Asset, todas cuentan historia.
