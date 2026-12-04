//! WARP endpoint scanner module for cftool.

mod export;
mod finding;
mod identity;
mod meta;
mod options;
mod plan;
mod probe;
mod registration;
mod tunnel;

use std::sync::Arc;

use cftool_core::error::ScanError;
use cftool_core::module::{ModuleMeta, ScannerModule};
use cftool_core::options::{ActionKind, ActionSpec, ModuleOptions, OptionsSpec, SubcommandSpec};
use cftool_core::probe::{BoxFuture, Probe};
use cftool_core::result::{ColumnSpec, ModuleFinding};
use cftool_core::target::TargetPlan;
use tokio_util::sync::CancellationToken;

pub use export::{AwgParams, ConfigFormat, ExportRequest, render as render_config};
pub use finding::WarpFinding;
pub use identity::{
    Identity, WarpError, delete_identity, load_identity, parse_wgcf, store_from_fields,
};
pub use options::{
    COLUMNS, EXPORT_SUBCOMMAND, IDENTITY_DIALOG, NoisePreset, OPTIONS_SPEC, PINNED_PORT,
    PORTS_FULL, PORTS_PRIMARY, PORTS_STANDARD, PoolMode, PortMode, SUBCOMMANDS, SweepMode,
    WarpOptions, identity_subcommands, ports_discovery, resolved_default,
};
pub use plan::{Lcg, build_plan, default_plan_for_test, lcg_walk24, ports_for};
pub use probe::{WarpProbe, classify_response, decode_key, derive_wire_index};
pub use registration::{
    API_VERSION, BUILD_NUMBER, CLIENT_VERSION, USER_AGENT, make_client, parse_registration,
    register, registration_hint, registration_rejected,
};

static DIALOGS: &[cftool_core::options::DialogSpec] = &[IDENTITY_DIALOG];

static ACTIONS: &[ActionSpec] = &[
    ActionSpec {
        id: "identity",
        label: "Identity…",
        kind: ActionKind::OpenDialog { dialog: "identity" },
    },
    ActionSpec {
        id: "register",
        label: "Register identity",
        kind: ActionKind::RunCommand {
            command: "identity register",
        },
    },
];

#[derive(Debug, Default)]
pub struct WarpModule;

impl WarpModule {
    pub fn new() -> Self {
        Self
    }
}

impl ScannerModule for WarpModule {
    fn meta(&self) -> &ModuleMeta {
        static META: std::sync::OnceLock<ModuleMeta> = std::sync::OnceLock::new();
        META.get_or_init(|| ModuleMeta {
            id: cftool_core::result::ModuleId("warp".to_string()),
            name: "WARP endpoint scanner",
            version: "0.1.0",
            description: "Probes Cloudflare WARP endpoint pools with WireGuard handshakes",
            cli_name: None,
            range_policy: cftool_core::module::RangePolicy::WarpEndpointPools,
            actions: ACTIONS,
            dialogs: DIALOGS,
        })
    }

    fn subcommands(&self) -> &[SubcommandSpec] {
        SUBCOMMANDS
    }

