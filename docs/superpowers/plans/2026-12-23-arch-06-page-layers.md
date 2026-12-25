# Architecture Plan 06: Page Layers, `PageWriter`, and `objects_for` Split

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Eliminate the seven-way per-slot boilerplate across `Session`, `PageSlot`, `Recovery`, and `objects_for` by introducing `PageWriter` (guaranteed `page_dict`-normalised page dict, one `q`/`Q` wrap per page, one resource merge), `Layers` on `PageSlot` with one `is_empty`, a `LayerStore` serialized as one recovery value (with a backwards-compatible recovery JSON shim), a generic `Session::set_layer`, and splitting the 380-line `objects_for` (`crates/edits-edit/src/session/pages.rs:717-1097`) into page planning, annotation writing, and `CatalogPatch`.

**Architecture:**
- `crates/edits-edit/src/session/page_writer.rs`: `PageWriter` wraps a page `Dict` that is guaranteed to have been normalised by `page_dict` (or created synthetically with inline `/Resources` and `/MediaBox`). All five overlay/content writers (`draw_content_edits`, `draw_ocr`, `draw_items`, `draw_decor`, `flatten_pages`) plus `redact_page` push streams and resource entries onto `PageWriter`. On `finish`, `PageWriter` wraps original `/Contents` in ONE shared `q\n` / `Q\n` pair (`[open_q, ...orig..., close_q, overlay_1, overlay_2, ...]`, where each overlay stream is self-contained `q\n...\nQ\n`) and merges `/Resources` (`/Font`, `/XObject`, `/ExtGState`) once. Legacy PDFs written before this change with `/EditsOpen` still strip cleanly in `items::strip_saved`.
- `crates/edits-edit/src/session/layers.rs`: defines `Layers` (flattened onto `PageSlot` via `#[serde(flatten, default)]`), `LayerArena<T>` (reusing Plan 02's `Versioned<T>` storage pattern), `LayerStore` (all per-slot arenas in one struct, serialized as one field on `Recovery` with a deserialize shim reading today's flat recovery JSON), and the `PageLayer` trait powering one generic `Session::set_layer<L: PageLayer>` (which rolls back the arena push if `set_order` fails).
- `crates/edits-edit/src/session/plan.rs` (or `catalog.rs` + `pages.rs`): splits `objects_for` into `plan_pages` (page preparation & foreign object placement), `write_page_annots` (reservation, `/IRT` reply resolution, appearances), per-page layer emission through `PageWriter`, and `CatalogPatch` (lazy catalog mutation replacing 7 `cat.get_or_insert_with(...)` copies).

**Status (2026-12-24): done.** Differences from the plan as written:
- No recovery shim: `Layers` is `#[serde(flatten)]` in `PageSlot` and `LayerStore` is `#[serde(flatten)]` in `Recovery` with the old field names (`item_lists`, `text_lists`, ...), so old and new recovery files have the same shape. Tests `legacy_flat_store_json_loads` and `a_slot_reads_as_before` replace `layer_store_recovery_round_trip_and_legacy_shim`.
- `LayerArena<T>` derefs to `[Arc<T>]` and adds `at`, `clone_at`, `push -> u32`, `pop`, `truncate`. `Session::layer_clone` joins `layer_of`. OCR and scan setters change several layers in one step, so they keep their own loop and cut the arenas back on failure.
- Task 5's `plan.rs` holds `objects_for` as named steps (`touched_pages`, `place_foreign`, `plan_page`, `write_page_annots`, `collect_layers`, `draw_layers`, `write_page_tree`, `patch_catalog_meta`), plus the moved `draw_ocr`, `draw_decor` and `retarget_outline`. `pages.rs` is 600 production lines and `plan.rs` 661.

**Tech Stack:** Rust (`edits-edit`).

**Spec:** `docs/superpowers/specs/2026-12-23-architecture-review.md` (Section C).

