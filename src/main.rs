use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use argus_reviewer::arena::Language;
use argus_reviewer::clones::cache;
use argus_reviewer::config::Config;
use argus_reviewer::context::{self, context};
use argus_reviewer::gate::{self, Proposal};
use argus_reviewer::hooks::claude;
use argus_reviewer::lexer::lex_file;
use argus_reviewer::reporters::{agent, human, Report};
use argus_reviewer::scan::{diff, scan};
use clap::{Parser, Subcommand, ValueEnum};

/// Código de salida: 0 sin errores bloqueantes, 1 con errores bloqueantes, 2 fallo de la herramienta.
const EXIT_BLOCKING: u8 = 1;
const EXIT_TOOL_FAILURE: u8 = 2;

#[derive(Parser)]
#[command(
    name = "argus",
    version,
    about = "Auditoría estática determinista para código generado por agentes"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Audita un proyecto o archivo. Sale con código 1 si hay errores bloqueantes.
    Scan {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long, value_enum, default_value_t = Format::Human)]
        format: Format,
        /// Archivo de configuración; por defecto el `.argus.toml` más cercano a `<path>`.
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Audita solo lo que cambió desde `--base` (por defecto `HEAD`: lo pendiente de commit) y lista
    /// solo los problemas nuevos o empeorados. Sale con código 1 si alguno es bloqueante.
    Diff {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Revisión de referencia; se compara con su ancestro común con `HEAD` (p. ej. `main`).
        #[arg(long, default_value = "HEAD")]
        base: String,
        #[arg(long, value_enum, default_value_t = Format::Human)]
        format: Format,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Evalúa el contenido propuesto para un archivo (leído de la entrada estándar) frente al actual.
    /// Sale con código 1 si la edición introduce o empeora un problema bloqueante.
    Check {
        /// Archivo que se escribiría; si es relativo, respecto a `--root`.
        path: PathBuf,
        /// Raíz del proyecto (índice de módulos y `.argus.toml`).
        #[arg(long, default_value = ".")]
        root: PathBuf,
        #[arg(long, value_enum, default_value_t = Format::Human)]
        format: Format,
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Mapa compacto de un archivo o carpeta para el agente: presupuestos, funciones y auxiliares
    /// exportadas reutilizables.
    Contexto {
        path: PathBuf,
        /// Raíz del proyecto; por defecto la carpeta indicada o la del archivo.
        #[arg(long)]
        root: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = Format::Human)]
        format: Format,
        #[arg(long, default_value_t = 60)]
        max_lines: usize,
    },
    /// Hook de un agente: lee su evento JSON por la entrada estándar y responde en su formato. Sale
    /// siempre con 0; un fallo interno se avisa por stderr y no bloquea (salvo `[gate] fail_open`).
    Hook { agent: Agent, event: HookEvent },
    /// Vuelca los tokens de un archivo (herramienta de desarrollo de los lexers).
    #[command(hide = true)]
    Tokens { path: PathBuf },
}

#[derive(Copy, Clone, ValueEnum)]
enum Format {
    Human,
    /// JSON determinista para agentes y harness.
    Agent,
}

#[derive(Copy, Clone, ValueEnum)]
enum Agent {
    /// Claude Code.
    Claude,
}

#[derive(Copy, Clone, ValueEnum)]
enum HookEvent {
    /// `PreToolUse` de `Write|Edit|MultiEdit`: deniega lo que la edición introduce o empeora.
    Pre,
    /// `Stop`: `argus diff` de los archivos editados en el turno, contra el commit con el que empezó.
    Stop,
    /// `SessionStart`: mapa de contexto del proyecto y reglas de la puerta.
    Session,
    /// `UserPromptSubmit`: empieza un turno nuevo; el de un turno interrumpido no se arrastra.
    Prompt,
    /// `PostToolUse` de `Write|Edit|MultiEdit`: el formateador que declara el proyecto.
    Format,
}

/// Pila del hilo de trabajo: el parser y los recorridos del árbol son recursivos y la pila de 1 MiB
/// del hilo principal de Windows no basta en debug para el anidamiento máximo que admite el parser.
const WORKER_STACK: usize = 256 * 1024 * 1024;

fn main() -> ExitCode {
    let worker = std::thread::Builder::new()
        .stack_size(WORKER_STACK)
        .spawn(run);
    match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(code)) => code,
        _ => tool_failure("fallo interno"),
    }
}

fn run() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) if is_hook_invocation() && err.use_stderr() => {
            eprintln!("argus: hook mal configurado; se permite sin revisar: {err}");
            return ExitCode::SUCCESS;
        }
        Err(err) => err.exit(),
    };
    match cli.command {
        Command::Scan {
            path,
            format,
            config,
        } => run_scan(&path, format, config.as_deref(), None),
        Command::Diff {
            path,
            base,
            format,
            config,
        } => run_scan(&path, format, config.as_deref(), Some(&base)),
        Command::Check {
            path,
            root,
            format,
            config,
        } => run_check(&path, &root, format, config.as_deref()),
        Command::Contexto {
            path,
            root,
            format,
            max_lines,
        } => run_context(&path, root.as_deref(), format, max_lines),
        Command::Hook { agent, event } => run_hook(agent, event),
        Command::Tokens { path } => dump_tokens(&path),
    }
}

/// `argus hook ...`: un error de argumentos no puede salir con 2, que Claude Code toma como denegar.
fn is_hook_invocation() -> bool {
    std::env::args().nth(1).is_some_and(|arg| arg == "hook")
}

