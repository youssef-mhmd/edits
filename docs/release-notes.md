# Release notes

## 1.1.0 (2026-12-07)

A big update in three parts: Quill (editing text rebuilt), Courier (AI agents use edits) and Lantern (English OCR).

### Quill: edit text that keeps the file's look

- Edit text picks exactly the paragraph you point at. It outlines the paragraph's lines, keeps table cells, headings, captions, form labels and list items apart, and never runs a paragraph across columns. Alt+click splits a paragraph at a line, or joins it to the one above.
- You see the real result while you type: the paragraph is drawn the way it will be saved, with the caret and selection over it, and a red tint where the text runs into other content. Escape puts the paragraph back as it was. The whole edit is one undo step.
- New text stays in the file's own font. When the font in the file lacks a letter you type, only that letter comes from another font: first the same family if it is installed, then a font with the same widths, then the nearest font for the script. The editor tells you which fonts stood in.
- Formatting inside a paragraph: bold, italic, font, size, colour, superscript and subscript on a selection. Each word keeps its own look when you rewrite a sentence, and colours keep the file's colour space.
- Arabic in the file's own font: edits learns the letter shapes a document's Arabic font already draws on the page and writes your new Arabic words with them, joined and shaped right, from right to left. The caret moves right to left through those lines. A word whose shapes the page does not show is written in the closest installed Arabic font, still fully shaped.
- An AI agent cannot throw away a paragraph you are typing: its changes wait until you leave the paragraph. If a paragraph is ever closed from outside, your typed text is put on the clipboard and a notice says so until you close it.
- Faster: opening a paragraph to edit takes about a third of the time it did, and typing stays well under 50 ms per key on the test documents.
- Still to come: more scripts (Hebrew, Greek, Cyrillic, then Devanagari and Bengali). Known limits: on many Arabic files only part of the new words can use the file's own font (the rest use an installed one); a letter followed by a diacritic in an installed font can read back wrongly when the text is copied out of the saved file; a justified paragraph whose last line is short may be read as right-aligned.

### Courier: let an AI agent use edits

- AI agents such as Claude Code and Claude Desktop can use edits for you, through MCP: open and read files, search, comment, fill forms and sign, organise pages, edit text, pictures, links and bookmarks, recognise scans, protect, redact, clean, compress, export and write documents. 69 tools in all.
- It all happens in the window you see. The agent's changes go into the same undo history as yours, so Ctrl Z takes back anything it did. Nothing is saved unless you or the agent saves.
- A marker in the title bar shows when an agent is connected, with its recent calls and a Disconnect button. Settings can turn agents off.
- Agents can read files quietly, without opening tabs in your window.
- Only your own Windows user can connect. Paths are relative to the agent's folder, and existing files are replaced only when the agent asks to.
- To connect Claude Code, run once: `claude mcp add edits -- "C:\Program Files\edits\edits.exe" --mcp`. The user guide shows the Claude Desktop setup.

### Lantern: recognise English text

- OCR now reads English as well as Arabic. Choose Arabic, English or Auto (the default) in the OCR dialog. Auto reads Arabic, English and mixed pages, and puts English pages in left-to-right order.
- English OCR also works for snipping text, correcting scanned lines with Edit text, PDFs made from pictures, and agents.
- Choosing English is about twice as fast as Auto on all-English documents, and the dialog remembers the language you chose. Arabic results are the same as before.

### Fixes

- Search no longer finds words removed by redaction or another whole-file change.
- A password or file name with a NUL character no longer stops page drawing.
- Closing a document an agent only read no longer removes the crash-recovery copy of your own unsaved changes.

## 1.0.0 (2026-11-29)

Protect, clean and export, and the first full release. Every feature planned for 1.0 is in.

- Protect (Document tab): a password to open the file and an owner password with permissions for printing, copying and changing, with AES-256 encryption. Open a protected file with its password to remove the protection.
- Redaction: mark text, pictures or areas, then apply. What is under the marks is taken out of the file, not just covered: the text, the drawings and the picture pixels. Comments and form fields touching a mark go too.
- Properties: change the title, author, subject and keywords (undo works), and see how, when and with what the file was made. Arabic titles are kept correctly for other readers.
- Remove hidden data: metadata, attached files, scripts and actions, and comments, each counted and chosen separately.
- Compress: best quality, balanced or smallest file. Large pictures are made smaller and the file is packed more tightly; across our test files sizes roughly halved. A file that would not get smaller is left as it was, and damaged pictures are never written again.
- Export: pages as PNG or JPEG at 72 to 600 dpi, or the text as a .txt file, for all pages, the current page or a range.
- Keyboard: Tab stays inside open dialogs and returns to where it was when they close; the arrow keys move between ribbon tabs. Dialogs are announced as dialogs to screen readers.
- A new look: one set of icons across the whole interface, even spacing and corners, short animations that follow Windows' "Animation effects" setting, clear focus rings for the keyboard, and the same page shadow and background in light and dark themes.
- Ctrl K opens a command palette: type the name of any command or setting, such as rotate, highlight or dark theme.
- Selecting text shows a small bar to highlight it, comment on it, copy it or edit it.
- The ribbon stays on one row as the window narrows, and Ctrl F1 (or a double-click on a ribbon tab) makes it a single short row of icons.
- Confirmations appear as short messages that go away by themselves. Empty panels say what to do to fill them. The pointer shows the tool in use. A few tips for the main tools are shown on the first start.
- A user guide and a website: https://youssef-mhmd.github.io/edits.
- edits is not code signed. Windows SmartScreen may warn on first install; the guide explains what to do.

