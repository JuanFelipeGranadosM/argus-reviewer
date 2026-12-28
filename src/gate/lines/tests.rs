use super::*;

fn text(lines: &[&str]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

#[test]
fn alignment_maps_each_new_line_to_its_old_one() {
    let before = text(&["a", "b", "c", "d"]);
    let after = text(&["a", "x", "b", "c", "y", "d"]);
    assert_eq!(
        align(&before, &after),
        [
            (1, true),
            (2, false),
            (2, true),
            (3, true),
            (4, false),
            (4, true)
        ]
    );
}

#[test]
fn identical_texts_touch_nothing() {
    assert!(touched("a\nb\n", "a\nb\n").is_empty());
    assert!(touched("", "").is_empty());
}

#[test]
fn a_new_file_is_touched_everywhere() {
    assert_eq!(touched("", "a\nb\nc"), [(1, 3)]);
}

#[test]
fn two_separate_changes_do_not_mark_the_middle() {
    let before = text(&["a", "b", "c", "d", "e", "f", "g"]);
    let after = text(&["a", "B", "c", "d", "e", "F", "g"]);
    assert_eq!(touched(&before, &after), [(2, 2), (6, 6)]);
}

#[test]
fn insertions_and_deletions_follow_git() {
    let before = text(&["a", "b", "c", "d"]);
    assert_eq!(
        touched(&before, &text(&["a", "x", "y", "b", "c", "d"])),
        [(2, 3)]
    );
    assert_eq!(touched(&before, &text(&["a", "c", "d"])), [(1, 2)]);
    assert_eq!(touched(&before, &text(&["b", "c", "d"])), [(1, 1)]);
    assert_eq!(
        touched(&before, &text(&["a", "b", "c", "d", "e"])),
        [(5, 5)]
    );
}

#[test]
fn line_endings_match_the_line_index() {
    assert_eq!(touched("a\r\nb\r\nc\r\n", "a\r\nB\r\nc\r\n"), [(2, 2)]);
    assert_eq!(touched("a\rb\rc", "a\rb\rC"), [(3, 3)]);
    assert_eq!(touched("a\n", "a"), [(1, 1)]);
}

#[test]
fn crlf_and_lf_are_the_same_ending() {
    assert!(touched("a\nb\n", "a\r\nb\r\n").is_empty());
    assert!(touched("a\r\nb\n", "a\nb\r\n").is_empty());
    assert_eq!(touched("a\nb\nc\n", "a\r\nB\r\nc\r\n"), [(2, 2)]);
    assert_eq!(
        align("a\nb\n", "x\r\na\r\nb\r\n"),
        [(1, false), (1, true), (2, true)]
    );
}

#[test]
fn interleaved_edits_are_minimal() {
    let before = text(&["1", "2", "3", "4", "5", "6", "7", "8"]);
    let after = text(&["1", "x", "3", "4", "y", "z", "6", "7", "8", "w"]);
    assert_eq!(touched(&before, &after), [(2, 2), (5, 6), (10, 10)]);
}

fn lcs(a: &[&str], b: &[&str]) -> usize {
    let mut row = vec![0usize; b.len() + 1];
    for x in a {
        let mut diag = 0;
        for (j, y) in b.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = if x == y { diag + 1 } else { up.max(row[j]) };
            diag = up;
        }
    }
    row[b.len()]
}

#[test]
fn myers_script_is_minimal_and_rebuilds_the_new_text() {
    fn next(seed: &mut u32) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed
    }
    fn pick(seed: &mut u32) -> Vec<&'static str> {
        let len = next(seed) % 9;
        (0..len)
            .map(|_| ["a", "b", "c", "d"][(next(seed) % 4) as usize])
            .collect()
    }
    let mut seed = 0x2545_f491_u32;
    for _ in 0..300 {
        let (old, new) = (pick(&mut seed), pick(&mut seed));
        let script = myers(&old, &new).unwrap();
        let edits = script.iter().filter(|s| **s != Step::Keep).count();
        assert_eq!(edits, old.len() + new.len() - 2 * lcs(&old, &new));
        let (mut x, mut rebuilt) = (0, Vec::new());
        for step in &script {
            match step {
                Step::Keep => {
                    rebuilt.push(old[x]);
                    x += 1;
                }
                Step::Insert => rebuilt.push(new[rebuilt.len()]),
                Step::Delete => x += 1,
            }
        }
        assert_eq!((x, rebuilt), (old.len(), new.clone()));
    }
}
