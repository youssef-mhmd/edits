// Editing text already on a page (M7). Pointing shows the paragraph under
// the pointer; a click opens it for writing in place, set as the page sets
// it; leaving the editor gives the paragraph its new text (one undo step).
// The page is then drawn again from the document, so what shows is what is
// saved. While a paragraph is open, the Format tab (ParaBar) changes its
// font, size, style, colour and alignment; the editor shows the new look at
// once and the change goes with the text. Paragraph geometry is in page
// fractions, sizes in points.

import {
  paragraphSet,
  paragraphsPage,
  scanSet,
  type Changed,
  type ParaStylePatch,
  type ParagraphView,
} from "./api";
import { t, type Key } from "./i18n.svelte";

/** Why a paragraph cannot be edited, in words. */
const refusal = (p: ParagraphView) => t(`etext.no.${p.refused ?? "unknown"}` as Key);

export interface TextEditHost {
  doc(): number;
  /** CSS pixels per point. */
  zoom(): number;
  /** The layer over page `i` (in page fractions), or null when not shown. */
  layer(i: number): HTMLDivElement | null;
  changed(c: Changed): void;
  error(e: unknown): void;
  /** The paragraph open for writing, with its look so far; null when none is. */
  editing(p: ParagraphView | null): void;
  /** A press on a page with no text at all (a scan not yet recognised). */
  noText(page: number): void;
}

/** Controls that work on the open paragraph: focus there does not close it. */
const BAR = ".parabar";

const pct = (v: number) => `${(v * 100).toFixed(4)}%`;

export class TextEdits {
  private pages = new Map<number, Promise<ParagraphView[]>>();
  private hovered: HTMLDivElement | null = null;
  private editing: {
    page: number;
    para: ParagraphView;
    area: HTMLTextAreaElement;
    note: HTMLDivElement;
    style: ParaStylePatch;
  } | null = null;

  constructor(private host: TextEditHost) {}

  private paragraphs(page: number): Promise<ParagraphView[]> {
    let p = this.pages.get(page);
    if (!p) {
      p = paragraphsPage(this.host.doc(), page).catch((e) => {
        this.pages.delete(page);
        throw e;
      });
      this.pages.set(page, p);
    }
    return p;
  }

  /** Pages whose text changed: their paragraphs are read again when needed. */
  forget(pages: number[]) {
    for (const p of pages) this.pages.delete(p);
  }

  private async at(page: number, fx: number, fy: number): Promise<ParagraphView | null> {
    const paras = await this.paragraphs(page);
    // A little around each paragraph counts, so lines are easy to hit.
    const m = 0.004;
    const hits = paras.filter(
      (p) => fx >= p.rect[0] - m && fx <= p.rect[2] + m && fy >= p.rect[1] - m && fy <= p.rect[3] + m,
    );
    // The smallest one: a heading inside a wide box is still found.
    hits.sort(
      (a, b) =>
        (a.rect[2] - a.rect[0]) * (a.rect[3] - a.rect[1]) - (b.rect[2] - b.rect[0]) * (b.rect[3] - b.rect[1]),
    );
    return hits[0] ?? null;
  }

  /** Shows the paragraph under the pointer. */
  async hover(page: number, fx: number, fy: number) {
    if (this.editing) return;
    const p = await this.at(page, fx, fy).catch(() => null);
    const layer = this.host.layer(page);
    if (!p || !layer) {
      this.clearHover();
      return;
    }
    let box = this.hovered;
    if (!box || box.parentElement !== layer) {
      this.clearHover();
      box = document.createElement("div");
      box.className = "tpara";
      layer.append(box);
      this.hovered = box;
    }
    box.classList.toggle("refused", p.refused !== null);
    box.title = p.refused ? refusal(p) : "";
    const s = box.style;
    s.left = pct(p.rect[0]);
    s.top = pct(p.rect[1]);
    s.width = pct(p.rect[2] - p.rect[0]);
    s.height = pct(p.rect[3] - p.rect[1]);
  }

