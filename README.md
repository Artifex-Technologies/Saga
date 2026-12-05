# Notes (`yggdrasil-notes`)

Yggdrasil's notepad, laid out like Windows 11's Notepad: plain text in tabs, and every tab kept on disk as I type, saved to a
file or not, named or untitled. Closing the window never asks to save, and the tabs come back after closing it, a restart,
logging off and on, an update or a crash, each with its cursor, selection and scroll. Light or dark like the rest of the
desktop, in the system font.

![Notes: three tabs, one of them a file, with Find and Replace open](../../assets/screenshots/notes.png)

![The same in the light style](../../assets/screenshots/notes-light.png)

- **Tabs.** Ctrl+N or Ctrl+T opens one, Ctrl+W closes one, Ctrl+Tab and Ctrl+Shift+Tab (or Ctrl+PageDown and Ctrl+PageUp) move
  between them. An untitled tab is named after its first line; a dot beside a tab's name means its text is not in a file yet.
- **Closing a tab on purpose.** A tab whose text is nowhere else (untitled, with text in it) shows "Tab closed" with Undo for five
  seconds, then it is gone, also from the disk. Ctrl+Shift+T brings it back in that time. An empty tab, or a file's tab with
  nothing unsaved, closes at once.
- **One window.** Starting Notes again, or opening a text file with it, opens the file as a new tab in the window that is open (or
  brings that window up). Only that window's tabs are kept, as in Notepad.
- **Files.** Ctrl+S saves a file's tab to its file; for an untitled tab it asks where, with the first line as the name. Ctrl+Shift+S
  is Save as, Ctrl+O opens files (several at once). Both use the desktop's open and save dialog (Minos in Yggdrasil), asked
  through the FileChooser portal as Saga MD and the Event Viewer ask it. A file keeps its Windows line ends (CR LF) and its byte
  order mark if it had them. Saving writes a copy beside the file and puts it in place, so a crash never leaves half a file (in a
  folder I may not write to, only the file itself is written).
- **Edits not saved to a file are kept too.** If the file was changed by another program in the meantime, a bar says so and asks:
  Keep mine, or Reload. If the file is gone, the bar says that and the text stays as unsaved. Neither side is ever dropped
  without asking.
- **Paste is plain text, always** (below), so Notes doubles as a way to clean text between apps.
- **Find and replace.** Ctrl+F finds, Ctrl+H replaces; Enter or F3 for the next match, Shift+F3 for the one before, Match case,
  Replace and Replace all. Every match is marked, the current one in the accent colour.
- **View.** Word wrap (Alt+Z), a monospace font, the text size (Ctrl+plus, Ctrl+minus, Ctrl+0, or Ctrl+wheel). The bar at the
  bottom shows the line and column, the characters (and how many are selected), the zoom, wrap, the line ends and the encoding.

![Undo after closing a tab with unsaved text](../../assets/screenshots/notes-undo.png)

All the keys: [docs/keys/notes.md](../../docs/keys/notes.md).

    yggdrasil-notes [FILE...]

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
  neither text is dropped; a file opened twice comes to the front instead.
- `clean`: CR LF, lone CR and the Unicode separators made newlines, control characters and a byte order mark dropped, letters,
  emoji and joiners kept; paste events cleaned and pictures dropped.
- `files`: line ends and a byte order mark come back on save; folders, binary and non-UTF-8 files are not opened; an untitled
  tab is offered under its title.
- `find`: matches with and without case, replace all, the next match from the cursor.
- `instance`: a second start hands its files to the first (the socket 0600), with no files it only brings the window up, and once
  the first is gone the next start is the first; only absolute paths are taken.
- The window: every control has a name for screen readers, Tab and Shift+Tab reach every control, and keys that come faster than
  the frames (Ctrl+T and typing) act in the order they came.

The real program was also run on Yggdrasil's headless compositor (a private runtime folder and home): text typed into three tabs
(a file, saved with Ctrl+S and then edited, and two untitled), Notes killed with SIGKILL and started again: the same three tabs,
the same window pixel for pixel but for the status bar's "Saved", which had timed out, and a character typed in each tab landed
at the cursor it had (and replaced the selection it had). Closing the window, and killing the compositor (the session) a second after typing, brought the tabs back the same way.
A copy offered as HTML and plain text with CR LF and a control character pasted as clean plain text; a copy offered only as HTML
pasted nothing.

## Known limitations

- Files over 8 MB, files that are not UTF-8 text and files with NUL bytes are not opened; the status bar says why.
- A copy offered only as HTML (no plain text with it) pastes nothing. Browsers and office programs always offer both.
- When another start hands a file over, the window asks the desktop to come to the front; the desktop may only mark it instead.
