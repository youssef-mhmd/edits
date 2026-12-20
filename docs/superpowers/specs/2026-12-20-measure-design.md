# M23 "Rule": measuring — design

Date: 2026-12-20. Milestone: docs/milestones.md, M23. Crate: `pdfcraft-measure` (`../refs/pdfcraft/crates/measure`, MIT OR Apache-2.0), at the rev the workspace already pins (80acbd07).

## Intent

People who read plans and engineering drawings need to measure on them: a wall's length, a room's perimeter, a floor's area, at the drawing's scale. The measurements are kept in the file as the standard measurement comments (ISO 32000-2 §12.9 and §12.5.6), so Acrobat and other readers show the same values.

## Goals

- Comment tab: a Measure group with Distance, Perimeter, Area and Scale.
- Drawing: click points; a live label shows the value ("4.25 m") next to the pointer. Shift keeps the next segment to 45° steps. Double-click or Enter finishes (Distance finishes on its second point); Backspace takes back the last point; Escape cancels the measurement.
- Snapping to the drawing: line ends, midpoints and crossings, with the target marked under the pointer. Alt held turns snapping off for that move.
- Scale per page: read from the file's viewports (/VP) when there is one, else set by the reader by typing a ratio ("1 cm = 1 m") or by drawing over a known length and typing its real size. The page's scale is shown on the status bar while a Measure tool is chosen.
- A scale set by the reader is saved in the page as a viewport (/VP with /Measure), so other readers use it too. Setting it is one undo step.
- Each measurement keeps the scale it was made with (its own /Measure). A new page scale does not change earlier measurements.
- Saved as Line (Distance, /IT /LineDimension), PolyLine (Perimeter, /IT /PolyLineDimension) and Polygon (Area, /IT /PolygonDimension) annotations with /Measure and an appearance that draws the shape and the caption. In the session, with undo and crash recovery; the screen shows what will be saved.
- Measurements can be moved, recoloured, given a note and deleted like other comments, and they are listed in the Comments sidebar with their value.
- Measurements from other apps (Acrobat's included) are read and listed with their values.
- Agent tool `measure`; UI scenario and agent scenario on a generated floor plan; `edits-bench measure-check`.
- English and Arabic interface text. NOTICE credits `pdfcraft-measure`.

## Non-goals

- Angle, radius and diameter tools, and CSV export (the crate has them; later if wanted).
- Moving one vertex of a saved measurement, or resizing one: either would change its value. Resize handles are hidden for measurements; moving the whole measurement keeps its value.
- Authoring compound units (feet and inches) or fractions. Scales read from files with them are used as stored; the reader types decimal units only.
- Snapping to raster pictures, glyph outlines or clipped-away parts (the crate does not read them).
- Geospatial and 3D measuring.

## Anti-goals

- Writing measurements around the session (with `pdfcraft_measure::add` into a PdfCraft document). Everything that changes the file goes through `Session`.
- Any cost to opening, scrolling or zooming. Nothing about measuring loads until a Measure tool is chosen; `edits-bench core` and `app` stay unchanged.
- The interface waiting on snapping. Reading a dense drawing's lines may take a while; until it is ready the tools work without snapping.
- A value on screen that differs from the value saved or the value another reader shows.

## Constraints

- PRD section 7 speed targets; `edits-bench core` and `app` before and after, with numbers in the milestone notes, and the exe size before and after.
- `cargo deny check licenses` passes (the crate is MIT OR Apache-2.0; its dependencies `pdfcraft-model`, `pdfcraft-content` and `pdfcraft-annot` must be checked too).
- Malformed files never crash or hang: geometry reading has the crate's limits and runs under `catch_unwind` as `edits_craft::open_session` does.
- Protected files: what edits writes is encrypted as always (`write::update`).
- Signed files: a measurement is an ordinary incremental change, like any comment.

## Approaches

1. **PdfCraft for the maths, edits' session for the writing (chosen).** `pdfcraft-measure` gives scales, calibration, readings, number formats, reading viewports and measurements from a file (`scale_at`, `list`) and snapping geometry (`snap::geometry`), all on the document as on screen (`edits_craft::Shown`). edits writes the annotations and the page viewport itself. Keeps undo, recovery and "the screen is the file"; costs new annotation kinds in edits.
2. **PdfCraft writes the annotation (`pdfcraft_measure::add`) and edits copies the result into the session.** Less appearance code, but the session would import a dictionary it didn't make, and undo and redraw would go round two models. Ruled out by the M17 rule that a crate's change to the file goes through the session.
3. **Everything in TypeScript.** Fast live readings, but formats, calibration and snapping would be written again, and the value on screen could differ from the value saved. Rejected.

## Design

### The engine side: `crates/edits-craft/src/measure.rs`

A thin layer over `pdfcraft-measure` on a `Shown` document:

- `page_scale(shown, page, at) -> Option<Scale>`: the scale from the last viewport containing `at` (`scale_at`), None when the page has none. (The default "1 pt = 1 pt" is never used silently: with no scale the tools say so; see the interface below.)
- `reading(kind, points, scale) -> Reading` (`pdfcraft_measure::reading`).
- `calibrate(a, b, real, unit, precision)` and `ratio(...)` (from a typed "1 cm = 1 m", parsed with `length::parse_length`).
- `geometry(shown, page) -> Geometry` (`snap::geometry_with_limits`, default limits), and `snap(geometry, at, tolerance)`.
- `list(shown) -> Listing` for the agent and the sidebar's values of measurements from other apps.
- `measure_dict(scale) -> edits_edit::pdf::Dict`: `Scale::dictionary()` converted from `pdfcraft_cos` objects to edits' own objects. The builder picks the conversion: walking the objects, or writing PDF syntax and parsing it with `pdf::object::parse`.

### The session: `crates/edits-edit`

- `Kind` gains `PolyLine` and `Polygon` (subtypes `PolyLine`, `Polygon`), drawable. `Annot` gains `vertices: Vec<[f32; 2]>` (/Vertices) and `measure: Option<Measure>`:
  - `Measure { kind: Distance | Perimeter | Area, dict: Dict, label: String }`: the /Measure dictionary as written, and the caption drawn in the appearance (the reading's label, so the screen and other readers show the same text).
  - `from_dict` reads /Vertices, /IT and /Measure (kept as a `Dict`); the caption of a measurement from another app is its /Contents or nothing, and its own appearance is kept (`own_ap` false) until it is recoloured.
- `fit_rect`, `translate` and `resize` handle `vertices` (resize is refused for measurements in the front end; see non-goals).
- `annot_dict` writes /Vertices, /IT, /Measure and, for Line measurements, /Cap true with /CP /Inline as Acrobat does. Polygon fill (/IC) stays unset unless the reader fills it.
- `ap::content` draws PolyLine and Polygon, and for measurements the caption: the label in Plex (`edits_text`, as text boxes and stamps draw text), at the line's middle above it for Distance, at the middle of the longest segment for Perimeter, at the centroid for Area, on a white backing with opacity 0.85 so it reads over the drawing. Shaped and in logical order like all text edits writes (Arabic unit names included).
- Page scale: `PageSlot` gains `scale: Option<u32>`, an index into `Session::scale_lists` (each a list of viewports `{ bbox, name, measure: Dict }` the session adds to the page's own /VP; an empty list keeps the page's own). Setting a scale is a page-list change kept for undo, like `links` and `groups` (`Command::Pages`), and a content-only change (no new viewer). The page dictionary is written again with its /VP made from the base page's /VP plus the session's viewports. `Session::set_page_scale(page, bbox, name, Dict)`.
- XFDF (M22): PolyLine and Polygon export and import with /Vertices and the measure data, or are left as before (they were `Other`); `xfdf-check` must stay as it is.

### The app: `src-tauri/src/measure.rs`

- `measure_scale(tab, page, at)`: the page's scale and its ratio text, or none.
- `measure_track(tab, page, points, cursor, snap)`: the snapped cursor (and what it snapped to), and the reading for `points + cursor`. The front end keeps one call in flight and sends the newest pointer, as `para_live` does.
- `measure_add(tab, page, kind, points, color)`: builds the `Annot` with its `Measure` and adds it through the session (one undo step); answers as other annotation adds do.
- `measure_set_scale(tab, page, ...)` from a ratio or a calibration.
- Snapping geometry is read on a background thread the first time a Measure tool is used on a page, kept per tab and page, and dropped when the page's content changes (`take_redraw`) or the tab closes. Until it is ready, `measure_track` answers without snapping. It is never read on the render thread or the interface thread.
- Geometry and readings use the document as on screen (`edits_craft::open_session`), opened once per tab while a Measure tool is chosen and opened again after each change.

### The front end

- Ribbon: Comment tab, a "Measure" group (`grp.measure`) with Distance, Perimeter, Area and Scale. New icons in `scripts/gen-icons.mjs` (a ruler, a broken line with ticks, a hatched shape, a scale bar), drawn on the set's grid and stroke.
- Viewer (`viewer.ts`): tools `mdist`, `mperim`, `marea`. Points are placed in page fractions and sent through `PageMap` as other geometry is. The shape in progress and its label are drawn in the annotation layer; the snap target is a small square (end), triangle (midpoint) or cross (crossing) in `--accent`.
- With no scale on the page, the first click opens a small card: "This page has no scale. Set one, or measure in points." Choosing points uses 1 pt = 1 pt (the crate's default) for that page until a scale is set.
- Scale dialog (`ScaleDialog.svelte`, loaded with `import()`): two ways in tabs, "Type a scale" (page length and unit, real length and unit, precision) and "Draw a known length" (draw a line, type its real length). It applies to the page, or to all pages (a viewport on each).
- Status bar: the page's scale ("1 cm = 1 m") while a Measure tool is chosen; clicking it opens the dialog.
- Comments sidebar: a measurement shows its value as its title line.
- Every string in `i18n.svelte.ts` in English and Arabic.

### Agent tool `measure`

One tool with `action`:

- `list`: measurements in the document or on `pages`, with kind, value, label, unit, points (points, top-left origin, pages from 1) and annotation id; unsupported ones with their reason.
- `read`: a reading for `kind` and `points` on a page at the page's scale (or a given one), with nothing added.
- `add`: adds a measurement (`kind`, `points`, optional `color`, `note`), answers with its id and reading.
- `scale`: gets the page's scale, or sets one from `ratio` ("1:50", "1 cm = 1 m") or from two points and a real length, on `pages`.

Batchable (`add` and `scale`), and works on silent documents for `list`, `read` and getting a scale.

### Checks

- Fixtures: `edits-bench measure-fixtures` writes `corpus/files/measure/`: `floor-plan.pdf` (rooms drawn with paths, a /VP at 1:50 in metres), `floor-plan-noscale.pdf`, `plan-two-viewports.pdf` (two viewports on one page at different scales), and a file with an Acrobat-style measurement written by hand (Line, PolyLine and Polygon with /Measure in feet and inches).
- `edits-bench measure-check`:
  - Values: known rooms on the fixtures measure to their drawn sizes (within 0.5% of the value).
  - Round trip: added measurements save and read back (edits' reader and `pdfcraft_measure::list`) with the same values; PDFium renders their appearance.
  - Scales: a set scale saves as /VP and reads back with `scale_at`; undo takes it away; existing measurements keep their value.
  - Snapping: on the floor plan each wall end snaps to its end within 0.01 pt; geometry reading time reported per file.
  - Corpus: every corpus file's pages read geometry or fail cleanly, none crash or hang (one process per file as `craft-check` does); time per page reported.
- UI `tests/ui/measure.json` on `floor-plan.pdf`: set no scale on the no-scale copy and see the card; measure a wall, a room's perimeter and its area with snapping; undo and redo; set a scale by drawing; save and reopen. Run in English and Arabic (`look`-style shots).
- Agent `tests/agent/measure.json`: list, read, add each kind, set a scale, undo.
- `edits-bench damage-check`, `xfdf-check` and `pages-check` unchanged; `cargo test` for the new kinds (read, write, translate) and for the scale list's undo.

## Left to the builder

- The conversion from `pdfcraft_cos` objects to edits' `Dict` (see above).
- Snap tolerance in screen pixels (about 8 px, turned into points at the zoom of the moment).
- Caption size and placement details, as long as other readers show the same text.
- How the measurements panel item shows a measurement from another app whose scale is unsupported (show the reason, never a wrong value).
- The exact icon drawings.
