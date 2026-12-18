# Ribbon groups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Put a short muted name under each run of ribbon commands on Home, Comment, Insert, Document and View.

**Architecture:** Each separator-bounded run in `ui/src/App.svelte` is wrapped in a `.grp` element holding a `.cmds` row and a `.gname` label; separators stay between groups. `ribbonfit.ts` gains a first tier that hides the names, before the existing label tiers. Names are i18n keys `grp.*`.

**Tech Stack:** Svelte 5, TypeScript, plain CSS; UI driver `scripts/ui-drive.mjs`.

**Spec:** docs/superpowers/specs/2026-12-15-ribbon-groups-design.md

## Global Constraints

- No `:has()` selectors, no forced layout (sizes read only in ResizeObserver callbacks), nothing animating while a document opens.
- Colours only from CSS variables; group names use `--muted`.
- Every i18n key in English and Arabic (`ui/src/i18n.svelte.ts`).
- Buttons keep their order, labels, titles, handlers and classes.
- `edits-bench app` before and after on the same file; a regression in first page or sharp after scroll blocks.
- A group name never equals a button label on its tab, in either language.

## Review Focus

- A narrow window: tool labels fold first, then all labels, then names; widening brings them back. (Task 2 test.) *(Order changed while building; see the spec.)*
- Single-line ribbon (Ctrl+F1): names hidden, ribbon height as before. (Task 2 test.)
- Arabic: names right to left, centred under their group, no clash with labels. (Task 2 test.)
- Conditional buttons (OCR only when installed, right-to-left only in two-page mode) leave no empty group and no stray separator. (Task 1: OCR stays in the File group with Print and Save; RTL stays inside Layout.)
- The command palette still lists every ribbon button once. (Task 2 test.)

---

### Task 1: Groups in markup, styles and fitting

**Files:**
- Modify: `ui/src/App.svelte` (panels at about lines 2811-3135; styles near `.panel` and `.sep`)
- Modify: `ui/src/app.css` (folding rules near `.ctxbar.fit1 .lbl`)
- Modify: `ui/src/ribbonfit.ts`
- Modify: `ui/src/i18n.svelte.ts` (English and Arabic blocks)

**Interfaces:**
- Produces: DOM `div.grp[role=group][aria-label=NAME] > div.cmds + span.gname` inside each `.panel` of the five tabs; i18n keys below; `.ctxbar` classes `fitn` (names hidden), `fit1`, `fit2`.

- [ ] **Step 1: i18n keys**

English / Arabic:

| key | en | ar |
|---|---|---|
| grp.pages | Pages | الصفحات |
| grp.edit | Edit | تحرير |
| grp.markup | Mark up | تمييز |
| grp.file | File | ملف |
| grp.annotate | Annotate | تعليقات |
| grp.draw | Draw | رسم |
| grp.approve | Approve | اعتماد |
| grp.finish | Finish | إنهاء |
| grp.content | Content | محتوى |
| grp.shapes | Shapes | أشكال |
| grp.links | Links | روابط |
| grp.security | Security | حماية |
| grp.redaction | Redaction | تنقيح |
| grp.prepare | Prepare | تجهيز |
| grp.output | Output | إخراج |
| grp.zoom | Zoom | تكبير |
| grp.layout | Layout | تخطيط |
| grp.rotate | Rotate | تدوير |
| grp.history | History | التنقل |

If one equals a button label on its tab (check `rib.*`, `tool.*`, `bar.*` values in both languages), change the name, not the label.

- [ ] **Step 2: Wrap the runs**

Groups per tab, in order (separators between them stay as `<span class="sep">`):
- Home: pages (Organise, Panel) · edit (Select, Snip, Edit text, Edit object, Find) · markup (`.marks` swatches and the four markup buttons) · file (OCR, Print, Save).
- Comment: annotate (TOOLS note to cross) · draw (ink to circle) · approve (the `.menu.sign` span) · finish (Flatten). Split the `{#each TOOLS}` into two `each` blocks over `TOOLS.slice(0, 6)` and `TOOLS.slice(6)` in place of the `id === "cross" || id === "circle"` separator test.
- Insert: content (`ITEM_TOOLS.slice(0, 3)`) · shapes (`ITEM_TOOLS.slice(3)`) · links (Link).
- Document: security (Protect) · redaction (Mark, Apply) · prepare (Properties, Clean, Compress, Compare) · output (Export).
- View: zoom · layout (modes and the conditional RTL) · rotate · history.