**Dependencies:**
- **Upstream:** Builds on **Plan 02** (`Effect`, `Session::commit`, and `Versioned<T>` in `crates/edits-edit/src/session/versioned.rs`). If executed before Plan 02, `set_layer` returns `Result<(), EditError>` and `LayerArena<T>` lives directly in `layers.rs`; with Plan 02 landed, `set_layer` returns `Result<Effect, EditError>` and `Versioned<T>` composes `LayerArena<T>` (or shares `versioned.rs`).
- **Downstream:** Plan 07 (`session/text.rs` split into `textedit/model.rs`, `textedit/set.rs`, `session/content_write.rs`) benefits cleanly because `draw_content_edits` already writes through `PageWriter` and `LayerStore`.

**Bench & Check Gates:**
Run before Task 1 and after the final task (expect identical pass/fail results):
- `edits-bench damage-check`
- `edits-bench pages-check`
- `edits-bench pdf-check`
- `edits-bench forms-check`
- `edits-bench redact-check`
- `edits-bench rewrite-check`
- `edits-bench own-check`
- `edits-bench style-check`
- `edits-bench measure-check`
- `edits-bench xfdf-check`
- Workspace checks after every task: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cargo deny check licenses`, `npm run lint`, `npm run check`.

## Global Constraints

- Visual rendering and document semantics are preserved across all page layers (text edits, object edits, OCR, items, decor, links, scales, flatten, redaction, annotations, bookmarks, forms).
- Note on content stream bytes: `PageWriter` emits ONE `q\n` / `Q\n` wrapper around the original page content plus self-contained `q\n...\nQ\n` overlay streams (instead of N nested `q\n` streams when N layers draw on the same page). Every layer remains pixel-identical (`damage-check`, `style-check`, `forms-check`, `pages-check`, `redact-check`), and `items::strip_saved` handles BOTH new self-contained `EditsItems` streams and legacy `/EditsOpen` + `Q\nq\n` `EditsItems` streams saved by earlier versions of edits.
- Recovery JSON backwards compatibility is preserved: `RECOVERY_1_0` (`crates/edits-edit/src/session/text.rs:1940-1966`) and any recovery file with flat `decors`/`ocr`/`item_lists`/`text_lists`/`group_lists`/`object_lists`/`link_lists`/`scale_lists` fields deserialize seamlessly into `LayerStore`.
- No file passes 1,000 production lines because of this plan; `crates/edits-edit/src/session/pages.rs` (~1,200 prod lines) shrinks below 1,000 production lines, and `session.rs` shrinks further.
- No GPL/AGPL dependencies (`cargo deny check licenses`), no new `unsafe`.
- The whole workspace compiles and passes `cargo test --workspace` after every task.

## Review Focus

- **Single `q`/`Q` wrap and balanced graphics state across stacked layers:** A page with text edits + OCR + items + decor + flatten in the same update has exactly ONE `q\n` before its original content and ONE `Q\n` right after, followed by self-contained `q\n...\nQ\n` overlay streams, with resources merged once (Task 1 test `stacked_layers_emit_one_q_wrap_and_merge_resources_once`).
- **Legacy `/EditsItems` + `/EditsOpen` reopen compatibility:** Reopening a pre-Plan-06 PDF whose page has `/EditsOpen` (`q\n`) + `/EditsItems` (`Q\nq\n...Q\n`) and calling `set_items` leaves `q` and `Q` balanced; reopening a new Plan-06 PDF and calling `set_items` also leaves `q` and `Q` balanced (Task 2 test `strip_saved_balances_both_legacy_and_new_items_streams`).
- **Groups-only slot edits stay invisible to `is_identity` and `objects_for`:** `Layers::is_content_empty` and `Layers::same_content` exclude `groups`, so `split_paragraph`/`join_paragraphs` never trigger unnecessary page rewrites or `layout: true` (Task 3 test `groups_override_does_not_mark_page_content_dirty`).
- **Recovery JSON shim:** Both `RECOVERY_1_0` (legacy flat `*_lists`) and new nested `layers: { ... }` JSON round-trip identically through `Recovery` and `Session::restore` (Task 3 tests `recovery_from_1_0_still_loads` and `layer_store_recovery_round_trip_and_legacy_shim`).
- **`set_layer` rollback on failure:** If `set_order` fails (e.g. rebuild error), `set_layer` pops the value it just pushed into `LayerStore`, leaving no orphan entries (Task 4 test `set_layer_pops_arena_on_commit_failure`).
- **`CatalogPatch` lazy emission:** When nothing touches the catalog, `CatalogPatch::finish` emits zero catalog objects into `Out` (Task 5 test `catalog_patch_skips_object_when_clean`).

---

### Task 1: Create `PageWriter` and `WrapStreams`

**Files:**
- Create: `crates/edits-edit/src/session/page_writer.rs`
- Modify: `crates/edits-edit/src/session.rs` (declare `mod page_writer;`)

**Interfaces:**
- Produces:
  - `pub(super) struct WrapStreams { open: Option<Ref>, close: Option<Ref> }` — lazily allocates at most one `q\n` stream and one `Q\n` stream in `Out` per update, shared by all pages that append overlay streams.
  - `pub(super) struct PageWriter`:
    - `PageWriter::from_base<S: Source>(f: &PdfFile<S>, page: Ref) -> Result<Self, PdfError>` — calls `page_dict(f, page)?`, guaranteeing normalised `/Contents` (inline array if indirect), inline `/Resources` with inline `/Font`, `/ExtGState`, `/XObject`, and `/MediaBox`.
    - `PageWriter::from_normalised(dict: Dict) -> Self` — for synthetic pages (`Blank`, `Image`, `Foreign`).
    - `dict(&self) -> &Dict` and `dict_mut(&mut self) -> &mut Dict`
    - `replace_streams(&mut self, replaced: &HashMap<Ref, Ref>)` — replaces stream refs in `/Contents` (preserving existing order).
    - `append_overlay(&mut self, stream: Ref)` — queues a self-contained (`q\n...\nQ\n`) overlay stream to draw after the wrapped original content.
    - `add_font(&mut self, name: impl Into<Vec<u8>>, r: Ref)`
    - `add_xobject(&mut self, name: impl Into<Vec<u8>>, r: Ref)`
    - `remove_xobject(&mut self, name: &[u8])`
    - `add_ext_gstate(&mut self, name: impl Into<Vec<u8>>, obj: Obj)`
    - `font_names(&self) -> Vec<Vec<u8>>` — returns existing `/Resources /Font` keys plus queued font keys (for `font_prefix` collision avoidance in `draw_content_edits`).
    - `finish(self, out: &mut Out, wrap: &mut WrapStreams) -> Dict` — if any overlays were queued, wraps existing `/Contents` once with `[open_q, ...orig..., close_q, ...overlays...]`; merges queued `Font`, `XObject` (additions and removals), and `ExtGState` into `/Resources` in one pass; returns the final `Dict`.

- [x] **Step 1: Write failing unit tests in `crates/edits-edit/src/session/page_writer.rs`**
  - `from_base_normalises_indirect_contents_and_resources`: constructs a PDF whose page has an indirect `/Contents` array and indirect `/Resources /Font` and `/XObject`, opens `PageWriter::from_base`, adds a font and an overlay, calls `finish`, and asserts `/Contents` is `[open_q, orig1, orig2, close_q, overlay]` and original + added resources are all present.
  - `stacked_layers_emit_one_q_wrap_and_merge_resources_once`: appends 3 overlays, 2 fonts, 2 XObjects (plus 1 removed XObject), and 1 ExtGState; asserts `open_q` and `close_q` appear ONCE each, overlays appear in exact append order after `close_q`, and all resources are merged once.
  - `no_overlays_skips_q_wrap_allocation`: calls `finish` without `append_overlay`; asserts `wrap.open.is_none() && wrap.close.is_none()` and `/Contents` is untouched.
- [x] **Step 2:** Run `cargo test -p edits-edit page_writer` → FAIL (`page_writer` module missing).
- [x] **Step 3:** Implement `crates/edits-edit/src/session/page_writer.rs`.
- [x] **Step 4:** Run `cargo test -p edits-edit page_writer` → PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-06: add PageWriter for normalised page dicts, single q/Q wrap, and single resource merge"`.

