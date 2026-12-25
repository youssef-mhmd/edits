<script lang="ts">
  import type { MeasureStatus } from "./measure";
  import type { Scaling } from "./scaling.svelte";
  import type { Viewer } from "./viewer";

  /** The scale dialog, loaded on first use. */
  let { scaling, viewer, status }: { scaling: Scaling; viewer: Viewer | null; status: MeasureStatus | null } =
    $props();
</script>

{#if scaling.ask && !scaling.ask.hidden && viewer}
  {@const ask = scaling.ask}
  {@const v = viewer}
  {#await import("./ScaleDialog.svelte") then m}
    <m.default
      page={ask.page}
      count={v.pageCount}
      missing={ask.missing}
      current={status?.page === ask.page ? status.ratio : null}
      drawn={ask.drawn}
      onapply={scaling.apply}
      ondraw={scaling.draw}
      onpoints={() => v.measure.usePoints(ask.page)}
      onclose={scaling.close}
    />
  {/await}
{/if}