  clearHover() {
    this.hovered?.remove();
    this.hovered = null;
  }

  /** Opens the paragraph under the pointer for writing. */
  async down(page: number, fx: number, fy: number) {
    this.finish();
    let p: ParagraphView | null;
    try {
      p = await this.at(page, fx, fy);
    } catch (e) {
      this.host.error(e);
      return;
    }
    if (!p) {
      // A scan whose text is not recognised yet: offer to recognise it.
      const all = await this.paragraphs(page).catch(() => null);
      if (all && all.length === 0) this.host.noText(page);
      return;
    }
    if (p.refused) {
      this.host.error(refusal(p));
      return;
    }
    this.open(page, p);
  }

  private open(page: number, p: ParagraphView) {
    const layer = this.host.layer(page);
    if (!layer) return;
    this.clearHover();
    const area = document.createElement("textarea");
    area.className = "iedit tedit";
    area.value = p.text;
    area.spellcheck = true;
    // Right-to-left paragraphs are written right to left; the browser moves
    // the caret through mixed Arabic and English as it shows them.
    area.dir = p.rtl ? "rtl" : "ltr";
    const st = area.style;
    // A little room around the text, so the caret at either end shows.
    const pad = 2;
    st.left = `calc(${pct(p.rect[0])} - ${pad}px)`;
    st.top = `calc(${pct(p.rect[1])} - ${pad}px)`;
    st.width = `calc(${pct(p.rect[2] - p.rect[0])} + ${2 * pad + 1}px)`;
    st.minHeight = `calc(${pct(p.rect[3] - p.rect[1])} + ${2 * pad}px)`;
    st.padding = `${pad}px`;
    this.look(area, p, layer);
    const grow = () => {
      area.style.height = "auto";
      area.style.height = `${area.scrollHeight}px`;
    };
    area.addEventListener("input", () => {
      grow();
      this.fontNote();
    });
    area.addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Escape") {
        area.value = p.text;
        if (this.editing) this.editing.style = {};
        this.finish();
      } else if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
        this.finish();
      }
    });
    area.addEventListener("mousedown", (e) => e.stopPropagation());
    area.addEventListener("blur", (e) => {
      if (!inBar(e.relatedTarget)) this.finish();
    });
    // Which font the text will be set in, when it is not the file's own.
    const note = document.createElement("div");
    note.className = "tnote";
    note.style.left = pct(p.rect[0]);
    note.style.bottom = `calc(${pct(1 - p.rect[1])} + ${pad + 4}px)`;
    layer.append(note, area);
    this.editing = { page, para: p, area, note, style: {} };
    this.fontNote();
    grow();
    area.focus();
    this.host.editing(p);
  }

  /** Sets the editor's text in the paragraph's look. */
  private look(area: HTMLTextAreaElement, p: ParagraphView, layer: HTMLDivElement) {
    const z = this.host.zoom();
    const st = area.style;
    st.fontSize = `${p.size * z}px`;
    st.lineHeight = `${p.spacing * z}px`;
    st.textIndent = `${p.indent * layer.getBoundingClientRect().width}px`;
    st.fontFamily = `"${p.family}", serif`;
    st.fontWeight = p.bold ? "700" : "400";
    st.fontStyle = p.italic ? "italic" : "normal";
    st.color = `rgb(${p.color.map((c) => Math.round(c * 255)).join(" ")})`;
    st.textAlign = p.align === "justify" ? "justify" : p.align;
  }

  /** The open paragraph with its look so far. */
  private shown(): ParagraphView | null {
    const ed = this.editing;
    if (!ed) return null;
    const s = ed.style;
    const p = { ...ed.para, ...s } as ParagraphView;
    if (s.size !== undefined && s.size !== ed.para.size) {
      // As the engine does: spacing and indent go with the size.
      const k = s.size / ed.para.size;
      p.spacing = ed.para.spacing * k;
      p.indent = ed.para.indent * k;
    }
    if (s.family !== undefined && s.family !== ed.para.family) p.substitute = null;
    return p;
  }

  /** Changes the open paragraph's look (kept until it is closed). */
  restyle(patch: ParaStylePatch) {
    const ed = this.editing;
    if (!ed) return;
    ed.style = { ...ed.style, ...patch };
    const p = this.shown()!;
    const layer = ed.area.parentElement as HTMLDivElement | null;
    if (layer) this.look(ed.area, p, layer);
    ed.area.dispatchEvent(new Event("input"));
    ed.area.focus();
    this.host.editing(p);
  }

  /**
   * Says which font the text will be set in, as the engine chooses it: the
   * file's own font when it has every character (and the face was not
   * changed), else the installed family, else the nearest one.
   */
  private fontNote() {
    const ed = this.editing;
    if (!ed) return;
    const p = this.shown()!;
    const s = ed.style;
    const sameFace =
      (s.family ?? p.family) === ed.para.family &&
      (s.bold ?? ed.para.bold) === ed.para.bold &&
      (s.italic ?? ed.para.italic) === ed.para.italic;
    // Right to left, text is always set in an installed font (shaping).
    const own = sameFace && !ed.para.rtl ? ed.para.own_chars : null;
    const missing =
      own === null ? [] : [...new Set([...ed.area.value].filter((c) => !/\s/.test(c) && !own.includes(c)))];
    let text = "";
    if ((own === null || missing.length) && p.substitute) {
      text = missing.length
        ? t("etext.missing", { font: p.pdf_font, chars: missing.slice(0, 6).join(" "), family: p.substitute })
        : t("etext.substitute", { font: p.pdf_font, family: p.substitute });
    }
    if (ed.para.mixed) text = text ? `${text} · ${t("etext.mixed")}` : t("etext.mixed");
    if (ed.para.scan) text = t("etext.scan");
    ed.note.textContent = text;
    ed.note.hidden = text === "";
  }

  /** Focus left the Format tab's controls for somewhere other than the editor. */
  barBlur(to: EventTarget | null) {
    const ed = this.editing;
    if (ed && to !== ed.area && !inBar(to)) this.finish();
  }

  /** Ends writing; gives the paragraph its new text if it changed. */
  finish() {
    const ed = this.editing;
    if (!ed) return;
    this.editing = null;
    this.host.editing(null);
    ed.area.remove();
    ed.note.remove();
    const text = ed.area.value.replace(/\s+$/, "");
    const sameText = text === ed.para.text.replace(/\s+$/, "");
    const p = ed.para;
    const style: ParaStylePatch = {};
    const s = ed.style;
    if (s.family !== undefined && s.family !== p.family) style.family = s.family;
    if (s.bold !== undefined && s.bold !== p.bold) style.bold = s.bold;
    if (s.italic !== undefined && s.italic !== p.italic) style.italic = s.italic;
    if (s.size !== undefined && Math.abs(s.size - p.size) > 1e-3) style.size = s.size;
    if (s.align !== undefined && s.align !== p.align) style.align = s.align;
    if (s.color && s.color.some((v, k) => Math.abs(v - p.color[k]) > 1e-3)) style.color = s.color;
    const restyled = Object.keys(style).length > 0;
    if (sameText && !restyled) return;
    // Recognised text on a scan: covered and written again (its look is
    // measured on the page).
    const run = ed.para.scan
      ? sameText
        ? Promise.resolve(null)
        : scanSet(this.host.doc(), ed.page, ed.para.id, text)
      : paragraphSet(this.host.doc(), ed.page, ed.para.id, sameText ? null : text, restyled ? style : null);
    run
      .then((c) => {
        if (!c) return;
        this.forget([ed.page]);
        this.host.changed(c);
      })
      .catch((e) => this.host.error(e));
  }

  get busy() {
    return this.editing !== null;
  }
}

function inBar(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(BAR) !== null;
}
