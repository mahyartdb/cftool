// The one place that talks to Rust. Components read `state` and call the
// actions here; nothing else imports `@tauri-apps/api`.

import { Effect, Option, Schema, SubscriptionRef } from "effect";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Modules, type ModuleDecl, type OptionDecl } from "$lib/schemas";
import { IdentityStatus, Progress, Row, ScanDone } from "./bridge/schemas";

export { IdentityStatus, Progress, Row, ScanDone };

export type OptionValue = boolean | number | string | string[];
export type Options = Record<string, OptionValue>;

/**
 * Serde's default enum encoding: `OptionValue` travels as `{"Number": 512}`,
 * `{"Text": "x"}`, `{"Bool": true}` or `{"List": [...]}`, tagged by variant.
 * `kind` comes from the option's declaration.
 */
const tagged = (kind: string, value: OptionValue) => {
  switch (kind) {
    case "bool": return { Bool: value };
    case "number": return { Number: value };
    case "list": return { List: value };
    default: return { Text: value };
  }
};

export type Phase =
  | { readonly _tag: "Idle" }
  | { readonly _tag: "Running"; readonly completed: number; readonly alive: number; readonly total: number }
  | { readonly _tag: "Done"; readonly summary: ScanDone }
  | { readonly _tag: "Failed"; readonly message: string };

export interface AppState {
  readonly modules: readonly ModuleDecl[];
  readonly selectedId: string;
  /** User edits per module; options absent here fall back to declared defaults. */
  readonly edits: Readonly<Record<string, Readonly<Options>>>;
  readonly phase: Phase;
  readonly rows: readonly Row[];
  readonly showFiltered: boolean;
  readonly identityPresent: boolean;
  /** A one-line notice for command outcomes; cleared on the next action. */
  readonly notice: Option.Option<string>;
}

const empty: AppState = {
  modules: [],
  selectedId: "",
  edits: {},
  phase: { _tag: "Idle" },
  rows: [],
  showFiltered: false,
  identityPresent: false,
  notice: Option.none(),
};

const call = <T = unknown>(command: string, args?: Record<string, unknown>) =>
  Effect.tryPromise({
    try: () => invoke<T>(command, args),
    catch: (e) => new Error(String(e)),
  });

/** The app state. Created once; `init` loads the declarations into it. */
export const appState = Effect.runSync(SubscriptionRef.make<AppState>(empty));

const update = (f: (s: AppState) => AppState) => SubscriptionRef.update(appState, f);

const refreshIdentity = Effect.gen(function* () {
  const identity = yield* call("identity_status").pipe(
    Effect.flatMap(Schema.decodeUnknownEffect(IdentityStatus)),
  );
  yield* update((s) => ({ ...s, identityPresent: identity.present }));
});

/** Subscribes to every scan event; resolves to a function that unsubscribes. */
const subscribeAll = Effect.tryPromise({
  try: () =>
    Promise.all([
      listen<unknown>("scan-progress", (e) =>
        run(
          Schema.decodeUnknownEffect(Progress)(e.payload).pipe(
            Effect.flatMap((p) =>
              update((s) =>
                s.phase._tag === "Running" ? { ...s, phase: { _tag: "Running", ...p } } : s,
              ),
            ),
          ),
        ),
      ),
      listen<unknown>("scan-rows", (e) =>
        run(
          Schema.decodeUnknownEffect(Schema.Array(Row))(e.payload).pipe(
            Effect.flatMap((rows) => update((s) => ({ ...s, rows }))),
          ),
        ),
      ),
      listen<unknown>("scan-done", (e) =>
        run(
          Schema.decodeUnknownEffect(ScanDone)(e.payload).pipe(
            Effect.flatMap((summary) =>
              update((s) => ({
                ...s,
                phase: summary.ok
                  ? { _tag: "Done", summary }
                  : { _tag: "Failed", message: Option.getOrUndefined(summary.error) ?? "scan failed" },
              })),
            ),
            Effect.andThen(refreshIdentity),
          ),
        ),
      ),
    ]).then((unlisteners) => () => unlisteners.forEach((u) => u())),
  catch: (e) => new Error(`listen failed: ${e}`),
});

