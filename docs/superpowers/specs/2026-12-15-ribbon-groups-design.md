# Ribbon groups: design

The last item of the Paper milestone (docs/milestones.md; redesign spec 2026-12-14, "Named groups under the commands ... wrap the existing buttons and keep their order").

## Intent

The ribbon's commands are runs of buttons split by separators. A name under each run tells the reader what the run is for, as Office's ribbon does, so commands are found by purpose and not only by icon.

## Goals

- Each separator-bounded run on Home, Comment, Insert, Document and View becomes a group with a short, muted name centred under it, in English and Arabic (`i18n.svelte.ts`).
- Buttons keep their order, labels, titles and handlers. UI tests and the command palette keep finding them as now.
- Fitting as the window narrows: tool labels fold first (`fit1`), then every label (`fit2`), and the group names last (`fitn`). *(Changed while building: the default 1280 px window already folds tool labels, so names folding first were never seen there, and names mostly add height, not width.)*
- The single-line ribbon (`html.ribbon-single`, Ctrl+F1) hides the names.

## Non-goals

- The Format tab (ItemBar, ParaBar, object and link bars) and the organise-mode bar stay as they are: they are contextual bars with their own layout.
- No reordering, no new commands, no dropdown groups.

## Anti-goals

- No cost to the first page: no `:has()`, no forced layout, nothing animating (CLAUDE.md design notes). `edits-bench app` before and after; a regression blocks.
- A group name must never equal a button's label in the same language, or tests and the palette that find commands by text may hit the name.

## Groups (English; Arabic given in i18n)

| Tab | Groups, in order |
|---|---|
| Home | Organise (Pages, Panel) · Edit (Select, Snip, Edit text, Edit object, Find) · Mark up (colours, highlight, underline, strikeout, squiggly) · File (OCR, Print, Save) |
| Comment | Annotate (note to cross) · Draw (ink to ellipse) · Approve (Sign) · Finish (Flatten) |
| Insert | Content (text, picture, table) · Shapes (rectangle to arrow) · Navigation (Links) |
| Document | Security (Protect) · Redaction (Mark, Apply) · Prepare (Properties, Clean, Compress, Compare) · Output (Export) |
| View | Zoom (Fit width, Fit page) · Layout (modes, right to left) · Rotate (left, right) · History (back, forward) |

Names are checked against the labels on their tab during implementation and changed if one clashes.

## Approaches

1. **Markup wrappers (chosen).** Each run is wrapped in `<div class="grp" role="group" aria-label=NAME>` holding the buttons and a `<span class="gname">`; separators stay between groups. Plain markup, no new component, keeps Svelte's per-button code as it is. `ribbonfit.ts` gains one tier and a taller row.
2. A `RibbonGroup.svelte` component with a slot. Same result with one more component per group; nothing it buys today.
3. Names drawn by CSS from a data attribute (`::after`). No extra elements, but the name is not in the accessibility tree and cannot be folded per width as cleanly.

## Left to the builder

- Exact sizes (name line about 14-16 px, `--muted`, small type), the new `ROW` in `ribbonfit.ts`, and how the tiers are named.
- Whether the separator line runs the full height of the group.
- Arabic names.
- Checks: `tests/ui/design.json`, `look.json` (both themes, both languages), `shell.json`, and every scenario that clicks ribbon commands by label; `npm run lint`, `npm run check`; `edits-bench app` before and after.
