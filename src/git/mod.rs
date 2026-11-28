//! Integración mínima con git para el modo incremental: se ejecuta el binario `git` y se lee su salida.
//!
//! Las opciones de cada llamada fijan el formato (prefijos, color, renombres, rutas sin escapar) para
//! no depender de la configuración del usuario.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("no se pudo ejecutar git: {0}")]
    Spawn(std::io::Error),
    #[error("`git {args}` falló: {stderr}")]
    Failed { args: String, stderr: String },
}

/// Un archivo distinto en el árbol de trabajo respecto a la base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Ruta actual, relativa a la raíz del repositorio y con `/`.
    pub path: String,
    /// Ruta en la base (distinta si se renombró); `None` si el archivo es nuevo.
    pub base_path: Option<String>,
    /// Líneas añadidas o modificadas (rangos inclusivos); `None` si todo el archivo es nuevo.
    pub lines: Option<Vec<(u32, u32)>>,
}

pub struct Repo {
    root: PathBuf,
}

impl Repo {
    /// Repositorio que contiene `dir`.
    pub fn discover(dir: &Path) -> Result<Self, GitError> {
        let root = run(dir, &["rev-parse", "--show-toplevel"])?;
        Ok(Self {
            root: PathBuf::from(root.trim()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Commit desde el que se mide el cambio: el ancestro común de `rev` y `HEAD`. Con `HEAD` es el
    /// propio `HEAD`; con `main` es donde la rama actual se separó de `main`.
    ///
    /// En un repositorio aún sin commits, `HEAD` es el árbol vacío: todo lo que hay es nuevo.
    pub fn merge_base(&self, rev: &str) -> Result<String, GitError> {
        match run(&self.root, &["merge-base", rev, "HEAD"]) {
            Ok(base) => Ok(base.trim().to_owned()),
            Err(err) if rev == "HEAD" && self.unborn() => self.empty_tree().map_err(|_| err),
            Err(err) => Err(err),
        }
    }

    /// El commit que nombra `rev`, si existe.
    pub fn commit(&self, rev: &str) -> Result<String, GitError> {
        let spec = format!("{rev}^{{commit}}");
        run(&self.root, &["rev-parse", "--verify", "--quiet", &spec]).map(|c| c.trim().to_owned())
    }

    /// El árbol vacío: la base de un repositorio que aún no tenía commits.
    pub fn empty_tree(&self) -> Result<String, GitError> {
        run(&self.root, &["hash-object", "-t", "tree", "--stdin"]).map(|t| t.trim().to_owned())
    }

    /// El commit de `HEAD`, o `None` en un repositorio aún sin commits.
    pub fn head(&self) -> Option<String> {
        let head = run(&self.root, &["rev-parse", "--verify", "--quiet", "HEAD"]).ok()?;
        Some(head.trim().to_owned()).filter(|h| !h.is_empty())
    }

    fn unborn(&self) -> bool {
        run(&self.root, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_err()
    }

    /// Archivos modificados, renombrados o nuevos (con seguimiento o sin él) desde `base`.
    pub fn changes(&self, base: &str) -> Result<Vec<Change>, GitError> {
        let diff = run(
            &self.root,
            &[
                "-c",
                "core.quotepath=off",
                "diff",
                "-U0",
                "-M",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                "--src-prefix=a/",
                "--dst-prefix=b/",
                base,
            ],
        )?;
        let mut changes = parse_diff(&diff);
        let untracked = run(
            &self.root,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        changes.extend(
            untracked
                .split('\0')
                .filter(|p| !p.is_empty())
                .map(|path| Change {
                    path: path.to_owned(),
                    base_path: None,
                    lines: None,
                }),
        );
        changes.sort_by(|a, b| a.path.cmp(&b.path));
        changes.dedup_by(|a, b| a.path == b.path);
        Ok(changes)
    }

    /// Rutas de `base` que ya no existen con ese nombre: archivos borrados y orígenes de renombrados.
    pub fn removed(&self, base: &str) -> Result<Vec<String>, GitError> {
        self.gone(base, "--diff-filter=DR")
    }

    /// Rutas de `base` borradas sin que git vea a dónde fueron (sin un renombrado en el índice).
    pub fn deleted(&self, base: &str) -> Result<Vec<String>, GitError> {
        self.gone(base, "--diff-filter=D")
    }

    fn gone(&self, base: &str, filter: &str) -> Result<Vec<String>, GitError> {
        let status = run(
            &self.root,
            &[
                "-c",
                "core.quotepath=off",
                "diff",
                "--name-status",
                "-z",
                "-M",
                filter,
                "--no-ext-diff",
                base,
            ],
        )?;
        let mut fields = status.split('\0').filter(|f| !f.is_empty());
        let mut removed = Vec::new();
        while let (Some(kind), Some(path)) = (fields.next(), fields.next()) {
            if kind.starts_with('R') {
                fields.next();
            }
            removed.push(path.to_owned());
        }
        Ok(removed)
    }

    /// Contenido en `base` de cada ruta, con un solo proceso `git cat-file --batch`. Las rutas que no
    /// existen allí o no son UTF-8 no aparecen en el resultado.
    pub fn read_all(
        &self,
        base: &str,
        paths: &[&str],
    ) -> Result<BTreeMap<String, String>, GitError> {
        if paths.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut child = Command::new("git")
            .args(["cat-file", "--batch"])
            .current_dir(&self.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(GitError::Spawn)?;
        let request: String = paths.iter().map(|p| format!("{base}:{p}\n")).collect();
        let mut stdin = child.stdin.take();
        let writer = std::thread::spawn(move || {
            stdin
                .as_mut()
                .map(|pipe| pipe.write_all(request.as_bytes()))
        });
        let mut output = Vec::new();
        if let Some(mut stdout) = child.stdout.take() {
            stdout.read_to_end(&mut output).map_err(GitError::Spawn)?;
        }
        let _ = writer.join();
        child.wait().map_err(GitError::Spawn)?;
        Ok(paths
            .iter()
            .zip(parse_batch(&output))
            .filter_map(|(path, text)| Some(((*path).to_owned(), text?)))
            .collect())
    }
}

/// Respuestas de `cat-file --batch`, en orden: `<oid> <tipo> <tamaño>\n<contenido>\n` o
/// `<objeto> missing\n`.
fn parse_batch(mut output: &[u8]) -> Vec<Option<String>> {
    let mut texts = Vec::new();
    while let Some(eol) = output.iter().position(|&b| b == b'\n') {
        let header = String::from_utf8_lossy(output.get(..eol).unwrap_or_default()).into_owned();
        output = output.get(eol + 1..).unwrap_or_default();
        let size = header
            .rsplit(' ')
            .next()
            .and_then(|s| s.parse::<usize>().ok());
        let Some(size) = size.filter(|_| !header.ends_with(" missing")) else {
            texts.push(None);
            continue;
        };
        let body = output.get(..size).unwrap_or_default();
        texts.push(String::from_utf8(body.to_vec()).ok());
        output = output.get(size + 1..).unwrap_or_default();
    }
    texts
}

/// Lo que git ignora bajo `dir` sin seguirlo (`.gitignore`, `info/exclude` y la exclusión global),
/// con rutas relativas a `dir`: una carpeta ignorada entera sale como `carpeta/`, y `./` si lo
/// ignorado es la propia `dir`.
pub fn ignored(dir: &Path) -> Result<String, GitError> {
    run(
        dir,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
    )
}

fn run(dir: &Path, args: &[&str]) -> Result<String, GitError> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(GitError::Spawn)?;
    if !output.status.success() {
        return Err(GitError::Failed {
            args: args.join(" "),
            stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        });
    }
    String::from_utf8(output.stdout).map_err(|err| GitError::Failed {
        args: args.join(" "),
        stderr: format!("salida no UTF-8: {err}"),
    })
}

/// Lee un `git diff -U0`. Las cabeceras solo se interpretan antes del primer `@@` de cada archivo:
/// dentro de un hunk, una línea añadida `++i;` se ve como `+++i;` y no es una cabecera.
fn parse_diff(diff: &str) -> Vec<Change> {
    let mut changes = Vec::new();
    let mut current: Option<Change> = None;
    let mut in_header = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            changes.extend(current.take());
            current = Some(Change {
                path: String::new(),
                base_path: None,
                lines: Some(Vec::new()),
            });
            in_header = true;
            continue;
        }
        let Some(change) = current.as_mut() else {
            continue;
        };
        if let Some(hunk) = line.strip_prefix("@@ ") {
            in_header = false;
            if let (Some(range), Some(lines)) = (added_range(hunk), change.lines.as_mut()) {
                lines.push(range);
            }
        } else if in_header {
            read_header(line, change);
        }
    }
    changes.extend(current);
    changes.retain(|c| !c.path.is_empty());
    changes
}

/// Un renombrado sin cambios no tiene `---`/`+++`: sus rutas van en `rename from`/`rename to`.
fn read_header(line: &str, change: &mut Change) {
    if let Some(old) = line.strip_prefix("rename from ") {
        change.base_path = Some(unquote(old));
    } else if let Some(new) = line.strip_prefix("rename to ") {
        change.path = unquote(new);
    } else if let Some(old) = line.strip_prefix("--- ") {
        change.base_path = old.strip_prefix("a/").map(unquote);
    } else if let Some(new) = line.strip_prefix("+++ ") {
        change.path = new.strip_prefix("b/").map(unquote).unwrap_or_default();
    }
}

/// Git añade un tabulador tras las rutas con espacios en las cabeceras `---`/`+++`.
fn unquote(path: &str) -> String {
    let path = path.strip_suffix('\t').unwrap_or(path);
    path.trim_matches('"').to_owned()
}

/// Rango añadido de `-a,b +c,d @@`. Con `d = 0` solo se borró: se marcan las líneas que lo rodean.
fn added_range(hunk: &str) -> Option<(u32, u32)> {
    let plus = hunk
        .split_whitespace()
        .find_map(|part| part.strip_prefix('+'))?;
    let (start, count) = match plus.split_once(',') {
        Some((start, count)) => (start.parse::<u32>().ok()?, count.parse::<u32>().ok()?),
        None => (plus.parse::<u32>().ok()?, 1),
    };
    if count == 0 {
        return Some((start.max(1), start.saturating_add(1)));
    }
    Some((start, start.saturating_add(count - 1)))
}

#[cfg(test)]
mod tests;
