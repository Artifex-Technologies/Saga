# Installing, building and testing Saga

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
  after a save, and on a disk without attributes (forced) its tags in the fallback store; the file chooser opens with the pictures a
  page takes shown for "Picture…", and with text and Markdown for everything else; folders, binary and non-UTF-8 files are not opened; an untitled
  tab is offered under its title.
- `find`: matches in either case counted in characters and bytes, Unicode letters (a letter whose capital is two letters
  matches only itself), an empty query finding nothing, overlapping matches counted once from the left, next and previous
  going round the end, Replace and Replace all, the next match from the cursor, and "3 of 4" / "No results".
- `large`, the editor of large files: after thousands of random changes its pieces are the text, and its lines the ones a new editor
  finds in it; a line's height as it is reckoned against egui's.
- The two editors against each other: the same made-up input (keys, clicks, drags, the wheel, the clipboard, the middle button, an
  input method's words, Undo and Redo, Find and Replace, both views; 12 rounds of 40 steps, the same at every run) goes to egui's
  text box and to the editor of large files, and the text, the cursor, the scroll, what is drawn, what is copied and what a screen
  reader is told are the same. Where I left egui's way on purpose, the test says why.
- A large file: a text that grows large keeps its cursor and every step of Undo and Redo; a word being composed is finished first;
  it comes back where it was after a restart; what is in view stays as the lines above it turn out taller than reckoned; a screen
  reader selects and writes in it, also far from the view; a click with Shift far away, and Ctrl+A with cut, paste and Undo, do the
  same in both editors.
- What is said in the bars and in the questions fits the window, also the smallest one: a tab's notice keeps its buttons in sight, a
  long message in the status bar has lines of its own, and a question's main answer is the last one.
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
  a new note never takes a name whose `.mtzy` is there; renamed to a name that another drawing has, a note's drawing takes its whole
  name (`Name.md.mtzy`), and where that is taken too, or the note itself can't go, nothing is renamed; where an assets folder that
  can't follow a rename stayed is told, the lists have the new name, the links still find the pictures (also when the links are what
  can't be written), and the folder follows once it can; to another disk (/dev/shm) a note goes with all it has or not at all, whatever
  fails on the way; the name of a note still open is not given; a list that can't be saved stops no rename; a tagged note keeps its tags when named from its first line, renamed,
  moved and copied (the copy has them too, and so do its pictures), with the attribute and with the fallback store (forced).
- The sidebar: New note writes its text without a save key and names it once; a file outside the Notes folder still waits for
  Ctrl+S; a move from outside asks (the question names where the file lives) and Cancel and Copy instead leave the original,
  Move takes it and its tab follows; inside the Notes folder a move does not ask; a rename that leaves pictures behind is shown in
  the tab, Recent, Pinned and the folder's list, and what is typed next goes into the renamed file; Clear all history asks first; every sidebar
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
  drawing is written, and what is drawn meanwhile is in the next write; a note renamed to the name of another drawing keeps its own,
  and the other one is not written over (one with nothing on its page shows the other; one whose drawing is still to be written is not
  renamed); a note doesn't get the name of one that is still open, was just closed or has a drawing still to be written; "Picture…"
  asks for pictures and names a chosen file that isn't one; a stroke under the pen is kept when Draw is switched off,
  the note is closed or Notes ends; a folder gone for a while and a note renamed while its drawing is written lose nothing; SIGTERM
  and SIGHUP write the last stroke, with a window that hangs too. Lines as wide as the world, shapes of 100,000 corners, giant
  labels and pictures and places beyond any page leave the window usable, and are written again as they were. Every drawing control is
  named, and only what applies shows (no paper before a page, Undo once there is something to undo, the eraser's two ways with
  the eraser); Ctrl+Z and Ctrl+Shift+Z step the ink; with the switch off the pen leaves no mark. The lasso selects a stroke,
  Delete removes it and Ctrl+Z brings it back. A picture put on a page goes into the `.mtzy` (no assets folder), the text below
  makes room for it, and its place is kept; a label typed with the Text tool is kept.
- The Edit menu, clicked: Undo, Cut, Copy, Paste and Select all are named with their keys and work on the text in front with the
  selection it had, though the click took the keyboard from it; on a formatted page there is Select all, Copy once something is
  selected, neither but Paste picture while the Draw switch is on, and Undo once there is ink.
- `select`, and selecting on a page (pointer events, headless): a drag across a heading, a paragraph, a list, a table and code, down
  and up, and what it copies to the letter; a double click takes a word that is half bold, a triple click a paragraph or a line of
  code; a click or Esc lets it go; Ctrl+A and Ctrl+C are a text field's while one has the keyboard. The selection stays when its
  beginning is scrolled out of view and when the page is zoomed, grows while the mouse is held below the page, is gone with
  another text, and asks for no frames. A finger scrolls and selects nothing, on a touch screen the mouse selects and does not
  scroll, and with the Draw switch on the mouse draws. A link opens by a click and not by a drag. Both views have one selection,
  the text's or the page's. Its color is told from the page and a code block, and text is read on it, dark and light, with
  accents from black to white.
- `FILE#heading` opens the file's page at that heading, also when its tab showed the source; a file with a # in its name opens as
  itself. A file another program changed while the window stays in front is not written over, by itself or with Ctrl+S, before
  the tab has asked; a note closed in that moment stays until it is closed again.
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

`tests/a11y/notes_a11y.sh` reads the window as a screen reader does, over AT-SPI, in the same kind of sandbox. It opens each part by
a reader's click (the sidebar, a formatted note, the drawing tools, both views, the source, the menus, Find and Replace, a file
changed by another program, a closed tab's Undo, two tab groups), looks for what belongs there by its name, and for anything
without a name. Undo, Cut, Paste and Select all are clicked in the Edit menu with a real clipboard, and Select all and Copy on a
page. It needs at-spi2-core and python-dbus, and Yggdrasil's compositor, so it is run by hand and not by this repository's checks.
From an Yggdrasil checkout with its compositor built, after `cargo build` here:

```
../Saga/tests/a11y/notes_a11y.sh --out /tmp/notes-a11y
```

It leaves the tree and a picture of each part in that folder.

## How fast it types, and its memory

```
cargo test --release --locked -- --ignored --nocapture typing_in_a_large_file
```

prints how long a letter typed in the middle of a large file takes, from the key to the triangles for the graphics card (without
the drawing itself, so no graphics card is needed), and the memory of the test's process. On my desktop computer, over four runs:

| File | Opened | A letter typed (best, middle, worst of 40) | With Find open (middle) | A redraw with nothing typed | Memory |
| --- | --- | --- | --- | --- | --- |
| 1 MB, 11,000 lines | 11 to 22 ms | 0.6 to 1.2, 0.7 to 1.5, 2.2 to 4.6 ms | 2 to 4 ms | 0.4 to 0.7 ms | 19 MB |
| 5 MB, 57,000 lines | 35 to 65 ms | 2.2 to 3.1, 2.6 to 4.4, 3.9 to 7.1 ms | 10 to 11 ms | 1.5 to 2.2 ms | 34 to 37 MB |
| 5 MB, 2,900 long lines that wrap | 34 to 36 ms | 2.4 to 2.7, 2.7 to 3.7, 5.7 to 7.8 ms | 10 to 12 ms | 1.6 to 1.7 ms | 129 MB |

So a letter is there well within one frame of a 60 Hz screen (16 ms). With egui's text box, which had these files before, the 5 MB
of short lines took 41 ms at best for a letter and 1.2 GB: it lays out every line of the whole text at each change, and keeps some
200 bytes for each letter.

Two editors share the work. A text under 512 KB is in egui's text box. From 512 KB on it is in the one in `src/large.rs`, which lays
out the lines in view, half a view around them and the cursor's. I kept both on purpose: egui's is fast enough for a note, nearly
every note is small, and nothing changes for them. A text that grows past the limit goes over with its cursor and its steps of Undo,
never while a word is being composed or something is selected, and stays there until the tab is closed.

- There is one text, the tab's. What the editor knows about it (its lines, and a copy in pieces of 8 KB that the steps of Undo
  share) is made from it after each change by comparing, and is never written back. Only Undo and Redo write, and what they write is a
  whole earlier text.
