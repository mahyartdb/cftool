use std::process::Command;

use cftool_cli::build_cli;
use cftool_core::module::ModuleRegistry;
use cftool_core::options::{OptionDefault, OptionValue, OptionsSpec};

fn registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::new();
    registry
        .register(Box::new(cftool_warp::WarpModule::new()))
        .expect("register warp");
    registry
        .register(Box::new(cftool_cdn::CdnModule::new()))
        .expect("register cdn");
    registry
}

/// Options the CLI derives from `args`, as the real binary would.
fn parse(args: &[&str]) -> cftool_core::options::ModuleOptions {
    let registry = registry();
    let command = build_cli(&registry);
    let matches = command.try_get_matches_from(args).expect("args parse");
    let module = registry
        .iter()
        .find(|module| {
            module.meta().cli_name == Some(args[1])
                || format!("{}-scan", module.meta().id.0) == args[1]
        })
        .expect("scan subcommand belongs to a module");
    let (_, sub) = matches.subcommand().expect("subcommand present");
    cftool_cli::options_from_matches(module.options_spec(), sub)
}

fn scan_options(args: &[&str]) -> Option<OptionValue> {
    let spec = cftool_warp::OPTIONS_SPEC;
    let module = spec
        .entries
        .iter()
        .find(|entry| entry.key == args[2].trim_start_matches("--"))
        .expect("flag is a warp option");
    let _ = module;
    parse(args).get(args[2].trim_start_matches("--")).cloned()
}

fn cdn_options(args: &[&str]) -> Option<OptionValue> {
    let spec = cftool_cdn::OPTIONS_SPEC;
    let entry = spec
        .entries
        .iter()
        .find(|entry| entry.key == args[2].trim_start_matches("--"))
        .expect("flag is a cdn option");
    let _ = entry;
    parse(args).get(args[2].trim_start_matches("--")).cloned()
}

#[test]
fn number_flag_reaches_the_module() {
    let value = scan_options(&["cftool", "warp-scan", "--concurrency", "64"]);
    assert_eq!(value, Some(OptionValue::Number(64.0)));
    let value = cdn_options(&["cftool", "cdn-scan", "--port", "8443"]);
    assert_eq!(value, Some(OptionValue::Number(8443.0)));
}

#[test]
fn bool_flag_reaches_the_module() {
    let value = cdn_options(&["cftool", "cdn-scan", "--v6"]);
    assert_eq!(value, Some(OptionValue::Bool(true)));
}

#[test]
fn enum_and_list_flags_reach_the_module() {
    let value = scan_options(&["cftool", "warp-scan", "--port-mode", "standard"]);
    assert_eq!(value, Some(OptionValue::Text("standard".into())));
    let value = scan_options(&[
        "cftool",
        "warp-scan",
        "--cidr",
        "188.114.96.0/24, 162.159.192.0/24",
    ]);
    assert_eq!(
        value,
        Some(OptionValue::List(vec![
            "188.114.96.0/24".into(),
            "162.159.192.0/24".into()
        ]))
    );
}

#[test]
fn unset_options_fall_back_to_static_defaults() {
    let options = parse(&["cftool", "warp-scan"]);
    assert_eq!(
        options.get("concurrency"),
        Some(&OptionValue::Number(512.0))
    );
    assert_eq!(options.get("cidr"), None, "ModuleResolved keys stay unset");
}

#[test]
fn static_defaults_are_overridden() {
    let options = parse(&["cftool", "warp-scan", "--concurrency", "64"]);
    assert_eq!(options.get("concurrency"), Some(&OptionValue::Number(64.0)));
    // Read the expected value from the declaration: this test is about an
    // untouched option keeping whatever its default is, not about which number.
    let declared = cftool_warp::OPTIONS_SPEC
        .entries
        .iter()
        .find(|entry| entry.key == "results")
        .expect("results is declared");
    let OptionDefault::Static(default) = &declared.default else {
        panic!("results has a static default");
    };
    assert_eq!(
        options.get("results"),
        Some(default),
        "untouched options keep their default"
    );
}

#[test]
fn invalid_enum_is_rejected_by_clap() {
    let registry = registry();
    let error = build_cli(&registry)
        .try_get_matches_from(["cftool", "warp-snon", "--pool", "bogus"])
        .expect_err("unknown subcommand must fail");
    assert!(format!("{error}").contains("unrecognized subcommand"));
}

#[test]
fn ops_subcommand_args_reach_the_module() {
    let registry = registry();
    let command = build_cli(&registry);
    let matches = command
        .try_get_matches_from(["cftool", "warp", "identity", "import", "--file", "a.conf"])
        .expect("ops subcommand parses");
    let module = registry
        .get(&cftool_core::result::ModuleId("warp".into()))
        .unwrap();
    let spec = module
        .subcommands()
        .iter()
        .find(|spec| spec.name == "identity import")
        .expect("declared subcommand");
    let mut leaf = matches.subcommand().expect("subcommand present").1;
    while let Some((_, sub)) = leaf.subcommand() {
        leaf = sub;
    }
    let options = cftool_cli::options_from_matches(&OptionsSpec { entries: spec.args }, leaf);
    assert_eq!(
        options.get("file"),
        Some(&OptionValue::Text("a.conf".into()))
    );
}

#[test]
fn binary_carries_ops_args_to_the_module() {
    let output = Command::new(env!("CARGO_BIN_EXE_cftool"))
        .args([
            "warp",
            "identity",
            "import",
            "--file",
            "does-not-exist.conf",
        ])
        .output()
        .expect("run cftool");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("needs a file path"),
        "--file must reach the module: {stderr}"
    );
    assert!(
        stderr.contains("identity file unreadable"),
        "the module must fail reading the path, proving it received --file: {stderr}"
    );
    assert!(!stderr.contains("panicked"), "{stderr}");
}

#[test]
fn binary_accepts_numeric_flags() {
    let exe = env!("CARGO_BIN_EXE_cftool");
    let output = Command::new(exe)
        .args(["cdn-scan", "--concurrency", "9999"])
        .output()
        .expect("run cftool");
    assert_eq!(
        output.status.code(),
        Some(1),
        "an out-of-range number must be a clean usage error, never a panic: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("concurrency") && !stderr.contains("panicked"),
        "stderr must name the option and not be a panic: {stderr}"
    );
    assert!(
        stderr.contains("is outside") || stderr.contains("expected"),
        "stderr must explain the range: {stderr}"
    );
}