## 0.9.0 (2026-11-29)

Write documents.

- "Write a document" on the start page opens an editor beside a live preview of the printed pages. The preview follows what you type, and a click on a page takes you to that place in the text.
- Text: headings, bold, italic, underline, strikethrough, superscript and subscript, font, size, colour, alignment, bulleted and numbered lists. Arabic and English can be mixed freely; each paragraph's direction follows its first letter, or can be set by hand.
- Tables with a header row, merged cells and adjustable columns. Pictures from a file, pasted or dropped, with a width, an alignment and a caption.
- Page setup: size, landscape, margins, the text and Arabic fonts, line spacing, page breaks, a header and footer with page numbers, numbered headings, and no header on a title page.
- Save as PDF makes a PDF with its fonts embedded and bookmarks from the headings. Ctrl S saves the document itself as an `.edoc` file, which opens again in edits to carry on writing.

## 0.8.0 (2026-11-29)

Edit Arabic text.

- Edit text now works on Arabic paragraphs, and on paragraphs that mix Arabic with English and numbers. You write right to left, and the cursor moves through mixed text as it is shown.
- Letters are joined and shaped properly. Only the lines you change are drawn again; the rest of the page stays exactly as it was.
- When the file's Arabic font is not on your computer, edits picks the closest one you have, by style (Naskh, Kufi and sans, Ruqaa, Nastaliq) and by how wide it sets the text, and tells you which.
- Correct scanned pages: with Edit text, click a line of a scanned page (edits recognises the page first if needed), fix the words, and the line is covered and written again in the scan's ink colour, on its baseline, at the size of its letters. Search then finds the corrected text.
- Arabic text from PDFs made by Word and by Chrome reads back in the right order: presentation forms, lam-alef, diacritics on the right letter, brackets the right way round, and letters drawn in pieces (Noto Naskh in Chrome) are read as letters.

## 0.7.0 (2026-11-28)

Edit what is already in a PDF.

- Edit text (Home tab): click a paragraph and change its words in place. It keeps its size, spacing, indent and alignment, and lines you do not change stay exactly as they were.
- edits writes your text in the file's own font when that font has the letters you typed; otherwise in the same font from your computer, or the nearest one, and it tells you which.
- While a paragraph is open, the Format tab changes its font, size, bold, italic, colour and alignment.
- Edit objects (Home tab): move, resize, replace or delete pictures and drawings on a page.
- Links (Insert tab): draw a link to a page or a web address, move or resize it, change where it goes, or delete it.
- Bookmarks: add, rename, reorder, nest and delete bookmarks in the side panel.
- Not yet: Arabic and other right-to-left text (coming in 0.8), text inside embedded objects, turned text, and recognised text from scans.

## 0.6.0 (2026-11-28)

Make documents from scratch, and a new look.

- New document (Ctrl N): choose the page size (A4, A5, A3, Letter, Legal or your own), portrait or landscape, margins and the number of pages.
- Add text boxes, pictures, rectangles, ellipses, lines, arrows and tables to any page, as real page content. They stay editable when you open the file again in edits.
- Text boxes: any font on your computer that may be embedded, or IBM Plex Sans Arabic; size, bold, italic, colour, alignment and direction. Arabic and English mix in one box.
- Tables: rows grow to fit their text, a heading row, right-to-left tables.
- Guides and snapping to the page edges, the middle, the margins and other items (hold Alt to turn it off); group (Ctrl G), bring forward and send back, line up, and nudge with the arrow keys.
- A new look: a ribbon with Home, Insert, Comment and View tabs (and Format when page items are chosen), a status bar with the page number, page layout and a zoom slider, a start page with large buttons and your recent files, and a new settings window.
- A new icon for edits, and PDF files that edits opens get their own icon.

## 0.5.0 (2026-11-28)

Text recognition for scanned pages.