- How tall a line is, where lines wrap, is reckoned from the widths of its letters until the line comes near the view, and is exact
  from then on. When one above the view turns out taller or shorter, the scroll moves with it, so that what is in view stays.
- A screen reader is told of the whole text, as egui's text box does it. That is made only while one is running, and takes most of
  the time then: 11 to 18 ms for a letter in 1 MB, 55 to 58 ms in 5 MB (131 ms before).

What is as slow as it was: a file that is one giant line (it is laid out whole: 0.1 s for a letter in 600 KB, 1 s and some 3 GB in
5 MB), and the formatted page of a large Markdown file, which is laid out whole (a redraw takes 20 ms in 1 MB and 100 ms in 5 MB, also
beside the text in both views).

Memory of a release build, drawn in software (Mesa's llvmpipe) on the headless compositor: an idle window, with an empty tab or a
short formatted note, 134 to 160 MB resident, of which 40 to 57 MB are its own and the rest shared libraries and files. It used no
processor time in ten idle seconds. With a 3.7 MB text file open it was 160 MB, of which 65 were its own (before the editor for
large files: 1.2 to 1.3 GB with 5 MB).

## The screenshots

They are made by a command, never by hand: from an [Yggdrasil](https://github.com/Artifex-Technologies/Yggdrasil) checkout,
`scripts/screenshots.sh --from ../Saga` builds this app and takes each picture on Yggdrasil's headless compositor, in a sandbox
without the network or my files. What each picture shows is in [tests/screenshots/shots.sh](../tests/screenshots/shots.sh), the
made-up notes beside it.