---

### Task 2: Migrate all page content/overlay writers to `PageWriter`

**Files:**
- Modify: `crates/edits-edit/src/session/pages.rs` (`draw_ocr`, `draw_decor`, and `objects_for` keeping per-page `PageWriter` instances until `finish`)
- Modify: `crates/edits-edit/src/session/ocr.rs` (`content` emits self-contained `q\nBT\n3 Tr\n...ET\nQ\n` without leading `Q\n`)
- Modify: `crates/edits-edit/src/session/decor.rs` (`content` emits self-contained `q\n...Q\n` without leading `Q\n`)
- Modify: `crates/edits-edit/src/session/items.rs` (`draw` emits self-contained `q\n...Q\n`; `draw_items` writes through `PageWriter`, no `/EditsOpen` stream; `strip_saved` keeps legacy `/EditsOpen` removal only when `/EditsOpen` is present)
- Modify: `crates/edits-edit/src/session/text.rs` (`draw_content_edits` uses `PageWriter::replace_streams`, `add_xobject`, `font_names`, `add_font`, `append_overlay` with self-contained `q\n{cover}...Q\n` without `/EditsOpen`)
- Modify: `crates/edits-edit/src/session/flatten.rs` (`flatten_pages` writes through `PageWriter` with self-contained `ops` where each annotation is already `q ... Q`)
- Modify: `crates/edits-edit/src/session/redact.rs` (`redact_objects` / `redact_page` use `PageWriter::from_base`, `replace_streams`, `add_xobject`/`remove_xobject`, `append_overlay` with self-contained `q\n...Q\n`, and `finish`)