Markup of one group:
```svelte
<div class="grp" role="group" aria-label={t("grp.edit")}>
  <div class="cmds">…buttons as they are…</div>
  <span class="gname" aria-hidden="true">{t("grp.edit")}</span>
</div>
```

- [ ] **Step 3: Styles**

In App.svelte: `.grp` a column, items centred; `.cmds` a row with the panel's 2 px gap; `.gname` 11 px, line-height 14 px, `--muted`, no wrapping, `pointer-events: none`. `.sep` height grows to the group's (about 44 px). In app.css: `html.ribbon-single .ctxbar .gname, .ctxbar.fitn .gname { display: none; }`.

- [ ] **Step 4: Fitting tier**

`ribbonfit.ts`: tiers 0-3; `apply(n)` toggles `fitn` at n ≥ 1, `fit1` at n ≥ 2, `fit2` at n ≥ 3; `check` stops at tier 3; `ROW` becomes 64 (one row with names is about 50 px, two rows without are over 64). Update the file's top comment to name the new first step.

- [ ] **Step 5: Build and check**

Run: `npm run lint; npm run check` — expected: no errors.
Run: `npx tauri build --no-bundle` — expected: builds.

- [ ] **Step 6: Commit**

```bash
git add ui/src/App.svelte ui/src/app.css ui/src/ribbonfit.ts ui/src/i18n.svelte.ts
git commit -m "Ribbon: named groups under the commands"
```

### Task 2: UI scenario, regressions and benchmark

**Files:**
- Create: `tests/ui/ribbon-groups.json`
- Modify: `docs/milestones.md` (tick the Paper item with its numbers), `CLAUDE.md` (one clause in the shell note: groups `.grp`/`.gname`, names fold first)

**Interfaces:**
- Consumes: Task 1's DOM and classes.

- [ ] **Step 1: Write the scenario** (run on corpus/files/word/report-calibri.pdf)

Steps, each with `expect`:
1. For each `.panel[data-tab]` of home, comment, insert, document, view: `.grp` count is 4, 4, 3, 4, 4; every `.grp` has a non-empty `.gname`.
2. No `.gname` text equals the trimmed `textContent` or `aria-label` of a button in its panel.
3. Button count per panel equals the count before this change (record it from the parent commit's build once and write the numbers into the scenario).
4. Set `document.querySelector('.ctxbar').style.maxWidth = '900px'`, wait 300: `.ctxbar` has `fitn` and `.gname` is not displayed; at `'560px'`: also `fit1`; remove the max width, wait 300: none of the three classes.
5. Ctrl+F1: `.gname` not displayed and `.ribbon` height equals design.json's single-line value; Ctrl+F1 again.
6. Ctrl+K: the palette lists the same number of ribbon commands as before (record as in 3); Escape.
7. Settings (Ctrl+,), Arabic, OK: rule 2 holds; a group's `.gname` is centred under its `.cmds` (centres within 2 px); shot `ribbon-groups-ar`. Shots `ribbon-groups-en` in step 1.

- [ ] **Step 2: Run it**

Run: `node scripts/ui-drive.mjs corpus/files/word/report-calibri.pdf tests/ui/ribbon-groups.json %TEMP%/rg` — expected: exit 0. Look at both shots.

- [ ] **Step 3: Regressions**

Run `design.json`, `look.json`, `shell.json`, `annotate.json`, `tools.json`, `document.json`, `items.json`, `sign.json`, `redact.json` — expected: all pass; `design.json` reports no control without a hover rule.

- [ ] **Step 4: Benchmark**

`edits-bench app` on latin-text-2000p against the parent commit's exe, three interleaved sets. Expected: first page, cold start and sharp after scroll within noise (a few ms).

- [ ] **Step 5: Tick, note, commit**

Tick the Paper item in docs/milestones.md with the numbers; add the CLAUDE.md clause.
```bash
git add tests/ui/ribbon-groups.json docs/milestones.md CLAUDE.md
git commit -m "Ribbon groups: scenario, numbers; Paper done"
```
