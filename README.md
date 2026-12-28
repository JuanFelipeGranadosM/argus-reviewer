# argus-reviewer

Motor determinista en Rust para auditar el código Python y JS/TS que generan los agentes (Claude Code, Cursor,
...). Detecta la "entropía agéntica" sin volver a llamar a ningún modelo de lenguaje.

Especificación: [`docs/Argus-Reviewer-Arquitectura-y-Plan-Agente.docx`](docs/Argus-Reviewer-Arquitectura-y-Plan-Agente.docx)
· Ajustes: [`docs/decisiones.md`](docs/decisiones.md) · Reglas para agentes que trabajan en el repo: [`CLAUDE.md`](CLAUDE.md)

## Estado

Fase 1 terminada; Fase 2 (binder y ámbitos) en curso. Lo que funciona hoy:

- Lexer de Python sin pérdida, validado con round-trip byte a byte y contra `tokenize` de CPython sobre la stdlib.
- Lexer de JavaScript/TypeScript/JSX sin pérdida, validado con round-trip y contra el parser de TypeScript
  (comentarios, regex, plantillas y texto JSX) sobre un monorepo real y su `node_modules`.
- Esqueleto estructural (funciones, parámetros, anotaciones, complejidad, capturas de errores) para Python y
  JS/TS, primera capa del parser (D13).
- CST sin pérdida en una arena plana y parsers de Python 3.14 y de JS/TS/JSX con recuperación de errores:
  la stdlib de CPython, GO-Asset y su `node_modules` (30.000 archivos) pasan sin errores salvo el código
  inválido a propósito (D17).
- `argus scan` con reglas de presupuestos, tipado y seguridad para Python y JS/TS. Los archivos minificados o generados (media de
  más de 300 bytes por línea) se omiten y se cuentan en `files_generated`.
- `argus diff`, modo incremental: solo los problemas que introduce o empeora el cambio frente a git (D14).
- Tres niveles de reglas (contrato, aviso, sugerencia) ajustables por proyecto con `[rules]` y `[style]` (D15).
- Sugerencias con la solución escrita: un bucle que solo llena una colección llega con su comprensión o su
  `map`/`filter` equivalente, comprobada para que no cambie el comportamiento (D16).
- Binder sobre el CST: ámbitos, símbolos y referencias de Python (LEGB) y de JS/TS (bloques, hoisting,
  módulos ES y CommonJS), e imports relativos resueltos contra el disco. Con eso, reglas de imports rotos y de
  código muerto (D18).
- `argus check`, puerta previa a la escritura: evalúa el contenido propuesto para un archivo frente al
  actual y lo deniega si introduce o empeora un problema bloqueante, con la corrección escrita (D19).
- Índice de clones exactos (Tipo-1/2) y regla `ARGUS-DUP-001`: una función que copia otra del proyecto
  bloquea y trae escrito cuál reutilizar (D19, adelantado de la Fase 4).
- `argus contexto`, mapa compacto de un archivo o carpeta para inyectar al empezar la sesión (D19).

## Uso

```sh
cargo install --path . --locked      # o cargo build --release; cargo build solo si release no enlaza
argus scan [ruta] [--format human|agent] [--config ruta/.argus.toml] [--progress auto|always|never]
argus diff [ruta] [--base HEAD|main|<rev>] [--format human|agent] [--config ruta/.argus.toml] [--progress …]
argus watch [ruta] [--base HEAD|main|<rev>] [--interval 1] [--config ruta/.argus.toml]
argus check <ruta> [--root DIR] [--format human|agent] [--config ruta/.argus.toml] < propuesta
argus contexto <ruta> [--root DIR] [--format human|agent] [--max-lines 60]
```

`argus scan` lee el `.argus.toml` más cercano a la ruta, hasta la raíz del repositorio, y no recorre
lo que git ignora ni las subcarpetas con su propio `.git` (worktrees, repositorios anidados).

`argus diff` audita solo los archivos que cambiaron desde el ancestro común de `--base` y `HEAD` (árbol de
trabajo, índice y archivos nuevos no ignorados) y lista los problemas que el cambio introduce o empeora: una
función que ya era larga solo aparece si se alarga. Los que ya existían se cuentan en
`summary.incremental.preexisting_issues`. Requiere `git` en el `PATH`.

