//! Correcciones de la ronda de revisión de la puerta (D19): reconstrucción de ediciones, emparejamiento
//! con la base, clones que no lo son y archivos que no son código escrito a mano.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::fs;
use std::path::{Path, PathBuf};

use argus_reviewer::config::Config;
use argus_reviewer::gate::{apply_edit, check, GateError, Proposal, Verdict};
use argus_reviewer::scan::scan;

fn long_py(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("    total += {i}\n")).collect();
    format!("def {name}(a: int) -> int:\n    total = a\n{body}    return total\n")
}

fn long_ts(name: &str, lines: usize) -> String {
    let body: String = (0..lines).map(|i| format!("  total += {i};\n")).collect();
    format!("export function {name}(): number {{\n  let total = 0;\n{body}  return total;\n}}\n")
}

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    root
}

fn gate(root: &Path, path: &str, content: &str) -> Verdict {
    let proposal = Proposal {
        path: Path::new(path),
        content,
    };
    check(root, &Config::default(), &proposal).unwrap()
}

fn ids(verdict: &Verdict) -> Vec<&'static str> {
    verdict.report.diagnostics.iter().map(|d| d.id).collect()
}

fn messages(verdict: &Verdict) -> String {
    let texts: Vec<String> = verdict
        .report
        .diagnostics
        .iter()
        .map(|d| {
            let action = d
                .agent_action
                .as_ref()
                .map_or("", |a| a.instruction.as_str());
            format!("{} {} {action}", d.id, d.message)
        })
        .collect();
    texts.join("\n")
}

#[test]
fn edits_on_crlf_files_match_like_claude_code() {
    let current = "def f(a):\r\n    return a\r\n\r\n\r\ndef g(b):\r\n    return b\r\n";
    let edited = apply_edit(
        current,
        "def f(a):\n    return a\n",
        "def f(a):\n    return 2\n",
        false,
    )
    .unwrap();
    assert_eq!(
        edited,
        "def f(a):\r\n    return 2\r\n\r\n\r\ndef g(b):\r\n    return b\r\n"
    );
    let ambiguous = apply_edit("x\r\nx\r\n", "x\n", "y\n", false);
    assert!(matches!(
        ambiguous,
        Err(GateError::EditAmbiguous { count: 2 })
    ));
}

#[test]
fn typographic_quotes_match_straight_ones() {
    let current = "msg = \u{201C}hola\u{201D}\nfin = 1\n";
    let edited = apply_edit(current, "msg = \"hola\"\n", "msg = \"adiós\"\n", false).unwrap();
    assert_eq!(edited, "msg = \"adiós\"\nfin = 1\n");
    assert!(matches!(
        apply_edit(current, "no está", "x", false),
        Err(GateError::EditNotFound)
    ));
}

#[test]
fn destructured_properties_and_annotated_types_are_not_renamed() {
    let ancho = "export function ancho(caja: Caja): number {\n  const { width } = caja;\n  if (width <= 0) {\n    return 0;\n  }\n  const doble = width * 2;\n  return doble + width;\n}\n";
    let root = project("hard_destructuring", &[("a.ts", ancho)]);
    let alto = ancho.replace("ancho", "alto").replace("width", "height");
    assert!(!gate(&root, "b.ts", &alto).blocked);
    let pieza = "export function pieza(datos: string): number {\n  const valor: Pieza = convertir(datos);\n  if (valor.peso <= 0) {\n    return 0;\n  }\n  const total = valor.peso * 2;\n  return total + valor.peso;\n}\n";
    let root = project("hard_annotation", &[("a.ts", pieza)]);
    let lote = pieza.replace("pieza", "lote").replace("Pieza", "Lote");
    assert!(!gate(&root, "b.ts", &lote).blocked);
    let copia = pieza.replace("pieza", "otra");
    assert_eq!(ids(&gate(&root, "b.ts", &copia)), ["ARGUS-DUP-001"]);
}

const NORMALIZA: &str = "def normaliza(valores: list[float]) -> list[float]:\n    total = sum(valores)\n    if total == 0:\n        return [0.0 for _ in valores]\n    resultado = []\n    for valor in valores:\n        resultado.append(valor / total)\n    return resultado\n";

const CUENTA: &str = "def cuenta(textos: list[str]) -> dict[str, int]:\n    vistos = {}\n    for texto in textos:\n        clave = texto.strip().lower()\n        if not clave:\n            continue\n        vistos[clave] = vistos.get(clave, 0) + 1\n    return vistos\n";

#[test]
fn swapping_one_duplicate_for_another_is_a_new_problem() {
    let util = format!("{NORMALIZA}\n\n{CUENTA}");
    let copia1 = NORMALIZA.replace("normaliza", "copia1");
    let root = project("hard_dup_swap", &[("util.py", &util), ("b.py", &copia1)]);
    let copia2 = CUENTA.replace("cuenta", "copia2");
    let verdict = gate(&root, "b.py", &copia2);
    assert!(verdict.blocked, "{}", messages(&verdict));
    assert!(messages(&verdict).contains("copia2"));
    let renamed = NORMALIZA.replace("normaliza", "copia_renombrada");
    assert!(!gate(&root, "b.py", &renamed).blocked);
}

