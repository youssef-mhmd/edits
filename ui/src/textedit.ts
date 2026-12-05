// Editing text already on a page (M7). Pointing shows the paragraph under
// the pointer; a click opens it for writing in place, set as the page sets
// it; leaving the editor gives the paragraph its new text (one undo step).
// The page is then drawn again from the document, so what shows is what is
// saved. While a paragraph is open, the Format tab (ParaBar) changes its
// font, size, style, colour and alignment; the editor shows the new look at
// once and the change goes with the text. Paragraph geometry is in page
// fractions, sizes in points.

import {
  paragraphFallback,
  paragraphJoin,
  paragraphSet,
  paragraphSplit,
  paragraphsPage,
  scanSet,
  type Changed,
  type ParaStylePatch,
  type ParagraphView,
  type Substitution,
} from "./api";
import { t, type Key } from "./i18n.svelte";
import { iconSvg } from "./icons";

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

/** How long the note waits after the last change before asking the engine. */
const NOTE_WAIT = 150;
/** Letters of the scripts `edits_text::joins` names: the engine never sets them in the file's font. */
const JOINING =
  /[\p{Script=Arabic}\p{Script=Syriac}\p{Script=Nko}\p{Script=Mongolian}\p{Script=Mandaic}\p{Script=Devanagari}\p{Script=Bengali}\p{Script=Gurmukhi}\p{Script=Gujarati}\p{Script=Oriya}\p{Script=Tamil}\p{Script=Telugu}\p{Script=Kannada}\p{Script=Malayalam}\p{Script=Sinhala}]/u;

const pct = (v: number) => `${(v * 100).toFixed(4)}%`;

/** How far around a line (page fraction) still counts as on it. */
const NEAR = 0.004;

/** The line under a point: its paragraph and its place in it. */
interface Hit {
  para: ParagraphView;
  line: number;
}

/** The line under (fx, fy): the nearest by its middle of those whose box,
 * grown by NEAR, holds the point. A linear scan of the page's lines. */
export function lineAt(paras: ParagraphView[], fx: number, fy: number): Hit | null {
  let best: Hit | null = null;
  let dist = Infinity;
  for (const para of paras) {
    for (let line = 0; line < para.lines.length; line++) {
      const r = para.lines[line].rect;
      if (fx < r[0] - NEAR || fx > r[2] + NEAR || fy < r[1] - NEAR || fy > r[3] + NEAR) continue;
      const d = Math.abs(fy - (r[1] + r[3]) / 2);
      if (d < dist) {
        dist = d;
        best = { para, line };
      }
    }
  }
  return best;
}

/** The paragraph whose last line is right above `p`'s first line. */
function above(paras: ParagraphView[], p: ParagraphView): ParagraphView | null {
  const first = p.lines[0]?.rect;
  if (!first) return null;
  let best: ParagraphView | null = null;
  let bottom = -Infinity;
  for (const q of paras) {
    const last = q.lines[q.lines.length - 1]?.rect;
    if (q === p || !last || q.rtl !== p.rtl) continue;
    const overlap = Math.min(last[2], first[2]) - Math.max(last[0], first[0]);
    if (overlap > 0 && last[3] <= first[1] + NEAR && last[3] > bottom) {
      bottom = last[3];
      best = q;
    }
  }
  return best;
}

