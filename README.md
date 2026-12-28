# Saga

Saga is Yggdrasil's notepad ("Notes" in its menus and launcher), laid out like Windows 11's Notepad: plain text in tabs, and every tab kept on disk as I type, saved to a
file or not, named or untitled. It is also the desktop's Markdown reader: a Markdown file opens formatted, and Ctrl+E shows
its source. Closing the window never asks to save, and the tabs come back after closing it, a restart,
logging off and on, an update or a crash, each with its cursor, selection and scroll. Light or dark like the rest of the
desktop, in the system font.

![Notes: a Markdown note formatted, beside the sidebar with pinned and recent notes, folders and tags](docs/screenshots/notes.png)

![The same in the light style](docs/screenshots/notes-light.png)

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
  without asking.
- **Paste is plain text, always** (below), so Notes doubles as a way to clean text between apps.
- **Find and replace.** A box at the top right of the text, as VS Code has it. Ctrl+F opens it at the Find field; beside the
  field "1 of 3" (or "No results"), the arrows for the previous and next match (Shift+Enter and Enter in the field, Shift+F3
  and F3 anywhere; after the last comes the first again) and × to close it (Esc). The chevron on its left (› closed, ⌄ open)
  shows the Replace row, and Ctrl+H opens the box with it: the Replace field, **Replace** (Enter in that field) and **Replace
  All** (Ctrl+Alt+Enter). Letters match in either case; there is no Match case switch. Every match is marked in the text, the
  current one in the accent colour. Every button has a name for screen readers and a tooltip with its key, and Tab reaches
  each of them.

![Three tabs, one of them a file, with Find and Replace open](docs/screenshots/notes-find.png)

- **Markdown.** Below.
- **Drawing on pages.** Below.
- **The sidebar.** Below.
- **View.** Word wrap (Alt+Z), a monospace font, the text size (Ctrl+plus, Ctrl+minus, Ctrl+0, or Ctrl+wheel). The bar at the
  bottom shows the line and column, the characters (and how many are selected), the zoom, wrap, the line ends and the encoding.

![Undo after closing a tab with unsaved text](docs/screenshots/notes-undo.png)

All the keys: [docs/keys/notes.md](docs/KEYS.md).

## Markdown

A Markdown file (`.md`, `.markdown` and the like, or a `README` without an ending) opens **formatted**: headings, bold and
italic in the system font (with its real bold and italic faces), lists and task lists, tables, quotes and GitHub's alerts
(`> [!NOTE]`), code blocks with a Copy button, footnotes, and pictures from the file's own folder. Every other file (`.txt`,
logs) opens as plain text. **Ctrl+E**, or the Formatted / Source switch at the right of the menu bar, shows a tab's **source**
(the text, to edit as any tab) and back; the choice is kept per tab with the rest of the tabs.

**Both views** (the button next to the switch, View > Both views, or **Ctrl+Shift+E**) shows the source on the left and the
formatted page on the right, in one tab. The page follows the text as I type. The two scroll together: whichever side I scroll
(the wheel, the scroll bar, or the cursor moving as I type) leads, and the other keeps the same block at its top (a heading, a
paragraph, a list, a code block), at the same share of that block's height. Ctrl+E from both views shows the page alone; the
Source button or Ctrl+Shift+E again shows the source alone. Find works in the source there (its matches are marked on the page
too). The mode is kept per tab.

![A Markdown file formatted](docs/screenshots/notes-markdown.png)

![The same file as its source, after Ctrl+E](docs/screenshots/notes-markdown-source.png)

