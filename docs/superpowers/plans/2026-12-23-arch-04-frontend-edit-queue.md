# Architecture Plan 04: Front-End Edit Queue and Unified Refresh (`EditQueue` + `apply`)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace the single global `editQueue` (assigned in 10 places in `ui/src/App.svelte`) and 48 drifting post-edit refresh call sites with one per-tab queue `run(tabId, fn, opts)` and one `apply(tabId, answer)` that refreshes tab status, viewer pages/layout, fields, outline, and open side panels from the answer — fixing the `applyRedactions` refresh defect while preserving agent `batch` inner-host semantics and `notEditing` checks without deadlock.

**Architecture:** Introduce `ui/src/editqueue.ts`, a pure TypeScript coordinator holding a `Map<number, Promise<void>>` of per-tab tails and a per-tab saving guard. Every edit, save, rewrite-save, Word mutation, and agent batch routes through `queue.run(tabId, fn, opts)` (or `queue.batch(tabId, fn, opts)` for grouped agent batches whose inner steps execute directly inside the acquired turn without re-queuing). Every state-changing answer (`Changed`, `Saved` rewrite/save, `DocxAnswer`) funnels through `queue.apply(tabId, answer)`, which applies status, path/XFA clearing, viewer rebuild (`info`), page invalidation + annotation/item/measure reload, whole-file rewrite refresh (`rewritten`), form fields (`fields`), outline (`outline`), and active sidebar panels (`comments`, `certSigs`, `a11yState`, `auditState`).

**Tech Stack:** TypeScript, Svelte 5 (`$state.raw` tabs), Node built-in test runner (`node --test`), Tauri IPC (`ui/src/api.ts`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section A — Front-end side; Confirmed defect: `App.svelte` `applyRedactions`).

**Dependencies:**
- **Optional / synergistic with Plan 03** (`src-tauri` per-doc lock and `Changed` flags): Plan 03 may add optional boolean fields `rewritten`, `fields`, `outline`, `audit` to Rust's `Changed` (`#[serde(default, skip_serializing_if = "is_false")]`). Plan 04 defines those optional fields on `ui/src/api.ts`'s `Changed` and `ui/src/editqueue.ts`'s `ApplyAnswer`, AND supplies them on front-end call sites where Rust's `Changed` or `Saved` does not yet carry them (`editUndo`, `editRedo`, `bookmarkEdit`, `flattenDoc`, `recoveryRestore`, `fieldCommit`, `fieldButton`, `formScriptsAllow`, `dataImport`, `protectDoc`, `redactApply`, `cleanDoc`, `compressDoc`, `signCertificate`). Therefore Plan 04 can land **before or after** Plan 03 with zero breakage.
- **Required by Plan 09** (`2026-12-23-arch-09-frontend-structure.md`): `docops.svelte.ts` builds directly on `EditQueue` and `ApplyAnswer`.

## Bench & Check Gates

Run before starting (Task 0) and after finishing (final task); record numbers and require zero regressions:

- **Static checks:** `npm run lint` (`eslint ui && prettier --check ui`), `npm run check` (`svelte-check --tsconfig ./tsconfig.json --fail-on-warnings`).
- **Rust checks (only if `Changed` flags are touched in Rust; otherwise baseline sanity):** `cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace`.
- **Front-end unit tests:** `node --test tests/agent/editqueue.test.mjs tests/agent/agentgeom.test.mjs tests/agent/writercheck.test.mjs`.
- **Performance benchmark (`edits-bench app`):** Release build (`npx tauri build --no-bundle`) against base exe, 5 interleaved runs on `corpus/files/real/latin-text-2000p.pdf` — first-page and scroll-sharp medians unchanged (within noise).
- **UI scenarios (`node scripts/ui-drive.mjs FILE tests/ui/<scenario>.json OUTDIR`):**
  - `shell.json`, `design.json`, `annotate.json`, `docx.json`, `redact.json`, `protect.json`, `document.json`, `sign-cert.json`, `forms.json`, `js.json`, `js-internet.json`, `organize.json`, `items.json`, `links.json`, `measure.json`, `a11y-check.json`, `restore.json`, `xfa.json`.