- Recognise text: scanned pages in Arabic, Persian or Urdu become searchable, and their text can be selected and copied. The text is added to the pages, invisible, over the picture, and is saved with the file.
- It works in the background: the pages you are looking at are read first, you can keep reading, and Stop ends it at any time. Undo takes the text away until you save.
- Choose the pages, keep or drop diacritics, and choose how digits come out. Pages that already have text are left alone.
- When a page has no text, edits offers to recognise it.
- Copy text from an area: draw a box over part of a page and its text is copied.
- Make a PDF from pictures (JPEG and PNG): in order, on A4, Letter, A5 or pages the shape of each picture, with text recognised if you like.
- Copying voweled Arabic text keeps each diacritic on its own letter.

## 0.4.0 (2026-11-27)

Forms and signing.

- Fill in forms: text boxes, tick boxes, choice buttons, drop-down lists and lists, in Arabic or English. Tab moves to the next field.
- Forms without fields: type anywhere, and add ✓ and ✗ marks.
- Sign: draw your signature, type it, or use a picture (white paper is made transparent). Signatures are kept on this computer for next time.
- Flatten: make annotations and filled-in fields a fixed part of the page.
- A cleaner window: tabs sit in the title bar beside the window buttons, and the toolbars are flat.
- Protected PDFs (with a password, or only restricted, as many government forms are) can now be filled, annotated and organised; they stay protected when saved.

## 0.3.0 (2026-11-27)

Organise pages.

- A page grid ("Pages"): choose pages with click, Ctrl-click or Shift-click, and drag them to a new place.
- Turn, copy and delete pages. Copies keep their annotations and links.
- Insert blank pages, pictures, or pages from another PDF (or drop files on the grid).
- Crop pages by margins.
- Add page numbers, headers, footers and a watermark, in Arabic or English, with Arabic-Indic digits if you like.
- Extract pages to a new file; split a document every N pages, by page ranges or at its bookmarks; combine several PDFs into one.
- Everything can be undone. When pages are deleted, saving writes the file anew so their content is really gone.

## 0.2.0 (2026-11-27)

Annotate and mark up.

- Highlight, underline, strike through or squiggly-underline selected text, in five colours.
- Draw with a pen; add lines, arrows, rectangles and ellipses (colour, width, fill).
- Sticky notes, and text boxes in Arabic or English (letters joined and ordered correctly; double-click to edit).
- Stamps (معتمد, مسودة, سري, APPROVED, DRAFT, CONFIDENTIAL, RECEIVED) and pictures (JPEG, PNG).
- Select any annotation, including ones made in other apps: move, resize, recolour, add a note, delete. The Comments tab in the side panel lists them all.
- Undo and redo (Ctrl Z, Ctrl Y), as far back as you like, also after saving.
- Save (Ctrl S) adds your changes to the end of the file, leaving the original content as it was; Save As (Ctrl Shift S). edits asks before closing with unsaved changes, and after a crash offers to restore them.
- Not yet: annotating password-protected files.

## 0.1.0 (2026-11-27)

The first release: a fast PDF reader for Windows, in English and Arabic.

**Reading**
- Opens PDFs by double-click (edits appears in "Open with" and Default apps; it never takes over your default), drag and drop, Ctrl O or the command line. Several files open as tabs.
- Continuous, single-page and two-page views, with right-to-left spreads for Arabic books. Fit width, fit page, zoom, rotate.
- Thumbnails and bookmarks panel (F4), links, Back and Forward (Alt ← / Alt →), go to page (Ctrl G).
- Remembers recent files and where you were in each.
- Password-protected files. Damaged pages show a message instead of stopping the document.

**Text**
- Select and copy text, in the right order for Arabic and mixed text.
- Find (Ctrl F) with Arabic options: ignore diacritics and tatweel, treat letter variants as equal.

**Print**
- Ctrl P: all pages, the current page or a range, at standard (150 dpi) or high (300 dpi) quality, then the Windows print dialog.

**Look and language**
- Light and dark theme, or the same as Windows. English or Arabic interface; Arabic mirrors the layout.
- Settings: Ctrl ,

**Speed**
- Pages that are slow to draw (very detailed drawings and maps) are drawn by up to three helper processes in parallel, and a page that crashes or hangs while drawing no longer affects the rest of the app.

**Updates**
- edits checks for a new version a few seconds after it starts (can be turned off in Settings) and installs it when you choose.

**Known limits**
- Memory: with a document open and after scrolling and zooming, edits and its WebView2 processes use 240–570 MB more than with no document open (target: 200 MB). Most of it is the WebView's GPU process; the most is for large image-heavy books.
- Pages with tens of thousands of vector paths still take more than 100 ms to become sharp after a zoom.
- The installer is not code-signed yet, so Windows SmartScreen shows a warning the first time.