![Both views: a note's source on the left, its formatted page on the right](docs/screenshots/notes-both.png)

- Links to web pages open in the browser; links to other Markdown and text files open in a tab of their own (or bring their tab
  to the front), and Alt+Left, or Back, returns to the tab the link was in; `#anchors` scroll to their heading; links to
  anything else open in its own program.
- Nothing is fetched from the web: a picture on the web shows as a link. HTML in a file is never run (its text, headings and
  `<img>` pictures show; scripts and styles are skipped).
- Code blocks are coloured for shell, Rust, Python, C and its kin, JavaScript and TypeScript, Lua, Go, TOML, INI, YAML and
  JSON (keywords, strings, numbers, comments; a scanner of its own, no grammar files); other languages show plain.
- The page is made again from the text only when the text changes; Ctrl+plus and Ctrl+minus size it with the rest.
- Find works on the page too: it marks and counts the matches the page shows (a link's address or the Markdown marks are not
  on the page, so they are not counted). Replace works in the source: on a formatted page Replace and Replace All switch the
  tab to its source first (Replace All then replaces there at once; Replace shows the match, and the next Replace replaces it).
- When another program changes the file, the tab follows it when Notes comes back to the front, or at F5 (with edits of
  its own here, it asks first: Keep mine or Reload).

    yggdrasil-notes [FILE...]

## Drawing on pages

![A note with a vegetable bed drawn on it: a highlighted date, rows of plants and labels with arrows](docs/screenshots/notes-draw.png)

A Markdown or `.txt` tab shown formatted (or as both views) has a **Draw** switch under the menus (View > Draw, or
**Ctrl+Shift+D**). On, the pen draws on the page; off, it points, scrolls and follows links as before. The switch is kept with
the sidebar's list. A `.txt` file's formatted view (Ctrl+E) is its text as plain paragraphs on a page, nothing in it read as
Markdown; a `.txt` that has a drawing opens on its page.

- **A note becomes a page.** Any Markdown or `.txt` file, in `~/Documents/Notes` or anywhere else, turns into a page at its
  first drawing: from then on its text is laid out at a fixed page width, in the font and text size it had then (kept with the
  page, so a font chosen later in Settings does not move its words under the ink), and Ctrl+plus, Ctrl+minus and a narrower
  window scale the whole page instead of wrapping its text anew. While the Draw switch is on, a note not yet a page is shown that
  way already, so the first stroke lands where it was drawn.
- **The text file is never changed by drawing.** What is drawn goes into a file beside the note with its name and the ending
  `.mtzy` (`Trip plan.md` and `Trip plan.mtzy`), made at the first drawing with no question and removed when the last thing on
  the page is. It is a zip with the page, the ink, the labels, the pictures placed on the page and a preview; the format is open
  and written up in [docs/MTZY.md](docs/MTZY.md). Two notes of one name in one folder (`x.md`, `x.txt`): the first drawn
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
- **Pictures** (Picture…, a picture file dropped on the page, or a picture pasted, while drawing) are copied into the note's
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
  line) take its `.mtzy` along and rename it with the note.

