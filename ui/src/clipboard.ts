import { t } from "./i18n.svelte";
import { toasts } from "./notices.svelte";
import type { Viewer } from "./viewer";

/** Copies `text`; when the async clipboard is refused, through a hidden text field (focus goes back to `v`). */
export async function copyText(text: string, v: Viewer) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // Fallback for when the async clipboard is refused.
    const ta = document.createElement("textarea");
    ta.value = text;
    document.body.append(ta);
    ta.select();
    document.execCommand("copy");
    ta.remove();
    v.scroller.focus();
  }
}

/** Copies the selection's text; with `tell`, says so. */
export async function copySelection(v: Viewer, tell = false) {
  const text = await v.selectedText();
  if (!text) return;
  await copyText(text, v);
  if (tell) toasts.notice = { text: t("selbar.copied"), path: null };
}