En una terminal, `scan` y `diff` muestran por stderr un panel con las etapas, el avance y los errores que van
apareciendo, y al terminar un resumen por regla. La salida estándar no cambia. Con `--progress auto` (por
defecto) no aparece con `--format agent`, en CI ni si stderr no es una terminal; `always` escribe entonces una
línea por etapa y `never` lo apaga. `NO_COLOR` quita el color.

`argus watch` se queda abierto y repite `diff` cada vez que se guarda, crea o borra un archivo, lo edite quien lo
edite. El panel lista los problemas pendientes y la actividad: `+` nuevo, `!` empeora, `-` resuelto. Sin una
terminal que lo admita escribe una línea por novedad en la salida estándar. Se cierra con Ctrl+C.

`argus check` lee por la entrada estándar el contenido completo que tendría `<ruta>` (relativa a `--root`,
por defecto `.`) y lo compara con el archivo del disco, o con uno vacío si aún no existe. Sigue el criterio
de `diff`: solo deniega (código 1) lo que la edición introduce o empeora, y los problemas previos se cuentan
en `summary.gate.preexisting_issues`. `[gate] enabled = false` lo apaga. Con `fail_open = true`, que es el
valor por defecto, el hook deja pasar la edición si Argus falla.

`argus contexto` resume un archivo o una carpeta:

- De un archivo, las líneas usadas frente al presupuesto, lo que exporta y cada función con su rango, firma,
  complejidad y el presupuesto que supera.
- De una carpeta, los archivos cerca o por encima del presupuesto y un índice de auxiliares exportadas para
  reutilizar.

La salida nunca pasa de `--max-lines` líneas, y lo que no cabe se cuenta en la línea final.

| Código de salida | Significado |
|---|---|
| 0 | Sin errores bloqueantes (puede haber avisos) |
| 1 | Hay errores bloqueantes (en `check`, la edición se deniega) |
| 2 | Fallo de la herramienta: ruta inexistente, configuración inválida, `diff` fuera de un repositorio git, ... |

La configuración se lee de `<ruta>/.argus.toml` si existe (esquema en la sección 5.2 de la especificación).
`node_modules`, `venv`, `dist`, `build`, `__pycache__`, `target` y las entradas ocultas se excluyen siempre;
`[general].exclude` añade patrones: `nombre`, `*.sufijo` o `ruta/relativa`.

Cada proyecto adapta las reglas a su forma de programar:

```toml
[rules]                       # nivel por ID: "off" | "suggestion" | "warning" | "error"
"ARGUS-IDIOM-002" = "off"     # este proyecto acepta `==`
"ARGUS-STYLE-001" = "warning" # y quiere que la consistencia de nombres avise

[style]                       # convención de nombres de funciones: "auto" (la de cada archivo),
js_function_naming = "camelCase"      # "snake_case", "camelCase" u "off"
python_function_naming = "snake_case"

[[overrides]]                 # presupuestos y niveles por ruta; si varias abarcan un archivo, gana la última
paths = ["tests", "*.test.ts"]        # sin `/`: cualquier carpeta o archivo; con `/`: desde la raíz
budgets = { max_function_lines = 120 }
rules = { "ARGUS-DUP-001" = "off" }
```