**Light.** Nothing is drawn while nothing changes; the only wait is while the pen is held still at the end of a stroke (to
straighten it). Each finished stroke is turned into triangles once, kept by the stroke, the scale and the text colour, and
copied where its block is on each frame; only strokes in view are copied, so a long page redraws cheaply. The ink is drawn in
the page's own scroll area, over the text, with the paper, the pictures behind the text and the highlighter under it. The pen is
read by a thread of its own that sleeps until the pen moves, and the `.mtzy` is written by another that sleeps until something was
drawn. A broken or hostile `.mtzy` cannot hold the window up either: how far what it says is drawn is in
[docs/MTZY.md](docs/MTZY.md#limits).

A line that the pen drew with the Pencil is no darker where it crosses itself, however dense the shading is. Such a page keeps its
ink as pictures of what is in view, drawn once and then only shown, and so does a page with very much ink of any kind. They are
worked on for 16 milliseconds a frame, and the page can be used meanwhile: a page full of shading takes one to three seconds after
it is opened or zoomed. Where it is not done yet its crossings look darker; of a page with millions of points, places are blank
until then. The pictures cost memory: about 40 MB for a window that fills a 1920x1080 screen with ink everywhere, half of it in
the graphics card. A page without either costs none of it.

## The sidebar

A pane at the left, as iPad's Notes has it, shown or hidden with the button at the left of the menu bar, View > Sidebar or
**Ctrl+Shift+L**. Started as the app (the launcher, the dock) Notes opens with the sidebar as I left it (open the first time);
started with a file (a double-click in Minos, `yggdrasil-notes FILE`) it opens as the plain editor with the sidebar closed.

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

## The screenshots

They are made by a command, never by hand: from an [Yggdrasil](https://github.com/Artifex-Technologies/Yggdrasil) checkout,
`scripts/screenshots.sh --from ../Saga` builds this app and takes each picture on Yggdrasil's headless compositor, in a sandbox
without the network or my files. What each picture shows is in [tests/screenshots/shots.sh](tests/screenshots/shots.sh), the
made-up notes beside it.

## Getting it

On Labyrinth OS it comes with the system as the package `saga-git`, from the `[labyrinth]` package repository, and updates
with the rest of it. It replaces `yggdrasil-notes`, the name it had while it lived in the Yggdrasil repository: `pacman -Syu`
swaps one for the other, and the tabs, notes and settings stay where they were.

To build it yourself: `cargo build --release --locked` with stable Rust. It runs on Wayland or X11 with libxkbcommon,
fontconfig and Vulkan or OpenGL; xdg-desktop-portal gives it the Open and Save As dialogs, and xdg-utils opens links in their
own programs. Cargo fetches three of Yggdrasil's shared crates (yggdrasil-conf, yggdrasil-ui and yggdrasil-tags: its settings,
its look and the file tags shared with Minos) from the Yggdrasil repository, pinned by commit in `Cargo.toml`.

The command is `saga`. The window's id and the desktop file keep the old name (`yggdrasil-notes`), so file associations and
pins made before the move keep working.

## How it is tested

`cargo test` in this repository:

- `cache`: the index written and read back unchanged; the folder 0700 and its files 0600; a crash between the temporary file
  and the rename (the new text written to a temporary file, never renamed) leaves the old tabs exactly as they were, and the
  temporary file is cleared at the next start; a closed tab's file removed; without an index every tab file comes back.
- `session`: three tabs (a saved file with edits, two untitled) restored exactly with their cursors, selections, scroll and the
  active tab; a closed tab with text comes back with Undo until its five seconds are up, then its file is removed; an empty or
  saved tab closes without Undo, and closing the last leaves an empty one; a file changed elsewhere shows Keep mine / Reload and
  neither text is dropped; a file opened twice comes to the front instead. Side by side: Open to the side makes two groups
  (a window's only tab has nowhere to go), a new tab joins the group in front and Ctrl+Tab goes round that group only, the
  other group keeps its tab when one is clicked, closing the tab a side shows shows its neighbour and closing a side's last tab
  joins the groups (Undo brings it back into the group there is); the split, each side's tab, the divider and both views come
  back after a restart; an index from before the split loads as one group, and a split whose group lost every tab is one group.
- `clean`: CR LF, lone CR and the Unicode separators made newlines, control characters and a byte order mark dropped, letters,
  emoji and joiners kept; paste events cleaned and pictures dropped.
- `files`: line ends and a byte order mark come back on save; a tagged note keeps its tags (and any other `user.` attribute)
  after a save, and on a disk without attributes (forced) its tags in the fallback store; folders, binary and non-UTF-8 files are not opened; an untitled
  tab is offered under its title.
- `find`: matches in either case counted in characters and bytes, Unicode letters (a letter whose capital is two letters
  matches only itself), an empty query finding nothing, overlapping matches counted once from the left, next and previous
  going round the end, Replace and Replace All, the next match from the cursor, and "3 of 4" / "No results".
- The find box: Ctrl+F opens it at the field, F3 and Shift+F3 go round the end, Ctrl+H opens the Replace row (Ctrl+F leaves it
  open), Ctrl+Alt+Enter replaces every match, Esc closes it; no control is about case.
- `md`, `highlight`, `page`: a plain text as its paragraphs, lines kept and nothing read as Markdown; the Markdown tree (headings
  and their anchors, lists, tables, alerts, HTML kept inert) and where in the text each top-level block begins, the code colours
  per language, where links go (anchors, web, other files, file:// addresses) and which files are Markdown.
- The Markdown view: a `.md` file opens formatted and a `.txt` as text, the choice kept with the tabs; Find counts the page's
  matches; a link to another Markdown file opens it in a tab, Alt+Left comes back, and Ctrl+E shows the source.
- Both views: Ctrl+Shift+E on a long README shows both sides (Both views, Formatted and Source named); after scrolling the
  text, then the page, then each again, both sides have the same heading at their top; typed text shows on the page at once;
  Ctrl+E from both views shows the page, again the source.
- Tabs side by side: a tab dragged by its title (pointer events, headless) to the right edge splits the window, the dragged tab
  on the right and in front; every control of the split window is named (the divider too); the divider dragged moves; written
  as on closing and started again, the same groups, tabs in front and divider. Right-click > Open to the side splits too; a
  click in the other group's text brings it in front and Ctrl+T and Ctrl+W act there; the last tab of a side closed with its
  button joins the groups. The new keys do only their own thing (Ctrl+Shift+E both views, Ctrl+E the page, Ctrl+\ to the side;
  Ctrl+Shift+E does nothing on a text file), and no key is listed twice in the keys doc.
- `instance`: a second start hands its files to the first (the socket 0600), with no files it only brings the window up, and once
  the first is gone the next start is the first; only absolute paths are taken.
- `library`: a deleted file drops off Recent (and Pinned) and stays off; Remove from Recent and Clear all history leave every file
  as it was; a new note is a Markdown file at once, named once from its first line (numbered when taken, never again by itself,
  and a rename never over another file); an empty new note goes when closed and no other file does; folders are real folders,
  listed without hidden and `.assets` ones; the sidebar closed when started with a file, else as left; picture addresses found in
  `![](...)` and `<img src>`; a README from outside copied in brings its assets folder and linked pictures (links rewritten, the
  original and its pictures untouched), and a move inside the Notes folder that has to number the name renames the assets folder
  and the links with it; a note's `.mtzy` moves with it into a folder that has one of its name (numbered with it, its manifest
  naming the new name), a copy gets its own and the original keeps its, Rename renames it, a damaged one goes along untouched, and
  a new note never takes a name whose `.mtzy` is there; a tagged note keeps its tags when named from its first line, renamed,
  moved and copied (the copy has them too, and so do its pictures), with the attribute and with the fallback store (forced).
- The sidebar: New note writes its text without a save key and names it once; a file outside the Notes folder still waits for
  Ctrl+S; a move from outside asks (the question names where the file lives) and Cancel and Copy instead leave the original,
  Move takes it and its tab follows; inside the Notes folder a move does not ask; Clear all history asks first; every sidebar
  control has a name for screen readers; Search finds by text; Ctrl+Shift+L hides it and that is remembered. Tags: a tag set
  from the sidebar is in the file's attribute in the known spelling; Tags lists the tags of the Notes folder's and Recent's
  notes with their counts (a tagged file elsewhere that was never opened is not listed), a click lists the notes, a row names
  its tags; the right-click menu's Tags submenu opens with a named checkmark per tag and the New tag box; an untagged tag
  leaves the list.
- `ink`: a page's `page.json` round-trips exactly (look, strokes, labels and pictures, the blocks' fingerprints, which are fixed
  numbers on every machine); a damaged one (an unknown kind, broken JSON, broken points or fingerprints, a width out of range,
  fingerprints that do not match the blocks, a block index past them) is refused; points round-trip compactly; ink stays with
  its paragraph when one is added above, after it is written and read again against a text changed meanwhile, and when the
  paragraph is edited; a `.txt`'s blocks are its paragraphs; ink and a label of a
  deleted paragraph stay where it was; blocks are found again in order; the eraser's reach, a cut into two pieces, the end cut
  off, a filled shape erased from inside; the lasso takes what is mostly inside; holding still straightens a wobbly line into a
  line, a drawn square into a rectangle and a ring into an ellipse; a concave shape is filled whole; the ink as an SVG
  picture, the preview (colours, a label's text escaped, an arrow's head). A pen's stroke keeps its widths and darkness when it is
  written and read, a page without one is the same to the byte as version 1.0.0 wrote it, and widths that do not fit their
  points or lie out of range are refused; erased in part, moved, resized or copied, each piece is as wide as it was there.
- `mtzy`: a container round-trips (`mimetype` first, stored and readable at byte 38; the manifest; the page; the picture's
  bytes; the preview); a new one takes its note's permissions, a written one keeps its own, and no temporary file is left;
  `x.md` and `x.txt` side by side each get their own (`x.mtzy`, `x.md.mtzy`) and each opens its note; a note renamed with its
  container by another program takes it back, and its manifest is rewritten with the rest copied as it was. Cut short, not a
  zip, no or a compressed `mimetype`, a newer version, a name with `..` or an absolute one, a page that unpacks past its cap
  (a zip bomb), a broken page and too many entries are all refused, and the file is left byte for byte. The type's
  shared-mime-info file and the desktop file name it.
- `keeper`: a page changed again before it is written is written once, as it is last; two writes never run at once or change
  places; the end waits for the write under way and what waits; one that fails is said once, stays and is tried again; nothing is
  written while a note's files move; a page that breaks the packing holds up no other.
- `nib`: what pressure and tilt make of each tool's line; a trembling hand's line is calm and its ends are as the pen left
  them; a quick stroke is a curve; the line's shape pixel by pixel (as wide as it should be, no gap in a sharp turn, round ends,
  a tap a round dot).