- **Agent scenarios (`node scripts/agent-drive.mjs tests/agent/<scenario>.json OUTDIR`):**
  - `batch.json`, `reader-typing.json`, `busy-call.json`, `closed-tab.json`, `document.json`, `docx.json`, `forms.json`, `comment.json`, `content.json`, `pages.json`, `sign-cert.json`, `save-copy.json`, `xfa.json`.
- **Agent fuzz:** `node scripts/agent-fuzz.mjs OUTDIR`.

## Global Constraints

- **Speed first:** `edits-bench app` numbers before and after must not regress. No `:has()` selectors, no animations on document open, no extra IPC round trips on open.
- **Tabs stay `$state.raw` with `patchTab`:** Never mutate a `Tab` object in place; `EditQueue` only mutates tab state through its injected `patchTab(tabId, patch)` callback.
- **Viewer stays plain DOM:** `ui/src/viewer.ts` is untouched except keeping `onItemsChanged` wired to `apply(tabId, c, { skipItems: true })` so `ItemLayer` never clears its own selection on drag/resize.
- **Ribbon DOM invariants:** All ribbon panels remain in DOM (`hidden`), Comment before Insert; no markup changes in this plan.
- **File size limit:** Every new or touched production file stays under 1,000 production lines (`App.svelte` shrinks).
- **i18n:** No new user-facing strings are required by this plan; if any are added, add matching English and Arabic keys in `ui/src/i18n.svelte.ts`.

## Review Focus

- **Per-tab isolation (no cross-tab stalls):** A slow promise on tab 1 must not delay `run(2, ...)` on tab 2, while two calls on tab 1 run strictly in FIFO order, and a rejected first call on tab 1 never poisons subsequent calls on tab 1 (Task 1 unit tests `per_tab_parallel_same_tab_fifo`, `error_does_not_poison_queue`, `idle_tab_entry_is_cleaned_up`).
- **Batch deadlock prevention:** Inside `batch(tabId, ...)`, inner steps MUST call `step(fn)` (direct execution inside the active queue turn) and NEVER re-enter `queue.run(tabId, ...)`. `h.scriptsReady(tab)` MUST stay before `h.batch(...)` in `ui/src/agent.ts` because `decideScripts` queues an edit on `tabId` (Task 1 unit test `batch_runs_inner_steps_without_deadlock_and_rolls_back_on_error`; agent scenario `tests/agent/batch.json`).
- **Reader typing priority (`notEditing` vs `finish`):**
  - Agent calls use `onEditing: "refuse"` and run `gate()` FIRST when the turn starts, then `notEditing(v)`. An open paragraph or text box MUST NOT be committed or closed by an agent call (Task 1 unit test `agent_gate_and_refuse_on_editing`; agent scenario `tests/agent/reader-typing.json` and `tests/agent/busy-call.json`).
  - Ribbon calls use `onEditing: "finish"`, awaiting `v.textEdits.finish()` before `fn` — fixing the existing omission in `applyProtection`, `applyProperties`, and `applyRedactions` so open paragraph text is always committed before a rewrite or properties edit.
- **Confirmed defect fixed (`applyRedactions`):** After ribbon `applyRedactions`, `apply(tabId, { status, path, rewritten: true, fields: true, outline: true, audit: true })` invalidates all pages, forgets text, reloads annotations, items, **form fields**, **outline**, and refreshes open **Audit**, **Accessibility**, **Comments**, and **Signatures** panels — matching `agentHost.rewrite` (Task 3 + `tests/ui/redact.json` + `tests/agent/document.json`).
- **ItemLayer self-edit preservation:** Edits coming from `v.onItemsChanged` pass `skipItems: true` so `v.items.reload(c.pages)` is skipped and the selected page item keeps its handles (`tests/ui/items.json`).
- **Closed tab safety:** If a tab is closed while an edit is queued behind another edit, when the queued item reaches the front of the queue, `getTab(tabId)` returns `null`: ribbon turns exit cleanly (`undefined`), agent turns throw `AgentError("tab N was closed")` (`tests/agent/closed-tab.json`).
- **Zero remaining raw `editQueue` assignments or `afterHistory` hooks:** `Select-String -Path ui/src/App.svelte -Pattern 'editQueue'` returns 0 matches; `afterHistory` is removed from `AgentHost` and all `agent-*.ts` files.

---

### Task 0: Branch and base numbers

