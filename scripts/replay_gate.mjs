#!/usr/bin/env node
// Repite ediciones reales de un repositorio git a través de la puerta de Argus (`argus check`).
//
// Uso: node scripts/replay_gate.mjs <argus.exe> <repo git> [--commits N] [--out informe.json]
//                                    [--tmp DIR] [--no-timing]
//
// Para cada uno de los N últimos commits no merge que tocan .py/.js/.jsx/.ts/.tsx/.mjs/.cjs se
// extrae el árbol del padre con `git archive <padre> | tar -x` a una carpeta temporal y cada archivo
// añadido o modificado se propone con su contenido del commit:
//   argus check <tmp>/<ruta> --root <tmp> --format agent   (contenido por stdin; 0/1/2)
// El repositorio solo se lee: nunca se hace checkout, worktree ni nada que escriba en él.
//
// El informe es determinista salvo las latencias; `--no-timing` las omite para poder comparar dos
// ejecuciones byte a byte. Sale con 0 si todo se pudo evaluar, 1 si alguna llamada a argus falló o
// dio un veredicto incoherente con su JSON, y 2 ante un error de uso o del entorno.
import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";

const EXTENSIONS = new Set([".py", ".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs"]);
const PATHSPECS = [...EXTENSIONS].map((ext) => `*${ext}`);
const MAX_BUFFER = 512 * 1024 * 1024;
const FIRST_BLOCKED = 20;
const USAGE =
  "uso: replay_gate.mjs <argus.exe> <repo git> [--commits N] [--out informe.json] [--tmp DIR] [--no-timing]";

class Fatal extends Error {}

function parseArgs(argv) {
  const opts = { commits: 40, out: null, tmp: null, timing: true, positional: [] };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    if (arg === "--commits") opts.commits = Number(argv[++i]);
    else if (arg === "--out") opts.out = argv[++i];
    else if (arg === "--tmp") opts.tmp = argv[++i];
    else if (arg === "--no-timing") opts.timing = false;
    else if (arg.startsWith("--")) throw new Fatal(`opción desconocida: ${arg}\n${USAGE}`);
    else opts.positional.push(arg);
  }
  const [exe, repo] = opts.positional;
  if (!exe || !repo || opts.positional.length > 2) throw new Fatal(USAGE);
  if (!Number.isInteger(opts.commits) || opts.commits <= 0) {
    throw new Fatal(`--commits debe ser un entero positivo\n${USAGE}`);
  }
  if (opts.out === undefined || opts.tmp === undefined) throw new Fatal(USAGE);
  return { ...opts, exe: resolve(exe), repo: resolve(repo) };
}

function git(repo, args) {
  const res = spawnSync("git", ["-C", repo, "-c", "core.autocrlf=false", "-c", "core.quotepath=false", ...args], {
    maxBuffer: MAX_BUFFER,
  });
  if (res.error) throw new Fatal(`no se pudo ejecutar git: ${res.error.message}`);
  if (res.status !== 0) {
    throw new Fatal(`git ${args.join(" ")} falló (${res.status}): ${res.stderr.toString().trim()}`);
  }
  return res.stdout;
}

function listCommits(repo, count) {
  const out = git(repo, ["log", "--no-merges", "-n", String(count), "--format=%H", "--", ...PATHSPECS]);
  return out.toString().split("\n").map((s) => s.trim()).filter(Boolean);
}

function parentOf(repo, commit) {
  const [, parent] = git(repo, ["rev-list", "--parents", "-n", "1", commit]).toString().trim().split(/\s+/);
  return parent ?? null;
}

function subjectOf(repo, commit) {
  return git(repo, ["log", "-n", "1", "--format=%s", commit]).toString().trim();
}