- `tiles`: ink as pictures. A pencil is as dark where it crosses itself as elsewhere, and each pixel of sixteen random scribbles
  as the graphics card would draw it; work stopped in the middle of a stroke again and again ends in the same picture; a
  scribble of 400,000 broad lines holds no frame up; only what is in view is kept; while a line grows only its end is made again.
- `pen`: the pen's moves are egui's pointer in their order and place at a zoom, with a press for each; two quick taps are two;
  the side buttons are the right and the middle one; a pen that goes away holds nothing and hovers nowhere, and the mouse's
  pointer coming back is not in its stroke; the other end is the eraser. With a made-up compositor: Draw switched on, off and on
  again before it has answered, a tablet plugged in just as the pen is given back, and the window closed in between all leave
  the window's connection whole, and the pen is heard afterwards.
- `touch`: a finger told from the pen; a palm put down, moved and lifted while the pen draws or is near leaves only the pen's
  events; the pen coming down on a resting finger, or near one, drops that finger, and not as a tap.
- `canvas`: the ruler puts a stroke begun just outside it on its edge; corners scale what they hold; a stroke's and a filled
  shape's triangles at their scale. No page, however much ink it holds, hands over more in a frame than fits half of the graphics
  card's largest buffer; what is not a picture yet is there as triangles, each place by one of the two; a pencil's line is moved
  and resized with the selection.
