<script lang="ts">
  import { Field, FieldDescription, FieldLabel } from "$lib/components/ui/field";
  import { Input } from "$lib/components/ui/input";
  import * as Select from "$lib/components/ui/select";
  import { Switch } from "$lib/components/ui/switch";
  import { defaultOf, editOption, type AppState, type OptionValue } from "$lib/bridge";
  import type { ModuleDecl, OptionDecl } from "$lib/schemas";

  let {
    module,
    app,
    running,
  }: { module: ModuleDecl; app: AppState; running: boolean } = $props();

  const edits = $derived(app.edits[module.id] ?? {});

  function current(option: OptionDecl): OptionValue | undefined {
    return edits[option.key] ?? defaultOf(option);
  }

  function text(option: OptionDecl): string {
    const v = current(option);
    return v === undefined ? "" : Array.isArray(v) ? v.join(", ") : String(v);
  }

  function onText(option: OptionDecl, value: string) {
    if (value === "") return editOption(module.id, option.key, undefined);
    if (option.kind === "number") {
      const n = Number(value);
      if (Number.isNaN(n)) return;
      return editOption(module.id, option.key, n);
    }
    if (option.kind === "list") {
      return editOption(module.id, option.key, value.split(",").map((s) => s.trim()).filter(Boolean));
    }
    editOption(module.id, option.key, value);
  }

  const label = (key: string) => key.replace(/[-_]/g, " ");
</script>

<div class="grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2 xl:grid-cols-3">
  {#each module.options as option (option.key)}
    <Field>
      <FieldLabel for="opt-{option.key}">{label(option.key)}</FieldLabel>

      {#if option.kind === "bool"}
        <Switch
          id="opt-{option.key}"
          checked={current(option) === true}
          disabled={running}
          onCheckedChange={(checked) => editOption(module.id, option.key, checked)}
        />
      {:else if option.kind === "enum"}
        <Select.Root
          type="single"
          value={String(current(option) ?? "")}
          disabled={running}
          onValueChange={(v) => v && editOption(module.id, option.key, v)}
        >
          <Select.Trigger id="opt-{option.key}" class="w-full">
            <Select.Value />
          </Select.Trigger>
          <Select.Content>
            {#each option.variants as variant (variant)}
              <Select.Item value={variant} label={variant} />
            {/each}
          </Select.Content>
        </Select.Root>
      {:else}
        <Input
          id="opt-{option.key}"
          type={option.kind === "secret" ? "password" : "text"}
          value={text(option)}
          disabled={running}
          oninput={(e) => onText(option, e.currentTarget.value)}
        />
      {/if}

      <FieldDescription>{option.help}</FieldDescription>
    </Field>
  {/each}
</div>
