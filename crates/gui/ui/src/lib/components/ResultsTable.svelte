<script lang="ts">
  import { Badge } from "$lib/components/ui/badge";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import * as Table from "$lib/components/ui/table";
  import { setShowFiltered, type AppState, type Row } from "$lib/bridge";
  import type { ModuleDecl } from "$lib/schemas";

  let { module, app }: { module: ModuleDecl; app: AppState } = $props();

  const rows = $derived(app.showFiltered ? app.rows : app.rows.filter((r) => !r.filtered));
  const numeric = new Set(["rtt_ms", "loss_pct", "attempts", "port", "speed_mb_per_s"]);

  function cell(row: Row, key: string): string {
    const c = row.cells.find((x) => x.key === key);
    if (!c || c.value === null) return "—";
    if (typeof c.value === "number") return Number.isInteger(c.value) ? String(c.value) : c.value.toFixed(3).replace(/\.?0+$/, "");
    return String(c.value);
  }
</script>

<div class="border-border flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border">
  <div class="bg-muted/40 flex items-center justify-between border-b px-3 py-2">
    <span class="text-sm font-medium">Results</span>
    <label class="flex items-center gap-2 text-xs">
      <Checkbox checked={app.showFiltered} onCheckedChange={(v) => setShowFiltered(v === true)} />
      Show filtered
      {#if app.rows.some((r) => r.filtered)}
        <Badge variant="outline" class="ml-1">{app.rows.filter((r) => r.filtered).length}</Badge>
      {/if}
    </label>
  </div>
  <div class="min-h-0 flex-1 overflow-auto">
    <Table.Root>
      <Table.Header>
        <Table.Row>
          {#each module.columns as col (col.key)}
            <Table.Head class={numeric.has(col.key) ? "text-right" : ""}>{col.header}</Table.Head>
          {/each}
        </Table.Row>
      </Table.Header>
      <Table.Body>
        {#if rows.length === 0}
          <Table.Row>
            <Table.Cell colspan={module.columns.length} class="text-muted-foreground h-24 text-center">
              {app.phase._tag === "Running"
                ? "Probing…"
                : app.phase._tag === "Done"
                  ? "No endpoints passed the filters"
                  : "Run a scan to see results"}
            </Table.Cell>
          </Table.Row>
        {:else}
          {#each rows as row, i (i)}
            <Table.Row>
              {#each module.columns as col (col.key)}
                <Table.Cell class={numeric.has(col.key) ? "text-right tabular-nums" : "font-mono text-xs"}>
                  {cell(row, col.key)}
                </Table.Cell>
              {/each}
            </Table.Row>
          {/each}
        {/if}
      </Table.Body>
    </Table.Root>
  </div>
</div>