/** Archivos añadidos o modificados (sin detección de renombrados), ordenados por ruta. */
function changedFiles(repo, parent, commit) {
  const range = parent ? [parent, commit] : ["--root", commit];
  const out = git(repo, ["diff-tree", "-r", "-z", "--no-commit-id", "--no-renames", "--name-status", ...range]);
  const fields = out.toString("utf8").split("\0");
  const files = [];
  for (let i = 0; i + 1 < fields.length; i += 2) {
    const status = fields[i];
    const path = fields[i + 1];
    if ((status === "A" || status === "M") && EXTENSIONS.has(extname(path).toLowerCase())) files.push(path);
  }
  return files.sort();
}

function tarBinary() {
  if (process.env.ARGUS_TAR) return process.env.ARGUS_TAR;
  const system = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "tar.exe");
  return process.platform === "win32" && existsSync(system) ? system : "tar";
}

/** `git archive <commit> | tar -x -f - -C <dir>` con tuberías de Node (sin shell). */
function extractTree(repo, commit, dir) {
  return new Promise((done, fail) => {
    const archive = spawn("git", ["-C", repo, "-c", "core.autocrlf=false", "archive", "--format=tar", commit]);
    const tar = spawn(tarBinary(), ["-x", "-f", "-", "-C", dir]);
    const errors = { git: "", tar: "" };
    archive.stderr.on("data", (d) => (errors.git += d));
    tar.stderr.on("data", (d) => (errors.tar += d));
    archive.stdout.pipe(tar.stdin);
    let pending = 2;
    const codes = {};
    const finish = (name) => (code) => {
      codes[name] = code;
      if (--pending > 0) return;
      if (codes.git !== 0) fail(new Fatal(`git archive ${commit} falló: ${errors.git.trim()}`));
      else done(codes.tar === 0 ? null : `tar salió con ${codes.tar}: ${errors.tar.trim().slice(0, 300)}`);
    };
    archive.on("error", (e) => fail(new Fatal(`no se pudo ejecutar git: ${e.message}`)));
    tar.on("error", (e) => fail(new Fatal(`no se pudo ejecutar tar (${tarBinary()}): ${e.message}`)));
    archive.on("close", finish("git"));
    tar.on("close", finish("tar"));
  });
}

function argusCommand(exe) {
  const ext = extname(exe).toLowerCase();
  return ext === ".mjs" || ext === ".js" ? [process.execPath, [exe]] : [exe, []];
}

/** Variantes de la carpeta temporal (larga, corta 8.3, con `/` o `\`) para relativizar rutas. */
function tmpPrefixes(dir) {
  const forms = new Set([dir]);
  try {
    forms.add(realpathSync.native(dir));
  } catch {}
  const all = new Set();
  for (const form of forms) {
    for (const variant of [form, form.replaceAll("\\", "/"), form.replaceAll("/", "\\")]) {
      all.add(variant + "/");
      all.add(variant + "\\");
      all.add(variant);
    }
  }
  return [...all].sort((a, b) => b.length - a.length);
}

function relativize(value, prefixes) {
  if (typeof value === "string") {
    let s = value;
    for (const p of prefixes) s = s.split(p).join("");
    return s;
  }
  if (Array.isArray(value)) return value.map((v) => relativize(v, prefixes));
  if (value && typeof value === "object") {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, relativize(v, prefixes)]));
  }
  return value;
}

function runCheck(exe, tmp, path, content) {
  const [cmd, pre] = argusCommand(exe);
  const target = join(tmp, ...path.split("/"));
  const args = [...pre, "check", target, "--root", tmp, "--format", "agent"];
  const start = process.hrtime.bigint();
  const res = spawnSync(cmd, args, { input: content, maxBuffer: MAX_BUFFER });
  const latency = Number(process.hrtime.bigint() - start) / 1e6;
  return { res, latency };
}

function parseReport(stdout, prefixes) {
  try {
    return { report: relativize(JSON.parse(stdout.toString("utf8")), prefixes), error: null };
  } catch (e) {
    return { report: null, error: `JSON no válido en la salida de argus: ${e.message}` };
  }
}

function isBlocking(diag) {
  return diag?.severity === "error" || diag?.severity === "contract";
}