**Interfaces:**
- Produces:
  - Every page writer takes `&mut PageWriter` (or `&mut [PageWriter]`) instead of indexing `&mut out.objects[at].1` and hand-editing `/Contents` and `/Resources`.
- Consumes: `PageWriter` and `WrapStreams` from Task 1.

- [x] **Step 1: Write/update tests covering self-contained streams and legacy `strip_saved`**
  - Update unit test stream-prefix assertions in `ocr.rs:256` (`starts_with("q\nBT\n3 Tr\n")`), `pages.rs:1553-1557` (`contents.len() == 4`, `contents[0] == b"q\n"`, `contents[2] == b"Q\n"`, `contents[3].starts_with("q\n")`), and `items.rs:930, 954-956` (`items_stream.starts_with("q\n")`, total `q` == total `Q`).
  - Add `strip_saved_balances_both_legacy_and_new_items_streams` in `items.rs`:
    1. Constructs a PDF with legacy `[EditsOpen("q\n"), orig, EditsItems("Q\nq\n...Q\n")]`, calls `strip_saved`, asserts both `EditsOpen` and `EditsItems` are removed and `q`/`Q` remain balanced.
    2. Constructs a PDF with new `[q\n, orig, Q\n, EditsItems("q\n...Q\n")]`, calls `strip_saved`, asserts only `EditsItems` is removed and `[q\n, orig, Q\n]` remains balanced.
  - Add `stacked_layers_preserve_graphics_state_on_single_page` in `pages.rs`: applies text edit + OCR + items + decor + flatten on the same page in one session, verifies exactly one `q\n` stream and one `Q\n` stream wrap the original page content and every overlay renders cleanly.
