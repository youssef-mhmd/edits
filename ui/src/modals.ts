/**
 * Which modals are open, so window shortcuts never act behind one. Every
 * `Dialog`, `SettingsDialog` and the prompts in App.svelte register while
 * they are shown (`registerModal`, or `use:modal` on the prompt's element);
 * the command palette registers as `palette`, so its own shortcut can
 * still close it.
 */
export type ModalKind = "dialog" | "palette";

const open: Record<ModalKind, number> = { dialog: 0, palette: 0 };
const watchers = new Set<() => void>();
const changed = () => watchers.forEach((f) => f());

/** Counts a modal as open; the function given back ends that (once). */
export function registerModal(kind: ModalKind = "dialog"): () => void {
  open[kind]++;
  changed();
  let done = false;
  return () => {
    if (done) return;
    done = true;
    open[kind]--;
    changed();
  };
}

/** Calls `f` whenever a modal opens or closes; the function given back stops it. */
export function watchModals(f: () => void): () => void {
  watchers.add(f);
  return () => watchers.delete(f);
}

/** Svelte action: the element is a modal while it is in the page. */
export function modal(_node: HTMLElement, kind: ModalKind = "dialog"): { destroy(): void } {
  return { destroy: registerModal(kind) };
}

/** A dialog, a prompt or the command palette is open. */
export const anyOpen = () => open.dialog + open.palette > 0;

/** A dialog or prompt is open (the command palette aside). */
export const dialogOpen = () => open.dialog > 0;
