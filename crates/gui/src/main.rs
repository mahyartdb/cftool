//! cftool GUI: a Tauri shell over the scanner core.
//!
//! The Rust side owns the registry, the scan runner and the identity store.
//! The frontend drives it through a handful of commands and listens for
//! `scan-progress` / `scan-result` / `scan-done` events. Every module is
//! described by its declaration, so nothing here names a module's options.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use cftool_core::events::{EventSink, ProgressSnapshot, RESULT_LANE_CAPACITY};
use cftool_core::module::{ModuleRegistry, ScannerModule};
use cftool_core::options::{ModuleOptions, OptionKind, OptionValue};
use cftool_core::probe::ProbeSource;
use cftool_core::runner::{ProbeRunner, ProbeRunnerConfig};
use cftool_core::target::TargetPlan;
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_dialog::DialogExt;
use tokio::sync::{Mutex, watch};
use tokio_util::sync::CancellationToken;

static REGISTRY: OnceLock<ModuleRegistry> = OnceLock::new();

fn registry() -> &'static ModuleRegistry {
    REGISTRY.get_or_init(|| {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Box::new(cftool_warp::WarpModule::new()))
            .expect("register warp");
        registry
            .register(Box::new(cftool_cdn::CdnModule::new()))
            .expect("register cdn");
        registry
    })
}

fn module(id: &str) -> Arc<dyn ScannerModule> {
    match id {
        "warp" => Arc::new(cftool_warp::WarpModule::new()),
        _ => Arc::new(cftool_cdn::CdnModule::new()),
    }
}

struct ModuleSource {
    module: Arc<dyn ScannerModule>,
    opts: ModuleOptions,
}

impl ProbeSource for ModuleSource {
    fn probe(&self, _opts: &ModuleOptions) -> Arc<dyn cftool_core::probe::Probe> {
        self.module.probe(&self.opts)
    }
}

/// The running scan's cancel token, so `cancel_scan` can reach it.
#[derive(Default)]
struct ScanState {
    cancel: Option<CancellationToken>,
}

// ---------------------------------------------------------------------------
// Declarations (read-only, sent to the frontend on startup)
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct OptionDecl {
    key: &'static str,
    kind: &'static str,
    variants: &'static [&'static str],
    /// `number`, `bool` or `text`; absent when the module resolves it.
    default: Option<serde_json::Value>,
    /// What the module falls back to for a `ModuleResolved` enum, if it has one.
    resolved_default: Option<&'static str>,
    help: &'static str,
}

#[derive(Serialize)]
struct ColumnDecl {
    key: &'static str,
    header: &'static str,
}

#[derive(Serialize)]
struct ActionDecl {
    id: &'static str,
    label: &'static str,
    /// `open-dialog` or `run-command`
    kind: &'static str,
    /// dialog id or command name, depending on `kind`
    target: &'static str,
}

#[derive(Serialize)]
struct DialogDecl {
    id: &'static str,
    title: &'static str,
    fields: Vec<FieldDecl>,
    confirm_command: &'static str,
}

#[derive(Serialize)]
struct FieldDecl {
    key: &'static str,
    secret: bool,
    help: &'static str,
}

#[derive(Serialize)]
struct ModuleDecl {
    id: String,
    name: &'static str,
    description: &'static str,
    options: Vec<OptionDecl>,
    columns: Vec<ColumnDecl>,
    actions: Vec<ActionDecl>,
    dialogs: Vec<DialogDecl>,
}

fn option_kind(kind: &OptionKind) -> &'static str {
    match kind {
        OptionKind::Bool => "bool",
        OptionKind::Number { .. } => "number",
        OptionKind::Enum { .. } => "enum",
        OptionKind::Text => "text",
        OptionKind::Secret => "secret",
        OptionKind::List => "list",
    }
}

fn resolved_default(module_id: &str, key: &str) -> Option<&'static str> {
    match module_id {
        "warp" => cftool_warp::resolved_default(key),
        _ => cftool_cdn::resolved_default(key),
    }
}

