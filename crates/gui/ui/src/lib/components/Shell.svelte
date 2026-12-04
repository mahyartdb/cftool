<script lang="ts">
  import { Option } from "effect";
  import { Badge } from "$lib/components/ui/badge";
  import { Button } from "$lib/components/ui/button";
  import { Separator } from "$lib/components/ui/separator";
  import { cancelScan, dismissNotice, runCommand, selectModule, startScan, type AppState } from "$lib/bridge";
  import type { ModuleDecl } from "$lib/schemas";
  import OptionsForm from "./OptionsForm.svelte";
  import IdentityDialog from "./IdentityDialog.svelte";
  import ResultsTable from "./ResultsTable.svelte";

  let { app }: { app: AppState } = $props();

  // Derived views of the phase so the template narrows without casting.
  const module = $derived(app.modules.find((m) => m.id === app.selectedId));
  const running = $derived(app.phase._tag === "Running" ? app.phase : null);
  const done = $derived(app.phase._tag === "Done" ? app.phase.summary : null);
  const failed = $derived(app.phase._tag === "Failed" ? app.phase.message : null);

  // Module-declared actions, resolved by kind; the shell has no module branch.
  const dialogs = $derived(new Map((module?.dialogs ?? []).map((d) => [d.id, d])));
  let openDialog = $state<string | null>(null);

  async function onAction(action: { kind: string; target: string }) {
    if (!module) return;
    if (action.kind === "open-dialog") {
      openDialog = action.target;
      return;
    }
    await runCommand(module.id, action.target);
  }
</script>

<div class="bg-background text-foreground flex h-screen w-screen overflow-hidden">
  <!-- Sidebar: modules + identity -->
  <aside class="bg-sidebar text-sidebar-foreground flex w-60 shrink-0 flex-col border-r">
    <div class="px-4 pt-5 pb-3">
      <div class="flex items-center gap-2">
        <span class="inline-block size-2.5 rounded-full bg-orange-500"></span>
        <span class="font-semibold tracking-tight">cftool</span>
      </div>
      <p class="text-muted-foreground mt-1 text-xs">Cloudflare endpoint scanner</p>
    </div>
    <nav class="flex-1 px-2" aria-label="Modules">
      {#each app.modules as m (m.id)}
        <button
          type="button"
          class="hover:bg-sidebar-accent hover:text-sidebar-accent-foreground flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-sm transition-colors disabled:opacity-60"
          class:bg-sidebar-accent={m.id === app.selectedId}
          class:font-medium={m.id === app.selectedId}
          disabled={!!running}
          aria-current={m.id === app.selectedId ? "page" : undefined}
          onclick={() => selectModule(m.id)}
        >
          {m.name}
        </button>
      {/each}
    </nav>
    <Separator class="mx-3" />
    <div class="px-4 py-3 text-xs">
      <div class="flex items-center justify-between">
        <span class="text-muted-foreground">WARP identity</span>
        {#if app.identityPresent}
          <Badge variant="secondary">registered</Badge>
        {:else}
          <Badge variant="outline">none</Badge>
        {/if}
      </div>
      {#if !app.identityPresent}
        <p class="text-muted-foreground mt-1.5 leading-snug">
          WARP scans need an identity. Register one or import its keys.
        </p>
      {/if}
    </div>
  </aside>

  <!-- Main -->
  <main class="flex min-w-0 flex-1 flex-col">
    <header class="flex items-center justify-between gap-4 border-b px-6 py-3">
      <div class="min-w-0 flex items-baseline gap-3">
        <h1 class="truncate text-base font-semibold">{module?.name}</h1>
        <p class="text-muted-foreground truncate text-xs">{module?.description}</p>
      </div>
      <div class="flex shrink-0 items-center gap-2">
        <!-- The results table owns ~100 focus stops (a copy and export button
             per row); without this a keyboard user tabs through all of them. -->
        <a
          href="#results-region"
          class="sr-only focus:not-sr-only focus:absolute focus:z-50 focus:rounded-md focus:bg-background focus:px-3 focus:py-2 focus:text-sm focus:underline focus:shadow-lg"
          onclick={(e) => {
            e.preventDefault();
            document.getElementById("results-region")?.focus();
          }}
        >
          Skip to results
        </a>
        {#each module?.actions ?? [] as action (action.id)}
          {#if action.kind === "open-dialog"}
            <Button variant="outline" size="sm" disabled={!!running} onclick={() => (openDialog = action.target)}>
              {action.label}
            </Button>
          {:else}
            <Button variant="outline" size="sm" disabled={!!running} onclick={() => onAction(action)}>
              {action.label}
            </Button>
          {/if}
        {/each}
      </div>
    </header>

    {#if Option.isSome(app.notice)}
      <div class="border-b px-6 py-2 text-sm" role="status">
        <span class="text-muted-foreground">{app.notice.value}</span>
        <button class="text-muted-foreground hover:text-foreground ml-2 text-xs underline" onclick={() => dismissNotice()}>
          Dismiss
        </button>
      </div>
    {/if}

    <!-- Two scroll owners, one each: the form scrolls its own region; the
         results region fills the rest and scrolls its table. The table is
         then reachable at any window height and any module's field count. -->
    <div class="flex min-h-0 flex-1 flex-col gap-4 px-6 py-4">
      <div class="flex flex-none flex-col gap-4">
        {#if module}
          <div class="max-h-[45vh] overflow-y-auto pr-1">
            <OptionsForm {module} {app} running={!!running} />
          </div>
        {/if}

        <!-- Scan bar -->
        <div class="flex items-center gap-3">
          {#if running}
            <Button size="sm" variant="secondary" onclick={() => void cancelScan()}>Cancel</Button>
            <progress
              class="bg-muted h-2 w-48 appearance-none overflow-hidden rounded-full border-0 [&::-webkit-progress-bar]:bg-transparent [&::-webkit-progress-value]:bg-primary [&::-webkit-progress-value]:transition-[inline-size] [&::-moz-progress-bar]:bg-primary"
              max={running.total}
              value={running.completed}
              aria-label="Scan progress"
            ></progress>
            <span class="text-muted-foreground text-sm tabular-nums" role="status">
              {running.completed} / {running.total} probed · {running.alive} alive
            </span>
          {:else}
            <Button size="sm" onclick={() => void startScan()}>Start scan</Button>
            {#if done}
              <span class="text-muted-foreground text-sm tabular-nums" role="status">
                Done in {(done.wall_ms / 1000).toFixed(1)}s · {done.probed} probed ·
                {done.alive} alive · {done.filtered} filtered
                {#if done.cancelled}· cancelled{/if}
              </span>
            {:else if failed}
              <span class="text-destructive text-sm" role="alert">{failed}</span>
            {/if}
          {/if}
        </div>
      </div>

      {#if module}
        <div class="flex min-h-0 flex-1 flex-col">
          <ResultsTable {module} {app} />
        </div>
      {/if}
    </div>
  </main>
</div>

{#if openDialog && dialogs.has(openDialog)}
  <IdentityDialog spec={dialogs.get(openDialog)!} moduleId={module!.id} onClose={() => (openDialog = null)} />
{/if}