- [ ] **Step 1:** Create branch `git switch -c arch-04-frontend-edit-queue`.
- [ ] **Step 2:** Verify clean baseline: `npm run lint; npm run check; node --test tests/agent/agentgeom.test.mjs tests/agent/writercheck.test.mjs`.
- [ ] **Step 3:** Build release exe (`npx tauri build --no-bundle`), copy `target/release/edits.exe` to `$TEMP/arch04base/edits.exe`, and run `edits-bench app` (5 runs on `corpus/files/real/latin-text-2000p.pdf`). Record baseline medians.

---

### Task 1: Per-tab `EditQueue` and `apply` coordinator (`ui/src/editqueue.ts`)

**Files:**
- Modify: `ui/src/api.ts` (add optional `rewritten?`, `fields?`, `outline?`, `audit?` fields to `Changed`, lines 273–281).
- Create: `ui/src/editqueue.ts` (~180 lines, pure TypeScript — zero Svelte/DOM imports so it runs under `node --test`).
- Create: `tests/agent/editqueue.test.mjs` (unit tests covering FIFO per tab, cross-tab concurrency, error recovery, map cleanup, `gate` ordering, `onEditing: "finish" | "refuse"`, `batch` inner-step execution & rollback, `saving` re-entrancy guard, and every `apply` flag combination).

**Interfaces:**
- Produces (`ui/src/api.ts`):
  ```ts
  export interface Changed {
    status: EditStatus;
    pages: number[];
    id: number | null;
    info: DocInfo | null;
    layout?: LayoutView;
    /** Optional refresh flags (set by backend commands in Plan 03 or front-end adapters). */
    rewritten?: boolean;
    fields?: boolean;
    outline?: boolean;
    audit?: boolean;
  }
  ```
- Produces (`ui/src/editqueue.ts`):
  ```ts
  import type { Changed, DocInfo, DocxAnswer, EditStatus, Saved } from "./api";

  /** Minimal tab view needed by the edit queue (satisfied by App's Tab and test fakes). */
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

  export interface QueueTab {
    id: number;
    docx: boolean;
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
  }

  export interface RunOpts {
    /** Agent turn gate (`agent_begin`); runs only when this turn reaches the front. */
    gate?: () => Promise<void>;
    /**
     * What to do when the reader has a paragraph or text box open:
     * - `"finish"` (ribbon default): commit the open paragraph before running `fn`.
     * - `"refuse"` (agent): throw via `host.notEditing(v)` without disturbing typing.
     */
    onEditing?: "finish" | "refuse";
    /** True for Word (`docx_*`) mutations; false/omitted refuses Word tabs. */
    docx?: boolean;
    /** True while an interactive save is in progress on this tab (blocks overlapping saves). */
    saving?: boolean;
    /** When true, missing tab throws via `host.closedError(tabId)` instead of returning undefined. */
    requireOpen?: boolean;
  }

  export interface QueueHost {
    getTab(tabId: number): QueueTab | null;
    isActive(tabId: number): boolean;
    patchStatus(tabId: number, patch: {
      dirty: boolean;
      canUndo: boolean;
      canRedo: boolean;
      path?: string;
      clearXfa?: boolean;
    }): void;
    replaceViewer(tabId: number, info: DocInfo): void;
    reloadOutline(tabId: number): void;
    /** Refreshes active sidebar panels that are open (`comments`, `certSigs`, `a11y`, `audit`). */
    refreshPanels(tabId: number, opts: { audit: boolean; rewritten: boolean }): void;
    /** Called when a PDF edit targets a Word tab; throws for agents, shows notice & returns false for ribbon. */
    refuseDocx(tab: QueueTab, isAgent: boolean): boolean;
    /** Throws when reader is actively editing text on `v` (agent `notEditing`). */
    notEditing(v: QueueViewer): void;
    /** Error thrown when `requireOpen` is true and the tab closed before its turn. */
    closedError(tabId: number): Error;
    /** Group hooks for `batch`. */
    beginGroup(doc: number): Promise<void>;
    endGroup(doc: number, keep: boolean): Promise<Changed>;
  }

  /** Helpers constructing canonical `ApplyAnswer`s from IPC answers. */
  export function fromChanged(c: Changed, extra?: Partial<ApplyAnswer>): ApplyAnswer;
  export function fromRewrite(r: Saved, extra?: Partial<ApplyAnswer>): ApplyAnswer;
  export function fromSave(r: Saved, clearXfa?: boolean): ApplyAnswer;
  export function fromDocx(a: DocxAnswer<unknown>): ApplyAnswer;

  export class EditQueue {
    constructor(host: QueueHost);
    /** True while a `saving: true` turn is active on `tabId`. */
    isSaving(tabId: number): boolean;
    /** Runs `fn` serialized on `tabId`'s queue. Rejects if `fn` or `gate` throws. */
    run<T>(tabId: number, fn: (doc: number, v: QueueViewer) => Promise<T>, opts?: RunOpts): Promise<T>;
    /**
     * Runs `fn` as one serialized turn on `tabId` wrapped in `beginGroup`/`endGroup`.
     * The `step` callback runs immediately inside the turn (never re-queuing) and applies
     * each step's `Changed` answer. On error, `endGroup(doc, false)` rolls back the group
     * and applies the rollback `Changed`.
     */
    batch<T>(
      tabId: number,
      fn: (step: (op: (doc: number) => Promise<Changed>, flags?: Partial<ApplyAnswer>) => Promise<Changed>) => Promise<T>,
      opts?: RunOpts,
    ): Promise<T>;
    /** Applies one answer to `tabId`: status, path/XFA, viewer rebuild or page invalidation, fields, outline, panels. */
    apply(tabId: number, answer: ApplyAnswer): void;
    /** Removes bookkeeping for a closed tab (in-flight promises still settle cleanly). */
    drop(tabId: number): void;
  }
  ```
