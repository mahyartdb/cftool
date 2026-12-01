<script lang="ts">
  import { toast } from "svelte-sonner";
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

  async function confirm() {
    busy = true;
    await runCommand(moduleId, spec.confirm_command, values);
    busy = false;
    onClose();
  }
</script>

<Dialog.Root open onOpenChange={(o) => !o && onClose()}>
  <Dialog.Content class="sm:max-w-md">
    <Dialog.Header>
      <Dialog.Title>
        {#snippet child({ props })}
          <h2 {...props}>{spec.title}</h2>
        {/snippet}
      </Dialog.Title>
      <Dialog.Description>Enter the identity's keys. Stored locally; never sent anywhere but Cloudflare.</Dialog.Description>
    </Dialog.Header>
    <form class="grid gap-4" onsubmit={(e) => { e.preventDefault(); confirm(); }}>
      {#each spec.fields as field (field.key)}
        <Field>
          <FieldLabel for="fld-{field.key}">{field.key.replace(/_/g, " ")}</FieldLabel>
          <Input
            id="fld-{field.key}"
            type={field.secret ? "password" : "text"}
            autocomplete="off"
            bind:value={values[field.key]}
          />
        </Field>
      {/each}
      <Dialog.Footer>
        <Button type="button" variant="outline" onclick={onClose}>Cancel</Button>
        <Button type="submit" disabled={busy}>{busy ? "Saving…" : "Save"}</Button>
      </Dialog.Footer>
    </form>
  </Dialog.Content>
</Dialog.Root>