fn describe(m: &dyn ScannerModule) -> ModuleDecl {
    let meta = m.meta();
    let id = meta.id.0.clone();
    ModuleDecl {
        id: id.clone(),
        name: meta.name,
        description: meta.description,
        options: m
            .options_spec()
            .entries
            .iter()
            .map(|e| {
                let default = match &e.default {
                    cftool_core::options::OptionDefault::Static(v) => match v {
                        OptionValue::Bool(b) => Some(serde_json::json!(b)),
                        OptionValue::Number(n) => Some(serde_json::json!(n)),
                        OptionValue::Text(t) => Some(serde_json::json!(t)),
                        OptionValue::List(l) => Some(serde_json::json!(l)),
                    },
                    cftool_core::options::OptionDefault::ModuleResolved => None,
                };
                OptionDecl {
                    key: e.key,
                    kind: option_kind(&e.kind),
                    variants: match &e.kind {
                        OptionKind::Enum { variants } => variants,
                        _ => &[],
                    },
                    default,
                    resolved_default: resolved_default(&id, e.key),
                    help: e.help,
                }
            })
            .collect(),
        columns: m
            .columns()
            .iter()
            .map(|c| ColumnDecl {
                key: c.key,
                header: c.header,
            })
            .collect(),
        actions: meta
            .actions
            .iter()
            .map(|a| ActionDecl {
                id: a.id,
                label: a.label,
                kind: match a.kind {
                    cftool_core::options::ActionKind::OpenDialog { .. } => "open-dialog",
                    cftool_core::options::ActionKind::RunCommand { .. } => "run-command",
                },
                target: match a.kind {
                    cftool_core::options::ActionKind::OpenDialog { dialog } => dialog,
                    cftool_core::options::ActionKind::RunCommand { command } => command,
                },
            })
            .collect(),
        dialogs: meta
            .dialogs
            .iter()
            .map(|d| DialogDecl {
                id: d.id,
                title: d.title,
                fields: d
                    .fields
                    .iter()
                    .map(|f| FieldDecl {
                        key: f.key,
                        secret: f.kind == OptionKind::Secret,
                        help: f.help,
                    })
                    .collect(),
                confirm_command: d.confirm_command,
            })
            .collect(),
    }
}

#[tauri::command]
fn list_modules() -> Vec<ModuleDecl> {
    registry().iter().map(describe).collect()
}

// ---------------------------------------------------------------------------
// Identity status
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct IdentityStatus {
    /// The id of a module whose identity gate is satisfied, else `None`.
    present: bool,
}

#[tauri::command]
fn identity_status() -> IdentityStatus {
    IdentityStatus {
        present: cftool_warp::load_identity().is_ok(),
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// Runs a module-declared command (such as `identity register`). Returns the
/// module's error text on failure so the UI can show it inline.
#[tauri::command]
async fn run_command(
    module_id: String,
    command: String,
    args: ModuleOptions,
) -> Result<(), String> {
    // `run_command` takes `&'static str`; the name comes from a declaration
    // the frontend echoed back, so leak once per distinct command, not per call.
    static COMMANDS: OnceLock<std::sync::Mutex<std::collections::HashSet<&'static str>>> =
        OnceLock::new();
    let commands = COMMANDS.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()));
    let command: &'static str = {
        let mut set = commands.lock().expect("command set");
        match set.get(command.as_str()) {
            Some(existing) => existing,
            None => {
                let leaked: &'static str = Box::leak(command.clone().into_boxed_str());
                set.insert(leaked);
                leaked
            }
        }
    };
    let cancel = CancellationToken::new();
    module(&module_id)
        .run_command(command, &args, &cancel)
        .await
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Scans
// ---------------------------------------------------------------------------

#[derive(Serialize, Clone)]
struct Progress {
    completed: usize,
    alive: usize,
    total: usize,
}

#[derive(Serialize)]
struct ScanDone {
    ok: bool,
    error: Option<String>,
    /// `probed`, `alive`, `filtered`
    probed: usize,
    alive: usize,
    filtered: usize,
    cancelled: bool,
    wall_ms: u64,
}

#[derive(Serialize)]
struct Cell {
    key: String,
    value: serde_json::Value,
}

#[derive(Serialize)]
struct Row {
    cells: Vec<Cell>,
    filtered: bool,
}

fn row_of(finding: &dyn cftool_core::result::ModuleFinding) -> Row {
    let row = finding.to_row();
    Row {
        cells: row
            .columns
            .iter()
            .map(|(key, value)| Cell {
                key: key.clone(),
                value: cell_json(value),
            })
            .collect(),
        filtered: finding.is_filtered(),
    }
}

fn cell_json(value: &cftool_core::result::CellValue) -> serde_json::Value {
    use cftool_core::result::CellValue;
    match value {
        CellValue::Text(t) => serde_json::json!(t),
        CellValue::Number(n) => serde_json::json!(n),
        CellValue::Bool(b) => serde_json::json!(b),
        CellValue::Null => serde_json::Value::Null,
    }
}