#[test]
fn swapping_one_broken_import_for_another_is_a_new_problem() {
    let root = project(
        "hard_import_swap",
        &[
            ("src/real.ts", "export const uno = 1;\n"),
            (
                "src/a.ts",
                "import { uno } from './no-existe';\n\nexport const valor = uno;\n",
            ),
        ],
    );
    let proposed = "import { uno } from './real';\nimport { dos } from './tampoco-existe';\n\nexport const valor = uno + dos;\n";
    let verdict = gate(&root, "src/a.ts", proposed);
    assert!(verdict.blocked);
    assert!(messages(&verdict).contains("./tampoco-existe"));
}

#[test]
fn renaming_an_oversized_function_keeps_it_preexisting() {
    let root = project("hard_rename", &[("m.py", &long_py("largo", 80))]);
    let verdict = gate(&root, "m.py", &long_py("largo_renombrado", 80));
    assert!(!verdict.blocked, "{}", messages(&verdict));
    assert!(verdict.preexisting >= 1);
}

#[test]
fn worsening_a_preexisting_problem_says_how_far_it_may_go() {
    let root = project("hard_worse", &[("src/app.ts", &long_ts("crear", 70))]);
    let verdict = gate(&root, "src/app.ts", &long_ts("crear", 71));
    assert_eq!(ids(&verdict), ["ARGUS-BLOAT-002"]);
    let text = messages(&verdict);
    assert!(text.contains("Ya existía con 74"), "{text}");
    assert!(text.contains("Basta con no pasar de 74"), "{text}");
}

#[test]
fn one_long_line_does_not_make_a_file_generated() {
    let root = project("hard_long_line", &[]);
    let logo = format!(
        "export const LOGO = \"data:image/png;base64,{}\";\n",
        "A".repeat(30_000)
    );
    let proposed = format!("{logo}{}", long_ts("larga", 84));
    assert_eq!(
        ids(&gate(&root, "src/app.ts", &proposed)),
        ["ARGUS-BLOAT-002"]
    );
    let minified = format!("/*! licencia */\n{}\n", "var a=1;".repeat(2_000));
    let verdict = gate(&root, "src/vendor.js", &minified);
    assert_eq!(verdict.report.summary.files_generated, 1);
}

#[test]
fn parser_errors_block_like_lexer_errors() {
    let root = project("hard_syntax", &[("app/s.py", "def f(a):\n    return a\n")]);
    let verdict = gate(&root, "app/s.py", "def f(:\n    return\n");
    assert_eq!(ids(&verdict), ["ARGUS-SYNTAX-001"]);
    let verdict = gate(&root, "app/s.ts", "export function f( {\n");
    assert_eq!(ids(&verdict), ["ARGUS-SYNTAX-001"]);
}

#[test]
fn generated_headers_and_stubs_do_not_take_part_in_duplicates() {
    let body =
        NORMALIZA.replace("normaliza", "uno") + "\n\n" + &NORMALIZA.replace("normaliza", "dos");
    let root = project("hard_generated", &[]);
    let generated =
        format!("# automatically generated by the FlatBuffers compiler, do not modify\n\n{body}");
    assert!(!gate(&root, "gen_fb.py", &generated).blocked);
    assert!(!gate(&root, "tipos.pyi", &body).blocked);
    assert!(gate(&root, "propio.py", &body).blocked);
}

const CODEC: &str = "import codecs\n\n\nclass Codec(codecs.Codec):\n    pass\n\n\nclass IncrementalEncoder(codecs.IncrementalEncoder):\n    pass\n\n\ndef getregentry():\n    return codecs.CodecInfo(\n        name='alfa',\n        encode=Codec().encode,\n        decode=Codec().decode,\n        incrementalencoder=IncrementalEncoder,\n    )\n";

#[test]
fn functions_bound_to_their_own_module_are_not_cross_file_clones() {
    let root = project("hard_codecs", &[("enc/alfa.py", CODEC)]);
    let beta = CODEC.replace("alfa", "beta");
    assert!(!gate(&root, "enc/beta.py", &beta).blocked);
}

