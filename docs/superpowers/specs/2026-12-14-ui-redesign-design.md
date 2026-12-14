# Interface redesign: Paper

Approved on 2026-12-14 from the prototypes in `.superpowers/brainstorm/1063-1797252245/content/` (`paper-refined-3.html`: the light window and dark option 1, "warm graphite").

## Why

The interface does not look like edits. The brand (docs/brand.md) is cobalt, a lighter page blue, coral for the cursor only, Ink for text, IBM Plex Sans Arabic. The shell is neutral grey with a lavender accent, set in Segoe UI. Its title bar is a cobalt gradient and its icons are Kubai's, in seven unrelated hues. It reads as a Microsoft Office clone. The reader wants it to look like its own product.

## Goals

- Light theme "Paper": warm off-white, so the document is the brightest thing on screen. Cobalt is the only strong colour.
- Dark theme "Graphite": Paper at night. Warm greys, with cobalt lifted to the mark's light page colour (#7F95F2) so it reads on dark.
- The interface is set in IBM Plex Sans Arabic, bundled with the app (no installed font needed).
- Our own icon set replaces Kubai: drawn for edits, on the brand's shapes.
- Coral (#FF6A3D) is the cursor: the text caret, the mark on the active document tab, the caret in text-related icons. It is never text and never a fill.

## Non-goals

- No command moves to another tab or panel, and none is renamed. UI tests click commands by name, and the command palette reads them from the ribbon.
- No new features. Layout changes stay within what the prototypes show.
- The page itself stays white in both themes. Documents are not recoloured.

## Anti-goals (a failure even if it looks right)

- Any regression in `edits-bench app`: cold start, first page, sharp after scroll. The font must not hold back the first page.
- Animations while a document opens, `:has()` selectors, layout reads outside ResizeObserver callbacks (CLAUDE.md design notes).
- SVG masks in icons (20 ms to the first page).
- Hard-coded colours in components.

## Approaches considered

1. **Restyle through the tokens, with small markup changes.** Change `app.css`'s variables and the shell's own CSS, reorder the title bar, and add the font and icons. Every component keeps its markup and names. Chosen: the shell is already token-driven, and its structure (status bar, sidebar tabs, palette button) already has every part the prototypes show.
2. **Rebuild the shell's components.** New title bar, ribbon and status bar components. This gives more freedom, but it puts every UI test and ribbonfit at risk for a look that approach 1 reaches.
3. **Theme layer on top.** A second stylesheet overriding the current one. This is the cheapest at first, but it leaves two sources of truth for every colour.

## Design

### Colours (tokens in `app.css`; names kept, values changed)

| Token | Paper (light) | Graphite (dark) |
|---|---|---|
| `--bg` (window) | #F6F4F0 | #1E1D1B |
| `--bar` (title bar, ribbon, sidebar, status bar) | #FBFAF7 | #252422 |
| `--ribbon` | #FBFAF7 | #252422 |
| `--control` / raised surfaces | #FFFFFF | #2E2D2A |
| `--border` (lines) | #E7E3DB | #3A3835 |
| soft line (inside a bar) | #EFECE6 | #312F2C |
| `--text` | #141A33 (Ink) | #EDEBE6 |
| secondary text | #4A5068 | #C4C1B9 |
| `--muted` | #858A9C | #8F8C85 |
| hover / press veil | Ink at 5.5% / 9% | warm white at 6% / 10% |
| `--accent` | #2B4EE6 | #7F95F2 |
| accent text | #1F37C2 | #A3B3F7 |
| `--accent-soft` / `--selected` | #E7ECFD | #7F95F2 at 16% |
| `--on-accent` | #FFFFFF | #141A33 |
| `--canvas` (behind pages) | #EDEAE4 | #171614 |
| `--title-bg` | flat `--bar` (no gradient, no cobalt) | flat `--bar` |

The other tokens (toasts, notes, fields, compare, guide, format) are moved onto the same warm or graphite base, each keeping its meaning. The `--hue-*` tokens stay for whatever still uses them outside icons. Icons no longer use them.

### Type

- IBM Plex Sans Arabic Regular and Bold (OFL, already in `crates/edits-text/fonts`). They are loaded by `@font-face` from the app's own assets, with Latin and Arabic in one family. Fallback: Segoe UI.
- `font-display` is chosen so the shell never waits on the font, and `edits-bench app` decides between the options. The font is stored as WOFF2 when that is smaller.
- Base size 13 px; bold for the open ribbon tab, the chosen tool and the active sidebar tab.

### Icons (our own set)

- Drawn in `scripts/gen-icons.mjs` itself (no Kubai, no external kit): every name that `ui/src/icons.ts` has today, with the same interface (`ICON_NAMES`, `iconBody`, `iconSvg`). `icons.ts` stays generated and is never edited by hand.
- 24 grid, one stroke weight (1.75), square line ends and mitred corners, like the cursor's serifs in the mark. Lines are `currentColor`. There are no fills, except small solid parts where a shape needs weight (a dot, a pen nib).
- Two accents only: coral for a cursor or caret inside an icon (text tools, sign, rename), and highlighter yellow for the highlight icon's stroke.
- No masks, no `url(#…)`, ASCII only. The generator checks all three.
- The generator also writes a contact sheet (`scripts/icon-sheet.html`, not shipped) showing every icon on both themes at 16, 20 and 24 px.

### Title bar

- Flat `--bar` with a hairline under it. On the left are the mark and the word "edits" (always shown), then a short divider.
- Document tabs: the type badge (PDF red, DOC cobalt), the name without its extension, the unsaved dot (accent), and a close button. The active tab is a raised white or graphite chip with a thin coral cursor on its leading edge.
- Quick Save, Undo and Redo sit together in one tray after the tabs, before Settings and the window controls. A disabled button is greyed out.
- The window controls keep Segoe Fluent glyphs, and Close turns red on hover.

### Ribbon

- Tabs are text. The open tab is bold with a 2 px accent underline, with no box. The contextual Format tab keeps its own colour.
- The palette button becomes a search field on the right: "Search commands" and a `Ctrl K` key cap. The single-line toggle stays beside it.
- Commands: icon and name side by side. Hovering a command shows the veil; a pressed or chosen tool shows the soft accent with bold accent text. Separators are short soft lines.
- Named groups under the commands (Mark up, Approve…) come in a later stage, once the rest has landed. They wrap the existing buttons and keep their order.

### Sidebar

- The tab strip becomes a segmented switch: the open panel shows its icon and name on a raised chip, and the others show only their icon.
- Thumbnails: the current page has a 2 px accent ring with a soft halo, and its number sits in an accent pill.

### Page area and overlays

- `--canvas` warm, pages with a quieter two-layer shadow.
- Selection bar, menus, dialogs: raised surface, hairline edge, soft shadow, 8 px corners. The first action in the selection bar shows the soft accent.
- The paragraph editor: a 1.5 px accent outline with a soft accent halo. The caret stays coral.

### Status bar

- The page number is a small raised box, "of N" beside it, then the unsaved state.
- View-mode buttons: the chosen mode shows the soft accent.
- Zoom: −, a slider with an accent fill and a round raised knob, +, then the percentage.

### Right to left

Everything mirrors under `dir="rtl"` as it does today. The coral tab cursor sits on the tab's leading edge, using logical properties.

## What is left to the builder

- Exact values for the tokens not listed (toasts, notes, fields), within the base above.
- The drawing of each icon, within the rules above.
- Which `font-display` and font format, decided by `edits-bench app`.

## Checks

- `npm run lint`, `npm run check`, `tests/ui/design.json` (hoverless list stays empty), and every UI scenario that clicks the shell: `textedit*.json`, `compare.json`, `organize.json`, `items.json`, `forms.json`, `agent.json`.
- `edits-bench app` before and after, numbers reported. There must be no regression.
- Screenshots of both themes in English and Arabic, checked against the prototypes.