#[tauri::command]
async fn start_scan(
    app: AppHandle,
    scan: State<'_, Mutex<ScanState>>,
    module_id: String,
    options: ModuleOptions,
) -> Result<(), String> {
    let module = module(&module_id);

    // One scan at a time: a second start is refused before any socket opens.
    // The token is stored under the same lock as the check, so two starts
    // racing through `plan()` cannot both pass — the loser would otherwise
    // overwrite the winner's token and leave its Cancel button dead.
    let cancel = CancellationToken::new();
    {
        let mut guard = scan.lock().await;
        if let Some(current) = &guard.cancel
            && !current.is_cancelled()
        {
            return Err("a scan is already running".into());
        }
        guard.cancel = Some(cancel.clone());
    }

    let plan: TargetPlan = match module.plan(&options) {
        Ok(plan) => plan,
        Err(e) => {
            scan.lock().await.cancel = None;
            return Err(e.to_string());
        }
    };
    let total = plan.plan_endpoints;

    let timeout = match options.get("scan-timeout") {
        Some(OptionValue::Number(v)) => *v as u64,
        _ if module_id == "warp" => 90,
        _ => 180,
    };
    let concurrency = match options.get("concurrency") {
        Some(OptionValue::Number(v)) => *v as usize,
        _ if module_id == "warp" => 512,
        _ => 200,
    };
    let runner = match ProbeRunner::new(
        ProbeRunnerConfig {
            concurrency,
            total_budget: Duration::from_secs(timeout),
        },
        options.clone(),
        Arc::clone(&module),
    ) {
        Ok(runner) => runner,
        Err(e) => {
            scan.lock().await.cancel = None;
            return Err(e.to_string());
        }
    };

    let (progress_tx, progress_rx) = watch::channel(ProgressSnapshot::default());
    let (results_tx, mut results_rx) = tokio::sync::mpsc::channel(RESULT_LANE_CAPACITY);
    let events = EventSink {
        progress: progress_tx,
        results: results_tx,
    };
    let source = Arc::new(ModuleSource {
        module: Arc::clone(&module),
        opts: options,
    });

    // Forward the progress lane to the window; it ends when the sender drops.
    let progress_app = app.clone();
    tokio::spawn(async move {
        let mut rx = progress_rx;
        while rx.changed().await.is_ok() {
            let snapshot = *rx.borrow();
            let _ = progress_app.emit(
                "scan-progress",
                Progress {
                    completed: snapshot.completed,
                    alive: snapshot.alive,
                    total,
                },
            );
        }
    });

    // The result lane must be drained or the runner aborts with an overflow.
    // Rows are delivered once, finalized, in `scan-done`'s companion event.
    tokio::spawn(async move { while results_rx.recv().await.is_some() {} });

    let started = std::time::Instant::now();
    let result = runner.run(plan, source, events, cancel).await;
    scan.lock().await.cancel = None;

    let done = match result {
        Ok(summary) => {
            let rows: Vec<Row> = summary
                .findings
                .iter()
                .map(|f| row_of(f.as_ref()))
                .collect();
            let _ = app.emit("scan-rows", &rows);
            ScanDone {
                ok: true,
                error: None,
                probed: summary.totals.probed,
                alive: summary.totals.alive,
                filtered: summary.totals.filtered,
                cancelled: summary.totals.cancelled,
                wall_ms: started.elapsed().as_millis() as u64,
            }
        }
        Err(error) => ScanDone {
            ok: false,
            error: Some(error.to_string()),
            probed: 0,
            alive: 0,
            filtered: 0,
            cancelled: false,
            wall_ms: started.elapsed().as_millis() as u64,
        },
    };
    let _ = app.emit("scan-done", &done);
    Ok(())
}

#[tauri::command]
async fn cancel_scan(scan: State<'_, Mutex<ScanState>>) -> Result<(), String> {
    let guard = scan.lock().await;
    if let Some(cancel) = &guard.cancel {
        cancel.cancel();
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

/// Writes the rows to a file the user picks. The frontend sends the already
/// serialized CSV/JSON bytes so the export matches the CLI byte for byte.
#[tauri::command]
async fn export_file(
    app: AppHandle,
    default_name: String,
    content: String,
) -> Result<bool, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_file_name(&default_name)
        .save_file(move |path| {
            let _ = tx.send(path);
        });
    let Some(path) = rx.await.map_err(|_| "dialog closed")? else {
        return Ok(false);
    };
    let path = path.into_path().map_err(|e| e.to_string())?;
    std::fs::write(path, content).map_err(|e| e.to_string())?;
    Ok(true)
}

/// Renders a ready-to-import client config for one scanned endpoint of the
/// stored WARP identity. The text is returned to the UI, which previews it and
/// hands it to [`export_file`] to save.
#[tauri::command]
fn export_config(endpoint: String, format: String) -> Result<String, String> {
    let format = cftool_warp::ConfigFormat::parse(&format)
        .ok_or_else(|| format!("unknown format {format:?}"))?;
    let endpoint: std::net::SocketAddr = endpoint
        .parse()
        .map_err(|_| format!("not an endpoint: {endpoint}"))?;
    let identity = cftool_warp::load_identity().map_err(|e| e.to_string())?;
    cftool_warp::render_config(
        format,
        &cftool_warp::ExportRequest {
            identity: &identity,
            endpoint,
            mtu: 1_280,
            awg: None,
        },
    )
    .map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Mutex::new(ScanState::default()))
        .invoke_handler(tauri::generate_handler![
            list_modules,
            identity_status,
            run_command,
            start_scan,
            cancel_scan,
            export_file,
            export_config
        ])
        .run(tauri::generate_context!())
        .expect("error while running cftool");
}