- [x] **Step 2:** Run `cargo test -p edits-edit` → FAIL (old writers still emit leading `Q\n` and multiple `q\n` streams).
- [x] **Step 3:** Migrate `draw_content_edits`, `draw_ocr`, `draw_items`, `draw_decor`, `flatten_pages`, and `redact_page`/`redact_objects` onto `PageWriter` and `WrapStreams`. Notice the ordering detail in `objects_for`: `flatten_pages` reads annotations from the page dicts and emits overlay streams, so either run `flatten_pages` while `PageWriter`s are still open (before `finish`) and push finished `(page_ref, Obj::Dict(writer.finish(&mut out, &mut wrap)))` at the end of page writing! Check `flatten.rs:24`: `flatten_pages` resolves newly written annotation objects from `out.objects` (which are already in `out.objects` before `flatten_pages` runs) and reads `Annots` from each `PageWriter::dict()`. That means EVERY layer (`content_edits`, `ocr`, `items`, `decor`, `flatten`) runs against the SAME `PageWriter` per page, and `PageWriter::finish` runs ONCE per page at the end!
- [x] **Step 4:** Run `cargo test --workspace` → PASS.
- [x] **Step 5:** Run `edits-bench damage-check`, `pages-check`, `forms-check`, `redact-check`, `style-check` + `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings` → PASS. Commit `"arch-06: migrate all content, overlay, flatten, and redaction writers to PageWriter"`.

---

### Task 3: Introduce `Layers` on `PageSlot` and `LayerStore` with recovery JSON shim

**Files:**
- Create: `crates/edits-edit/src/session/layers.rs`
- Modify: `crates/edits-edit/src/session/versioned.rs` (if Plan 02 landed, share `History<T>` / `LayerArena<T>` between `Versioned<T>` and `LayerStore`)
- Modify: `crates/edits-edit/src/session.rs` (declare `mod layers;`, replace the 8 per-slot fields on `Session` and `Recovery` with `layers: LayerStore`, add backwards-compatible `Recovery` deserialize shim accepting both new `"layers": { ... }` and legacy flat `decors`/`ocr`/`item_lists`/`text_lists`/`group_lists`/`object_lists`/`link_lists`/`scale_lists`)
- Modify: `crates/edits-edit/src/session/pages.rs` (`PageSlot` holds `#[serde(flatten, default)] pub layers: Layers`; simplify `identity`, `is_identity`, `content_keys`, `regrouped_keys`, `insert`, and the `objects_for` write gate)
- Modify: `crates/edits-edit/src/session/items.rs`, `links.rs`, `live.rs`, `objects.rs`, `ocr.rs`, `scales.rs`, `scan.rs`, `text.rs` (access `slot.layers.<field>` and `self.layers.<field>`)

**Interfaces:**
- Produces:
  - `edits_edit::session::Layers`:
    ```rust
    #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
    pub struct Layers {
        #[serde(default)]
        pub decor: Vec<u32>,
        #[serde(default)]
        pub ocr: Option<u32>,
        #[serde(default)]
        pub items: Option<u32>,
        #[serde(default)]
        pub text: Option<u32>,
        #[serde(default)]
        pub objects: Option<u32>,
        #[serde(default)]
        pub links: Option<u32>,
        #[serde(default)]
        pub groups: Option<u32>,
        #[serde(default)]
        pub scale: Option<u32>,
    }
    ```
    With:
    - `Layers::is_content_empty(&self) -> bool` (all fields except `groups` empty/`None` — used by `is_identity` and `objects_for` write gate)
    - `Layers::is_empty(&self) -> bool` (`self.is_content_empty() && self.groups.is_none()`)
    - `Layers::same_content(&self, other: &Layers) -> bool` (compares all fields except `groups` — used by `content_keys` without cloning `PageSlot`)
  - `pub(super) struct LayerArena<T>(pub(super) Vec<Arc<T>>)` (with `#[serde(transparent)]`, `push(&mut self, v: T) -> u32`, `pop(&mut self)`, `get(&self, k: u32) -> Option<&Arc<T>>`, `clone_at(&self, k: Option<u32>) -> T where T: Default + Clone`, `iter(&self)`).
  - `pub(super) struct LayerStore`:
    ```rust
    #[derive(Debug, Clone, Default, Serialize, Deserialize)]
    pub(super) struct LayerStore {
        #[serde(default)]
        pub(super) decors: Vec<Decor>,
        #[serde(default)]
        pub(super) ocr: LayerArena<OcrLayer>,
        #[serde(default)]
        pub(super) items: LayerArena<Vec<Item>>,
        #[serde(default)]
        pub(super) text: LayerArena<Vec<TextEdit>>,
        #[serde(default)]
        pub(super) groups: LayerArena<Vec<GroupOverride>>,
        #[serde(default)]
        pub(super) objects: LayerArena<Vec<ObjEdit>>,
        #[serde(default)]
        pub(super) links: LayerArena<Vec<LinkEdit>>,
        #[serde(default)]
        pub(super) scales: LayerArena<Vec<Viewport>>,
    }
    ```
  - `Recovery` serializes `layers: LayerStore` as one field, and its `Deserialize` implementation accepts EITHER `"layers": { ... }` OR legacy top-level `"decors"`, `"ocr"`, `"item_lists"`, `"text_lists"`, `"group_lists"`, `"object_lists"`, `"link_lists"`, `"scale_lists"`.