/** Une el veredicto (código de salida) con el JSON y detecta incoherencias entre ambos. */
function evaluate(path, run, prefixes) {
  const { res, latency } = run;
  const entry = { path, outcome: "failed", exit_code: res.status, latency_ms: round(latency) };
  if (res.error) return { ...entry, error: `no se pudo ejecutar argus: ${res.error.message}` };
  if (res.status !== 0 && res.status !== 1) {
    return { ...entry, error: `argus falló (salida ${res.status}): ${res.stderr.toString().trim().slice(0, 500)}` };
  }
  const { report, error } = parseReport(res.stdout, prefixes);
  if (!report) return { ...entry, error };
  const diags = Array.isArray(report.diagnostics) ? report.diagnostics : [];
  const blocking = diags.filter(isBlocking);
  const gate = report.summary?.gate;
  const blocked = res.status === 1;
  const issues = [];
  if (blocked !== blocking.length > 0) issues.push("el código de salida no coincide con los diagnósticos bloqueantes");
  if (gate && typeof gate.blocked === "boolean" && gate.blocked !== blocked) {
    issues.push("summary.gate.blocked no coincide con el código de salida");
  }
  return {
    ...entry,
    outcome: blocked ? "blocked" : "allowed",
    rules: uniqueSorted(diags.map((d) => d.id)),
    blocking_rules: uniqueSorted(blocking.map((d) => d.id)),
    preexisting: gate?.preexisting_issues ?? null,
    ...(issues.length ? { inconsistent: issues } : {}),
    diagnostics: blocking.map((d) => ({
      id: d.id,
      rule: d.rule,
      line_start: d.line_start,
      message: d.message,
      instruction: d.agent_action?.instruction ?? null,
    })),
    warnings: diags.length - blocking.length,
  };
}

function uniqueSorted(values) {
  return [...new Set(values.filter((v) => typeof v === "string"))].sort();
}

function round(ms) {
  return Math.round(ms * 100) / 100;
}

/** Percentil por rango más cercano sobre valores ya ordenados. */
function percentile(sorted, p) {
  if (!sorted.length) return null;
  const rank = Math.max(1, Math.ceil((p / 100) * sorted.length));
  return sorted[Math.min(rank, sorted.length) - 1];
}

async function replayCommit(opts, base, commit, index) {
  const parent = parentOf(opts.repo, commit);
  const files = changedFiles(opts.repo, parent, commit);
  const record = { commit, parent, subject: subjectOf(opts.repo, commit), files: [] };
  if (!files.length) return record;
  const tmp = join(base, `c${String(index).padStart(4, "0")}`);
  mkdirSync(tmp, { recursive: true });
  try {
    if (parent) {
      const warning = await extractTree(opts.repo, parent, tmp);
      if (warning) record.extract_warning = warning;
    }
    const prefixes = tmpPrefixes(tmp);
    for (const path of files) {
      const content = git(opts.repo, ["show", `${commit}:${path}`]);
      record.files.push(evaluate(path, runCheck(opts.exe, tmp, path, content), prefixes));
    }
  } finally {
    rmSync(tmp, { recursive: true, force: true, maxRetries: 3 });
  }
  return record;
}

