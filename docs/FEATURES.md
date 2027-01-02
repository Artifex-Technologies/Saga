# What Saga does, in full

The short version is the [README](../README.md). Saga is "Notes" in Yggdrasil's menus and launcher, and that is what this page calls it.

## The tabs and the text

- **Tabs.** Ctrl+N or Ctrl+T opens one, Ctrl+W closes one, Ctrl+Tab and Ctrl+Shift+Tab (or Ctrl+PageDown and Ctrl+PageUp) move
  between them. An untitled tab is named after its first line; a dot beside a tab's name means its text is not in a file yet.
- **Tabs side by side.** Drag a tab by its title to the right edge of the window (the right half lights up), right-click it >
  Open to the side, or press Ctrl+\ (backslash): the window splits into two tab groups, each with its own tab bar and its own tab in
  front, and a divider between them to drag (or, once Tab reaches it, to move with ← and →). A click anywhere in a group brings
  it in front (an accent line under its tabs): the keys, Find, Ctrl+T, Ctrl+W and Ctrl+Tab act on that group. A tab dragged onto
  the other group, or right-click > Move to the other side, moves there. Closing the last tab of a side joins the two again.
  Which tabs are on which side, the tab each side shows and the divider come back with the tabs; an index from before the split
  opens as one group, as it was.
- **Closing a tab on purpose.** A tab whose text is nowhere else (untitled, with text in it) shows "Tab closed" with Undo for five
  seconds, then it is gone, also from the disk. Ctrl+Shift+T brings it back in that time. An empty tab, or a file's tab with
  nothing unsaved, closes at once.
- **One window.** Starting Notes again, or opening a text file with it, opens the file as a new tab in the window that is open (or
  brings that window up). Only that window's tabs are kept, as in Notepad.
- **Files.** Ctrl+S saves a file's tab to its file; for an untitled tab it asks where, with the first line as the name. Ctrl+Shift+S
  is Save as, Ctrl+O opens files (several at once). Both use the desktop's open and save dialog (Minos in Yggdrasil), asked
  through the FileChooser portal as the Event Viewer asks it; a file dropped on the window opens too. A file keeps its Windows line ends (CR LF) and its byte
  order mark if it had them. Saving writes a copy beside the file and puts it in place, so a crash never leaves half a file (in a
  folder I may not write to, only the file itself is written). A file marked read-only is never saved over: the tab keeps the text,
  and Save as writes it to another file.
- **Edits not saved to a file are kept too.** If the file was changed by another program in the meantime, a bar says so and asks:
  Keep mine, or Reload. If the file is gone, the bar says that and the text stays as unsaved. Neither side is ever dropped
  without asking. Notes looks at its files when its window comes to the front, at F5, and before it writes one: a file changed
  while I was typing is not written over, by Ctrl+S or by itself, until the bar is answered (or Ctrl+S is pressed again).
  A note closed just then stays open with that bar, and goes when it is closed again.
- **The Edit menu** has Undo, Cut, Copy, Paste and Select all with their keys, for the text of the tab in front (in both views too),
  and Find and Replace. On a formatted page it has only what works there: Select all, Copy once something is selected, Undo once
  there is ink to undo, and, while the Draw switch is on, Paste picture in place of Copy and Select all.
- **Paste is plain text, always** (below), so Notes doubles as a way to clean text between apps.
- **Find and replace.** A box at the top right of the text, as VS Code has it. Ctrl+F opens it at the Find field; beside the
  field "1 of 3" (or "No results"), the arrows for the previous and next match (Shift+Enter and Enter in the field, Shift+F3
  and F3 anywhere; after the last comes the first again) and × to close it (Esc). The chevron on its left (› closed, ⌄ open)
  shows the Replace row, and Ctrl+H opens the box with it: the Replace field, **Replace** (Enter in that field) and **Replace
  all** (Ctrl+Alt+Enter). Letters match in either case; there is no Match case switch. Every match is marked in the text, the
  current one in the accent colour. Every button has a name for screen readers and a tooltip with its key, and Tab reaches
  each of them.

![Three tabs, one of them a file, with Find and Replace open](screenshots/notes-find.png)

- **Markdown.** Below.
- **Drawing on pages.** Below.
- **The sidebar.** Below.
- **View.** Word wrap (Alt+Z), a monospace font, the text size (Ctrl+plus, Ctrl+minus, Ctrl+0, or Ctrl+wheel). The bar at the
  bottom shows the line and column, the characters (and how many are selected), the zoom, wrap, the line ends and the encoding.

