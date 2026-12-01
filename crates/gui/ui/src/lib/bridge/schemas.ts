// Runtime schemas for the events and commands that cross the Tauri bridge.
// Rust serializes with snake_case keys; `Option<T>` arrives as `null` when
// absent, so every nullable field decodes into an `Option`.

import { Schema } from "effect";

export const Progress = Schema.Struct({
  completed: Schema.Number,
  alive: Schema.Number,
  total: Schema.Number,
});

export const Cell = Schema.Struct({
  key: Schema.String,
  value: Schema.Json,
});

export const Row = Schema.Struct({
  cells: Schema.Array(Cell),
  filtered: Schema.Boolean,
});

export const ScanDone = Schema.Struct({
  ok: Schema.Boolean,
  error: Schema.OptionFromNullOr(Schema.String),
  probed: Schema.Number,
  alive: Schema.Number,
  filtered: Schema.Number,
  cancelled: Schema.Boolean,
  wall_ms: Schema.Number,
});

export const IdentityStatus = Schema.Struct({
  present: Schema.Boolean,
});

export type Progress = typeof Progress.Type;
export type Row = typeof Row.Type;
export type ScanDone = typeof ScanDone.Type;
