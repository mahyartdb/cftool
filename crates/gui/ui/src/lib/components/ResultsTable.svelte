<script lang="ts">
  import CheckIcon from "@lucide/svelte/icons/check";
  import CopyIcon from "@lucide/svelte/icons/copy";
  import FileDownIcon from "@lucide/svelte/icons/file-down";
  import TriangleAlertIcon from "@lucide/svelte/icons/triangle-alert";
  import { Badge } from "$lib/components/ui/badge";
  import { Checkbox } from "$lib/components/ui/checkbox";
  import * as Table from "$lib/components/ui/table";
  import { setShowFiltered, type AppState, type Row } from "$lib/bridge";
  import type { ModuleDecl } from "$lib/schemas";
  import ExportDialog from "./ExportDialog.svelte";

  let { module, app }: { module: ModuleDecl; app: AppState } = $props();

  // Config export is a WARP capability: its exporter renders the stored WARP
  // identity. The CDN module has no identity to export, so no button there.
  const canExport = $derived(module.id === "warp");
  let exporting = $state<string | null>(null);

  const rows = $derived(app.showFiltered ? app.rows : app.rows.filter((r) => !r.filtered));
  const filteredCount = $derived(app.rows.filter((r) => r.filtered).length);
  const numeric = new Set(["rtt_ms", "tun_rtt_ms", "loss_pct", "attempts", "port", "speed_mb_per_s"]);

  /** The one column that can run long; it sticks and yields width. */
  const isAddress = (key: string) => key === "endpoint" || key === "ip";

  const fmt = new Intl.NumberFormat(undefined, { maximumFractionDigits: 3 });

  function cell(row: Row, key: string): string {
    const c = row.cells.find((x) => x.key === key);
    // An empty string is a missing value too: the WARP meta fetch sets
    // node_location to "" once it lands, while an unvalidated row sends null.
    if (!c || c.value === null || c.value === "") return "—";
    if (typeof c.value === "number") return fmt.format(c.value);
    return String(c.value);
  }

  // "torn-down" is a status with a visual cue beyond colour (WCAG 1.4.1): the
  // badge carries an icon, so the state survives for colour-blind and SR users.
  function statusVariant(row: Row): "default" | "secondary" | "destructive" | "outline" {
    const status = row.cells.find((x) => x.key === "status")?.value;
    if (status === "torn-down") return "destructive";
    if (status === "cookie") return "outline";
    if (status === "origin-suspect") return "destructive";
    if (status === "alive" || status === "ok") return "secondary";
    return "default";
  }

  let copied = $state<string | null>(null);
  async function copyEndpoint(endpoint: string) {
    try {
      await navigator.clipboard.writeText(endpoint);
      copied = endpoint;
    } catch {
      copied = null;
    }
  }
</script>

<div class="border-border flex min-h-0 flex-1 flex-col overflow-hidden rounded-lg border">
  <div class="bg-muted/40 flex items-center justify-between border-b px-3 py-2">
    <span class="text-sm font-medium" id="results-heading">{module.name} results</span>
    <label class="flex flex-row flex-nowrap items-center gap-2 whitespace-nowrap text-xs">
      <Checkbox
        checked={app.showFiltered}
        onCheckedChange={(v) => setShowFiltered(v === true)}
        aria-describedby="filtered-count"
      />
      <span>Show filtered</span>
      {#if filteredCount > 0}
        <Badge variant="outline" id="filtered-count">
          {filteredCount}
        </Badge>
      {/if}
    </label>
  </div>
  <p class="sr-only" role="status">
    {rows.length}
    {rows.length === 1 ? "row" : "rows"}{filteredCount > 0 && !app.showFiltered
      ? `, ${filteredCount} filtered hidden`
      : ""}
  </p>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
  <div
    id="results-region"
    tabindex="-1"
    class="min-h-0 flex-1 overflow-auto focus:outline-none focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
    role="region"
    aria-labelledby="results-heading"
  >
    <Table.Root>
      <Table.Caption class="sr-only">
        {module.name} results, {rows.length} rows
      </Table.Caption>
      <Table.Header>
        <Table.Row>
          {#each module.columns as col (col.key)}
            <Table.Head
              scope="col"
              class="{numeric.has(col.key) ? 'text-right' : ''} {col.header.length > 8 ? 'max-w-28 whitespace-normal normal-case tracking-normal' : ''} {isAddress(col.key) ? 'left-0 z-30' : ''}"
            >{col.header}</Table.Head>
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
            <!-- The address cell is sticky and must stay opaque, including on
                 hover, so the row carries `group` and the cell paints solid
                 backgrounds itself instead of inheriting the row's translucent
                 hover tint. -->
            <Table.Row class="group bg-background">
              {#each module.columns as col (col.key)}
                <Table.Cell
                  class="{numeric.has(col.key) ? 'text-right tabular-nums' : 'font-mono text-xs'}
                    {isAddress(col.key) ? 'sticky left-0 z-20 border-r bg-background group-hover:bg-[color-mix(in_oklch,var(--muted)_50%,var(--background))]' : ''}"
                >
                  {#if col.key === "status"}
                    <Badge variant={statusVariant(row)} class="font-sans">
                      {#if cell(row, col.key) === "torn-down"}
                        <TriangleAlertIcon class="size-3" aria-hidden="true" />
                      {/if}
                      {cell(row, col.key)}
                    </Badge>
                  {:else if col.key === "endpoint" || col.key === "ip"}
                    <span class="flex min-w-0 max-w-full items-center gap-1">
                      <span class="min-w-0">{cell(row, col.key)}</span>
                      <span class="flex shrink-0 items-center">
                        <button
                          type="button"
                          class="text-muted-foreground hover:text-foreground focus-visible:ring-ring inline-flex size-6 items-center justify-center rounded focus-visible:ring-2"
                          aria-label="Copy {cell(row, col.key)} to clipboard"
                          title="Copy"
                          onclick={() => copyEndpoint(cell(row, col.key))}
                        >
                          {#if copied === cell(row, col.key)}
                            <CheckIcon class="size-3" aria-hidden="true" />
                            <span class="sr-only" role="status">Copied</span>
                          {:else}
                            <CopyIcon class="size-3" aria-hidden="true" />
                          {/if}
                        </button>
                        {#if canExport}
                          <button
                            type="button"
                            class="text-muted-foreground hover:text-foreground focus-visible:ring-ring inline-flex size-6 items-center justify-center rounded focus-visible:ring-2 disabled:opacity-50"
                            aria-label="Export a client config for {cell(row, col.key)}"
                            title="Export config"
                            disabled={exporting !== null}
                            onclick={() => (exporting = cell(row, col.key))}
                          >
                            <FileDownIcon class="size-3" aria-hidden="true" />
                          </button>
                        {/if}
                      </span>
                    </span>
                  {:else if col.key === "noise_preset"}
                    <span class="text-muted-foreground font-sans text-xs">{cell(row, col.key)}</span>
                  {:else if col.key === "truncated"}
                    {cell(row, col.key) === "true" ? "Yes" : "—"}
                  {:else}
                    {cell(row, col.key)}
                  {/if}
                </Table.Cell>
              {/each}
            </Table.Row>
          {/each}
        {/if}
      </Table.Body>
    </Table.Root>
  </div>
</div>

{#if exporting}
  <ExportDialog endpoint={exporting} onClose={() => (exporting = null)} />
{/if}