export class TextEdits {
  private pages = new Map<number, Promise<ParagraphView[]>>();
  /** The outlines of the paragraph under the pointer, and its split marks. */
  private hovered: { page: number; id: string; boxes: HTMLElement[] } | null = null;
  private editing: {
    page: number;
    para: ParagraphView;
    area: HTMLTextAreaElement;
    note: HTMLDivElement;
    style: ParaStylePatch;
  } | null = null;
  /** The engine's last answer for the note, and what it was asked for. */
  private fallback: { key: string; subs: Substitution[] } | null = null;
  private noteTimer: ReturnType<typeof setTimeout> | undefined;
  private noteBusy = false;
  /** Newer text came while a request was out: ask again when it ends. */
  private noteAgain = false;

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
    return lineAt(await this.paragraphs(page), fx, fy)?.para ?? null;
  }

  /** Shows the lines of the paragraph under the pointer. */
  async hover(page: number, fx: number, fy: number) {
    if (this.editing) return;
    const p = await this.at(page, fx, fy).catch(() => null);
    const layer = this.host.layer(page);
    if (!p || !layer) {
      // The pointer on a split mark keeps its paragraph shown.
      if (!this.hovered?.boxes.some((b) => b.matches(":hover"))) this.clearHover();
      return;
    }
    const h = this.hovered;
    if (h && h.page === page && h.id === p.id && h.boxes[0]?.parentElement === layer) return;
    this.clearHover();
    const boxes: HTMLElement[] = [];
    p.lines.forEach((l, i) => {
      const box = document.createElement("div");
      box.className = "tline";
      box.classList.toggle("refused", p.refused !== null);
      box.classList.toggle("unsure-gap", p.unsure.includes(i));
      box.title = p.refused ? refusal(p) : "";
      place(box, l.rect);
      boxes.push(box);
    });
    if (!p.refused && !p.edited) {
      for (const i of p.unsure) {
        const line = p.lines[i];
        const prev = p.lines[i - 1];
        if (!line || !prev) continue;
        const mark = document.createElement("button");
        mark.className = "tsplit";
        mark.type = "button";
        mark.setAttribute("aria-label", t("etext.split"));
        mark.title = t("etext.split");
        mark.innerHTML = iconSvg("snip", 12);
        const s = mark.style;
        s.left = pct(p.rtl ? line.rect[2] : line.rect[0]);
        s.top = pct((prev.rect[3] + line.rect[1]) / 2);
        if (p.rtl) mark.classList.add("rtl");
        mark.addEventListener("mousedown", (e) => e.stopPropagation());
        mark.addEventListener("click", (e) => {
          e.stopPropagation();
          this.split(page, line.key);
        });
        boxes.push(mark);
      }
    }
    layer.append(...boxes);
    this.hovered = { page, id: p.id, boxes };
  }

  clearHover() {
    for (const b of this.hovered?.boxes ?? []) b.remove();
    this.hovered = null;
  }

  /** Alt+click: on a line that is not its paragraph's first, starts a new
   * paragraph there; on a first line, joins that paragraph to the one right
   * above it. */
  async regroup(page: number, fx: number, fy: number) {
    this.finish();
    let paras: ParagraphView[];
    try {
      paras = await this.paragraphs(page);
    } catch (e) {
      this.host.error(e);
      return;
    }
    const hit = lineAt(paras, fx, fy);
    if (!hit) return;
    if (hit.line > 0) {
      this.split(page, hit.para.lines[hit.line].key);
      return;
    }
    const upper = above(paras, hit.para);
    if (upper) this.apply(page, paragraphJoin(this.host.doc(), page, upper.id, hit.para.id));
  }

  private split(page: number, line: string) {
    this.apply(page, paragraphSplit(this.host.doc(), page, line));
  }

  private apply(page: number, change: Promise<Changed>) {
    this.clearHover();
    change
      .then((c) => {
        this.forget([page]);
        this.host.changed(c);
      })
      .catch((e) => this.host.error(e));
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
    this.fallback = null;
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
   * file's own font when it sets at least half the letters (and the face
   * was not changed), else the installed family; and each face letters fall
   * back to, as the engine names them (asked 150 ms after the last change).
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
    // As the engine: the file's font is used when it sets half the letters
    // (it never sets letters of joining scripts, which need shaping).
    const letters = [...ed.area.value].filter((c) => !/\s/.test(c));
    const set = own === null ? 0 : letters.filter((c) => own.includes(c) && !JOINING.test(c)).length;
    const ownPath = own !== null && (letters.length === 0 || set / letters.length >= 0.5);
    const parts: string[] = [];
    if (!ownPath && p.substitute)
      parts.push(t("etext.substitute", { font: p.pdf_font, family: p.substitute }));
    const key = this.noteKey();
    // Until the engine answers for the newest text, the last answer stays.
    if (this.fallback) {
      for (const sub of this.fallback.subs) {
        const chars = [...new Set([...sub.chars])];
        parts.push(
          t(chars.length === 1 ? "etext.fallback.one" : "etext.fallback.many", {
            n: chars.length,
            family: sub.family,
            chars: chars.slice(0, 6).join(" "),
          }),
        );
      }
    }
    if (ed.para.mixed) parts.push(t("etext.mixed"));
    let text = parts.join(" · ");
    if (ed.para.scan) text = t("etext.scan");
    ed.note.textContent = text;
    ed.note.hidden = text === "";
    if (!this.fallback || this.fallback.key !== key) {
      clearTimeout(this.noteTimer);
      this.noteTimer = setTimeout(() => this.askFallback(), NOTE_WAIT);
    }
  }

  /** What the fallback note depends on: the open paragraph's text and look. */
  private noteKey(): string {
    const ed = this.editing;
    return ed ? JSON.stringify([ed.page, ed.para.id, ed.area.value, ed.style]) : "";
  }

  /** Asks the engine which faces the newest text falls back to. One request
   * at a time; an answer for older text is dropped. */
  private askFallback() {
    const ed = this.editing;
    if (!ed) return;
    if (this.noteBusy) {
      this.noteAgain = true;
      return;
    }
    const key = this.noteKey();
    const text = ed.area.value;
    const style = Object.keys(ed.style).length ? { ...ed.style } : null;
    // The file's own text, unchanged, is drawn as it was.
    if (ed.para.scan || (!ed.para.edited && text === ed.para.text && style === null)) {
      this.fallback = { key, subs: [] };
      this.fontNote();
      return;
    }
    this.noteBusy = true;
    paragraphFallback(this.host.doc(), ed.page, ed.para.id, text, style)
      .then((subs) => {
        if (this.editing === ed && this.noteKey() === key) {
          this.fallback = { key, subs };
          this.fontNote();
        }
      })
      .catch(() => {
        // A failed answer must not leave the note naming letters the text no longer has.
        if (this.editing === ed && this.noteKey() === key) {
          this.fallback = { key, subs: [] };
          this.fontNote();
        }
      })
      .finally(() => {
        this.noteBusy = false;
        if (this.noteAgain) {
          this.noteAgain = false;
          this.askFallback();
        }
      });
  }

  /** Focus left the Format tab's controls for somewhere other than the editor. */
  barBlur(to: EventTarget | null) {
    const ed = this.editing;
    if (ed && to !== ed.area && !inBar(to)) this.finish();
  }

  /** Ends writing; gives the paragraph its new text if it changed. The
   * promise settles once that change is shown (print waits for it). */
  finish(): Promise<void> {
    const ed = this.editing;
    if (!ed) return Promise.resolve();
    this.editing = null;
    clearTimeout(this.noteTimer);
    this.fallback = null;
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
    if (sameText && !restyled) return Promise.resolve();
    // Recognised text on a scan: covered and written again (its look is
    // measured on the page).
    const run = ed.para.scan
      ? sameText
        ? Promise.resolve(null)
        : scanSet(this.host.doc(), ed.page, ed.para.id, text)
      : paragraphSet(this.host.doc(), ed.page, ed.para.id, sameText ? null : text, restyled ? style : null);
    return run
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

/** Places `el` over `r` (page fractions: left, top, right, bottom). */
function place(el: HTMLElement, r: number[]) {
  const s = el.style;
  s.left = pct(r[0]);
  s.top = pct(r[1]);
  s.width = pct(r[2] - r[0]);
  s.height = pct(r[3] - r[1]);
}
