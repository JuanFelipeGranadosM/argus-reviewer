use super::*;

#[test]
fn missing_keys_take_defaults() {
    let config = Config::parse("[budgets]\nmax_file_lines = 300\n", Path::new("t")).unwrap();
    assert_eq!(config.budgets.max_file_lines, 300);
    assert_eq!(config.budgets.max_function_lines, 60);
}

#[test]
fn user_excludes_add_to_builtin_ones() {
    let config = Config::parse("[general]\nexclude = [\"pkg\"]\n", Path::new("t")).unwrap();
    let all = config.general.all_excludes();
    assert!(all.iter().any(|e| e == "node_modules"));
    assert!(all.iter().any(|e| e == "pkg"));
}

#[test]
fn spec_example_sections_are_accepted() {
    let text = "[clones]\nenabled = true\n[typing]\nforbid_ts_explicit_any = true\n";
    assert!(Config::parse(text, Path::new("t")).is_ok());
}

#[test]
fn typing_and_security_switches_are_read() {
    let text = "[typing]
forbid_ts_explicit_any = false
[security]
forbid_dynamic_eval = false
";
    let config = Config::parse(text, Path::new("t")).unwrap();
    assert!(!config.typing.forbid_ts_explicit_any);
    assert!(config.typing.require_python_param_types);
    assert!(!config.security.forbid_dynamic_eval);
    assert!(config.security.forbid_empty_catch);
}

#[test]
fn rule_levels_and_style_are_read_and_unknown_ids_rejected() {
    let text =
        "[rules]\n\"ARGUS-IDIOM-002\" = \"off\"\n[style]\njs_function_naming = \"camelCase\"\n";
    let config = Config::parse(text, Path::new("t")).unwrap();
    assert_eq!(config.rules.get("ARGUS-IDIOM-002"), Some(&Level::Off));
    assert_eq!(config.style.js_function_naming, Naming::CamelCase);
    assert_eq!(config.style.python_function_naming, Naming::Auto);
    let typo = Config::parse("[rules]\n\"ARGUS-IDIOM-999\" = \"off\"\n", Path::new("t"));
    assert!(matches!(typo, Err(ConfigError::UnknownRule { .. })));
}

#[test]
fn gate_section_is_read() {
    assert!(Config::default().gate.enabled);
    let config = Config::parse("[gate]\nfail_open = false\n", Path::new("t")).unwrap();
    assert!(config.gate.enabled);
    assert!(!config.gate.fail_open);
}

#[test]
fn typo_in_budgets_is_rejected() {
    let err = Config::parse("[budgets]\nmax_file_line = 10\n", Path::new("t"));
    assert!(matches!(err, Err(ConfigError::Invalid { .. })));
}
