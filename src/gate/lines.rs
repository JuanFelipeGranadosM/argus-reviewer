//! Líneas que una edición añade o modifica, con la misma numeración que `LineIndex` (`\n`, `\r\n` y
//! `\r` terminan línea) y el mismo criterio que `git diff -U0` con `core.autocrlf`: `\r\n` y `\n` son
//! el mismo final. La base sale de git en LF y el árbol de trabajo puede estar en CRLF.
//!
//! Se recortan el prefijo y el sufijo comunes y el resto se alinea con Myers. Si la distancia de
//! edición supera [`MAX_EDIT_DISTANCE`], todo lo que queda entre prefijo y sufijo cuenta como tocado:
//! se marca de más, nunca de menos.

const MAX_EDIT_DISTANCE: usize = 1024;

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
enum Step {
    Keep,
    Insert,
    Delete,
}

/// Rangos inclusivos (base 1) de líneas de `after` añadidas o modificadas respecto a `before`. Un
/// borrado puro marca las líneas que lo rodean.
pub(crate) fn touched(before: &str, after: &str) -> Vec<(u32, u32)> {
    let (prefix, script, _) = script(before, after);
    if script.is_empty() {
        return Vec::new();
    }
    hunks(&script, prefix)
}

/// Para cada línea de `after` (la de índice 0 es la línea 1), la línea de `before` que le
/// corresponde y si la edición la dejó igual. Una línea añadida apunta a la de `before` que la sigue.
pub(crate) fn align(before: &str, after: &str) -> Vec<(u32, bool)> {
    let (prefix, script, suffix) = script(before, after);
    let mut out: Vec<(u32, bool)> = (1..=to_u32(prefix)).map(|line| (line, true)).collect();
    let mut old = to_u32(prefix);
    for step in &script {
        match step {
            Step::Keep => {
                old += 1;
                out.push((old, true));
            }
            Step::Insert => out.push((old + 1, false)),
            Step::Delete => old += 1,
        }
    }
    out.extend((1..=to_u32(suffix)).map(|k| (old + k, true)));
    out
}

/// Longitud del prefijo común, guion de Myers del tramo central y longitud del sufijo común.
fn script(before: &str, after: &str) -> (usize, Vec<Step>, usize) {
    let old = split_lines(before);
    let new = split_lines(after);
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let rest_old = old.get(prefix..).unwrap_or_default();
    let rest_new = new.get(prefix..).unwrap_or_default();
    let suffix = rest_old
        .iter()
        .rev()
        .zip(rest_new.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mid_old = rest_old.get(..rest_old.len() - suffix).unwrap_or_default();
    let mid_new = rest_new.get(..rest_new.len() - suffix).unwrap_or_default();
    let script = myers(mid_old, mid_new).unwrap_or_else(|| {
        let mut steps = vec![Step::Delete; mid_old.len()];
        steps.resize(mid_old.len() + mid_new.len(), Step::Insert);
        steps
    });
    (prefix, script, suffix)
}

/// Lo que se compara de cada línea: su texto sin el `\n` o `\r\n` final y si lo tenía.
type Line<'a> = (&'a str, bool);

fn comparable(line: &str) -> Line<'_> {
    match line.strip_suffix('\n') {
        Some(rest) => (rest.strip_suffix('\r').unwrap_or(rest), true),
        None => (line, false),
    }
}

fn split_lines(text: &str) -> Vec<Line<'_>> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        let ends_line = b == b'\n' || (b == b'\r' && bytes.get(i + 1) != Some(&b'\n'));
        if ends_line {
            lines.extend(text.get(start..=i).map(comparable));
            start = i + 1;
        }
    }
    let rest = text.get(start..).filter(|rest| !rest.is_empty());
    lines.extend(rest.map(comparable));
    lines
}

