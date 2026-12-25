/**
 * Per-tab edit serialization and unified post-change refresh (arch-04).
 *
 * Pure TypeScript (zero Svelte/DOM imports) so unit tests run directly under
 * `node --test`. Every PDF edit, save, rewrite-save, Word mutation, and agent
 * batch routes through `EditQueue.run` / `EditQueue.batch`, and every
 * state-changing answer flows through `EditQueue.apply`.
 */
import type { Changed, DocInfo, DocxAnswer, EditStatus, Saved } from "./api";

/** Minimal viewer surface needed by the edit queue (satisfied by Viewer and test fakes). */
export interface QueueViewer {
  info: { doc: number };
  pageCount: number;
  textEdits: { busy: boolean; finish(): Promise<void> };
  items: { busy: boolean; reload(pages: number[]): void };
  measure: { refresh(): void };
  invalidatePages(pages: number[]): void;
  forgetText(pages: number[]): void;
  reloadAnnots(pages: number[]): void;
  reloadFields(): void;
}

/** Minimal tab view needed by the edit queue. */
export interface QueueTab {
  id: number;
  kind: "pdf" | "docx" | "writer";
  viewer: QueueViewer | null;
}

/**
 * Everything `apply(tabId, answer)` refreshes from. Covers `Changed`, `Saved`
 * (plain save and whole-file rewrite), and `DocxAnswer`.
 */
export interface ApplyAnswer {
  status: EditStatus;
  path?: string;
  clearXfa?: boolean;
  info?: DocInfo | null;
  pages?: number[];
  rewritten?: boolean;
  fields?: boolean;
  outline?: boolean;
  audit?: boolean;
  /** True when ItemLayer originated the change and must keep its current selection. */
  skipItems?: boolean;
  /** True when interactive field typing/button press updates inputs in place via `applyFieldChanges`. */
  skipFields?: boolean;
}

export interface RunOpts {
  /** Agent turn gate (`agent_begin`); runs only when this turn reaches the front. */
  gate?: () => Promise<void>;
  /**
   * What to do when the reader has a paragraph or text box open:
   * - `"finish"` (ribbon): commit the open paragraph before running `fn`.
   * - `"refuse"` (agent): throw via `host.notEditing(v)` without disturbing typing.
   */
  onEditing?: "finish" | "refuse";
  /** True for Word (`docx_*`) mutations; false/omitted refuses Word tabs. */
  docx?: boolean;
  /** True while an interactive save is in progress on this tab (blocks overlapping saves). */
  saving?: boolean;
  /** When true, a missing tab throws via `host.closedError(tabId)` instead of returning undefined. */
  requireOpen?: boolean;
}

export interface StatusPatch {
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  path?: string;
  clearXfa?: boolean;
}

export interface QueueHost {
  getTab(tabId: number): QueueTab | null;
  isActive(tabId: number): boolean;
  patchStatus(tabId: number, patch: StatusPatch): void;
  replaceViewer(tabId: number, info: DocInfo): void;
  reloadOutline(tabId: number): void;
  /** Refreshes open sidebar panels on the active tab (`comments`, `certSigs`, `a11y`, `audit`). */
  refreshPanels(tabId: number, opts: { audit: boolean; rewritten: boolean }): void;
  /** Called when a PDF edit targets a Word tab; throws for agents, shows notice & returns true for ribbon. */
  refuseDocx(tab: QueueTab, isAgent: boolean): boolean;
  /** Throws when the reader is actively editing text on `v` (agent `notEditing`). */
  notEditing(v: QueueViewer): void;
  /** Error thrown when `requireOpen` is true and the tab closed before its turn. */
  closedError(tabId: number): Error;
  /** Group hooks for `batch`. */
  beginGroup(doc: number): Promise<void>;
  endGroup(doc: number, keep: boolean): Promise<Changed>;
}

/** Builds an `ApplyAnswer` from a backend `Changed` payload. */
export function fromChanged(c: Changed, extra?: Partial<ApplyAnswer>): ApplyAnswer {
  return {
    ...extra,
    status: c.status,
    info: c.info,
    pages: c.pages,
    fields: extra?.skipFields ? false : Boolean(c.fields_changed) || Boolean(extra?.fields),
    outline: Boolean(c.outline_changed) || Boolean(extra?.outline),
  };
}

/** Builds an `ApplyAnswer` from a whole-file rewrite save (`protect`, `redact`, `clean`, `compress`, `sign`). */
export function fromRewrite(r: Saved, extra?: Partial<ApplyAnswer>): ApplyAnswer {
  return {
    status: r.status,
    path: r.path,
    rewritten: true,
    fields: true,
    outline: true,
    audit: true,
    ...extra,
  };
}

/** Builds an `ApplyAnswer` from a plain save (`saveDoc` or `docxSave`). */
export function fromSave(r: { status: EditStatus; path: string }, clearXfa = false): ApplyAnswer {
  return {
    status: r.status,
    path: r.path,
    ...(clearXfa ? { clearXfa: true } : {}),
  };
}

/** Builds an `ApplyAnswer` from a Word (`docx_*`) mutation. */
export function fromDocx(a: DocxAnswer<unknown>): ApplyAnswer {
  return {
    status: a.status,
    info: a.info,
  };
}

/**
 * Serializes mutations per tab without blocking unrelated tabs, and applies
 * every change answer through one refresh path.
 */
export class EditQueue {
  private readonly host: QueueHost;
  private readonly queues = new Map<number, Promise<void>>();
  private readonly savingCounts = new Map<number, number>();

  constructor(host: QueueHost) {
    this.host = host;
  }

