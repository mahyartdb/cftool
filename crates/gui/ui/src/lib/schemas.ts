// Declarations the Rust side sends on startup. `Option<T>` from serde
// arrives as `null` (or absent), so nullable fields decode into Option.

import { Schema } from "effect";

export const OptionDecl = Schema.Struct({
  key: Schema.String,
  // `bool` | `number` | `enum` | `text` | `secret` | `list`
  kind: Schema.String,
  variants: Schema.Array(Schema.String),
  default: Schema.OptionFromNullOr(Schema.Json),
  resolved_default: Schema.OptionFromNullOr(Schema.String),
  help: Schema.String,
});

export const ColumnDecl = Schema.Struct({
  key: Schema.String,
  header: Schema.String,
});

export const ActionDecl = Schema.Struct({
  id: Schema.String,
  label: Schema.String,
  // `open-dialog` | `run-command`
  kind: Schema.String,
  target: Schema.String,
});

export const FieldDecl = Schema.Struct({
  key: Schema.String,
  secret: Schema.Boolean,
  help: Schema.String,
});

export const DialogDecl = Schema.Struct({
  id: Schema.String,
  title: Schema.String,
  fields: Schema.Array(FieldDecl),
  // Rust: `confirm_command` (serde snake_case)
  confirm_command: Schema.String,
});

export const ModuleDecl = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  description: Schema.String,
  options: Schema.Array(OptionDecl),
  columns: Schema.Array(ColumnDecl),
  actions: Schema.Array(ActionDecl),
  dialogs: Schema.Array(DialogDecl),
});

export type ModuleDecl = typeof ModuleDecl.Type;
export type OptionDecl = typeof OptionDecl.Type;
export type DialogDecl = typeof DialogDecl.Type;

export const Modules = Schema.Array(ModuleDecl);