/// Agrupa los pasos consecutivos que no son `Keep` en rangos de líneas nuevas.
fn hunks(script: &[Step], prefix: usize) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    let mut line = to_u32(prefix) + 1;
    let mut open: Option<(u32, u32)> = None;
    for step in script.iter().chain(std::iter::once(&Step::Keep)) {
        match step {
            Step::Keep => {
                if let Some((start, inserted)) = open.take() {
                    ranges.push(range(start, inserted));
                }
                line += 1;
            }
            Step::Insert => {
                open.get_or_insert((line, 0)).1 += 1;
                line += 1;
            }
            Step::Delete => {
                open.get_or_insert((line, 0));
            }
        }
    }
    ranges
}

fn range(start: u32, inserted: u32) -> (u32, u32) {
    if inserted == 0 {
        let before = start.saturating_sub(1);
        return (before.max(1), before + 1);
    }
    (start, start + inserted - 1)
}

/// Guion mínimo de Myers, o `None` si la distancia supera [`MAX_EDIT_DISTANCE`]. `trace[d]` guarda,
/// para cada diagonal `k` en `-d..=d`, la `x` más lejana alcanzada con `d` ediciones.
fn myers<T: PartialEq>(old: &[T], new: &[T]) -> Option<Vec<Step>> {
    let (n, m) = (to_i64(old.len()), to_i64(new.len()));
    let limit = to_i64(MAX_EDIT_DISTANCE.min(old.len() + new.len()));
    let mut trace: Vec<Vec<i64>> = Vec::new();
    for d in 0..=limit {
        let mut row = vec![0; usize::try_from(2 * d + 1).unwrap_or_default()];
        let mut done = false;
        for k in (-d..=d).step_by(2) {
            let mut x = if d == 0 {
                0
            } else {
                let prev = trace.last().map(Vec::as_slice).unwrap_or_default();
                if goes_down(prev, d, k) {
                    at(prev, d - 1, k + 1)
                } else {
                    at(prev, d - 1, k - 1) + 1
                }
            };
            while x < n && x - k < m && same(old, new, x, x - k) {
                x += 1;
            }
            if let Some(slot) = usize::try_from(k + d).ok().and_then(|i| row.get_mut(i)) {
                *slot = x;
            }
            done |= x >= n && x - k >= m;
        }
        trace.push(row);
        if done {
            return Some(backtrack(&trace, n, m));
        }
    }
    None
}

fn backtrack(trace: &[Vec<i64>], n: i64, m: i64) -> Vec<Step> {
    let mut steps = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..to_i64(trace.len())).rev() {
        let prev = trace
            .get(usize::try_from(d - 1).unwrap_or_default())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let k = x - y;
        let down = goes_down(prev, d, k);
        let prev_k = if down { k + 1 } else { k - 1 };
        let prev_x = at(prev, d - 1, prev_k);
        let prev_y = prev_x - prev_k;
        let (from_x, from_y) = if down {
            (prev_x, prev_y + 1)
        } else {
            (prev_x + 1, prev_y)
        };
        while x > from_x && y > from_y {
            steps.push(Step::Keep);
            x -= 1;
            y -= 1;
        }
        steps.push(if down { Step::Insert } else { Step::Delete });
        (x, y) = (prev_x, prev_y);
    }
    steps.extend((0..x.max(0)).map(|_| Step::Keep));
    steps.reverse();
    steps
}

/// En el paso `d`, la diagonal `k` se alcanza bajando (inserción) desde `k + 1` o yendo a la derecha
/// (borrado) desde `k - 1`, la que llegue más lejos.
fn goes_down(prev: &[i64], d: i64, k: i64) -> bool {
    k == -d || (k != d && at(prev, d - 1, k - 1) < at(prev, d - 1, k + 1))
}

fn at(row: &[i64], d: i64, k: i64) -> i64 {
    usize::try_from(k + d)
        .ok()
        .and_then(|i| row.get(i))
        .copied()
        .unwrap_or_default()
}

fn same<T: PartialEq>(old: &[T], new: &[T], x: i64, y: i64) -> bool {
    let a = usize::try_from(x).ok().and_then(|i| old.get(i));
    let b = usize::try_from(y).ok().and_then(|i| new.get(i));
    a.is_some() && a == b
}

fn to_i64(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests;
