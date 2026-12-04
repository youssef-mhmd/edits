# Hand-marked paragraphs

Each file marks the blocks a reader would edit as one, on one page of a corpus file. `edits-bench group-check` compares edits' paragraph grouping with them. It fails when fewer than 97% of all blocks are found exactly (the overall gate), when a folder of documents is under 97% (forms have a lower floor), when a page is stale, or when a paragraph is an over-join of either kind below. Pages are grouped with the form's field boxes. The check also groups every page of `corpus/files/fuzzed`, and fails on a panic.

## Format

```json
{"file": "word/report-calibri.pdf", "page": 0,
 "blocks": [["Quarterly Report"], ["The quick brown fox ...", "the meeting. Results ..."]]}
```

- `file` is under `corpus/files`. `page` counts from 0.
- A block is a list of its lines' text in reading order, first line first, as `Line::logical` gives it.
- A block is exact when one paragraph on the page has exactly its lines.
- An over-join is a found paragraph with lines of two or more marked blocks. Each is counted once per kind, and any over-join fails the check:
  - it crosses a column when two of its lines from different blocks do not overlap along x;
  - it takes in a heading when one block it touches has a single line that is at least 1.1 times the median size of the other lines, or is in a font none of the other lines use. The font counts only when at least one other line it touches has a font (a line in mixed fonts has none).
- A page is stale when one of its lines is no longer on the page, because the file or the reader changed. Mark it again.

## What a block is

- A paragraph, with all its lines, including a line that wraps inside a list item.
- A heading, a caption, a list item, a footnote and a page number are each a block of their own.
- Each table cell is a block, even when the table has no rules.
- Each label in a figure is a block.
- On forms, each field label and each checkbox option is a block. A label that wraps ("Step 1: Enter / Personal Information") is one block.
- Lines that edits splits in the middle of a line (a word on its own after a wide gap) stay as edits reads them. Line splitting is not grouping.

## Adding a page

1. `edits-bench group-mark FILE PAGE OUT` (FILE under `corpus/files`, PAGE from 1) writes OUT.json with today's grouping and OUT.png with the lines (orange) and paragraphs (blue) drawn on the page.
2. Correct OUT.json against the picture, then save it here as `NN-<folder>-<name>-p<page>.json`.
3. Never change a mark to make the check pass. Change one only if it was marked wrong, and say why in the commit message.
