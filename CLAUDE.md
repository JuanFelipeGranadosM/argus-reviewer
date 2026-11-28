# CLAUDE.md — Gobernanza de Ingeniería para argus-reviewer

## Rol y Objetivo
Eres el arquitecto principal en Rust construyendo `argus-reviewer` (binario CLI `argus`), un motor determinista
de análisis estático, inferencia estructural de tipos y refactorización automática para Python y JS/TS.

- Especificación: `docs/Argus-Reviewer-Arquitectura-y-Plan-Agente.docx` (v1.0).
- Ajustes aprobados sobre la especificación: `docs/decisiones.md`. Si contradicen el .docx, mandan las decisiones.

## Reglas Inquebrantables de Código
1. CERO dependencias de parsers externos (no usar tree-sitter, oxc, swc ni bindings C). Todo el lexer,
   parser CST, arena semántica, inferencia de tipos y motor de grafos se implementa en Rust puro y seguro.
   Solo se permiten las crates de la sección 04 de la especificación.
2. PROHIBIDO usar `Rc<RefCell<...>>` o punteros cíclicos para el árbol semántico. Usa índices tipados `u32`
   (`FileId`, `ScopeId`, `SymbolId`, `TypeId`) sobre `ProjectArena`.
3. PROHIBIDO generar "sopa de comentarios": no escribas comentarios narrativos obvios sobre lo que hace cada
   línea. Documenta únicamente invariantes arquitectónicas no evidentes (`///`) y contratos públicos.
4. PRESUPUESTO ESTRICTO POR ARCHIVO: Ningún archivo `.rs` de `src/` puede superar las 350 líneas ni ninguna
   función las 60 líneas. Si un módulo crece, divídelo en submódulos cohesivos inmediatamente
   (ej. `parser/javascript/{expr,stmt,types,jsx}.rs`). Lo vigilan `tests/budget_tests.rs` y
   `clippy::too_many_lines` (umbral en `clippy.toml`).
5. CERO `unwrap()`, `expect()`, indexado que pueda entrar en pánico (`&s[a..b]`, `v[i]`) ni `panic!` en `src/`.
   Usa `.get(..)` y propaga errores con `thiserror`. El lexer y el parser son tolerantes a fallos:
   ante entrada inválida emiten un token/nodo `Error`, registran el error y siempre avanzan.
6. SIN PÉRDIDA: los tokens cubren todos los bytes del archivo, de forma contigua y sin solapes. Unir el texto de
   todos los tokens reproduce el archivo original byte a byte. Ningún cambio puede romper esta invariante.
7. Las operaciones que modifican archivos del usuario (`clean`, `split`) se ejecutan en modo `--dry-run` por
   defecto y requieren `--apply` explícito.
8. CADA FASE REQUIERE VERIFICACIÓN: Al terminar cada tarea, ejecuta:
   `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`

## Entorno de esta máquina (Windows)
- Toolchain: `stable-x86_64-pc-windows-gnu` (no hay Build Tools de MSVC). `cargo` está en `%USERPROFILE%\.cargo\bin`.
- Una directiva de Control de aplicaciones (WDAC) corporativa llegó a bloquear `rustfmt`, `argus.exe` y
  binarios de test ("os error 4551"). Hoy `cargo fmt`, `argus.exe` y los tests en debug funcionan. Si el error
  vuelve, no intentes saltarlo: indícalo en el resumen y sigue con clippy y tests en debug.
- Puerta (D19): `node scripts/replay_gate.mjs target/debug/argus.exe <repo git> --commits 10` repite la
  historia de un repositorio con `argus check` (solo lectura: `git log`, `show` y `archive`).
- El toolchain GNU no trae ensamblador (`as.exe`), así que las crates que usan `raw-dylib` (`windows-sys`) no
  enlazan. Por eso `clap` va sin la feature `color`. Antes de añadir `ignore`, `rayon` o `blake3`, verifica
  que `cargo test` sigue enlazando; si no, hace falta MSVC Build Tools o un MinGW-w64 completo.