export const init = () =>
  Effect.gen(function* () {
  const modules = yield* call("list_modules").pipe(Effect.flatMap(Schema.decodeUnknownEffect(Modules)));
  const identity = yield* call("identity_status").pipe(
    Effect.flatMap(Schema.decodeUnknownEffect(IdentityStatus)),
  );
  yield* update((s) => ({
    ...s,
    modules,
    selectedId: s.selectedId || (modules[0]?.id ?? ""),
    identityPresent: identity.present,
  }));
  // The listeners live for the page's lifetime, so no scoped release: an
  // `Effect.scoped` here would unsubscribe as soon as init resolves.
  yield* subscribeAll;
  }).pipe(Effect.runPromise);

/**
 * Run an effect from a Tauri event callback, where there is no runtime.
 * Decoding infers a phantom service requirement of `any`; it needs none, so
 * the requirement is dropped here rather than threaded through every caller.
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const run = (effect: Effect.Effect<unknown, unknown, any>): void => {
  Effect.runPromise(effect as Effect.Effect<unknown, unknown, never>).catch((e) =>
    console.error("bridge event failed", e),
  );
};

/** State edits run immediately; components call these from event handlers. */
const edit = (f: (s: AppState) => AppState) => Effect.runSync(SubscriptionRef.update(appState, f));

export const selectModule = (id: string) =>
  edit((s) => ({ ...s, selectedId: id, phase: { _tag: "Idle" }, rows: [] }));

export const editOption = (moduleId: string, key: string, value: OptionValue | undefined) =>
  edit((s) => {
    const forModule = { ...(s.edits[moduleId] ?? {}) };
    if (value === undefined) delete forModule[key];
    else forModule[key] = value;
    return { ...s, edits: { ...s.edits, [moduleId]: forModule } };
  });

export const setShowFiltered = (show: boolean) => edit((s) => ({ ...s, showFiltered: show }));

export const dismissNotice = () => edit((s) => ({ ...s, notice: Option.none() }));

/** The selected module's options on the wire: declared defaults under the
 *  user's edits, each tagged by its declared kind. */
function currentOptionsWire(s: AppState): Record<string, unknown> {
  const module = s.modules.find((m) => m.id === s.selectedId);
  if (!module) return {};
  const out: Record<string, unknown> = {};
  for (const option of module.options) {
    const edited = s.edits[module.id]?.[option.key];
    const value = edited !== undefined ? edited : defaultOf(option);
    if (value !== undefined) out[option.key] = tagged(option.kind, value);
  }
  return out;
}

export function defaultOf(option: OptionDecl): OptionValue | undefined {
  if (Option.isSome(option.default)) {
    const v = option.default.value;
    if (typeof v === "boolean" || typeof v === "number" || typeof v === "string") return v;
    if (Array.isArray(v)) return v.map(String);
    return undefined;
  }
  return Option.getOrUndefined(option.resolved_default);
}

export const startScan = () =>
  Effect.gen(function* () {
    const s = yield* SubscriptionRef.get(appState);
    yield* update((t) => ({
      ...t,
      phase: { _tag: "Running", completed: 0, alive: 0, total: 0 },
      rows: [],
      notice: Option.none(),
    }));
    // Resolves when the scan ends; progress and rows arrive as events. A plan
    // error (bad option, missing identity) rejects here and becomes Failed.
    yield* call("start_scan", { moduleId: s.selectedId, options: { values: currentOptionsWire(s) } }).pipe(
      Effect.catch((e) => update((t) => ({ ...t, phase: { _tag: "Failed", message: e.message } }))),
    );
  }).pipe(Effect.runPromise);

export const cancelScan = () => Effect.runPromise(call("cancel_scan"));

/** Run a module-declared command. Declared command args are text fields
 *  (the identity dialog's), so every value is tagged `Text`. */
export const runCommand = (moduleId: string, command: string, args: Record<string, string> = {}) =>
  Effect.gen(function* () {
    yield* update((s) => ({ ...s, notice: Option.none() }));
    const values = Object.fromEntries(Object.entries(args).map(([k, v]) => [k, { Text: v }]));
    yield* call("run_command", { moduleId, command, args: { values } }).pipe(
      Effect.catch((e) => update((s) => ({ ...s, notice: Option.some(e.message) }))),
    );
    yield* refreshIdentity;
  }).pipe(Effect.runPromise);

export const exportFile = (defaultName: string, content: string) =>
  Effect.runPromise(call("export_file", { defaultName, content })).then((r) => r === true);

/** Render a client config for a scanned endpoint. Rejects with the backend's
 *  reason (no identity, unknown format) for the caller to show inline. */
export const renderConfig = (endpoint: string, format: string) =>
  Effect.runPromise(call<string>("export_config", { endpoint, format }));
