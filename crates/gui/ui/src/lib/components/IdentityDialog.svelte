<script lang="ts">
  import { Button } from "$lib/components/ui/button";
  import * as Dialog from "$lib/components/ui/dialog";
  import { Field, FieldLabel } from "$lib/components/ui/field";
  import { Input } from "$lib/components/ui/input";
  import { runCommand } from "$lib/bridge";
  import type { DialogDecl } from "$lib/schemas";

  let {
    spec,
    moduleId,
    onClose,
  }: { spec: DialogDecl; moduleId: string; onClose: () => void } = $props();

  let values = $state<Record<string, string>>({});
  let busy = $state(false);
  let error = $state<string | null>(null);

  async function confirm() {
    busy = true;
    error = null;
    try {
      await runCommand(moduleId, spec.confirm_command, values);
    } catch (e) {
      // Stay open on failure so the user can retry; runCommand also surfaces
      // errors as a notice, this keeps the message next to the form.
      error = e instanceof Error ? e.message : String(e);
    }
    busy = false;
    if (!error) onClose();
  }
</script>

<Dialog.Root open onOpenChange={(o) => !o && !busy && onClose()}>
  <Dialog.Content aria-describedby={undefined} class="sm:max-w-md">
    <Dialog.Header>
      <Dialog.Title>
        {#snippet child({ props })}
          <h2 {...props}>{spec.title}</h2>
        {/snippet}
      </Dialog.Title>
      <Dialog.Description>Enter the identity's keys. Stored locally; never sent anywhere but Cloudflare.</Dialog.Description>
    </Dialog.Header>
    <form class="grid gap-4" onsubmit={(e) => { e.preventDefault(); confirm(); }}>
      {#each spec.fields as field, i (field.key)}
        <Field>
          <FieldLabel for="fld-{field.key}">{field.key.replace(/_/g, " ")}</FieldLabel>
          <Input
            id="fld-{field.key}"
            type={field.secret ? "password" : "text"}
            autocomplete={field.secret ? "new-password" : "off"}
            autofocus={i === 0}
            bind:value={values[field.key]}
          />
        </Field>
      {/each}
      {#if error}
        <p class="text-destructive text-sm" role="alert">{error}</p>
      {/if}
      <Dialog.Footer>
        <Button type="button" variant="outline" onclick={onClose} disabled={busy}>Cancel</Button>
        <Button type="submit" disabled={busy} aria-busy={busy}>{busy ? "Saving…" : "Save"}</Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>
