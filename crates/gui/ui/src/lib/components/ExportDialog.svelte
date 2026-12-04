<script lang="ts">
  import CheckIcon from "@lucide/svelte/icons/check";
  import CopyIcon from "@lucide/svelte/icons/copy";
  import { Button } from "$lib/components/ui/button";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import * as Dialog from "$lib/components/ui/dialog";
  import { Field, FieldLabel } from "$lib/components/ui/field";
  import * as Select from "$lib/components/ui/select";
  import { exportFile, renderConfig } from "$lib/bridge";

  let { endpoint, onClose }: { endpoint: string; onClose: () => void } = $props();

  // The names are the backend's `ConfigFormat::NAMES`; the label is what a
  // person picks by. The tuple type makes "at least one" a fact, not an assert.
  const FORMATS = [
    { name: "wg", label: "WireGuard (.conf)" },
    { name: "awg", label: "AmneziaWG (.conf)" },
    { name: "mihomo", label: "mihomo / Clash Meta (YAML)" },
  ] as const;

  let format = $state<string>(FORMATS[0].name);
  let config = $state("");
  let error = $state<string | null>(null);
  let busy = $state(false);
  let revealed = $state(false);
  let copied = $state(false);

  // A config carries the identity's private key, so it stays masked until the
  // user asks to see it: a default that puts a secret on screen is a leak.
  const preview = $derived(
    revealed ? config : config.replace(/^(PrivateKey\s*=\s*|private-key:\s*)(.+)$/gm, "$1••••••••"),
  );
  const defaultName = $derived(
    `cftool-${endpoint.replace(":", "_")}.${format === "mihomo" ? "yaml" : "conf"}`,
  );

  async function load() {
    busy = true;
    error = null;
    copied = false;
    try {
      config = await renderConfig(endpoint, format);
    } catch (e) {
      config = "";
      error = e instanceof Error ? e.message : String(e);
    }
    busy = false;
  }

  // The first render happens once, on mount; later ones follow a format change.
  $effect(() => {
    format;
    if (config === "" && !error) void load();
  });

  async function copy() {
    try {
      await navigator.clipboard.writeText(config);
      copied = true;
    } catch {
      copied = false;
    }
  }
</script>

<Dialog.Root open onOpenChange={(o) => !o && !busy && onClose()}>
  <Dialog.Content aria-describedby={undefined} class="sm:max-w-lg">
    <Dialog.Header>
      <Dialog.Title>
        {#snippet child({ props })}
          <h2 {...props}>Export config for {endpoint}</h2>
        {/snippet}
      </Dialog.Title>
      <Dialog.Description>
        A ready-to-import client config for the stored identity on this endpoint.
        It contains the private key: keep it to yourself.
      </Dialog.Description>
    </Dialog.Header>

    <div class="grid gap-4">
      <Field>
        <FieldLabel for="export-format">Format</FieldLabel>
        <Select.Root
          type="single"
          bind:value={format}
          disabled={busy}
          onValueChange={() => void load()}
        >
          <Select.Trigger id="export-format" class="w-full">
            <Select.Value />
          </Select.Trigger>
          <Select.Content>
            {#each FORMATS as f (f.name)}
              <Select.Item value={f.name} label={f.label} />
            {/each}
          </Select.Content>
        </Select.Root>
      </Field>

      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {:else}
        <label class="flex items-center gap-2 text-xs">
          <Checkbox id="export-reveal" bind:checked={revealed} disabled={busy} />
          <span>Show private key</span>
        </label>
        <pre
          class="bg-muted max-h-64 overflow-auto rounded-lg border p-3 font-mono text-xs"
          aria-busy={busy}
          aria-label={revealed ? "Config preview, private key shown" : "Config preview, private key hidden"}
        >{busy ? "Rendering…" : preview}</pre>
      {/if}
    </div>

    <Dialog.Footer>
      <Button type="button" variant="outline" onclick={onClose} disabled={busy}>Close</Button>
      <Button type="button" variant="outline" onclick={copy} disabled={busy || !config}>
        {#if copied}
          <CheckIcon class="size-3.5" aria-hidden="true" />
          Copied
        {:else}
          <CopyIcon class="size-3.5" aria-hidden="true" />
          Copy
        {/if}
      </Button>
      <Button
        type="button"
        onclick={async () => {
          if (await exportFile(defaultName, config)) onClose();
        }}
        disabled={busy || !config}
      >
        Save…
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
