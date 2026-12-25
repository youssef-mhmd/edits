# M17: one craft-libs for WordCraft and PdfCraft

Findings of 2026-12-18. Checked against craft-libs, PdfCraft and WordCraft as fetched that day.

## The two revisions

- WordCraft at 7374341f (what M15 pins) patches craft-libs' vendored crates (krilla, hayro, hayro-interpret, hayro-syntax, hayro-jbig2, hayro-cmap, hayro-postscript, linesweeper) at **823197fc** (2026-12-11).
- PdfCraft at 80acbd07 (what M16 pins) patches the same crates at **9888a585** (2026-12-01), and its crates depend on craft-libs' own crates (`craft-pdf` and others) at that revision.

Neither revision contains the other. Both come from c07d46d7 (2026-12-01): 823197fc is 11,073 commits on from it, and 9888a585 is 12 commits on a side branch. In `vendor/`, the side branch changes only `hayro-interpret` (e11a2858, accents in unembedded Arial and Times CID fonts). 823197fc has the same fix as f5072e43, along with its other changes since c07d46d7. Both hold PdfCraft's hayro-syntax patch (`TypedIter::committed`, the one `craft-pdf`'s `content` feature calls).

Newer revisions don't help. WordCraft's newest commit that changes its `Cargo.toml` still pins 823197fc. PdfCraft's newest pins 3d597d24 (2026-12-09), on another branch that contains neither revision.

## What was done

The workspace patches craft-libs' vendored crates at 823197fc, the revision WordCraft pins. That revision is the only source of those crates, so M15 builds exactly as before. No existing entry in `Cargo.lock` changed, and M17 only adds packages.

PdfCraft's crates build against it. With `pdfcraft-cos` and the seven crates built on it (`sign`, `preflight`, `a11y`, `xfdf`, `audit`, `measure`, `xfa`) added to `edits-craft` for a trial, plus hayro-syntax and hayro-jbig2 patched at 823197fc, `cargo check` passed. `cargo tree -d` then showed one krilla 0.8.2 and one hayro-syntax 0.7.2, both from 823197fc. The trial dependencies were taken out again.

Only krilla is patched today. With `pdfcraft-cos` alone, nothing asks for hayro from crates.io, and Cargo warns about every unused patch. The first PdfCraft crate that reads content streams adds `hayro-syntax` and `hayro-jbig2` (and any other hayro crate it pulls) at 823197fc. Without that patch it gets crates.io's hayro-syntax, which lacks `committed`, and `craft-pdf` fails to build. That was the conflict this milestone named.

## What stays duplicated

craft-libs' own crates (`craft-pdf`, `craft-xml`, `craft-jpeg`, `craft-tiff`, `craft-dds`, `craft-metadata`, `craft-image-codecs`) come in twice: at 823197fc through WordCraft and at 9888a585 through PdfCraft. They are git packages, not crates.io ones. Cargo refuses a `[patch]` that points a git source at another revision of the same repository, and the milestone rules out forking or copying craft-libs. The two copies don't share types and don't clash, so the only cost is size. `edits-craft` isn't in the app yet, so M17 doesn't change `edits.exe`.

The way to one copy is for PdfCraft and WordCraft to pin craft-libs revisions on one line, which is storytold's call. Worth asking when M18 brings `pdfcraft-sign` into the app.

Typst 0.14 (the document writer, M9) brings krilla 0.5 and hayro 0.4 from crates.io. Those are other versions and stay as they are.

## Found for later milestones

- `pdfcraft-print` (M26) does not resolve beside edits: craft-libs' `craft-i18n` asks for `icu_locale_core ~2.3` and edits' lock has 2.4.0 (from Tauri's `url`).
- `pdfcraft-js` (M24) with `pdfcraft-print`: boa 0.22 asks for `icu_normalizer ~2.3.0`, the same clash.
- `pdfcraft-export` (M21) and `pdfcraft-js` alone were not tried.
- `pdfcraft-print` (M26) and craft-libs' `craft-print` bring storytold's fork of winprint.rs (`winprint`, BSD-3-Clause; `craft-winprint-gdi`, MIT OR Apache-2.0), pinned by rev in their own `Cargo.toml` at three revisions, so `deny.toml` allows that repository too.

## The bridge

`crates/edits-craft` opens the document as on screen (the session's file with its update appended, protected files with the session's password) as a `pdfcraft_cos::Document`, read only (`Shown` derefs to `&Document`), and catches a panic in PdfCraft's reader as an error. `pages` walks the page tree with loops and depth bounded. Unit tests cover an unsaved annotation seen through the update, protected files, files that are not PDFs and a page tree that lists itself.

`edits-bench craft-check [DIR]` runs each corpus file in its own process (120 s limit). Results on the 187 corpus files:

- 177 opened and 10 were refused cleanly (fuzzed and synthetic damaged files, "no document catalog" or "not a PDF"). None crashed or hung.
- 62 damaged files edits can't edit opened as they are on disk.
- 113 files edits can edit (one of them protected) opened with an unsaved square on page 1, and in every one PdfCraft saw the same pages and the new annotation. Two fuzzed files that edits opens with no pages had nothing to add to.
- One fuzzed file reads one page in PdfCraft (repaired) and none in edits' reader.
- Opening with the update: `large-1000p-500mb` 360 ms (most of it reading the file into memory) and 187 ms again with the update, Arabic_language_prep2_t1 (162 pages) 76 ms, latin-text-2000p 42 ms.
