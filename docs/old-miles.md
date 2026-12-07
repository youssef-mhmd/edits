# edits: Old milestone items

Open items from finished milestones, parked here so they no longer count as open work. Each keeps its note from [milestones.md](milestones.md). Work on one only when the owner asks.

## M0: Foundation and speed spike

- [ ] LICENSE (Apache-2.0), NOTICE, README; public GitHub repository *(files done; repository not created yet)*
- [ ] CI on Windows: build, tests, clippy, rustfmt, front-end lint, dependency license check (`cargo-deny`) *(workflow written; runs once the repository is on GitHub)*
- [ ] Test corpus collected (Arabic and Latin, scans, forms, encrypted, damaged, 1,000+ pages) *(synthetic and generated parts done; real-world files still needed, see corpus/README.md)*

## M1.4: Speed and memory

- [ ] Decide PRD open questions 5 and 6 (cold start and memory targets) and meet the result *(decided 2026-11-27: ≤ 500 ms, ≤ 200 MB above the no-file start. Cold start passes (436 ms). Memory does not: 236–568 MB above idle after scrolling and zooming, mostly the WebView2 GPU process)*
- [ ] Benchmarks on a reference-class machine (4 cores, 8 GB) *(emulated with a 4-processor affinity mask only; real laptop still needed)*

## M5: OCR and PDFs from scans

- [ ] Parity tests against stored arabic-ocr output (same text, boxes within 2 px) *(`edits-bench ocr-parity`: 12 of 14 pages identical, 322 of 324 lines; see notes)*

## M10: Protect, clean, export, release

- [ ] Full corpus, benchmark and manual test pass