    fn run_command(
        &self,
        id: &'static str,
        args: &ModuleOptions,
        cancel: &CancellationToken,
    ) -> BoxFuture<'_, Result<(), ScanError>> {
        let owned_args = args.clone();
        let owned_cancel = cancel.clone();
        Box::pin(async move {
            let args = &owned_args;
            let cancel = &owned_cancel;
            match id {
                "identity register" => {
                    let force = matches!(
                        args.get("force"),
                        Some(cftool_core::options::OptionValue::Bool(true))
                    );
                    let _ = (force, cancel);
                    #[cfg(feature = "mock")]
                    {
                        let _ = registration::register_mock().await?;
                    }
                    #[cfg(not(feature = "mock"))]
                    {
                        let _ = registration::register(force, cancel).await?;
                    }
                    Ok(())
                }
                "identity import" => {
                    let path = match args.get("file") {
                        Some(cftool_core::options::OptionValue::Text(path)) => path.clone(),
                        _ => {
                            return Err(ScanError::OptionsInvalid {
                                key: "file".into(),
                                reason: "an identity import needs a file path".into(),
                            });
                        }
                    };
                    identity::import_wgcf_file(path)
                        .map_err(|e| ScanError::InvalidPlan(e.to_string()))?;
                    Ok(())
                }
                "identity save" => {
                    let field = |key: &str| match args.get(key) {
                        Some(cftool_core::options::OptionValue::Text(value)) => value.clone(),
                        _ => String::new(),
                    };
                    identity::store_from_fields(
                        &field("private_key"),
                        &field("peer_public_key"),
                        &field("endpoint"),
                        &field("reserved"),
                    )
                    .map_err(|e| ScanError::InvalidPlan(e.to_string()))?;
                    Ok(())
                }
                "identity show" => {
                    identity::load_identity()?;
                    Ok(())
                }
                "export" => {
                    let text = |key: &'static str,
                                fallback: Option<&'static str>|
                     -> Result<String, ScanError> {
                        match (args.get(key), fallback) {
                            (Some(cftool_core::options::OptionValue::Text(value)), _) => {
                                Ok(value.clone())
                            }
                            (None, Some(default)) => Ok(default.to_string()),
                            (None, None) => Err(ScanError::OptionsInvalid {
                                key: key.to_string(),
                                reason: format!(
                                    "{key} is required: e.g. --endpoint 162.159.192.1:2408"
                                ),
                            }),
                            (Some(_), _) => Err(ScanError::OptionsInvalid {
                                key: key.to_string(),
                                reason: "expected text".into(),
                            }),
                        }
                    };
                    let endpoint: std::net::SocketAddr =
                        text("endpoint", None)?
                            .parse()
                            .map_err(|_| ScanError::OptionsInvalid {
                                key: "endpoint".into(),
                                reason: "expected ip:port, e.g. 162.159.192.1:2408".into(),
                            })?;
                    let format = ConfigFormat::parse(&text("format", resolved_default("format"))?)
                        .ok_or_else(|| ScanError::OptionsInvalid {
                            key: "format".into(),
                            reason: format!("expected one of {}", ConfigFormat::NAMES.join(", ")),
                        })?;
                    let awg = matches!(
                        args.get("awg"),
                        Some(cftool_core::options::OptionValue::Bool(true))
                    );
                    let mtu = match args.get("mtu") {
                        None => 1_280,
                        Some(cftool_core::options::OptionValue::Number(value))
                            if (576.0..=1_500.0).contains(value) =>
                        {
                            *value as u16
                        }
                        Some(_) => {
                            return Err(ScanError::OptionsInvalid {
                                key: "mtu".into(),
                                reason: "expected a number from 576 to 1500".into(),
                            });
                        }
                    };
                    let config = render_config(
                        format,
                        &ExportRequest {
                            identity: &identity::load_identity()?,
                            endpoint,
                            mtu,
                            awg: awg.then_some(AwgParams::DEFAULT),
                        },
                    )?;
                    match args.get("out") {
                        Some(cftool_core::options::OptionValue::Text(path)) => {
                            std::fs::write(path, config).map_err(|e| {
                                ScanError::InvalidPlan(format!("cannot write {}: {e}", path))
                            })
                        }
                        _ => {
                            println!("{config}");
                            Ok(())
                        }
                    }
                }
                other => Err(ScanError::OptionsInvalid {
                    key: "command".into(),
                    reason: format!("unknown command `{other}`"),
                }),
            }
        })
    }

    fn options_spec(&self) -> &OptionsSpec {
        &OPTIONS_SPEC
    }

    fn columns(&self) -> &[ColumnSpec] {
        COLUMNS
    }

    fn plan(&self, opts: &ModuleOptions) -> Result<TargetPlan, ScanError> {
        build_plan(opts)
    }

    fn probe(&self, opts: &ModuleOptions) -> Arc<dyn Probe> {
        let identity = {
            #[cfg(feature = "mock")]
            {
                identity::scripted_identity()
            }
            #[cfg(not(feature = "mock"))]
            {
                identity::load_identity().expect("plan() validates the identity before probe()")
            }
        };
        let options = WarpOptions::try_from_options(opts).unwrap_or_default();
        Arc::new(WarpProbe::new(
            &identity,
            options.noise,
            std::time::Duration::from_millis(options.timeout_per_probe_ms),
        ))
    }

    fn finalize<'a>(
        &'a self,
        outcomes: &'a [cftool_core::probe::ProbeOutcome],
        opts: &'a ModuleOptions,
        cancel: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Vec<Box<dyn ModuleFinding>>, ScanError>> {
        finding::finalize(outcomes, opts, cancel)
    }
}