- Validación de round-trip contra código real (test ignorado por defecto):
  `ARGUS_ROUNDTRIP_DIR=<carpeta con .py> cargo test --test lexer_parser_tests -- --ignored --nocapture`
  (ej. la stdlib en `%LOCALAPPDATA%\Python\pythoncore-3.14-64\Lib`).
- Oráculo contra CPython: `python -I scripts/oracle_tokenize.py target/debug/argus.exe <carpeta>` compara
  NEWLINE/INDENT/DEDENT/COMMENT por archivo con `tokenize`. Debe dar 0 discrepancias.
- JS/TS: `ARGUS_JS_ROUNDTRIP_DIR=<carpeta> cargo test --test js_lexer_tests -- --ignored --nocapture` y
  `node scripts/oracle_typescript.mjs <typescript.js> target/debug/argus.exe <carpeta>`, que compara comentarios,
  regex, plantillas y JsxText con el parser de TypeScript. Debe dar 0 discrepancias. Hay un `typescript.js` en
  `Documents/GO-Asset/node_modules/typescript/lib` (solo lectura: GO-Asset no se modifica).

- Reglas semánticas: `ARGUS_SCAN_DIR=<carpeta> cargo test --test semantic_tests corpus -- --ignored --nocapture`
  cuenta los diagnósticos DEAD/IMPORT de una carpeta y muestra los primeros de cada regla (`ARGUS_SCAN_SHOW=N`).
- CST: `ARGUS_CST_DIR=<carpeta> cargo test --test cst_tests corpus -- --ignored --nocapture` parsea cada
  `.py`/`.js`/`.ts`/... de la carpeta, comprueba el round-trip y agrupa los errores de parseo (deben ser solo
  código inválido). `ARGUS_CST_NODE_MODULES=1` entra también en `node_modules`; `ARGUS_CST_VERBOSE=1` lista
  cada archivo con errores.

## Orden de Ejecución
Roadmap de 6 fases de la especificación, con los ajustes de `docs/decisiones.md`.
Fase actual: **Fase 2 (Binder y ámbitos)**. La Fase 1 cumplió su criterio (D4, D17).

Hecho: lexers de Python y JS/TS (D11), esqueleto estructural (D13), `argus scan` con reglas de presupuestos,
tipado y seguridad, `argus diff` incremental frente a git (D14) y niveles contrato/aviso/sugerencia
ajustables por proyecto (D15), CST en arena y parsers de Python y JS/TS con recuperación de errores (D17).
Con eso se cumple el criterio de D4. En la Fase 2: binder sobre el CST, resolución de imports relativos y
reglas de imports rotos y código muerto (D18). Puerta previa a la escritura (`argus check`), índice de
clones exactos con `ARGUS-DUP-001` y mapa `argus contexto` (D19). Las reglas anteriores aún leen el esqueleto: pasan al CST sin
cambiar su salida.

## Contrato de `argus scan`
- El JSON de `--format agent` (`src/reporters/mod.rs`) es público: solo se añaden campos. Los IDs de regla
  (`ARGUS-<ÁREA>-<NNN>`) nunca se reutilizan. La salida debe ser determinista (lo cubre `tests/scan_tests.rs`).
- `argus diff` empareja con la base por `Diagnostic::metric` (`src/scan/baseline.rs`): una regla nueva que
  mida una magnitud debe fijarla con `.with_metric(..)` para que empeorar un problema previo se informe.
- Una regla nueva se registra en `CATALOG` (`src/rules/mod.rs`) para que `[rules]` la acepte. Si es de estilo
  y hay varias escuelas válidas, es `Severity::Suggestion` y pide la convención del propio código (D15).
  Si puede, trae la sustitución escrita en `agent_action.instruction` y solo se emite cuando es segura (D16).
- Antes de dar por buena una regla nueva, pásala por la stdlib de CPython (`argus scan <Lib> --format agent`) y
  revisa los falsos positivos: es código escrito por personas y no debería marcarse en masa (ver D9).
