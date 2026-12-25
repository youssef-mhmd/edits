<script lang="ts">
  // The look of the text chosen in the paragraph open in "Edit text": font,
  // size, bold, italic, underline, colour, superscript and subscript (of the text typed
  // at the caret when nothing is chosen), and the paragraph's alignment.
  // Each control shows the look all the chosen text shares, and nothing
  // pressed (or an empty field) when it differs. Changes show in the editor
  // at once and are saved with its text when it closes (one undo step).
  // Focus in these controls keeps the paragraph open; buttons never take it.
  import type { ParagraphView, ParaStylePatch } from "./api";
  import ColorPick from "./ColorPick.svelte";
  import Icon from "./Icon.svelte";
  import type { SelectionLook, TextEdits } from "./textedit";
  import { t, type Key } from "./i18n.svelte";

  interface Props {
    para: ParagraphView;
    edits: TextEdits;
    /** Installed font families: [name, has Arabic]. */
    fonts: [string, boolean][];
  }
  let { para, edits, fonts }: Props = $props();

  const COLORS: number[][] = [
    [0, 0, 0],
    [0.35, 0.35, 0.38],
    [1, 1, 1],
    [0.85, 0.15, 0.12],
    [0.95, 0.55, 0.1],
    [0.15, 0.55, 0.25],
    [0.15, 0.4, 0.8],
    [0.45, 0.2, 0.65],
  ];
  // Built in code: the characters themselves could be lost in a file.
  const SUPER = "x" + String.fromCharCode(0xb2);
  const SUB = "x" + String.fromCharCode(0x2082);
  // The selection's look, read again whenever the selection or its look changes.
  let look: SelectionLook = $state.raw({ mixed: [] });
  $effect(() => {
    // The paragraph as last restyled counts too.
    void para;
    look = edits.selectionLook();
    return edits.watch(() => (look = edits.selectionLook()));
  });
  const has = (f: string) => !look.mixed.includes(f);
  const bold = $derived(has("bold") && look.bold === true);
  const italic = $derived(has("italic") && look.italic === true);
  const underline = $derived(has("underline") && look.underline === true);
  const rise = $derived(has("rise") ? (look.rise ?? 0) : 0);
  const family = $derived(has("family") ? (look.family ?? "") : "");
  const size = $derived(
    has("size") && look.size !== undefined ? String(Math.round(look.size * 10) / 10) : "",
  );
  const ALIGNS: [ParagraphView["align"], string, Key][] = [
    ["left", "alignLeft", "item.alignLeft"],
    ["center", "alignCenter", "item.alignCenter"],
    ["right", "alignRight", "item.alignRight"],
    ["justify", "alignJustify", "etext.justify"],
  ];
  // The selection's family is offered even when it is not in the list.
  const families = $derived(
    family === "" || fonts.some(([f]) => f === family) ? fonts : [[family, false], ...fonts],
  );
  const set = (s: ParaStylePatch) => edits.restyle(s);
  const keep = (e: MouseEvent) => e.preventDefault();
</script>

<span
  class="parabar"
  role="group"
  aria-label={t("etext.bar")}
  onfocusout={(e) => edits.barBlur(e.relatedTarget)}
>
  <div class="grp" role="group" aria-label={t("grp.text")}>
    <div class="cmds">
      <select
        class="font"
        value={family}
        title={t("item.font")}
        aria-label={t("item.font")}
        onchange={(e) => set({ family: e.currentTarget.value })}
      >
        {#each families as [name] (name)}
          <option value={name}>{name}</option>
        {/each}
      </select>
      <input
        class="size"
        type="number"
        min="4"
        max="400"
        step="0.5"
        value={size}
        title={t("item.size")}
        aria-label={t("item.size")}
        onchange={(e) => {
          const v = Number(e.currentTarget.value);
          if (v >= 4 && v <= 400) set({ size: v });
        }}
      />
      <button
        class="mark"
        class:active={bold}
        aria-pressed={bold}
        title={t("item.bold")}
        onmousedown={keep}
        onclick={() => set({ bold: !bold })}
      >
        <b>B</b>
      </button>
      <button
        class="mark"
        class:active={italic}
        aria-pressed={italic}
        title={t("item.italic")}
        onmousedown={keep}
        onclick={() => set({ italic: !italic })}
      >
        <i>I</i>
      </button>
      <button
        class="mark"
        class:active={underline}
        aria-pressed={underline}
        title={t("para.underline")}
        aria-label={t("para.underline")}
        onmousedown={keep}
        onclick={() => set({ underline: !underline })}
      >
        <u>U</u>
      </button>
      <button
        class="mark"
        class:active={rise > 0}
        aria-pressed={rise > 0}
        title={t("para.super")}
        onmousedown={keep}
        onclick={() => set({ script: rise > 0 ? "none" : "super" })}
      >
        {SUPER}
      </button>
      <button
        class="mark"
        class:active={rise < 0}
        aria-pressed={rise < 0}
        title={t("para.sub")}
        onmousedown={keep}
        onclick={() => set({ script: rise < 0 ? "none" : "sub" })}
      >
        {SUB}
      </button>
      <ColorPick
        kind="text"
        colors={COLORS}
        value={look.color ?? null}
        known={has("color")}
        label={t("item.textColor")}
        {keep}
        onpick={(c) => c && set({ color: c })}
      />
    </div>
    <span class="gname" aria-hidden="true">{t("grp.text")}</span>
  </div>
  <span class="sep"></span>
  <div class="grp" role="group" aria-label={t("grp.para")}>
    <div class="cmds">
      {#each ALIGNS as [al, icon, key] (al)}
        <button
          class="mark"
          class:active={para.align === al}
          aria-pressed={para.align === al}
          title={t(key)}
          aria-label={t(key)}
          onmousedown={keep}
          onclick={() => set({ align: al })}
        >
          <Icon name={icon} size={18} />
        </button>
      {/each}
    </div>
    <span class="gname" aria-hidden="true">{t("grp.para")}</span>
  </div>
</span>

<style>
  /* Named groups and flat buttons as on the ribbon (app.css). */
  .parabar {
    display: flex;
    align-items: center;
    gap: 2px;
    flex-wrap: nowrap;
  }
  .font {
    max-width: 170px;
  }
  .size {
    width: 4.5em;
  }
  select,
  input {
    height: 30px;
    padding: 0 8px;
  }
  .mark {
    min-width: 32px;
    justify-content: center;
    font-size: 15px;
  }
</style>