![Undo after closing a tab with unsaved text](screenshots/notes-undo.png)

All the keys: [KEYS.md](KEYS.md).

## Markdown

A Markdown file (`.md`, `.markdown` and the like, or a `README` without an ending) opens **formatted**: headings, bold and
italic in the system font (with its real bold and italic faces), lists and task lists, tables, quotes and GitHub's alerts
(`> [!NOTE]`), code blocks with a Copy button, footnotes, and pictures from the file's own folder. Every other file (`.txt`,
logs) opens as plain text. **Ctrl+E**, or the Formatted / Source switch at the right of the menu bar, shows a tab's **source**
(the text, to edit as any tab) and back; the choice is kept per tab with the rest of the tabs.

**Selecting on the page.** Text on a formatted page is selected by dragging over it with the mouse, through headings,
paragraphs, lists, tables and code blocks; a double click takes a word, a triple click a paragraph (in a code block a line), and
Ctrl+A the whole page. Dragged past the top or the bottom, the page scrolls along, and the selection stays when the page is
scrolled or zoomed. Ctrl+C copies it as plain text in reading order: an empty line between blocks, list items on lines of their
own with their dash, number or checkbox, table cells with a tab between them, code as it is. A click elsewhere on the page or in
the text, or Esc, lets it go. A link still opens by a click; a drag from it selects. While the Draw switch is on nothing is
selected, and a finger scrolls.

**Both views** (the button next to the switch, View > Both views, or **Ctrl+Shift+E**) shows the source on the left and the
formatted page on the right, in one tab. The page follows the text as I type. The two scroll together: whichever side I scroll
(the wheel, the scroll bar, or the cursor moving as I type) leads, and the other keeps the same block at its top (a heading, a
paragraph, a list, a code block), at the same share of that block's height. Ctrl+E from both views shows the page alone; the
Source button or Ctrl+Shift+E again shows the source alone. Find works in the source there (its matches are marked on the page
too). The mode is kept per tab.

![A Markdown file formatted](screenshots/notes-markdown.png)

![The same file as its source, after Ctrl+E](screenshots/notes-markdown-source.png)

