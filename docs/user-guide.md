# edits user guide

edits reads, marks up, organises, fills, writes and protects PDF files. It works in English and Arabic. This guide covers version 1.0 on Windows.

## Install

1. Download `edits_1.0.0_x64-setup.exe` from the [latest release](https://github.com/youssef-mhmd/edits/releases/latest).
2. Run it. It installs for you only and needs no administrator rights.

edits is not signed with a code signing certificate. The first time you run the installer, Windows SmartScreen may say "Windows protected your PC". Click **More info**, check that the publisher reads "Unknown publisher" and the file name is the one you downloaded, then click **Run anyway**. Download edits only from its GitHub releases page.

The installer offers edits as a program for `.pdf` files. To make it the default, open a PDF's **Open with** menu, pick edits and tick **Always use this app**.

edits checks for updates when it starts and asks before installing one.

## The window

- **Title bar:** Save, Undo, Redo, the open documents as tabs, and Settings.
- **Ribbon:** Home, Comment, Insert, View and Document tabs. A Format tab appears while page items or a paragraph are chosen.
- **Status bar:** page number, page layout (continuous, single page, two pages) and zoom.
- **Side panel** (F4): page thumbnails, bookmarks, comments and attachments.

Settings (Ctrl ,) changes the theme (light, dark or as Windows) and the language. In Arabic the whole interface is mirrored.

## Read

- Open a file with Ctrl O, by dragging it onto the window, by double-clicking it in Explorer, or from the recent list on the start page. Each file opens in its own tab, at the place where you left it.
- Search with Ctrl F. F3 and Shift F3 go to the next and previous match. Arabic search ignores diacritics and tatweel, and can treat letter variants as the same.
- Select text with the mouse and copy it with Ctrl C. Arabic text is copied in reading order.
- Print with Ctrl P.
- Password-protected files ask for their password when opened.

## Mark up (Comment tab)

Highlight, underline, strike out or squiggle text; draw freehand, lines, arrows, rectangles and ellipses; add sticky notes, text boxes, stamps and pictures. Click a mark to move it, resize it or change its colour. Delete removes it. Comments are standard PDF annotations, so other readers show them too.

## Organise pages

**Organise pages** shows every page in a grid. Drag pages to reorder them; rotate, delete, duplicate or extract them; insert pages from another PDF, blank pages or pictures. You can also merge files, split a file, crop pages, and add page numbers, headers, footers and watermarks.

## Forms and signatures

Click a form field to fill it. For forms without fields, type anywhere with a text box and add ticks with the Tick mark tool. With **Sign**, draw, type or pick a picture for your signature; it is kept for next time. **Flatten** turns fields and comments into plain page content.

## Recognise scanned text (OCR)

When a page has no text, edits offers to recognise it. Recognition runs in the background, visible pages first, and can be stopped. Afterwards you can search, select and copy the text.

Choose the **Language** before you start:

- **Auto** (the default) reads Arabic, Persian and Urdu, and reads the lines that are in English as English. Words of English inside an Arabic sentence are still read as Arabic. Auto reads every page in Arabic first and then reads the English lines again, so on English pages it is the slowest choice: about 7 seconds a page on a scan at 300 dpi.
- **Arabic** reads Arabic, Persian and Urdu only. On Arabic pages it is a little faster than Auto.
- **English** reads English and other text in Latin letters, with digits and punctuation. For a document that is all in English, choose **English**: it is about twice as fast as Auto (about 4 seconds a page).

The dialog remembers the language you chose last. Choose English once and later reads use it too, until you choose another.

If the English models are not installed, the dialog says so and Arabic still works.

## Create

- **New document** (Ctrl N): empty pages of any size. Add text boxes, pictures, shapes, lines and tables from the Insert tab.
- **PDF from pictures:** pick or drop pictures, order them, and save them as a PDF, with OCR if you like.
- **Write a document:** a simple word processor with a live preview of the pages. Save as PDF makes the PDF; Ctrl S keeps the document as an `.edoc` file you can open again.

## Edit what is in the PDF (Home tab)

- **Edit text:** click a paragraph and type. Arabic is shaped and written right to left. The text stays in the file's own font where it can. If that font cannot draw a letter you typed, only that letter is set in another font: first the same family installed, then a font of the same width, then the nearest font for the script. A small note above the paragraph names each such font and its letters, for example "2 letters set in Calibri: ş ğ".
- **While you type,** the page shows the text as it will be saved. Red marks where the text runs over other content. Escape puts the paragraph back as it was.
- **Choose what to edit:** pointing at text outlines each line of the paragraph it belongs to. If two paragraphs were read as one, Alt+click the line where the second should start. If one paragraph was read as two, Alt+click the first line of the lower one to join it to the one above. Where edits is unsure that two lines belong together, a small scissors mark sits in the gap: click it to split there. Undo takes back a split or a join.
- **Edit objects:** move, resize, replace or delete pictures and drawings.
- **Links** (Insert tab) and **bookmarks** (side panel) can be added, changed and deleted.
- On scanned pages, Edit text corrects a recognised line by writing it again over the scan.

Text does not flow from one page to the next.

## Protect, clean and export (Document tab)

- **Protect:** set a password to open the file, and an owner password with permissions (printing, copying, changing). Files are encrypted with AES-256. To take protection off, open the file with its password and choose **Remove protection**.
- **Mark for redaction**, then **Apply redactions:** the text, pictures and drawings under each mark are removed from the file, not just covered. Comments and form fields touching a mark are removed too. This cannot be undone once saved, so keep a copy of the original.
- **Properties:** change the title, author, subject and keywords, and see how and when the file was made.
- **Remove hidden data:** take out metadata, attached files, scripts and comments.
- **Compress:** Best quality keeps every picture as it is; Balanced and Smallest file make large pictures smaller. edits only keeps the result if the file gets smaller.
- **Export:** save pages as PNG or JPEG pictures at 72 to 600 dpi, or the text as a .txt file.

Protect, apply redactions, remove hidden data and compress save the file straight away.

## Compare two PDFs

Open the newer version, then choose **Compare** on the Document tab and pick the older version. edits reads both and marks what changed on the newer file's pages:

- **Green:** words added.
- **Red:** words removed. A red bar shows where they were.
- **Amber:** words changed.

The **Changes** panel in the sidebar lists every change with its page and its words before and after. Click one, or use the arrows, to go to it. **Swap** opens the older file and shows the same changes on its pages. **Close** ends the comparison. It also ends when you close the tab or change its pages.

Words are compared, not their look: a change of font or colour is not marked. Arabic is compared by whole words, and a tatweel (ـ) does not count as a change. Scanned pages have no words to compare; recognise their text first (OCR). Marks are on the screen only: nothing is written into either file.

## Word documents

edits opens Word documents (`.docx`). Their pages are laid out as Word would set them, and you can read, search, zoom and print them like a PDF. A long document takes a moment to lay out the first time.

- Pages of a Word document are not marked up: comments, drawing and editing tools are for PDFs. To mark one up, save it as PDF (Save As, then choose PDF) and open the PDF.
- Save (Ctrl S) writes the Word document. Save As writes another Word document, or a PDF of its pages.
- Protected Word documents ask for their password.
- An AI agent can change a Word document's text, replace words and fill its form fields (see below). Ctrl Z takes back what it did.

## Let an AI agent use edits

An AI agent, such as Claude Code or Claude Desktop, can use edits for you: open files, read them, comment, fill forms, organise pages, edit text, recognise scans, protect, redact, write documents, and change and fill Word documents. It works in the edits window you see. Its changes go into the same undo history as yours, so Ctrl Z takes back anything it did. Nothing is saved unless you or the agent saves.

To connect Claude Code, run this once:

```
claude mcp add edits -- "C:\Program Files\edits\edits.exe" --mcp
```

For Claude Desktop, add this to its `claude_desktop_config.json` (Settings, Developer, Edit Config) and restart it:

```json
{
  "mcpServers": {
    "edits": { "command": "C:\\Program Files\\edits\\edits.exe", "args": ["--mcp"] }
  }
}
```

If edits is not running, the agent starts it. While an agent is connected, **Agent connected** shows in the title bar. Click it to see what the agent did last, or to disconnect it. To stop agents altogether, turn off **Let AI agents control edits** in Settings. Only programs on your own computer, signed in as you, can connect.

An agent that only needs to read files, for example to summarise a folder of PDFs, can open them **silently**: no tab opens and your window stays as it is. It can read text, see pages and search them, but not change them. Silent files close when the agent disconnects.

Lists the agent reads, such as a page's paragraphs or a form's fields, are short: they leave out details an agent rarely needs, and fields that are empty or off. The agent can ask for everything with `full`. Agents made for edits 1.1 that read those details need `full`. An agent can read the text of many pages in one go; a very long document comes in parts. When it opens a file, it is told the size of the pages.

When an agent adds a text box, a table or a note, or rewrites a paragraph, edits tells it what was drawn: the box the text took, how many lines it has, whether a line was broken because it was too long, and how far it ran past the box it was given. A rewritten paragraph also says what other text it now runs over. The agent can ask for a box to grow to fit its text, or for the text to get smaller (down to 6 points) to fit the box.

An agent can move or resize one item, or move a paragraph, without sending everything again. A moved paragraph keeps its lines and its font. It can also delete a paragraph or an item. Each move or delete is one step to undo. It can centre a text box, an item, a note or a paragraph across the page or between the margins. Documents made in edits have their own margins; for other files the margins are one inch (72 points) on each side.

An agent can make many changes in one go, for example fill in twenty text boxes or rewrite several paragraphs. They are one step to undo. If one of them fails, none is made. It can find a paragraph or an item by its text, so it does not have to read the page again after saving. When it highlights several places at once, it can make one highlight for each, so you can remove them one by one.

An agent can save a copy of a file under another name while the tab stays on the file you opened. It can also open a PNG or JPEG picture: edits makes a PDF of it next to the picture, with the same name, and opens that.

While you are typing in a paragraph or text box, the agent's text edits are turned away, and it tries again once you finish. Replacing a file, such as saving over one that exists, needs the agent to ask for it.

## Save and undo

Ctrl S saves; Ctrl Shift S saves under a new name. Ctrl Z undoes and Ctrl Y redoes every change since the file was opened. If edits closes unexpectedly, it offers your unsaved changes the next time you open the file.

## Keyboard

| Keys | Action |
| --- | --- |
| Ctrl O / Ctrl N / Ctrl W | Open, new document, close tab |
| Ctrl Tab, Ctrl Page Down / Up | Next or previous tab |
| Ctrl S / Ctrl Shift S | Save, save as |
| Ctrl Z / Ctrl Y | Undo, redo |
| Ctrl F, F3, Shift F3 | Search, next and previous match |
| Ctrl P | Print |
| Ctrl G | Go to a page |
| Home / End | First and last page |
| Page Up / Page Down, Space | Scroll a screen, or turn the page |
| Alt Left / Alt Right | Back and forward after following a link |
| Ctrl + / Ctrl - | Zoom in and out |
| Ctrl 0 / Ctrl 1 / Ctrl 2 | Fit width, actual size, fit page |
| Ctrl Shift + / Ctrl Shift - | Turn the pages right or left |
| Ctrl A | Select the page's text |
| Esc | Back to the select tool, or clear the selection |
| Delete | Delete the chosen comment or item |
| F4 | Show or hide the side panel |
| Ctrl , | Settings |

Tab moves through the title bar, ribbon and status bar. In the ribbon's tab row, the arrow keys, Home and End change tabs. In a dialog, Tab stays inside it, Enter confirms and Esc cancels.

## Help and feedback

Report problems on [GitHub issues](https://github.com/youssef-mhmd/edits/issues). If a file makes edits misbehave, attach it if you can share it.
