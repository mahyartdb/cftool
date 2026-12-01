//! Library target of the `cftool` CLI.
//!
//! `main.rs` is a thin shell over these items: exports, configuration and exit
//! codes live here so they can be exercised without a terminal. This is the
//! parity target for the CLI contract in `04-cli.md`.

use std::path::{Path, PathBuf};

use cftool_core::error::ScanError;
use cftool_core::module::ModuleRegistry;
use cftool_core::options::{ModuleOptions, OptionDefault, OptionKind, OptionValue, OptionsSpec};
use cftool_core::output::{OutputError, write_csv, write_json};
use cftool_core::result::{ColumnSpec, FindingRow, ScanSummary};
use clap::{Arg, ArgAction, ArgMatches, Command, builder::PossibleValuesParser};

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn add_option_args(command: Command, entries: &[cftool_core::options::OptionSpec]) -> Command {
    let mut command = command;
    for spec in entries {
        let mut arg = Arg::new(spec.key)
            .long(spec.key)
            .help(spec.help)
            .required(false);
        arg = match spec.kind {
            OptionKind::Bool => arg.action(ArgAction::SetTrue),
            OptionKind::Number { .. } => arg.value_parser(clap::value_parser!(f64)),
            OptionKind::Enum { variants } => {
                arg.value_parser(PossibleValuesParser::new(variants.iter().copied()))
            }
            OptionKind::Text | OptionKind::Secret | OptionKind::List => arg.action(ArgAction::Set),
        };
        command = command.arg(arg);
    }
    command
}

fn add_subcommand_paths(
    mut group: Command,
    specs: &[cftool_core::options::SubcommandSpec],
) -> Command {
    for spec in specs {
        let parts: Vec<&str> = spec.name.split_whitespace().collect();
        group = add_path(group, &parts, spec);
    }
    group
}

fn add_path(
    mut group: Command,
    parts: &[&str],
    spec: &cftool_core::options::SubcommandSpec,
) -> Command {
    if parts.is_empty() {
        return group;
    }
    let name = parts[0];
    let existing = group
        .get_subcommands()
        .find(|candidate| candidate.get_name() == name)
        .cloned();
    let child = existing.unwrap_or_else(|| Command::new(leak(name.to_string())));
    let child = if parts.len() == 1 {
        child.about(spec.description)
    } else {
        child
    };
    let child = add_path(child, &parts[1..], spec);
    let child = if parts.len() == 1 {
        add_option_args(child, spec.args)
    } else {
        child
    };
    if group
        .get_subcommands()
        .any(|candidate| candidate.get_name() == name)
    {
        let slot = group
            .get_subcommands_mut()
            .find(|candidate| candidate.get_name() == name)
            .expect("subcommand present");
        *slot = child;
    } else {
        group = group.subcommand(child);
    }
    group
}

/// Build the top-level `cftool` command from the registered modules.
pub fn build_cli(registry: &ModuleRegistry) -> Command {
    let mut command = Command::new("cftool")
        .version(env!("CARGO_PKG_VERSION"))
        .about("Modular Cloudflare scanning toolkit")
        .arg(
            Arg::new("config")
                .long("config")
                .value_name("PATH")
                .global(true),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .action(ArgAction::SetTrue)
                .global(true),
        )
        .arg(Arg::new("csv").long("csv").value_name("PATH").global(true))
        .arg(
            Arg::new("show-filtered")
                .long("show-filtered")
                .action(ArgAction::SetTrue)
                .global(true),
        )
        .arg(
            Arg::new("quiet")
                .long("quiet")
                .action(ArgAction::SetTrue)
                .global(true),
        )
        .arg(
            Arg::new("verbose")
                .long("verbose")
                .action(ArgAction::SetTrue)
                .global(true),
        )
        .arg(
            Arg::new("timeout")
                .long("timeout")
                .value_name("SECONDS")
                .value_parser(clap::value_parser!(u64))
                .global(true),
        );

    #[cfg(feature = "mock")]
    {
        command = command.arg(
            Arg::new("mock")
                .long("mock")
                .value_name("SCRIPT")
                .value_name("PATH")
                .global(true),
        );
    }

    command = command.subcommand(Command::new("modules").about("List registered modules"));
    command = command.subcommand(
        Command::new("config")
            .about("Configuration helpers")
            .subcommand(Command::new("init").about("Write a config template"))
            .subcommand(Command::new("path").about("Print the config path")),
    );
    command = command.subcommand(
        Command::new("ranges")
            .about("Range helpers")
            .subcommand(Command::new("refresh").about("Use the compiled Cloudflare snapshot")),
    );

    for module in registry.iter() {
        let meta = module.meta();
        let id = meta.id.0.clone();
        let scan_name = meta
            .cli_name
            .map(str::to_string)
            .unwrap_or_else(|| format!("{id}-scan"));
        command = command.subcommand(add_option_args(
            Command::new(leak(scan_name)).about(meta.description),
            module.options_spec().entries,
        ));
        let ops = add_subcommand_paths(
            Command::new(leak(id.clone())).about(format!("{id} commands")),
            module.subcommands(),
        );
        command = command.subcommand(ops);
    }
    command
}