#[test]
fn the_exported_copy_is_the_original() {
    let helper = |export: &str| {
        format!("{export}function hace(desde: number): string {{\n  const minutos = Math.round((Date.now() - desde) / 60000);\n  if (minutos < 60) {{\n    return `hace ${{minutos}} min`;\n  }}\n  const horas = Math.round(minutos / 60);\n  return `hace ${{horas}} h`;\n}}\n")
    };
    let root = project(
        "hard_direction",
        &[
            ("src/pages/Hoy.tsx", &helper("")),
            ("src/pages/comun.tsx", &helper("export ")),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    let dup: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.id == "ARGUS-DUP-001")
        .collect();
    assert_eq!(dup.len(), 1);
    assert_eq!(dup[0].file, "src/pages/Hoy.tsx");
    assert!(dup[0].message.contains("src/pages/comun.tsx"));
}

#[test]
fn anonymous_callbacks_are_not_reused_from_each_other() {
    let test = |ruta: &str| {
        format!("describe('acceso', () => {{\n  it('niega', async () => {{\n    const respuesta = await pedir('{ruta}');\n    expect(respuesta.status).toBe(403);\n    expect(respuesta.body.error).toBe('prohibido');\n    expect(respuesta.headers.vary).toBeDefined();\n  }});\n}});\n")
    };
    let root = project("hard_anon", &[("test/a.test.ts", &test("/api/hoy"))]);
    let verdict = gate(&root, "test/b.test.ts", &test("/api/edificios"));
    assert!(!verdict.blocked, "{}", messages(&verdict));
}

#[test]
fn copies_across_monorepo_apps_ask_for_a_shared_package() {
    let color = "export function colorDe(nivel: number, alerta: boolean): string {\n  if (alerta && nivel > 95) {\n    return 'parpadeo-rojo';\n  }\n  if (nivel > 80) {\n    return 'rojo';\n  }\n  if (nivel > 40) {\n    return alerta ? 'naranja' : 'ambar';\n  }\n  return nivel < 0 ? 'gris' : 'verde';\n}\n";
    let root = project("hard_monorepo", &[("apps/web/src/Mapa.tsx", color)]);
    let verdict = gate(&root, "apps/movil/src/mapa.tsx", color);
    assert!(verdict.blocked);
    assert!(
        messages(&verdict).contains("paquete compartido"),
        "{}",
        messages(&verdict)
    );
}

#[test]
fn uppercase_extensions_are_analyzed() {
    let root = project("hard_upper", &[]);
    assert!(gate(&root, "app/n.PY", &long_py("larga", 80)).blocked);
    assert!(gate(&root, "app/n.Tsx", &long_ts("larga", 80)).blocked);
}

#[test]
fn paths_outside_the_root_are_shown_plainly_and_folders_are_rejected() {
    let root = project("hard_paths/dentro", &[("app/x.py", "x = 1\n")]);
    let outside = root.parent().unwrap().join("fuera.py");
    let verdict = gate(&root, outside.to_str().unwrap(), "x = 1\n");
    let shown = verdict.report.summary.gate.unwrap().path;
    assert!(!shown.contains('\\') && !shown.contains("?"), "{shown}");
    assert!(shown.ends_with("hard_paths/fuera.py"), "{shown}");
    let proposal = Proposal {
        path: Path::new("app"),
        content: "x = 1\n",
    };
    let folder = check(&root, &Config::default(), &proposal);
    assert!(matches!(folder, Err(GateError::IsDirectory(_))));
}

#[test]
fn virtualenvs_and_site_packages_are_not_walked() {
    let root = project(
        "hard_venv",
        &[
            ("env/pyvenv.cfg", "home = C:\\Python\n"),
            ("env/Lib/site-packages/dep/m.py", &long_py("dep", 80)),
            ("otro/Lib/site-packages/m.py", &long_py("dep", 80)),
            ("app.py", "x = 1\n"),
        ],
    );
    let report = scan(&root, &Config::default()).unwrap();
    assert_eq!(report.summary.files_scanned, 1);
}

#[test]
fn huge_proposals_are_only_measured_by_their_lines() {
    let root = project("hard_huge", &[]);
    let huge: String = (0..120_000)
        .map(|i| format!("def f{i}(a):\n    return a + {i}\n"))
        .collect();
    let verdict = gate(&root, "m.py", &huge);
    assert_eq!(ids(&verdict), ["ARGUS-BLOAT-001"]);
    assert_eq!(verdict.report.summary.files_generated, 1);
    let minified = format!("var a = [{}];\n", "1, ".repeat(1_200_000));
    let verdict = gate(&root, "bundle.js", &minified);
    assert!(!verdict.blocked);
    assert_eq!(verdict.report.summary.files_generated, 1);
}

#[test]
fn anonymous_functions_are_named_in_lowercase_mid_sentence() {
    let body: String = (0..14)
        .map(|i| format!("  if (x === {i}) {{ return {i}; }}\n"))
        .collect();
    let source = format!("export const f = [1].map((x) => {{\n{body}  return 0;\n}});\n");
    let root = project("hard_lower", &[]);
    let text = messages(&gate(&root, "src/app.ts", &source));
    assert!(text.contains("de la función anónima"), "{text}");
    assert!(!text.contains("de La función"), "{text}");
}

#[test]
fn repeated_specifiers_are_cited_once() {
    let root = project("hard_specifiers", &[]);
    let source =
        "import { a } from '../lib/api';\nexport { b } from '../lib/api';\n\nexport const c = a;\n";
    let verdict = gate(&root, "src/x.ts", source);
    let text = messages(&verdict);
    assert_eq!(text.matches("`../lib/api`").count(), 1, "{text}");
}
