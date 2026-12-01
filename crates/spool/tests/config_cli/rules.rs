use std::fs;

use super::support::{TempHome, run};

#[test]
fn rules_list_prints_the_effective_order_without_a_daemon() {
    let home = TempHome::new("rules-list");
    let path = home.config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"
[windowRules]
rules = [
  { name = "first-ignores", match = { appName = "Finder" }, action = { ignore = true } },
  { name = "second-floats", match = { bundleId = "com.example.app" }, action = { floating = true } },
]
"#,
    )
    .unwrap();

    let output = run(&home, &["rules", "list"]);
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("windowRules: enabled=true adoptExisting=false rules=2"),
        "{stdout}"
    );
    let first = stdout.find("1. first-ignores").expect(&stdout);
    let second = stdout.find("2. second-floats").expect(&stdout);
    assert!(first < second, "{stdout}");
    assert!(stdout.contains("appName=\"Finder\" -> ignore"), "{stdout}");
    assert!(
        stdout.contains("bundleId=\"com.example.app\" -> floating"),
        "{stdout}"
    );
    assert_eq!(run(&home, &["rules", "--help"]).status.code(), Some(0));
}

#[test]
fn rules_list_falls_back_to_the_bundled_defaults_as_a_whole() {
    let home = TempHome::new("rules-fallback");
    let path = home.config_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"windowRules = { rules = [ { match = { titleRegex = "([" }, action = { floating = true } } ] }"#,
    )
    .unwrap();

    let output = run(&home, &["rules", "list"]);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("config error"), "{stderr}");
    assert!(stderr.contains("titleRegex"), "{stderr}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("rules=0"), "{stdout}");
    assert!(stdout.contains("no rules"), "{stdout}");
}