- Consumes: `ui/src/api.ts` types only (`Changed`, `DocInfo`, `DocxAnswer`, `EditStatus`, `Saved`).

- [ ] **Step 1: Write failing unit tests in `tests/agent/editqueue.test.mjs`**
  - `per_tab_parallel_same_tab_fifo`: tab 1 holds a deferred promise while tab 2 runs and finishes immediately; a second call on tab 1 waits for the first and runs in order.
  - `error_does_not_poison_queue`: first call on tab 1 rejects; second call on tab 1 still runs and resolves.
  - `idle_tab_entry_is_cleaned_up`: after all work on tab 1 settles, `drop(1)` or natural completion leaves no lingering state.
  - `agent_gate_and_refuse_on_editing`: `gate` runs only when turn reaches front (not at enqueue time); if `gate` throws, `fn` never runs; with `onEditing: "refuse"`, `notEditing` is called (never `textEdits.finish()`), and throws without calling `fn`.
  - `ribbon_finishes_text_edits`: with `onEditing: "finish"`, `v.textEdits.finish()` is awaited before `fn` runs.
  - `docx_refusal`: PDF call (`docx: false`) on a `docx: true` tab calls `refuseDocx` and skips `fn`; Word call (`docx: true`) runs normally.
  - `batch_runs_inner_steps_without_deadlock_and_rolls_back_on_error`:
    - Success case: calls `beginGroup`, runs 2 `step()` calls sequentially without deadlocking, applies each step, calls `endGroup(doc, true)` and applies final `Changed`; a concurrent `run(tabId, ...)` enqueued while batch runs waits until `endGroup` finishes.
    - Failure case: step 2 throws → `endGroup(doc, false)` is called, rollback `Changed` is applied, original error rethrown.
  - `apply_flags_dispatch`:
    - Plain `Changed` (`pages: [0, 2]`): patches status, calls `invalidatePages([0, 2])`, `reloadAnnots([0, 2])`, `measure.refresh()`, `items.reload([0, 2])`, `refreshPanels`, does NOT call `reloadFields` or `reloadOutline`.
    - `skipItems: true`: skips `items.reload`.
    - `info` present: calls `replaceViewer(tabId, info)` AND `refreshPanels` (fixing the old early-return omission of panels!).
    - `fields: true`, `outline: true`: calls `v.reloadFields()` and `host.reloadOutline(tabId)`.
    - `rewritten: true`: patches status + `path`, computes `all = [0..pageCount-1]`, calls `invalidatePages(all)`, `forgetText(all)`, `reloadAnnots(all)`, `items.reload(all)`, `measure.refresh()`, `reloadFields()`, `reloadOutline(tabId)`, and `refreshPanels(tabId, { audit: true, rewritten: true })`.
    - `fromSave(r, true)`: patches `path`, `clearXfa: true`, status; does NOT invalidate pages.
    - `fromDocx(a)`: patches status, calls `replaceViewer` only when `a.info` is non-null.
