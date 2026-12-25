import { ocrRegion, type OcrOptions } from "./api";
import { copyText } from "./clipboard";
import { ocrMessage, type DocOps } from "./docops.svelte";
import { t } from "./i18n.svelte";
import { toasts } from "./notices.svelte";
import { settings, updateSettings } from "./recent";
import type { Viewer } from "./viewer";

/** Text recognition from the shell: its dialog, the offer on pages without text, the snip tool. */
export class Recognition {
  constructor(private ops: DocOps) {}

  // Text recognition: installed (and its English models), its dialog open, and the tab offered it.
  ocrInstalled = $state(false);
  ocrEnglish = $state(false);
  ocrOpen = $state(false);
  ocrOffer: number | null = $state(null);
  ocrOptions: OcrOptions = $state(settings().ocr);
  ocrSkipText = $state(settings().ocrSkipText);

  /** Starts recognising text on `pages` of the active document. */
  startOcr = async (pages: number[], options: OcrOptions, skipText: boolean) => {
    const tab = this.ops.active;
    if (!tab?.viewer) return;
    this.ocrOptions = options;
    this.ocrSkipText = skipText;
    updateSettings({ ocr: options, ocrSkipText: skipText });
    this.ocrOffer = null;
    await this.ops.startOcr(tab.id, pages, options, skipText);
  };

  /** The snip tool: reads the text in a box and copies it. */
  snip = async (v: Viewer, page: number, rect: number[]) => {
    if (!this.ocrInstalled) {
      toasts.error = t("ocr.missing");
      return;
    }
    toasts.notice = { text: t("ocr.snipReading"), path: null, sticky: true };
    try {
      const text = (await ocrRegion(v.info.doc, page, rect, this.ocrOptions)).trim();
      if (!text) {
        toasts.notice = { text: t("ocr.snipEmpty"), path: null };
        return;
      }
      await copyText(text, v);
      const short = text.length > 80 ? `${text.slice(0, 80)}…` : text;
      toasts.notice = { text: t("ocr.snipCopied", { text: short }), path: null };
    } catch (e) {
      toasts.notice = null;
      toasts.error = ocrMessage(e);
    }
  };

  /** Editing text on a page with none: recognise it first. */
  noText = (tabId: number, p: number) => {
    if (!this.ocrInstalled) {
      toasts.error = t("etext.noText");
      return;
    }
    if (this.ops.tab(tabId)?.ocr) return;
    toasts.notice = { text: t("etext.recognising", { page: p + 1 }), path: null, sticky: true };
    void this.startOcr([p], this.ocrOptions, this.ocrSkipText).catch((e) => {
      toasts.notice = null;
      toasts.error = String(e);
    });
  };
}