  /** True while a `saving: true` turn is queued or active on `tabId`. */
  isSaving(tabId: number): boolean {
    return (this.savingCounts.get(tabId) ?? 0) > 0;
  }

  /** Number of tabs with currently pending queue entries (for diagnostics/tests). */
  get pendingTabs(): number {
    return this.queues.size;
  }

  /** Runs `fn` serialized on `tabId`'s queue. Rejects if `fn` or `gate` throws. */
  run<T>(tabId: number, fn: (doc: number, v: QueueViewer) => Promise<T>, opts: RunOpts = {}): Promise<T> {
    if (opts.saving) {
      this.savingCounts.set(tabId, (this.savingCounts.get(tabId) ?? 0) + 1);
    }
    const exec = async (): Promise<T> => {
      if (opts.gate) await opts.gate();
      const tab = this.host.getTab(tabId);
      const v = tab?.viewer;
      if (!tab || !v) {
        if (opts.requireOpen) throw this.host.closedError(tabId);
        return undefined as T;
      }
      if (!opts.docx && tab.kind === "docx") {
        if (this.host.refuseDocx(tab, opts.onEditing === "refuse")) return undefined as T;
      }
      if (opts.onEditing === "refuse") {
        this.host.notEditing(v);
      } else if (opts.onEditing === "finish") {
        await v.textEdits.finish();
      }
      return fn(v.info.doc, v);
    };

    const prev = this.queues.get(tabId) ?? Promise.resolve();
    const out = prev.then(exec);
    const tail = out.then(
      () => {},
      () => {},
    );
    this.queues.set(tabId, tail);
    void tail.finally(() => {
      if (this.queues.get(tabId) === tail) this.queues.delete(tabId);
      if (opts.saving) {
        const n = (this.savingCounts.get(tabId) ?? 1) - 1;
        if (n <= 0) this.savingCounts.delete(tabId);
        else this.savingCounts.set(tabId, n);
      }
    });
    return out;
  }

  /**
   * Runs `fn` as one serialized turn on `tabId` wrapped in `beginGroup`/`endGroup`.
   * The `step` callback runs directly inside the turn (never re-queuing) and applies
   * each step's `Changed` answer. On error, `endGroup(doc, false)` rolls back the group
   * and applies the rollback `Changed`.
   */
  batch<T>(
    tabId: number,
    fn: (
      step: <C extends Changed>(op: (doc: number) => Promise<C>, flags?: Partial<ApplyAnswer>) => Promise<C>,
    ) => Promise<T>,
    opts: RunOpts = {},
  ): Promise<T> {
    return this.run(
      tabId,
      async (doc) => {
        await this.host.beginGroup(doc);
        let ok = false;
        try {
          const out = await fn(
            async <C extends Changed>(op: (doc: number) => Promise<C>, flags?: Partial<ApplyAnswer>) => {
              const c = await op(doc);
              this.apply(tabId, fromChanged(c, flags));
              return c;
            },
          );
          ok = true;
          return out;
        } finally {
          const c = await this.host.endGroup(doc, ok).catch(() => null);
          if (c) this.apply(tabId, fromChanged(c));
        }
      },
      opts,
    );
  }

  /** Applies one answer to `tabId`: status, path/XFA, viewer rebuild or page invalidation, fields, outline, panels. */
  apply(tabId: number, answer: ApplyAnswer): void {
    this.host.patchStatus(tabId, {
      dirty: answer.status.dirty,
      canUndo: answer.status.can_undo,
      canRedo: answer.status.can_redo,
      ...(answer.path !== undefined ? { path: answer.path } : {}),
      ...(answer.clearXfa ? { clearXfa: true } : {}),
    });
    if (answer.info) {
      this.host.replaceViewer(tabId, answer.info);
      if (answer.outline) this.host.reloadOutline(tabId);
      if (this.host.isActive(tabId)) {
        this.host.refreshPanels(tabId, {
          audit: Boolean(answer.audit || answer.rewritten),
          rewritten: Boolean(answer.rewritten),
        });
      }
      return;
    }
    const v = this.host.getTab(tabId)?.viewer;
    if (!v) return;
    if (answer.rewritten) {
      const all = Array.from({ length: v.pageCount }, (_, i) => i);
      v.invalidatePages(all);
      v.forgetText(all);
      v.reloadAnnots(all);
      v.measure.refresh();
      if (!answer.skipItems) v.items.reload(all);
      v.reloadFields();
      this.host.reloadOutline(tabId);
      if (this.host.isActive(tabId)) {
        this.host.refreshPanels(tabId, { audit: true, rewritten: true });
      }
      return;
    }
    if (answer.pages && answer.pages.length > 0) {
      v.invalidatePages(answer.pages);
      v.reloadAnnots(answer.pages);
      if (!answer.skipItems) v.items.reload(answer.pages);
    }
    if (answer.pages !== undefined) {
      // Scales may have changed (set, undone): measuring reads the pages again.
      v.measure.refresh();
    }
    if (answer.fields) v.reloadFields();
    if (answer.outline) this.host.reloadOutline(tabId);
    if (
      this.host.isActive(tabId) &&
      (answer.pages !== undefined || answer.fields || answer.outline || answer.audit)
    ) {
      this.host.refreshPanels(tabId, {
        audit: Boolean(answer.audit),
        rewritten: false,
      });
    }
  }

  /** Removes bookkeeping for a closed tab (in-flight promises still settle cleanly). */
  drop(tabId: number): void {
    this.queues.delete(tabId);
    this.savingCounts.delete(tabId);
  }
}
