use std::process::Command;

#[test]
fn brand_overrides_and_scheme_normalization() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join("brand.toml");
    let mut command = Command::new(env!("CARGO_BIN_EXE_oem-prepare"));
    command.arg("--skip-icons").arg("--config").arg(&config);
    for key in [
        "APP_BRAND_NAME",
        "APP_SLUG",
        "APP_BUNDLE_ID",
        "APP_PUBLISHER",
        "APP_URL_SCHEME",
    ] {
        command.env_remove(key);
    }
    let check = |cmd: &mut Command, expected: &[&str]| {
        let output = cmd.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        for line in expected {
            assert!(stdout.lines().any(|actual| actual == *line), "{line}");
        }
    };
    let brand = r#"
[brand]
name = "Example"
slug = "example-app"
bundle_id = "cn.example.desktop"
publisher = "Example Inc"
url_scheme = "Acme_Studio"
"#;
    std::fs::write(&config, brand).unwrap();
    check(
        &mut command,
        &[
            "APP_BUNDLE_ID=cn.example.desktop",
            "APP_PUBLISHER=Example Inc",
            "APP_URL_SCHEME=acmestudio",
        ],
    );
    std::fs::write(&config, brand.replace("Acme_Studio", "AgentConfig")).unwrap();
    check(&mut command, &["APP_URL_SCHEME=exampleapp"]);
    command.env("APP_URL_SCHEME", "Override+App");
    check(&mut command, &["APP_URL_SCHEME=override+app"]);
}