- `session`: a note with a `.mtzy` opens with its page and its text exactly as the file has it, a `.txt` drawn on opens on its
  page, one whose `.mtzy` is damaged opens as its text with the reason and no page (the `.mtzy` untouched), the same from the
  tabs' cache; opening writes nothing; opening a `.mtzy` opens its note; ink drawn before another program added a paragraph
  above it is on its paragraph when the note is opened again.
- Drawing (pointer and touch events, headless): a stroke over a note's third block makes the note a page, its ink in
  `map.mtzy` and its file the same to the byte (nothing waits for Ctrl+S); another program adds a paragraph above and the file
  is read again: the ink belongs to the same paragraph, now lower; the same after a restart with the text changed again; the
  last stroke undone, the `.mtzy` is removed. A README outside the Notes folder gets its `README.mtzy` the same way and its file
  is untouched; a `.txt` shown formatted is its two paragraphs and gets `list.mtzy`; a note with a damaged `.mtzy` has no Draw
  switch, says why, and a stroke leaves the file as it was. With Draw with finger off a finger leaves no mark and the pen draws;
  on, the finger draws; a palm put down while the pen draws does not pull its line, and what it drew or erased just before the
  pen came is taken back. A pen's line gets thicker as it is pressed harder; the mouse's, the Highlighter's, one along the ruler
  and a straightened one are even; no stroke has a hook at its ends. The pen's other end erases whichever tool is chosen, the
  toolbar shows the Eraser and the page does not move for it; a pen that goes in the middle of a stroke leaves it there; its
  mark shows over the page only; the first stroke after the window was moved by its title strip is drawn. A page full of shading
  is there in the first frame and by its pictures after a few more, and then nothing is drawn any more. The window goes on while a
  drawing is written, and what is drawn meanwhile is in the next write; a stroke under the pen is kept when Draw is switched off,
  the note is closed or Notes ends; a folder gone for a while and a note renamed while its drawing is written lose nothing; SIGTERM
  and SIGHUP write the last stroke, with a window that hangs too. Lines as wide as the world, shapes of 100,000 corners, giant
  labels and pictures and places beyond any page leave the window usable, and are written again as they were. Every drawing control is
  named, and only what applies shows (no paper before a page, Undo once there is something to undo, the eraser's two ways with
  the eraser); Ctrl+Z and Ctrl+Shift+Z step the ink; with the switch off the pen leaves no mark. The lasso selects a stroke,
  Delete removes it and Ctrl+Z brings it back. A picture put on a page goes into the `.mtzy` (no assets folder), the text below
  makes room for it, and its place is kept; a label typed with the Text tool is kept.
