use super::*;

#[test]
fn batch_output_is_split_by_declared_sizes() {
    let output = b"aa blob 6\na\nb\nc\n\nx.py missing\nbb blob 2\n\xff\xfe\ncc blob 0\n\n";
    assert_eq!(
        parse_batch(output),
        [
            Some("a\nb\nc\n".to_owned()),
            None,
            None,
            Some(String::new())
        ]
    );
}

#[test]
fn diff_headers_hunks_and_renames_are_read() {
    let diff = "\
diff --git a/src/a.ts b/src/a.ts
index 1..2 100644
--- a/src/a.ts
+++ b/src/a.ts
@@ -3 +3,2 @@ function f() {
-  x;
+  ++i;
+++j;
@@ -10,2 +11,0 @@
diff --git a/viejo.py b/nuevo.py
similarity index 90%
rename from viejo.py
rename to nuevo.py
--- a/viejo.py
+++ b/nuevo.py
@@ -1 +1 @@
-a = 1
+a = 2
diff --git a/creado.py b/creado.py
new file mode 100644
--- /dev/null
+++ b/creado.py
@@ -0,0 +1,3 @@
diff --git a/borrado.py b/borrado.py
deleted file mode 100644
--- a/borrado.py
+++ /dev/null
@@ -1,2 +0,0 @@
diff --git a/movido.py b/destino.py
similarity index 100%
rename from movido.py
rename to destino.py
";
    let changes = parse_diff(diff);
    type Row<'a> = (&'a str, Option<&'a str>, Vec<(u32, u32)>);
    let summary: Vec<Row> = changes
        .iter()
        .map(|c| {
            let lines = c.lines.clone().unwrap_or_default();
            (c.path.as_str(), c.base_path.as_deref(), lines)
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("src/a.ts", Some("src/a.ts"), vec![(3, 4), (11, 12)]),
            ("nuevo.py", Some("viejo.py"), vec![(1, 1)]),
            ("creado.py", None, vec![(1, 3)]),
            ("destino.py", Some("movido.py"), vec![]),
        ]
    );
}

#[test]
fn paths_with_spaces_lose_the_tab_git_appends() {
    let diff = "diff --git a/ma in.js b/ma in.js\nindex 1..2 100644\n--- a/ma in.js\t\n+++ b/ma in.js\t\n@@ -1 +1 @@\n";
    let changes = parse_diff(diff);
    let paths: Vec<(&str, Option<&str>)> = changes
        .iter()
        .map(|c| (c.path.as_str(), c.base_path.as_deref()))
        .collect();
    assert_eq!(paths, [("ma in.js", Some("ma in.js"))]);
}