![Both views: a note's source on the left, its formatted page on the right](screenshots/notes-both.png)

- Links to web pages open in the browser; links to other Markdown and text files open in a tab of their own (or bring their tab
  to the front), and Alt+Left, or Back, returns to the tab the link was in; `#anchors` scroll to their heading; links to
  anything else open in its own program.
- Nothing is fetched from the web: a picture on the web shows as a link. HTML in a file is never run (its text, headings and
  `<img>` pictures show; scripts and styles are skipped).
- Code blocks are coloured for shell, Rust, Python, C and its kin, JavaScript and TypeScript, Lua, Go, TOML, INI, YAML and
  JSON (keywords, strings, numbers, comments; a scanner of its own, no grammar files); other languages show plain.
- The page is made again from the text only when the text changes; Ctrl+plus and Ctrl+minus size it with the rest.
- Find works on the page too: it marks and counts the matches the page shows (a link's address or the Markdown marks are not
  on the page, so they are not counted). Replace works in the source: on a formatted page Replace and Replace all switch the
  tab to its source first (Replace all then replaces there at once; Replace shows the match, and the next Replace replaces it).
- When another program changes the file, the tab follows it when Notes comes back to the front, or at F5 (with edits of
  its own here, it asks first: Keep mine or Reload).

    saga [FILE | FILE#HEADING]...

`saga "Coast in May.md#Getting there"` opens the file's page at that heading, as a link to it does (`#getting-there` works as well).
A file whose own name has a # in it opens as ever.

## Drawing on pages

![A note with a vegetable bed drawn on it: a highlighted date, rows of plants and labels with arrows](screenshots/notes-draw.png)

A Markdown or `.txt` tab shown formatted (or as both views) has a **Draw** switch under the menus (View > Draw, or
**Ctrl+Shift+D**). On, the pen draws on the page; off, it points, selects text and follows links as the mouse does. The switch is
kept with the sidebar's list. A `.txt` file's formatted view (Ctrl+E) is its text as plain paragraphs on a page, nothing in it read as
Markdown; a `.txt` that has a drawing opens on its page.

- **A note becomes a page.** Any Markdown or `.txt` file, in `~/Documents/Notes` or anywhere else, turns into a page at its
  first drawing: from then on its text is laid out at a fixed page width, in the font and text size it had then (kept with the
  page, so a font chosen later in Settings does not move its words under the ink), and Ctrl+plus, Ctrl+minus and a narrower
  window scale the whole page instead of wrapping its text anew. While the Draw switch is on, a note not yet a page is shown that
  way already, so the first stroke lands where it was drawn.
- **The text file is never changed by drawing.** What is drawn goes into a file beside the note with its name and the ending
  `.mtzy` (`Trip plan.md` and `Trip plan.mtzy`), made at the first drawing with no question and removed when the last thing on
  the page is. It is a zip with the page, the ink, the labels, the pictures placed on the page and a preview; the format is open
  and written up in [MTZY.md](MTZY.md). Two notes of one name in one folder (`x.md`, `x.txt`): the first drawn
  on takes `x.mtzy`, the other `x.txt.mtzy`. Opening a `.mtzy` (from Minos, say) opens its note.
- **Ink stays with its text.** Each stroke, label and picture belongs to the top-level block it was put on (a heading, a
  paragraph, a list, a code block; in a `.txt`, a paragraph): a paragraph added or changed above it carries it down, an edited
  paragraph keeps its ink, and ink whose block is deleted stays where it was on the page. The container keeps a fingerprint of
  each block, so this holds when the text was changed in another program too: the ink finds its paragraph when the note is
  read again.
- **Typing stays in the text**: the source, or the left side of both views (where the page on the right follows as I type). The
  page takes ink and pictures only.
- **The pen's pressure, tilt and other end.** Pressed harder, the Pen draws a thicker line. The Pencil gets darker and a little
  broader, and leaned over far it draws broad and soft, with the side of its lead. The Marker answers a little. The Highlighter,
  the shapes, a line along the ruler and a stroke straightened by holding still are as wide all along as they always were, and so
  is everything drawn with the mouse or a finger. The pen's other end is the Eraser, whichever tool is chosen, and rubs out the
  way the Eraser is set to; turned round again, the pen has its tool back. Over the page a dot shows where the pen is and how
  broad its line is, and a ring shows what the eraser takes. The menus, the buttons, the ruler, labels and scroll bars work with
  the pen as they do with the mouse, and a button on its side is the right click.
- **Tools**: Pen, Pencil (thinner and lighter), Marker (broad), Highlighter (broad and see-through, under the text); the
  Eraser, taking whole strokes or only the part of a stroke it passes over; the Lasso, drawn round ink to select it, then dragged
  to move it or by its corners to resize it (Delete removes it, Esc lets it go); Line, Arrow, Rectangle and Ellipse, dragged
  from corner to corner; **holding the pen still at the end of a stroke straightens it** (a line, or a rectangle or ellipse
  when the stroke closes on itself), as on an iPad; Fill, a tap inside a closed shape filling it with the colour; Text, a tap to
  put a label on the page (a tap on a label changes it, emptied it goes). Three widths per tool, a palette (the page's own text
  colour first, which is light on a dark page and dark on a light one, then six colours) and a picker for any other colour.
  **Ruler**: a ruler on the page to move by its middle and turn by its knob (it settles at level and every 45°); a stroke begun
  just outside its edge runs along that edge. **Undo** and **Redo** (Ctrl+Z, Ctrl+Shift+Z or Ctrl+Y on the page) step through
  the ink; in both views they are the text's while the text has the keyboard. **Paper**: blank, grid or dots, per page.
- **Pictures** (Picture…, whose file chooser opens with pictures shown, a picture file dropped on the page, or a picture pasted,
  while drawing) are copied into the note's
  `.mtzy` and put on the page in line, under the block they were put on. Right-click one for its place: in line, wrapped with
  the text on its right or its left, behind the text, or in front of it; or to delete it. With the Lasso tool it is dragged to
  another place and resized by its corners. Pictures linked in the Markdown text itself stay in its `Name.assets` folder, as
  before.
- **A finger or the pen.** View > **Draw with finger** is off by default: a finger on the page scrolls and never draws, so only
  the pen (or the mouse) leaves ink. On, a finger draws too. Either way, touches are ignored while the pen is near the page, so a
  hand resting on the screen moves nothing (palm rejection). If the hand came down first and has begun a line, that line
  is taken back when the pen comes near.
- **How the pen is read.** While a page with Draw on is in front, Notes asks the desktop for the pen itself (Wayland's tablet
  protocol, version 2, which Yggdrasil, GNOME, KDE and the wlroots desktops have). The rest of the time the pen is the desktop's
  own pointer, and it is over the title strip and the window's edges too, so a window can be moved and resized with it. Without
  that protocol, and on X11, the pen draws as the mouse does, and touches are ignored while its tip is down.
- **Saved as drawn.** The `.mtzy` is written with the tabs' own beat (about half a second after the pen stops; no Ctrl+S), when
  a tab closes and when Notes ends, at a log-out too, with a stroke still under the pen as far as it came. A thread of its own
  writes it, so drawing never waits for the disk, each time whole and safely: a temporary file in the same folder, flushed to the disk,
  renamed over the old one, and the folder flushed, so a crash leaves the old drawing or the new one. It keeps its permissions;
  a new one takes its note's. Saving a note as another file (Save as) writes its drawing beside that file too.
- **A drawing that cannot be written** (a full disk, a read-only file, a folder that is gone) is said in the status bar, counts as
  unsaved and is tried again by itself until it is written.
- **A drawing that cannot be read is never lost.** A `.mtzy` that is damaged, from a newer Notes, too large, or with a name in
  it that points outside it, does not keep its note from opening: the text opens as it is, the bar under the menus says the
  drawing could not be read and why, and that note cannot be drawn on, so the file is never written over. Moving the note in
  Notes takes such a file along as it is.
- **Moving and renaming** a note in Notes (the sidebar's Move, Copy and Rename, and the naming of a new note from its first
  line) take its `.mtzy` along and rename it with the note. Where another drawing has the new name already (`Beach.mtzy`, when I
  rename a note to `Beach.md`), the note's becomes `Beach.md.mtzy` and the other one is left alone. A note is never renamed or moved
  without its drawing: if the drawing can't go, the note stays, too, and the status bar says why.

**Light.** Nothing is drawn while nothing changes; the only wait is while the pen is held still at the end of a stroke (to
straighten it). Each finished stroke is turned into triangles once, kept by the stroke, the scale and the text colour, and
copied where its block is on each frame; only strokes in view are copied, so a long page redraws cheaply. The ink is drawn in
the page's own scroll area, over the text, with the paper, the pictures behind the text and the highlighter under it. The pen is
read by a thread of its own that sleeps until the pen moves, and the `.mtzy` is written by another that sleeps until something was
drawn. A broken or hostile `.mtzy` cannot hold the window up either: how far what it says is drawn is in
[MTZY.md](MTZY.md#limits).

A line that the pen drew with the Pencil is no darker where it crosses itself, however dense the shading is. Such a page keeps its
ink as pictures of what is in view, drawn once and then only shown, and so does a page with very much ink of any kind. They are
worked on for 16 milliseconds a frame, and the page can be used meanwhile: a page full of shading takes one to three seconds after
it is opened or zoomed. Where it is not done yet its crossings look darker; of a page with millions of points, places are blank
until then. The pictures cost memory: about 40 MB for a window that fills a 1920x1080 screen with ink everywhere, half of it in
the graphics card. A page without either costs none of it.

## The sidebar

A pane at the left, as iPad's Notes has it, shown or hidden with the button at the left of the menu bar, View > Sidebar or
**Ctrl+Shift+L**. Started as the app (the launcher, the dock) Notes opens with the sidebar as I left it (open the first time);
started with a file (a double-click in Minos, `saga FILE`) it opens as the plain editor with the sidebar closed.

- **Search** at the top: the listed notes (Pinned, Recent and every note in the Notes folder) by file name or text.
- **New note**: a real Markdown file at once, in the folder chosen below (else `~/Documents/Notes`, made then if it is not
  there). It opens in its source, is written to its file as I type (no Ctrl+S), and is named once from its first line when that
  line is done (or I leave the tab): `Shopping list.md`, numbered if the name is taken. After that it is never renamed by
  itself; right-click > Rename does it. A new note closed without a word in it goes again.
- **Pinned**: notes pinned from their right-click menu, on top.
- **Recent**: every file opened in Notes, wherever it lives, newest first, each with its name, when it was opened and its first
  line. A file that no longer exists drops off. Right-click > Remove from Recent, and Clear all history (it asks first), change
  only the list: no file is touched.
- **Folders**: the real folders of `~/Documents/Notes` (the same ones Minos shows); a click lists a folder's notes under it, New
  folder makes a real folder in it.
- **Tags**: every tag the notes in `~/Documents/Notes` and in Recent have (not a search of the whole home folder), each with
  its colour's dot and how many notes have it; a click lists those notes under it. Right-click a note > Tags: a checkmark for
  each known tag (the seven colours and my own), ticked or unticked without the menu closing, and a box to type a new one
  (Enter adds it). A note's coloured tags show as dots at the right of its name. The tags are the file's own, in its
  `user.xdg.tags` attribute (`getfattr -n user.xdg.tags FILE` shows them), or on a disk without such attributes in the
  shared fallback store, with the colours and names Minos uses too ([packages/tags](https://github.com/Artifex-Technologies/Yggdrasil/blob/main/packages/tags/README.md)).
- **Moving a note**: drag it onto a folder, or right-click > Move to. Inside the Notes folder it simply moves. A file from
  anywhere else asks first, saying where it lives: Move, Copy instead (the original stays as it was) or Cancel. A note's
  `Name.assets` folder (its pictures) and its drawing (`Name.mtzy`) move or are copied with it; a file from outside also brings
  the local pictures it links to into that folder, and the links in the moved or copied note are rewritten to them (on Copy the
  original is untouched).
  If the `Name.assets` folder can't follow a rename (another folder has its new name, or the disk is full), the note has its new name
  all the same, the pictures it shows are still found, and the status bar says where the folder stayed and why. Once nothing is in
  the way, renaming the note back and then again takes the folder along. To another disk a note goes whole or not at all: if its
  drawing or its folder can't be copied, everything stays where it was, and the status bar says why. A picture from elsewhere that
  can't be copied keeps its link and is named.
  A note doesn't get the name of one that is still open in another tab though its file is gone: their drawings would be written over
  each other. Rename says so, and a move or a first line takes the next number.
  The note's tab, Recent and Pinned follow a move, and its tags (and those of its pictures) follow a move, a rename and a
  copy.

Notes in `~/Documents/Notes` are written to their files as I type, half a second after the last change (with the tabs' own
beat), unless another program changed or removed the file meanwhile (the tab's bar asks then). Files anywhere else are saved
with Ctrl+S as before. The list, the pins and whether the sidebar is open are kept in `library.json` beside the tabs (below);
the lists are read from the disk only when something changed them, never every frame.

## Where the tabs are kept

`~/.local/state/yggdrasil/notes` (`$XDG_STATE_HOME/yggdrasil/notes` when that is set), never in `/tmp`: one file per tab
(`tab-N.txt`, its text) and `index.json` (the tabs' order, the active tab, each tab's cursor and selection, scroll, title, its
file's path, whether it has edits not saved to that file and the file's size and time when it was read, the text size, wrap and
font). The folder is mode 0700 and every file in it 0600.

A thread of its own writes them half a second after the last change (at least every two seconds while typing goes on), so
typing never waits for the disk. Every file is written the same way: to a temporary file in the same folder, flushed to the
disk, renamed over the old one, and then the folder flushed. A crash at any moment leaves the old file or the new one, never half
of one; at most the last half second of typing is lost. When Notes starts it throws away a temporary file a crash left, and a
tab file with no line in the index (a tab closed on purpose). A lost or broken index loses nothing: every tab file comes back as
an untitled tab.

One Notes per account: the first holds a lock in that folder and listens on `$XDG_RUNTIME_DIR/yggdrasil-notes.sock` (mode 0600).
A second start sends its files there (absolute paths only, at most 64) and leaves. If the Notes that holds the lock does not
answer within three seconds, the second start says so and leaves too: a second window would write over the same tabs.

## Why rich text cannot get through

The text box reads the clipboard as text only. On Wayland it asks for `text/plain;charset=utf-8`, `UTF8_STRING` or
`text/plain`; on X11 for `UTF8_STRING`, `text/plain` or `STRING`; never for `text/html` or `text/rtf`. A browser offers a copied
page both as HTML and as plain text, and only the plain text is taken. What comes in is then cleaned before the text box sees it:
Windows and old Mac line ends and the Unicode line and paragraph separators become plain newlines, and every control character
except tab and newline is dropped (escape sequences, NUL, a byte order mark). A pasted picture is ignored. Middle-click paste
is cleaned the same way.

## Light

An idle window does no work: the text cursor stops blinking ten seconds after the last key (as GTK's does), and nothing else
wakes it. The tabs are written by one thread that sleeps until there is something to write, and the drawings by another; the
socket's thread sleeps until another start knocks, and one more until Notes is told to end by a signal.

## Left out on purpose

Saga took over from an older Markdown viewer of mine, which had these. I do not miss them here:

- **Line numbers beside the source.** They are for programs, and a note's lines are wrapped paragraphs. The bar at the bottom says
  which line and column the cursor is in.
- **Options to start in the source or at a zoom** (`--source`, `--zoom`). Every tab comes back in the view it was left in, and
  the text size is kept too. Ctrl+E and Ctrl+plus change them.
- **Looking at every open file once a second.** Saga does nothing while I do nothing. A file changed by another program is
  noticed when the window comes to the front, at F5, and before Saga writes that file. A change made while I only look at the
  window shows at F5.

## Known limitations

- On a formatted page pictures, and labels written with the Text tool, are not part of a selection. The keyboard selects the whole
  page (Ctrl+A) and no part of it; the source does.
- With the Draw switch off Saga does not read the pen: it is the desktop's pointer, and a drag with it selects as the mouse's does.
- Find on a formatted page looks inside each run of text, so a match across a change of style (half of it bold) is not found
  there; the source finds it.
- A large file is quick to type in as text, but not everywhere: its formatted page is slow (in a 5 MB Markdown file each redraw takes
  about 0.1 s, in both views too), and so is a file that is one giant line. The measurements are in
  [BUILDING.md](BUILDING.md#how-fast-it-types-and-its-memory).
- Files over 8 MB, files that are not UTF-8 text and files with NUL bytes are not opened; the status bar says why.
- A copy offered only as HTML (no plain text with it) pastes nothing. Browsers and office programs always offer both.
- Side by side: a tab is in one group at a time (no tab shown in both groups at once); the bar of a file changed elsewhere and
  the status bar speak for the tab in front only. Both views keep the sides together block by block, so inside one very long
  block (a huge code block or table) the two can drift a little until the next block.
- When another start hands a file over, Yggdrasil's compositor brings the window to the front; another desktop is asked to, and may
  only mark it instead.
- Drawing: pressure, tilt and the pen's other end need Wayland's tablet protocol; on X11 the pen is the mouse. How strongly a
  tool answers the pressure cannot be set yet. Strokes are smoothed lightly.
- Notes 1.0.0 opens a page drawn with pressure and shows its lines as wide all along; if the page is changed there, the pressure is
  gone from the file.
- The window moves by the pen on its title strip only after the pen has been over the strip for a moment: put down there at once
  from the page, its first press does nothing.
- A page scales its text with its fixed width, but a few spacings on the page (code blocks' and quotes' margins) are fixed
  points, so at a zoom far from 100 % ink drawn inside a code block or a quote can sit a little off its line (ink follows each
  block's top exactly).
- A page's own font is loaded through fontconfig by its family name; a font no longer installed falls back to what
  fontconfig offers for that name. Code on a page is in the system's monospace font of the day.
- Ink and the pictures placed on a page are in its `.mtzy`, not in its Markdown, so GitHub and other viewers show the text
  without them. Pictures are copied into the `.mtzy` (at most 64 MB each) and the whole file is written again as the page
  changes, so many large photos make each save larger. A deleted picture stays in memory while the tab is open (Undo can bring
  it back) and leaves the `.mtzy` at its next save.
- An untitled tab cannot be drawn on (its drawing needs a file to go beside); a `.mtzy` that cannot be read stops drawing on its
  note until it is put right or moved away, and a damaged `x.mtzy` beside both `x.md` and `x.txt` stops both, since whose it is
  cannot be told. If writing a `.mtzy` fails (a read-only folder), the status bar says so and the ink stays in the open tab
  only, to be written at its next change.
- Wrapped pictures make room beside whole blocks: the text beside one is narrower from the block it is put on until the block
  after its bottom, not line by line.
- A moved note's links to anything other than pictures (another file next to a README, say) are not rewritten; Search reads
  every listed note once per change of the query, which is quick for a notebook but not meant for thousands of large files.