- The window: every control has a name for screen readers, Tab and Shift+Tab reach every control, and keys that come faster than
  the frames (Ctrl+T and typing) act in the order they came.

The real program was also run on Yggdrasil's headless compositor (a private runtime folder and home): text typed into three tabs
(a file, saved with Ctrl+S and then edited, and two untitled), Notes killed with SIGKILL and started again: the same three tabs,
the same window pixel for pixel but for the status bar's "Saved", which had timed out, and a character typed in each tab landed
at the cursor it had (and replaced the selection it had). Closing the window, and killing the compositor (the session) a second after typing, brought the tabs back the same way.
A copy offered as HTML and plain text with CR LF and a control character pasted as clean plain text; a copy offered only as HTML
pasted nothing.

`tests/pen.sh` draws in the real program with the virtual pen of that compositor, in a sandbox, and looks at the screen and at
the `.mtzy`: pressure and tilt with each tool, the eraser end, a menu and the toolbar by pen, the window moved by the pen, a palm
beside the pen, screen scales from 1 to 2 and a larger text size with the page zoomed, Draw switched off and on under a resting
pen or with its tip down, and on and off faster than the compositor answers, the pen unplugged in the middle of a stroke, and the
window closed, Notes ended by a signal or the compositor killed while the pen draws. It is run by hand from an Yggdrasil checkout:

```
../Saga/tests/pen.sh --out /tmp/pen
```

## Known limitations

- Find on a formatted page looks inside each run of text, so a match across a change of style (half of it bold) is not found
  there; the source finds it.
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

## Licence

Mozilla Public License 2.0 (`LICENSE`), like Yggdrasil. The `.mtzy` format is described in full in `docs/MTZY.md` so that
other programs can read and write it.
