<script lang="ts">
  import {
    pagesDecorate,
    pagesDelete,
    pagesDuplicate,
    pagesMove,
    pagesRotate,
    pagesUndecorate,
    type Decor,
  } from "./api";
  import CropDialog from "./CropDialog.svelte";
  import HeaderDialog from "./HeaderDialog.svelte";
  import MergeDialog from "./MergeDialog.svelte";
  import NewDocDialog from "./NewDocDialog.svelte";
  import type { Organize } from "./organize.svelte";
  import PageGrid from "./PageGrid.svelte";
  import PicturesDialog from "./PicturesDialog.svelte";
  import SplitDialog from "./SplitDialog.svelte";
  import { baseName, type Tab } from "./tabs";
  import type { Viewer } from "./viewer";

  /** The page grid with its dialogs, and the dialogs that make new documents (`organize.svelte.ts`). */
  let {
    org,
    viewer,
    active,
    page,
    ocrInstalled,
    onprint,
  }: {
    org: Organize;
    viewer: Viewer | null;
    active: Tab | null;
    page: number;
    ocrInstalled: boolean;
    onprint: () => void;
  } = $props();
</script>

{#if viewer && active?.organize}
  {#key active.id}
    <PageGrid
      {viewer}
      start={page}
      onmove={(pages, before) => org.pageEdit((doc) => pagesMove(doc, pages, before)).catch(() => {})}
      onrotate={(pages, q) => org.pageEdit((doc) => pagesRotate(doc, pages, q)).catch(() => {})}
      ondelete={(pages) => org.pageEdit((doc) => pagesDelete(doc, pages)).catch(() => {})}
      onduplicate={(pages) => org.pageEdit((doc) => pagesDuplicate(doc, pages)).catch(() => {})}
      oninsert={org.insertPages}
      onextract={(pages) => void org.extractPages(pages)}
      oncrop={(pages) => (org.cropFor = pages)}
      onheader={(pages) => (org.headerFor = pages)}
      onsplit={() => (org.splitOpen = true)}
      ondone={(p) => org.setOrganize(false, p)}
      {onprint}
    />
  {/key}
{/if}
{#if org.cropFor && viewer}
  <CropDialog
    chosen={org.cropFor}
    count={viewer.pageCount}
    oncrop={org.cropPages}
    onclose={() => (org.cropFor = null)}
  />
{/if}
{#if org.headerFor && viewer}
  <HeaderDialog
    chosen={org.headerFor}
    count={viewer.pageCount}
    ondecorate={(pages, d: Decor) => org.pageEdit((doc) => pagesDecorate(doc, pages, d))}
    onremove={(pages) => org.pageEdit((doc) => pagesUndecorate(doc, pages))}
    onclose={() => (org.headerFor = null)}
  />
{/if}
{#if org.splitOpen && viewer && active}
  <SplitDialog
    count={viewer.pageCount}
    outline={active.outline}
    base={baseName(active.path)}
    onsplit={org.splitPages}
    onclose={() => (org.splitOpen = false)}
  />
{/if}
{#if org.newOpen}
  <NewDocDialog onmake={org.makeNew} onclose={() => (org.newOpen = false)} />
{/if}
{#if org.picturesOpen}
  <PicturesDialog
    canOcr={ocrInstalled}
    onmake={org.makePictures}
    onclose={() => (org.picturesOpen = false)}
  />
{/if}
{#if org.mergeFiles_}
  <MergeDialog initial={org.mergeFiles_} onmerge={org.combine} onclose={() => (org.mergeFiles_ = null)} />
{/if}