/// Escribe en stdout sin entrar en pánico si se cerró la tubería (`argus scan | head`).
fn emit(text: &str) {
    let _ = writeln!(std::io::stdout(), "{text}");
}

fn run_hook(agent: Agent, event: HookEvent) -> ExitCode {
    enable_cache();
    let input = match std::io::read_to_string(std::io::stdin()) {
        Ok(input) => input,
        Err(err) => {
            eprintln!("argus: no se pudo leer el evento del hook: {err}");
            return ExitCode::SUCCESS;
        }
    };
    let response = match (agent, event) {
        (Agent::Claude, HookEvent::Pre) => claude::run(claude::Event::Pre, &input),
        (Agent::Claude, HookEvent::Stop) => claude::run(claude::Event::Stop, &input),
        (Agent::Claude, HookEvent::Session) => claude::run(claude::Event::SessionStart, &input),
        (Agent::Claude, HookEvent::Prompt) => claude::run(claude::Event::UserPromptSubmit, &input),
        (Agent::Claude, HookEvent::Format) => claude::run(claude::Event::PostToolUse, &input),
    };
    if let Some(warning) = response.warning {
        eprintln!("{warning}");
    }
    if let Some(output) = response.stdout {
        emit(&output);
    }
    ExitCode::SUCCESS
}

fn run_context(path: &Path, root: Option<&Path>, format: Format, max_lines: usize) -> ExitCode {
    let root = match root {
        Some(root) => root.to_path_buf(),
        None if path.is_dir() => path.to_path_buf(),
        None => path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
    };
    let config = match Config::discover(&root, None) {
        Ok(config) => config,
        Err(err) => return tool_failure(err),
    };
    let map = match context(&root, path, &config, max_lines) {
        Ok(map) => map,
        Err(err) => return tool_failure(err),
    };
    let output = match format {
        Format::Human => context::render_human(&map),
        Format::Agent => match context::render_agent(&map) {
            Ok(json) => json,
            Err(err) => return tool_failure(err),
        },
    };
    emit(&output);
    ExitCode::SUCCESS
}

fn tool_failure(message: impl std::fmt::Display) -> ExitCode {
    eprintln!("argus: {message}");
    ExitCode::from(EXIT_TOOL_FAILURE)
}

/// `base` es `None` para `scan` (todo el proyecto) y la revisión de referencia para `diff`.
fn run_scan(path: &Path, format: Format, config: Option<&Path>, base: Option<&str>) -> ExitCode {
    let config = match Config::discover_upward(path, config) {
        Ok(config) => config.noticed(),
        Err(err) => return tool_failure(err),
    };
    let result = match base {
        Some(base) => diff(path, &config, base),
        None => scan(path, &config),
    };
    let report = match result {
        Ok(report) => report,
        Err(err) => return tool_failure(err),
    };
    match render(&report, format) {
        Ok(output) => emit(&output),
        Err(code) => return code,
    }
    if report.has_blocking_issues() {
        ExitCode::from(EXIT_BLOCKING)
    } else {
        ExitCode::SUCCESS
    }
}

fn render(report: &Report, format: Format) -> Result<String, ExitCode> {
    match format {
        Format::Human => {
            let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
            Ok(human::render(report, color))
        }
        Format::Agent => agent::render(report).map_err(tool_failure),
    }
}

fn run_check(path: &Path, root: &Path, format: Format, config: Option<&Path>) -> ExitCode {
    enable_cache();
    let config = match Config::discover(root, config) {
        Ok(config) => config.noticed(),
        Err(err) => return tool_failure(err),
    };
    let content = match std::io::read_to_string(std::io::stdin()) {
        Ok(content) => content,
        Err(err) => return tool_failure(format!("no se pudo leer la entrada estándar: {err}")),
    };
    let proposal = Proposal {
        path,
        content: &content,
    };
    let verdict = match gate::check(root, &config, &proposal) {
        Ok(verdict) => verdict,
        Err(err) => return tool_failure(err),
    };
    match render(&verdict.report, format) {
        Ok(output) => emit(&output),
        Err(code) => return code,
    }
    if matches!(format, Format::Human) {
        let decision = if verdict.blocked {
            "Edición denegada: introduce o empeora problemas bloqueantes"
        } else {
            "Edición permitida"
        };
        emit(&format!(
            "{decision} · {} problemas previos sin listar",
            verdict.preexisting
        ));
    }
    if verdict.blocked {
        ExitCode::from(EXIT_BLOCKING)
    } else {
        ExitCode::SUCCESS
    }
}

fn enable_cache() {
    if let Some(dir) = cache::default_dir() {
        cache::enable(dir);
    }
}

fn dump_tokens(path: &Path) -> ExitCode {
    let source = match std::fs::read_to_string(path) {
        Ok(source) => source,
        Err(err) => return tool_failure(format!("no se pudo leer {}: {err}", path.display())),
    };
    let Some(language) = Language::from_path(path) else {
        return tool_failure(format!("{}: extensión no soportada", path.display()));
    };
    let lexed = match lex_file(&source, language, path) {
        Ok(lexed) => lexed,
        Err(err) => return tool_failure(format!("{}: {err}", path.display())),
    };
    for token in &lexed.tokens {
        let range = token.range;
        emit(&format!(
            "{}..{} {:?} {:?}",
            range.start,
            range.end,
            token.kind,
            token.text(&source)
        ));
    }
    for error in &lexed.errors {
        eprintln!(
            "{}..{} error: {}",
            error.range.start, error.range.end, error.kind
        );
    }
    if lexed.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