- Consumes: Plan 02's `Versioned<T>` storage convention (if landed).

- [x] **Step 1: Write failing tests in `crates/edits-edit/src/session/layers.rs` and `crates/edits-edit/src/session.rs`**
  - `groups_override_does_not_mark_page_content_dirty`: creates `Layers::default()`, sets `groups = Some(0)`, asserts `is_content_empty() == true`, `is_empty() == false`, and `same_content(&Layers::default()) == true`.
  - `layer_store_recovery_round_trip_and_legacy_shim`:
    1. Creates a session with items, links, scales, decor, and OCR; serializes `Recovery` to JSON; asserts JSON has a single `"layers"` key (not 8 `*_lists` keys); restores into a new session and verifies all layers and `tail()` match.
    2. Deserializes a legacy flat JSON payload containing `"decors"`, `"ocr"`, `"item_lists"`, `"text_lists"`, `"group_lists"`, `"object_lists"`, `"link_lists"`, `"scale_lists"` and verifies every field populates `r.layers` accurately.
  - Note: update `text.rs:2002` (`a_stage3_recovery_without_spans_loads`) from `r.text_lists[0][0]` to `r.layers.text.get(0).unwrap()[0]` (leaving `RECOVERY_1_0` JSON literal untouched so the legacy compatibility guarantee is strictly tested!).
- [x] **Step 2:** Run `cargo test -p edits-edit layers` → FAIL (`layers` module missing).
- [x] **Step 3:** Implement `crates/edits-edit/src/session/layers.rs`. Replace the 8 fields on `PageSlot` with `#[serde(flatten, default)] pub layers: Layers` and the 8 fields on `Session` and `Recovery` with `layers: LayerStore` plus the `Recovery` deserialize shim. Update all call sites across `session/*.rs`.
- [x] **Step 4:** Run `cargo test --workspace` → PASS (including `recovery_from_1_0_still_loads` and `a_stage3_recovery_without_spans_loads`).
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-06: introduce PageSlot::layers and LayerStore with recovery JSON shim"`.

---

### Task 4: Generic `Session::set_layer` replacing repeated setter idioms

**Files:**
- Modify: `crates/edits-edit/src/session/layers.rs` (`PageLayer` trait + impls + `Session::layer_of` + `Session::set_layer`)
- Modify: `crates/edits-edit/src/session/items.rs` (`set_items` uses `self.set_layer(index, items)`)
- Modify: `crates/edits-edit/src/session/text.rs` (`push_group`, `change_paragraph`, `push_unchanged` use `self.set_layer`)
- Modify: `crates/edits-edit/src/session/objects.rs` (`set_page_object` uses `self.set_layer`)
- Modify: `crates/edits-edit/src/session/links.rs` (`set_link` uses `self.set_layer`)
- Modify: `crates/edits-edit/src/session/scales.rs` (`add_page_scale` uses `self.set_layer`)
- Modify: `crates/edits-edit/src/session/scan.rs` (`set_scan_text` updates `ocr` + `text` atomically via `layers` helper, popping any pushed arena entry on `set_order` failure)

