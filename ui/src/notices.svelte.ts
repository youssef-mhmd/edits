/** A toast: goes by itself unless `sticky`; `path` adds Show in folder, `copy` a Copy button. */
export interface Notice {
  text: string;
  path: string | null;
  sticky?: boolean;
  copy?: string;
}

/** The shell's two toasts (`Toasts.svelte`): a notice that needs no decision, and an error. */
class Toasts {
  notice: Notice | null = $state.raw(null);
  error = $state("");

  /** Shows `n`, or takes the notice away with null. */
  show(n: Notice | null) {
    this.notice = n;
  }

  /** Clears `n` if it is still the notice shown. */
  clear(n: Notice) {
    if (this.notice === n) this.notice = null;
  }

  fail(msg: string) {
    this.error = msg;
  }
}

export const toasts = new Toasts();