/// Options for one subcommand: static defaults overlaid with the flags the
/// user actually passed.
pub fn options_from_matches(spec: &OptionsSpec, matches: &ArgMatches) -> ModuleOptions {
    let mut options = ModuleOptions::default();
    for entry in spec.entries {
        if let OptionDefault::Static(value) = &entry.default {
            options.set(entry.key, value.clone());
        }
        let value = match entry.kind {
            OptionKind::Bool => matches
                .get_one::<bool>(entry.key)
                .copied()
                .map(OptionValue::Bool),
            OptionKind::Number { .. } => matches
                .get_one::<f64>(entry.key)
                .copied()
                .map(OptionValue::Number),
            _ => matches
                .get_one::<String>(entry.key)
                .and_then(|text| parse_option(&entry.kind, text).ok()),
        };
        if let Some(value) = value {
            options.set(entry.key, value);
        }
    }
    options
}
/// Write `rows` as CSV using `columns`.
pub fn export_csv(
    columns: &[ColumnSpec],
    rows: &[FindingRow],
    out: &mut impl std::io::Write,
) -> Result<(), OutputError> {
    write_csv(columns, rows, out)
}

/// Write `summary` as JSON.
pub fn export_json(
    summary: &ScanSummary,
    out: &mut impl std::io::Write,
) -> Result<(), OutputError> {
    write_json(summary, out)
}

/// Process exit code for a scan that failed.
///
/// Exit 5 is normally derived from `totals.cancelled` in `main`; this mapping is
/// the fallback used when no summary was produced.
pub fn exit_code(error: &ScanError) -> i32 {
    match error {
        ScanError::OptionsInvalid { .. } => 1,
        ScanError::InvalidPlan(_)
        | ScanError::AllowlistViolation(_)
        | ScanError::IdentityMissing => 3,
        ScanError::Network { .. } | ScanError::Busy | ScanError::RegistrationRejected { .. } => 4,
        ScanError::Cancelled | ScanError::BudgetExhausted => 5,
        ScanError::ResultLaneOverflow { .. } | ScanError::Internal(_) => 6,
    }
}

/// On-disk configuration: engine and GUI settings plus per-module options.
///
/// `[modules.<id>]` is a nested table, so module options are a map of maps.
/// Values stay as JSON so a module can read its own keys without the CLI
/// knowing every option.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, Default)]
pub struct CftoolConfig {
    /// `[engine]` settings such as `scan-timeout` and `concurrency`.
    pub engine: std::collections::BTreeMap<String, serde_json::Value>,
    /// `[modules.<id>]` option tables keyed by module id.
    pub modules:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, serde_json::Value>>,
    /// `[gui]` settings such as theme, window and the last module used.
    pub gui: std::collections::BTreeMap<String, serde_json::Value>,
}

/// Path of the config file: `override_path` when given, else the per-user default.
pub fn config_path(override_path: Option<&Path>) -> PathBuf {
    if let Some(path) = override_path {
        return path.to_path_buf();
    }
    dirs::config_dir()
        .unwrap_or_default()
        .join("cftool")
        .join("cftool.toml")
}

/// Load the config file, falling back to defaults when it does not exist.
///
/// A missing file is not an error; unreadable or malformed files name the path
/// so the user can fix or remove it.
pub fn load_config(path: Option<&Path>) -> Result<CftoolConfig, String> {
    let path = config_path(path);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(CftoolConfig::default());
        }
        Err(error) => {
            return Err(format!(
                "cannot read config `{}`: {error}; check the path and its permissions",
                path.display()
            ));
        }
    };
    toml::from_str(&text).map_err(|error| {
        format!(
            "cannot parse config `{}`: {error}; fix the TOML or delete the file to fall back to defaults",
            path.display()
        )
    })
}

/// Commented TOML template written by `cftool config init`.
pub fn config_template() -> &'static str {
    r#"# cftool configuration.
# Every section is optional; missing keys fall back to built-in defaults.

[engine]
# Seconds to wait for a single scan request.
scan-timeout = 30
# Maximum number of in-flight requests.
concurrency = 4

[modules.warp]
enabled = true
threads = 4

[modules.cdn]
enabled = true
provider = "cloudflare"

[gui]
theme = "dark"
# Initial window geometry.
window = "1280x800"
last_module = "warp"
"#
}

/// Parse a raw CLI value for an option of `kind`.
///
/// Values are validated against the kind up front so a bad flag fails before a
/// scan is planned.
pub fn parse_option(kind: &OptionKind, text: &str) -> Result<OptionValue, ScanError> {
    match kind {
        OptionKind::Bool => match text {
            "true" => Ok(OptionValue::Bool(true)),
            "false" => Ok(OptionValue::Bool(false)),
            _ => Err(ScanError::OptionsInvalid {
                key: "value".to_owned(),
                reason: format!("expected a bool (`true` or `false`), got `{text}`"),
            }),
        },
        OptionKind::Number { .. } => {
            text.trim()
                .parse::<f64>()
                .map(OptionValue::Number)
                .map_err(|_| ScanError::OptionsInvalid {
                    key: "value".to_owned(),
                    reason: format!("expected a number, got `{text}`"),
                })
        }
        OptionKind::Enum { variants } => {
            if variants.contains(&text) {
                Ok(OptionValue::Text(text.to_owned()))
            } else {
                Err(ScanError::OptionsInvalid {
                    key: "value".to_owned(),
                    reason: format!("expected one of {}, got `{text}`", variants.join(", ")),
                })
            }
        }
        OptionKind::Text | OptionKind::Secret => Ok(OptionValue::Text(text.to_owned())),
        OptionKind::List => Ok(OptionValue::List(
            text.split(',').map(|item| item.trim().to_owned()).collect(),
        )),
    }
}