**Interfaces:**
- Produces:
  ```rust
  pub(super) trait PageLayer: Sized {
      fn arena(store: &LayerStore) -> &LayerArena<Self>;
      fn arena_mut(store: &mut LayerStore) -> &mut LayerArena<Self>;
      fn slot(layers: &Layers) -> Option<u32>;
      fn slot_mut(layers: &mut Layers) -> &mut Option<u32>;
  }
  ```
  Implemented for `Vec<Item>`, `Vec<TextEdit>`, `Vec<GroupOverride>`, `Vec<ObjEdit>`, `Vec<LinkEdit>`, `Vec<Viewport>`, and `OcrLayer`.
  - `Session::layer_of<L: PageLayer>(&self, index: u32) -> Option<&Arc<L>>`
  - `Session::set_layer<L: PageLayer>(&mut self, index: u32, value: L) -> Result<Effect, EditError>` (checks `index`, pushes `value` to `L::arena_mut`, clones order, sets `*L::slot_mut = Some(id)`, calls `self.set_order(order)`, and pops `L::arena_mut` on error).
- Consumes: `LayerStore`, `Layers` from Task 3; `Session::set_order` / `Effect` from Plan 02.

- [x] **Step 1: Write failing tests in `crates/edits-edit/src/session/layers.rs`**
  - `set_layer_updates_slot_and_supports_undo_redo`: calls `set_layer` with `Vec<Viewport>` on page 0, verifies `layer_of::<Vec<Viewport>>(0)` returns it, `undo()` restores `None`, `redo()` brings it back.
  - `set_layer_pops_arena_on_commit_failure`: triggers a rebuild failure during `set_layer`, asserts `Err` and `self.layers.scales.all.len()` is unchanged (no leaked arena entry).
- [x] **Step 2:** Run `cargo test -p edits-edit set_layer` → FAIL (`set_layer` does not exist).
- [x] **Step 3:** Implement `PageLayer`, `Session::layer_of`, and `Session::set_layer` in `layers.rs`. Replace the 7 hand-written push/clone-order/set-index/`set_order` sequences in `items.rs`, `text.rs` (3 sites), `objects.rs`, `links.rs`, `scales.rs`, and clean up `scan.rs` rollback.
- [x] **Step 4:** Run `cargo test --workspace` → PASS.
- [x] **Step 5:** Run `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace` → PASS. Commit `"arch-06: replace repeated layer-setter boilerplate with generic Session::set_layer"`.

---

### Task 5: Split `objects_for` into page planning, annotation writing, and `CatalogPatch`

**Files:**
- Create: `crates/edits-edit/src/session/plan.rs` (page planning `plan_pages` + `PreparedPage`, annotation writing `write_page_annots`, `CatalogPatch`, and `build_catalog`)
- Modify: `crates/edits-edit/src/session.rs` (declare `mod plan;`)
- Modify: `crates/edits-edit/src/session/pages.rs` (`objects_for` becomes a concise ~60-line orchestrator calling `plan_pages`, `write_page_annots`, layer drawers, `PageWriter::finish`, and `build_catalog`; file shrinks well below 1,000 production lines)
- Modify: `crates/edits-edit/src/session/fields.rs` (`field_objects` takes `&mut CatalogPatch` instead of `(&mut Option<Dict>, Option<&Dict>)`)

