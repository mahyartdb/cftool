<script lang="ts">
  import { Effect, Stream, SubscriptionRef } from "effect";
  import { ModeWatcher } from "mode-watcher";
  import { Toaster } from "svelte-sonner";
  import { readable } from "svelte/store";
  import { onMount } from "svelte";
  import { appState, init, type AppState } from "$lib/bridge";
  import Shell from "$lib/components/Shell.svelte";

  // Effect owns the state; this readable mirrors its change stream into a
  // Svelte store, so `$app` below re-renders on every update. `changes` emits
  // the current value first, so no separate seed is needed.
  const app = readable<AppState>(Effect.runSync(SubscriptionRef.get(appState)), (set) => {
    const fiber = Effect.runFork(
      Stream.runForEach(SubscriptionRef.changes(appState), (next) => Effect.sync(() => set(next))),
    );
    return () => fiber.interruptUnsafe();
  });

  let ready = $state(false);
  let error = $state<string | null>(null);

  onMount(() => {
    init()
      .then(() => (ready = true))
      .catch((e: unknown) => (error = e instanceof Error ? e.message : String(e)));
  });
</script>

<ModeWatcher />
<Toaster position="bottom-right" richColors />

{#if error}
  <div role="alert" class="bg-background text-foreground flex h-screen items-center justify-center p-8">
    <div class="max-w-md text-center">
      <h1 class="text-lg font-semibold">Couldn't start cftool</h1>
      <p class="text-muted-foreground mt-2 text-sm">{error}</p>
    </div>
  </div>
{:else if ready}
  <Shell app={$app} />
{:else}
  <div class="bg-background text-foreground flex h-screen items-center justify-center">
    <p class="text-muted-foreground text-sm">Loading…</p>
  </div>
{/if}