- [ ] **Step 2:** Run `node --test tests/agent/editqueue.test.mjs` → FAIL (module missing).
- [ ] **Step 3:** Add the optional flags to `Changed` in `ui/src/api.ts`, and implement `ui/src/editqueue.ts`.
  - Keep `EditQueue.run` tail cleanup exact:
    ```ts
    const prev = this.queues.get(tabId) ?? Promise.resolve();
    const out = prev.then(exec);
    const tail = out.then(
      () => {},
      () => {},
    );
    this.queues.set(tabId, tail);
    void tail.finally(() => {
      if (this.queues.get(tabId) === tail) this.queues.delete(tabId);
    });
    return out;
    ```
  - Track `savingTabs = new Set<number>()` so `saving: true` marks `tabId` while queued/running and removes it in `finally`.
- [ ] **Step 4:** Run `node --test tests/agent/editqueue.test.mjs` → PASS; `npm run lint; npm run check` → PASS.
- [ ] **Step 5:** Commit `"arch-04: add per-tab EditQueue and unified apply coordinator"`.

---

### Task 2: Wire `EditQueue` into `App.svelte` and replace all 10 `editQueue` sites

**Files:**
- Modify: `ui/src/App.svelte` (instantiate `edits = new EditQueue(...)`, replace all 10 `editQueue` assignments and global `busy` flag).

**Interfaces:**
- Consumes: `EditQueue`, `fromChanged`, `fromRewrite`, `fromSave`, `fromDocx` from `ui/src/editqueue.ts`.
- Exact 10 `editQueue` sites in `ui/src/App.svelte` replaced:
  1. Line 338–339: remove `let busy = false` and `let editQueue: Promise<void> = Promise.resolve()`. Replace with `const edits = new EditQueue({ ... })`.
  2. Line 1286–1292: delete `queued<T>(fn)` and `agentTurn(id, gate)`; `agentHost` methods call `edits.run` / `edits.batch` directly with `{ gate, onEditing: "refuse", requireOpen: true }`.
  3. Line 1510–1525: `runEdit(tabId, fn, flags?)` delegates to `edits.run(tabId, async (doc) => { const c = await fn(doc); edits.apply(tabId, fromChanged(c, flags)); }, { onEditing: "finish" }).catch((e) => { error = String(e); })`.
  4. Line 1608–1619: `edit(fn)` delegates to `edits.run(tab.id, (_doc, v) => fn(tab, v as Viewer), { onEditing: "finish" }).catch((e) => { error = String(e); })` (guarded by `!edits.isSaving(tab.id)`).
  5. Line 2050–2073: `applyProtection(p, allowBreakSignatures)` delegates to `edits.run(tab.id, async (doc) => { const r = await protectDoc(doc, p, null, allowBreakSignatures); edits.apply(tab.id, fromRewrite(r)); ... }, { onEditing: "finish" })` — now commits any open paragraph first and refreshes consistently!
  6. Line 2086–2100: `applyProperties(p)` delegates to `edits.run(tab.id, async (doc) => { edits.apply(tab.id, fromChanged(await propsSet(doc, p))); }, { onEditing: "finish" })` — now commits any open paragraph first!
  7. Line 2386–2421: `applyCertSign(req)` delegates to `edits.run(tab.id, async (doc) => { const r = await signCertificate(doc, req); edits.apply(tab.id, fromRewrite(r)); ... }, { onEditing: "finish" })`.
  8. Line 2431–2462: `rewriteSave(fn, message)` (`applyClean`, `applyCompress`) delegates to `edits.run(tab.id, async (doc) => { const r = await fn(doc); edits.apply(tab.id, fromRewrite(r)); notice = ...; }, { onEditing: "finish" })`.
  9. Line 2509–2548: `applyRedactions()` delegates to `edits.run(tab.id, async (doc) => { const r = await redactApply(doc, null, allowBreak); edits.apply(tab.id, fromRewrite(r)); ... }, { onEditing: "finish" })` — **fixes the spec's confirmed defect** (fields, outline, Audit panel, and a11y panel all refresh!).
  10. Lines 2663–2674 & 4340–4350: `saveActive(as)` and `saveAuditAsk` "Save anyway" guard with `!edits.isSaving(tab.id)` and delegate to `edits.run(tab.id, () => save(tab, as, skipAuditOffer).then(() => {}), { saving: true, docx: tab.docx, onEditing: "finish" })` (for writer tabs, keep a small `savingWriters = new Set<number>()` guard). Inside `closeTab(id)`, call `edits.drop(id)`.
  - Also update `docxStep` (line 1641) and `applyScale` (line 1702) from `queued(...)` to `edits.run(tab.id, ..., { docx: true })` / `edits.run(tab.id, ..., { onEditing: "finish" })`.
  - Also update `save()` (line 2648) and `saveDocx()` (line 866) to apply status/path through `edits.apply(tab.id, fromSave(r, true))` (or `fromSave` with `clearXfa: true` for PDF saves).