function byRule(edits) {
  const rules = new Map();
  for (const edit of edits) {
    for (const d of edit.diagnostics ?? []) {
      const entry = rules.get(d.id) ?? { id: d.id, rule: d.rule, blocked_edits: 0, diagnostics: 0, files: new Set() };
      entry.diagnostics += 1;
      entry.files.add(`${edit.commit}:${edit.path}`);
      rules.set(d.id, entry);
    }
  }
  return [...rules.values()]
    .map(({ files, ...rest }) => ({ ...rest, blocked_edits: files.size }))
    .sort((a, b) => b.blocked_edits - a.blocked_edits || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
}

function summarize(opts, commits) {
  const edits = commits.flatMap((c) => c.files.map((f) => ({ ...f, commit: c.commit })));
  const count = (outcome) => edits.filter((e) => e.outcome === outcome).length;
  const blocked = count("blocked");
  const evaluated = blocked + count("allowed");
  const latencies = edits.map((e) => e.latency_ms).sort((a, b) => a - b);
  const summary = {
    commits_analyzed: commits.length,
    edits: edits.length,
    allowed: count("allowed"),
    blocked,
    failed: count("failed"),
    blocked_pct: evaluated ? round((100 * blocked) / evaluated) : 0,
    inconsistent: edits.filter((e) => e.inconsistent).length,
  };
  if (opts.timing) {
    summary.latency_ms = { p50: percentile(latencies, 50), p95: percentile(latencies, 95), max: latencies.at(-1) ?? null };
  }
  const firstBlocked = edits
    .filter((e) => e.outcome === "blocked")
    .slice(0, FIRST_BLOCKED)
    .map((e) => ({ commit: e.commit, path: e.path, diagnostics: e.diagnostics }));
  return { summary, by_rule: byRule(edits), first_blocked: firstBlocked };
}

function stripTiming(commits) {
  return commits.map((c) => ({ ...c, files: c.files.map(({ latency_ms, ...rest }) => rest) }));
}

function printHuman(report) {
  const s = report.summary;
  const lines = [
    `Repositorio: ${report.repo}`,
    `Commits analizados: ${s.commits_analyzed} (pedidos ${report.commits_requested})`,
    `Ediciones: ${s.edits} · permitidas ${s.allowed} · bloqueadas ${s.blocked} (${s.blocked_pct}%) · fallos ${s.failed} · incoherentes ${s.inconsistent}`,
  ];
  if (s.latency_ms) lines.push(`Latencia (ms): p50 ${s.latency_ms.p50} · p95 ${s.latency_ms.p95} · máx ${s.latency_ms.max}`);
  if (report.by_rule.length) lines.push("", "Por regla (ediciones bloqueadas / diagnósticos):");
  for (const r of report.by_rule) lines.push(`  ${r.id} ${r.rule ?? ""}: ${r.blocked_edits} / ${r.diagnostics}`);
  if (report.first_blocked.length) lines.push("", `Primeras ${report.first_blocked.length} bloqueadas:`);
  for (const b of report.first_blocked) {
    lines.push(`  ${b.commit.slice(0, 10)} ${b.path}`);
    for (const d of b.diagnostics) lines.push(`    ${d.id} L${d.line_start}: ${d.message}`);
  }
  const failures = report.commits.flatMap((c) => c.files.filter((f) => f.error || f.inconsistent).map((f) => [c, f]));
  if (failures.length) lines.push("", "Fallos e incoherencias:");
  for (const [c, f] of failures) lines.push(`  ${c.commit.slice(0, 10)} ${f.path}: ${f.error ?? f.inconsistent.join("; ")}`);
  console.log(lines.join("\n"));
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (!existsSync(opts.exe)) throw new Fatal(`no existe el binario de argus: ${opts.exe}`);
  git(opts.repo, ["rev-parse", "--git-dir"]);
  const hashes = listCommits(opts.repo, opts.commits);
  const base = mkdtempSync(join(opts.tmp ? resolve(opts.tmp) : tmpdir(), "argus-replay-"));
  const commits = [];
  try {
    for (const [i, hash] of hashes.entries()) {
      process.stderr.write(`[${i + 1}/${hashes.length}] ${hash.slice(0, 10)}\n`);
      commits.push(await replayCommit(opts, base, hash, i));
    }
  } finally {
    rmSync(base, { recursive: true, force: true, maxRetries: 3 });
  }
  const report = {
    repo: opts.repo.replaceAll("\\", "/"),
    commits_requested: opts.commits,
    ...summarize(opts, commits),
    commits: opts.timing ? commits : stripTiming(commits),
  };
  if (opts.out) writeFileSync(opts.out, JSON.stringify(report, null, 2) + "\n");
  printHuman(report);
  return report.summary.failed > 0 || report.summary.inconsistent > 0 ? 1 : 0;
}

main().then(
  (code) => process.exit(code),
  (e) => {
    console.error(e instanceof Fatal ? e.message : e.stack ?? String(e));
    process.exit(2);
  },
);