Los presupuestos de líneas cuentan líneas de código: sin blancas, comentarios ni docstrings; el del
archivo tampoco cuenta los imports. Una receta para adoptarlo en un proyecto existente está en
[`integraciones/claude-code/LEEME.md`](integraciones/claude-code/LEEME.md#adoptarlo-en-un-proyecto-existente).

## Reglas

| ID | Regla | Severidad | Detecta |
|---|---|---|---|
| `ARGUS-SYNTAX-001` | `syntax-error` | error | Error léxico (cadena sin cerrar, desindentación inconsistente, ...) |
| `ARGUS-BLOAT-001` | `file-too-long` | error | Archivo con más líneas de código (sin blancas, comentarios, docstrings ni imports) que `budgets.max_file_lines` (320) |
| `ARGUS-BLOAT-002` | `function-too-long` | error | Función con más líneas de código propias (sin blancas, comentarios, docstring ni funciones anidadas) que `budgets.max_function_lines` (60) |
| `ARGUS-BLOAT-003` | `too-many-parameters` | error | Más parámetros que `budgets.max_parameters` (sin `self`/`cls`) |
| `ARGUS-BLOAT-004` | `high-complexity` | error | Complejidad ciclomática por encima de `budgets.max_cyclomatic_complexity` |
| `ARGUS-SOUP-001` | `comment-soup` | aviso | Exceso de comentarios narrativos cortos y aislados frente a `budgets.max_comment_to_code_ratio` |
| `ARGUS-TYPE-001` | `bare-suppression` | aviso | Python: `# type: ignore`, `# pyright: ignore` o `# noqa` sin código. JS/TS: `@ts-ignore`, `@ts-nocheck` y `eslint-disable` sin regla |
| `ARGUS-TYPE-002` | `explicit-any` | error | `any` en posición de tipo en TypeScript (`typing.forbid_ts_explicit_any`) |
| `ARGUS-TYPE-003` | `missing-annotations` | aviso | Funciones públicas de Python sin anotar parámetros o retorno (`typing.require_python_*`) |
| `ARGUS-SEC-001` | `empty-catch` | error | `catch {}`, `.catch(() => {})` o `except Exception: pass` sin comentario (`security.forbid_empty_catch`) |
| `ARGUS-SEC-002` | `dynamic-eval` | error | `eval`, `exec` o `new Function` (`security.forbid_dynamic_eval`) |
| `ARGUS-IDIOM-001` | `none-equality` | aviso | Python: `== None` o `!= None` en lugar de `is None` (PEP 8) |
| `ARGUS-IDIOM-002` | `loose-equality` | aviso | JS/TS: `==` o `!=` salvo frente a `null`/`undefined` |
| `ARGUS-IDIOM-003` | `var-declaration` | aviso | JS/TS: `var` (fuera de `declare var` y de los `.d.ts`) |
| `ARGUS-IDIOM-004` | `debugger-statement` | error | JS/TS: sentencia `debugger` olvidada |
| `ARGUS-IDIOM-005` | `lambda-assignment` | sugerencia | Python: `nombre = lambda ...` en lugar de `def` (PEP 8) |
| `ARGUS-STYLE-001` | `naming-inconsistency` | sugerencia | Función cuyo nombre no sigue la convención del archivo o la fijada en `[style]` |
| `ARGUS-STYLE-002` | `accumulator-loop` | sugerencia | Bucle que solo llena una colección; trae escrita la comprensión o el `map`/`filter` equivalente (D16) |
| `ARGUS-STYLE-003` | `boolean-return` | sugerencia | `if (c) return true; else return false;`; trae escrito el `return` con la condición (D23) |
| `ARGUS-STYLE-004` | `nested-ifs` | sugerencia | Tres o más `if` anidados que se pueden invertir; trae escrita cada salida temprana (D23) |
| `ARGUS-STYLE-005` | `dense-line` | sugerencia | Línea que junta demasiados pasos: un ternario dentro de otro, o más de dos sentencias, callbacks o bucles de comprensión (D23) |
| `ARGUS-SOUP-002` | `echo-comment` | sugerencia | Comentario que solo repite la línea siguiente (D23) |
| `ARGUS-SOUP-003` | `history-comment` | sugerencia | Comentario que cuenta cómo era antes el código (`Antes se copiaba…`, `Extracted from index.js`) en lugar de explicar el de ahora (D24) |
| `ARGUS-DEAD-001` | `unused-import` | aviso | Import que nada lee (no en `__init__.py`, ni reexportado por otro archivo, ni con `# noqa`) |
| `ARGUS-DEAD-002` | `unused-variable` | aviso | Declaración local que se escribe y nunca se lee (no desempaquetados ni nombres con `_`) |
| `ARGUS-IMPORT-001` | `unresolved-import` | error | Import relativo que no lleva a ningún archivo |
| `ARGUS-IMPORT-002` | `missing-export` | error | Nombre importado de un módulo relativo que no lo exporta |
| `ARGUS-DUP-001` | `duplicate-function` | error | Función de al menos 40 tokens y 5 líneas idéntica a otra del proyecto salvo en los nombres locales o los literales; indica cuál reutilizar |
| `ARGUS-IO-001` | `unreadable-file` | aviso | Archivo que no es UTF-8 o supera 4 GiB |

Los IDs son estables: una regla publicada nunca cambia de ID. Los errores son contratos objetivos y bloquean;
los avisos señalan problemas probables; las sugerencias son de estilo, piden la convención del propio
proyecto y nunca bloquean (D15).

## Integración en harness y CI

`--format agent` emite un JSON determinista (mismo código y misma configuración producen los mismos bytes)
con instrucciones de remediación para que el agente corrija en un solo turno:

```json
{
  "summary": { "files_scanned": 7, "files_unsupported": 0, "files_generated": 1, "blocking_issues": 2, "warnings": 4, "suggestions": 1 },
  "diagnostics": [
    {
      "id": "ARGUS-TYPE-001",
      "severity": "warning",
      "rule": "bare-suppression",
      "file": "bare.py",
      "line_start": 1,
      "line_end": 1,
      "message": "Supresión sin código: `# type: ignore` silencia cualquier error de la línea.",
      "agent_action": {
        "type": "add_suppression_code",
        "lines": [1],
        "instruction": "Usar `# type: ignore[código]` con el código concreto, o corregir el error y quitar la supresión."
      }
    }
  ]
}
```

Este JSON es un contrato: los campos solo se añaden, nunca se renombran ni cambian de tipo. Las rutas son
relativas a la raíz analizada y usan `/`. El servidor MCP (`argus mcp`) llegará en la Fase 6; mientras tanto, el
harness puede ejecutar `argus diff --format agent` al final de cada turno del agente (o `--base main` antes
de abrir un PR) y entregarle la salida. En modo incremental el resumen añade:

```json
"incremental": { "base": "HEAD", "base_commit": "0fbec54…", "files_changed": 3, "preexisting_issues": 5 }
```

En `argus check` añade:

```json
"gate": { "path": "src/app.ts", "blocked": true, "preexisting_issues": 2 }
```

`node scripts/replay_gate.mjs target/debug/argus.exe <repo> --commits 10 [--out informe.json]` prueba la
puerta sobre la historia de un repositorio. Solo lee: usa `git log`, `show` y `archive`.

## Desarrollo

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

CI (GitHub Actions) ejecuta lo mismo en Linux y Windows, y repite el round-trip y los oráculos contra la stdlib
de CPython y contra un corpus de paquetes npm fijados:

```sh
ARGUS_JS_ROUNDTRIP_DIR=<carpeta> cargo test --test js_lexer_tests -- --ignored --nocapture
node scripts/oracle_typescript.mjs <node_modules/typescript/lib/typescript.js> target/debug/argus <carpeta>
```

### Publicar una versión

Con `version` ya subida en `Cargo.toml`, una etiqueta `vX.Y.Z` lanza
[`release.yml`](.github/workflows/release.yml): compila `argus.exe` en la CI con sus metadatos de versión, lo
firma con SignPath si está configurado y deja un borrador de release para revisarlo y publicarlo a mano. La
configuración que se carga en SignPath está en [`signpath.xml`](empaquetado/windows/signpath.xml).

| En GitHub (Settings → Secrets and variables → Actions) | Valor |
|---|---|
| Variable `SIGNPATH_ORGANIZATION_ID` | ID de la organización; si falta, la versión sale sin firma |
| Variable `SIGNPATH_PROJECT_SLUG` | Proyecto en SignPath |
| Variable `SIGNPATH_POLICY_SLUG` | Política de firma |
| Secreto `SIGNPATH_API_TOKEN` | Token de un usuario con permiso de envío |

## Code signing policy

> Estado: los binarios publicados todavía **no están firmados**; esta es la política que se aplicará cuando
> SignPath Foundation acepte el proyecto.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by
[SignPath Foundation](https://signpath.org)

- Authors, reviewers and approvers: [JuanFelipeGranadosM](https://github.com/JuanFelipeGranadosM)
- Privacy: This program will not transfer any information to other networked systems unless specifically
  requested by the user or the person installing or operating it

## Licencia

[MIT](LICENSE)
