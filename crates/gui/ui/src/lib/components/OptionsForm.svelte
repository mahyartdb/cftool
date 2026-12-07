<script lang="ts">
  import { Field, FieldDescription, FieldLabel, FieldLegend, FieldSet } from "$lib/components/ui/field";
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
      // `Number("1.")` is 1, so committing it would re-render the field as "1"
      // and swallow the dot; a fractional value could never be typed. A number
      // still being typed keeps its trailing dot until the next digit lands.
      if (Number.isNaN(n) || value.endsWith(".")) return;
      return editOption(module.id, option.key, n);
    }
    if (option.kind === "list") {
      return editOption(module.id, option.key, value.split(",").map((s) => s.trim()).filter(Boolean));
    }
    editOption(module.id, option.key, value);
  }

  const label = (key: string) => key.replace(/[-_]/g, " ");
  const helpId = (key: string) => `opt-help-${key}`;

  // Options are grouped by concern so a long form reads as sections rather than
  // a wall. An option named here lands in its group; anything unlisted falls
  // into the last one, so a module can add options without touching this map.
  const GROUPS: { title: string; keys: string[] }[] = [
    { title: "Targets", keys: ["pool", "cidr", "sample-per-subnet", "enable-v6", "v6-samples", "all-ips", "v6"] },
    { title: "Ports and transport", keys: ["port-mode", "port", "sweep-ports", "mode", "noise"] },
    {
      title: "Probing",
      keys: ["timeout-per-probe", "concurrency", "attempts", "scan-timeout", "max-rtt", "min-rtt", "max-loss", "results"],
    },
    { title: "Validation", keys: ["validate", "validate-count", "tunnel-concurrency", "node", "country", "exclude-node", "exclude-country", "cfcolo"] },
    { title: "Speed test", keys: ["speed", "speed-count", "speed-time", "speed-min", "speed-max-bytes", "speed-url"] },
  ];
  const grouped = $derived.by(() => {
    const used = new Set<string>();
    const sections = GROUPS.map((group) => ({
      title: group.title,
      options: module.options.filter((o) => group.keys.includes(o.key) && !used.has(o.key) && used.add(o.key)),
    }));
    const rest = module.options.filter((o) => !used.has(o.key));
    if (rest.length) sections.push({ title: "Other", options: rest });
    return sections.filter((s) => s.options.length > 0);
  });
</script>

<div class="flex flex-col gap-6">
  {#each grouped as section (section.title)}
    <FieldSet>
      <FieldLegend variant="label">{section.title}</FieldLegend>
      <div class="grid grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-2 xl:grid-cols-3">
        {#each section.options as option (option.key)}
          <Field>
            <FieldLabel for="opt-{option.key}">{label(option.key)}</FieldLabel>

            {#if option.kind === "bool"}
              <Switch
                id="opt-{option.key}"
                aria-describedby={option.help ? helpId(option.key) : undefined}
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
                <Select.Trigger
                  id="opt-{option.key}"
                  class="w-full"
                  aria-describedby={option.help ? helpId(option.key) : undefined}
                >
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
                aria-describedby={option.help ? helpId(option.key) : undefined}
                autocomplete="off"
                disabled={running}
                oninput={(e) => onText(option, e.currentTarget.value)}
              />
            {/if}

            {#if option.help}
              <FieldDescription id={helpId(option.key)}>{option.help}</FieldDescription>
            {/if}
          </Field>
        {/each}
      </div>
    </FieldSet>
  {/each}
</div>
