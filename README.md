# Notes (`yggdrasil-notes`)

Yggdrasil's notepad, laid out like Windows 11's Notepad: plain text in tabs, and every tab kept on disk as I type, saved to a
file or not, named or untitled. It is also the desktop's Markdown reader: a Markdown file opens formatted, and Ctrl+E shows
its source. Closing the window never asks to save, and the tabs come back after closing it, a restart,
logging off and on, an update or a crash, each with its cursor, selection and scroll. Light or dark like the rest of the
desktop, in the system font.

![Notes: three tabs, one of them a file, with Find and Replace open](../../assets/screenshots/notes.png)

![The same in the light style](../../assets/screenshots/notes-light.png)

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
  folder I may not write to, only the file itself is written).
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
- **Markdown.** Below.
- **The sidebar.** Below.
- **View.** Word wrap (Alt+Z), a monospace font, the text size (Ctrl+plus, Ctrl+minus, Ctrl+0, or Ctrl+wheel). The bar at the
  bottom shows the line and column, the characters (and how many are selected), the zoom, wrap, the line ends and the encoding.

![Undo after closing a tab with unsaved text](../../assets/screenshots/notes-undo.png)

All the keys: [docs/keys/notes.md](../../docs/keys/notes.md).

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
  shared fallback store, with the colours and names Minos uses too ([packages/tags](../tags/README.md)).
- **Moving a note**: drag it onto a folder, or right-click > Move to. Inside the Notes folder it simply moves. A file from
  anywhere else asks first, saying where it lives: Move, Copy instead (the original stays as it was) or Cancel. A note's
  `Name.assets` folder (its pictures) moves or is copied with it; a file from outside also brings the local pictures it links
  to into that folder, and the links in the moved or copied note are rewritten to them (on Copy the original is untouched).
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
wakes it. The tabs are written by one thread that sleeps until there is something to write; the socket's thread sleeps until
another start knocks.

## How it is tested

`cargo test` in this folder:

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
- `md`, `highlight`, `page`: the Markdown tree (headings and their anchors, lists, tables, alerts, HTML kept inert) and where
  in the text each top-level block begins, the code colours per language, where links go (anchors, web, other files, file://
  addresses) and which files are Markdown.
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
- `library`: a deleted file drops off Recent (and Pinned) and stays off; Remove from Recent and Clear all history leave every
  file as it was; a new note is a Markdown file at once, named once from its first line (numbered when taken, never again by
  itself, and a rename never over another file); an empty new note goes when closed and no other file does; folders are real
  folders, listed without hidden and `.assets` ones; the sidebar closed when started with a file, else as left; picture
  addresses found in `![](...)` and `<img src>`; a README from outside copied in brings its assets folder and linked pictures
  (links rewritten, the original and its pictures untouched), and a move inside the Notes folder that has to number the name
  renames the assets folder and the links with it; a tagged note keeps its tags when named from its first line, renamed, moved
  and copied (the copy has them too, and so do its pictures), with the attribute and with the fallback store (forced).
- The sidebar: New note writes its text without a save key and names it once; a file outside the Notes folder still waits for
  Ctrl+S; a move from outside asks (the question names where the file lives) and Cancel and Copy instead leave the original,
  Move takes it and its tab follows; inside the Notes folder a move does not ask; Clear all history asks first; every sidebar
  control has a name for screen readers; Search finds by text; Ctrl+Shift+L hides it and that is remembered. Tags: a tag set
  from the sidebar is in the file's attribute in the known spelling; Tags lists the tags of the Notes folder's and Recent's
  notes with their counts (a tagged file elsewhere that was never opened is not listed), a click lists the notes, a row names
  its tags; the right-click menu's Tags submenu opens with a named checkmark per tag and the New tag box; an untagged tag
  leaves the list.
- The window: every control has a name for screen readers, Tab and Shift+Tab reach every control, and keys that come faster than
  the frames (Ctrl+T and typing) act in the order they came.

The real program was also run on Yggdrasil's headless compositor (a private runtime folder and home): text typed into three tabs
(a file, saved with Ctrl+S and then edited, and two untitled), Notes killed with SIGKILL and started again: the same three tabs,
the same window pixel for pixel but for the status bar's "Saved", which had timed out, and a character typed in each tab landed
at the cursor it had (and replaced the selection it had). Closing the window, and killing the compositor (the session) a second after typing, brought the tabs back the same way.
A copy offered as HTML and plain text with CR LF and a control character pasted as clean plain text; a copy offered only as HTML
pasted nothing.

## Known limitations

- Find on a formatted page looks inside each run of text, so a match across a change of style (half of it bold) is not found
  there; the source finds it.
- Files over 8 MB, files that are not UTF-8 text and files with NUL bytes are not opened; the status bar says why.
- A copy offered only as HTML (no plain text with it) pastes nothing. Browsers and office programs always offer both.
- Side by side: a tab is in one group at a time (no tab shown in both groups at once); the bar of a file changed elsewhere and
  the status bar speak for the tab in front only. Both views keep the sides together block by block, so inside one very long
  block (a huge code block or table) the two can drift a little until the next block.
- When another start hands a file over, the window asks the desktop to come to the front; the desktop may only mark it instead.
- A moved note's links to anything other than pictures (another file next to a README, say) are not rewritten; Search reads
  every listed note once per change of the query, which is quick for a notebook but not meant for thousands of large files.