**Interfaces:**
- Produces:
  - `pub(super) struct CatalogPatch`:
    - `CatalogPatch::new(base: Option<Dict>) -> Self`
    - `base(&self) -> Option<&Dict>`
    - `set(&mut self, key: &[u8], val: Obj)`
    - `remove(&mut self, key: &[u8])`
    - `dict_mut(&mut self) -> &mut Dict`
    - `is_dirty(&self) -> bool`
    - `finish(self, catalog_ref: Option<Ref>, out: &mut Out)`
  - `pub(super) struct PreparedPage { pub page_ref: Ref, pub writer: PageWriter, pub annots: Vec<Obj>, pub write: bool }`
  - `Session::plan_page(&self, slot: &PageSlot, base_pages: &[Ref], structural: bool, root_ref: Option<Ref>, touched: &BTreeSet<u32>, starts: &HashMap<u32, u32>, foreign_seen: &mut HashSet<(u32, u32)>, out: &mut Out) -> Result<PreparedPage, PdfError>`
  - `Session::write_page_annots(&self, page_ref: Ref, slot_key: u32, list: &mut Vec<Obj>, assigned: &mut HashMap<AnnotId, Ref>, out: &mut Out) -> Result<(), PdfError>`
  - `Session::build_catalog(&self, order: &[PageSlot], base_pages: &[Ref], kids: Vec<Obj>, page_refs: &HashMap<u32, Ref>, structural: bool, export: bool, root_ref: Option<Ref>, catalog_ref: Option<Ref>, catalog: Option<Dict>, out: &mut Out) -> Result<(), PdfError>`
- Consumes: `PageWriter`, `WrapStreams`, `Layers`, `LayerStore` from Tasks 1–4.

- [x] **Step 1: Write failing unit tests in `crates/edits-edit/src/session/plan.rs`**
  - `catalog_patch_skips_object_when_clean`: creates `CatalogPatch::new(Some(base_dict))`, calls `finish(Some((1, 0)), &mut out)`, asserts `out.objects.is_empty()`.
  - `catalog_patch_emits_once_when_mutated`: calls `set(b"Lang", ...)` and `remove(b"PageLabels")`, calls `finish`, asserts `out.objects.len() == 1` with both changes applied on top of `base_dict`.
  - `write_page_annots_resolves_reply_irt_to_same_update_parent`: adds a parent annotation with `NM = "p1"` and a reply with `in_reply_to = Some("p1")` in the same session, runs `objects_for`, and asserts the reply's `/IRT` points to the parent's newly allocated `Ref`.
- [x] **Step 2:** Run `cargo test -p edits-edit plan` → FAIL (`plan` module missing).
- [x] **Step 3:** Implement `crates/edits-edit/src/session/plan.rs` with `CatalogPatch`, `PreparedPage`, `plan_foreign`, `plan_page`, `write_page_annots`, and `build_catalog`. Update `fields.rs::field_objects` to take `&mut CatalogPatch`. Slim `pages.rs::objects_for` into the clear 4-step orchestrator:
  1. Plan foreign objects + each `PageSlot` via `plan_page` (building `PreparedPage`, `kids`, `page_refs`).
  2. For each page with `write == true`: write scales, plan links, `write_page_annots`, apply structural `Parent`/`Rotate`/`CropBox`, strip saved items if `slot.layers.items.is_some()`, collect layer work lists.
  3. Run layer writers (`write_links`, `draw_content_edits`, `draw_ocr`, `draw_items`, `draw_decor`, and if `self.flattened` run `flatten_pages`) directly against the open `PageWriter`s, then call `writer.finish(&mut out, &mut wrap)` once per written page and push `(page_ref, Obj::Dict(dict))`.
  4. Call `build_catalog` (handling `Pages` root, export cleanup, `retarget_outline`/`PageLabels`, `write_outline`, `field_objects`, `AcroForm` removal on flatten, `catalog_meta`, and `CatalogPatch::finish`).
- [x] **Step 4:** Run `cargo test --workspace` → PASS.
- [x] **Step 5:** Run full verification & bench gates:
  - `cargo fmt --all; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace; cargo deny check licenses; npm run lint; npm run check`
  - `edits-bench damage-check`, `pages-check`, `pdf-check`, `forms-check`, `redact-check`, `rewrite-check`, `own-check`, `style-check`, `measure-check`, `xfdf-check` — verify identical pass counts vs baseline.
  - Check production line counts of `crates/edits-edit/src/session/pages.rs`, `plan.rs`, `page_writer.rs`, and `layers.rs` (all strictly under 1,000 production lines).
  - Commit `"arch-06: split objects_for into page planning, annotation writing, and CatalogPatch"`.