- [ ] **Step 1:** Implement `edits = new EditQueue({ ... })` in `App.svelte` with `refreshPanels(tabId, { audit, rewritten })`:
  - If `tabId !== activeId`, return immediately (fixes `agentHost.rewrite`'s bug where background-tab rewrites refreshed the active tab's `comments`/`certSigs`!).
  - If `comments !== null`: `void loadComments()`.
  - If `certSigs !== null`: if `sidebarOpen && sidebarPanel === "signatures"` call `void loadCertSigs()`, else `certSigs = null`.
  - If `a11yState !== null`: `void refreshA11y()`.
  - If `auditState !== null` (on any edit or `audit` / `rewritten`): `void refreshAudit()`.
- [ ] **Step 2:** Replace all 10 `editQueue` sites and `busy` in `App.svelte`. Verify `Select-String -Path ui/src/App.svelte -Pattern 'editQueue'` returns 0 lines.
- [ ] **Step 3:** Run `npm run lint; npm run check`.
- [ ] **Step 4:** Commit `"arch-04: route all App.svelte edits, saves, and rewrites through per-tab EditQueue"`.

---

### Task 3: Replace all 48 refresh call sites with `apply` flags and remove `AgentHost.afterHistory`

**Files:**
- Modify: `ui/src/App.svelte` (delete `changed()` and `docxChanged()` wrappers; wire `v.onItemsChanged = (c) => edits.apply(id, fromChanged(c, { skipItems: true }))`; pass explicit flags on ribbon history/bookmark/script/restore/import/flatten calls; remove `afterHistory` from `agentHost`).
- Modify: `ui/src/agent-util.ts` (remove `afterHistory(id: number): void` from `AgentHost`; allow optional `flags?: { fields?: boolean; outline?: boolean }` on `AgentHost.edit` or rely on `Changed` flags).
- Modify: `ui/src/agent.ts` (forward `flags` through `callHost` and `batch`'s `inner` host).
- Modify: `ui/src/agent-docs.ts` (`undo`, `redo`: pass `{ fields: true, outline: true }` to `h.edit`, remove `h.afterHistory`).
- Modify: `ui/src/agent-forms.ts` (`field_set`, `field_button`, `flatten`: pass `{ fields: true }` to `h.edit`, remove `h.afterHistory`).
- Modify: `ui/src/agent-content.ts` (`bookmark_edit`: pass `{ outline: true }` to `h.edit`, remove `h.afterHistory`).
- Modify: `ui/src/agent-document.ts` (`comments_import`: remove manual `if (imported.fields > 0) v.reloadFields()`, pass `{ fields: true }` or set `fields: r.fields > 0` on the returned `Changed`).

**Interfaces:**
- Updates `AgentHost.edit` (`ui/src/agent-util.ts`):
  ```ts
  edit(
    id: number,
    fn: (doc: number) => Promise<Changed>,
    gate?: Gate,
    flags?: { fields?: boolean; outline?: boolean },
  ): Promise<Changed>;
  ```
  (When Plan 03 populates `Changed.fields` and `Changed.outline` in Rust, the optional 4th `flags` parameter becomes redundant and can be dropped cleanly; passing it now makes Plan 04 self-contained and removes `afterHistory` immediately.)
- Complete inventory of ribbon refresh call sites consolidated into `edits.apply`:
  - `undo()` / `redo()`: `{ fields: true, outline: true }` — remove manual `v.reloadFields()` and `reloadOutline(tab.id)`.
  - `editBookmarks()`: `{ outline: true }` — remove `.then(() => reloadOutline(id))`.
  - `answerRestore(true)`: `{ fields: true, outline: true }` — remove `.then(() => v.reloadFields())` (also fixes restore missing `reloadOutline`!).
  - `allowScripts(tabId, yes)`: `{ fields: yes }` — remove manual `viewer?.reloadFields()`.
  - `importDataFile()`: return `{ ...r, fields: r.fields > 0 }` from `fn` — remove manual `if (counts.fields > 0) v.reloadFields()`.
  - `flatten()`: `{ fields: true }` — fixes ribbon `flatten` previously forgetting `reloadFields()` (agent `flatten` called `afterHistory`!).
  - `applyA11yLang()` / `applyA11yTitle()`: remove redundant `.then(() => void refreshA11y())` because `apply` already refreshes `a11yState` when open.
  - `applyRedactions()`, `applyClean()`, `applyCompress()`, `applyProtection()`, `applyCertSign()`, `agentHost.rewrite()`: all call `edits.apply(tabId, fromRewrite(r))` — one shared refresh path for every rewrite!
  - `v.onItemsChanged = (c) => edits.apply(id, fromChanged(c, { skipItems: true }))`.
  - `docxStep` & `agentHost.docx`: call `edits.apply(tabId, fromDocx(a))`.

- [ ] **Step 1:** Update `AgentHost` in `ui/src/agent-util.ts`, `ui/src/agent.ts`, `ui/src/agent-docs.ts`, `ui/src/agent-forms.ts`, `ui/src/agent-content.ts`, `ui/src/agent-document.ts`.
- [ ] **Step 2:** Consolidate every remaining refresh site in `ui/src/App.svelte` onto `edits.apply(...)`; delete `changed`, `docxChanged`, and `agentHost.afterHistory`.
- [ ] **Step 3:** Audit `ui/src/App.svelte` with `Select-String -Pattern 'reloadFields|reloadOutline|invalidatePages|forgetText|reloadAnnots|refreshA11y|refreshAudit|loadComments|loadCertSigs'` — confirm that post-mutation refreshes live ONLY inside `edits`'s `QueueHost` callbacks (plus tab-activate / panel-open / OCR progress, which are read-only view transitions, not edits).
- [ ] **Step 4:** Run `npm run lint; npm run check; node --test tests/agent/editqueue.test.mjs tests/agent/agentgeom.test.mjs tests/agent/writercheck.test.mjs`.
- [ ] **Step 5:** Commit `"arch-04: unify post-edit refreshes through EditQueue.apply and drop AgentHost.afterHistory"`.

---

### Task 4: Regression test for `applyRedactions` refresh + full gate & benchmark verification

**Files:**
- Modify (if needed) or add assertions in `tests/ui/redact.json` (or create a focused check verifying Audit panel and form fields refresh after ribbon `Apply redactions`).

- [ ] **Step 1:** Build release exe (`npx tauri build --no-bundle`).
- [ ] **Step 2:** Run UI scenarios via `node scripts/ui-drive.mjs`:
  - `shell.json`, `design.json`, `annotate.json`, `docx.json`, `redact.json`, `protect.json`, `document.json`, `sign-cert.json`, `forms.json`, `js.json`, `js-internet.json`, `organize.json`, `items.json`, `links.json`, `measure.json`, `a11y-check.json`, `restore.json`, `xfa.json`.
  - Specifically verify `redact.json` + a redaction over a form field with Audit panel open refreshes both fields and Audit panel cleanly.
- [ ] **Step 3:** Run Agent scenarios via `node scripts/agent-drive.mjs`:
  - `batch.json`, `reader-typing.json`, `busy-call.json`, `closed-tab.json`, `document.json`, `docx.json`, `forms.json`, `comment.json`, `content.json`, `pages.json`, `sign-cert.json`, `save-copy.json`, `xfa.json`.
  - Run `node scripts/agent-fuzz.mjs $TEMP/arch04-fuzz` → 0 hangs, every tool answers.
- [ ] **Step 4:** Run `edits-bench app` (5 runs on `corpus/files/real/latin-text-2000p.pdf`, interleaved with `$TEMP/arch04base/edits.exe`). Verify no regression in first-page or scroll-sharp medians.
- [ ] **Step 5:** Run full workspace checks: `cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; npm run lint; npm run check`.
- [ ] **Step 6:** Commit any test additions: `"arch-04: verify redaction refresh and edit-queue gates"`.
