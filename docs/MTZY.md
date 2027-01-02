# The .mtzy format (version 1)

A `.mtzy` file (said "mitzee": M = Markdown, T = text, Z = zip, Y = Yggdrasil) holds what was drawn on a note in Saga: the
page's width, font and paper, the ink, the text labels, the pictures placed on the page, a small preview, and a fingerprint of
each paragraph so the ink finds its paragraph again after the text was edited in another program. The note's own text file is
never changed by drawing; it stays plain Markdown or plain text that every program reads as before.

I made the format open: it is described here in full, under the same licence as the rest of Saga (MPL-2.0), and anyone may
read or write it. The code that reads and writes it is `src/mtzy.rs` (the container) and
`src/ink.rs` (`page.json`).

## Where it lives

- Beside its note, with the note's name and the ending `.mtzy`: `Trip plan.md` has `Trip plan.mtzy`, `list.txt` has
  `list.mtzy`. It is an ordinary visible file, so it is seen and copied with its note.
- It is made at the first stroke, label or picture on any `.md` or `.txt` file, inside `~/Documents/Notes` or anywhere else, and
  written again as the drawing changes (with the beat the tabs are kept with, about half a second after the pen stops). When
  everything on the page is removed, the file is removed.
- **Two notes of one name.** `x.mtzy` belongs to the file its manifest names. If `x.md` and `x.txt` lie in the same folder, the
  first one drawn on takes `x.mtzy`, and the other one's drawing is `x.txt.mtzy` (or `x.md.mtzy`): the note's whole name, which
  always belongs to that note.
- **Moved or renamed.** Moving, copying or renaming a note in Saga takes its `.mtzy` along, renames it with the note and
  rewrites the manifest's file name. Where another drawing has that name already, or the manifest can't be written, the note's
  drawing gets the note's whole name (`x.md.mtzy`). If another program renamed both the note and its `.mtzy` (so the manifest names a file
  that is no longer there), the note takes it back, unless a second note of the same name lies beside it. A note moved without
  its `.mtzy` loses nothing: they join again when they are side by side.
- **Opened by itself.** The desktop knows the type (`application/x-yggdrasil-mtzy`, a kind of zip, glob `*.mtzy`;
  `yggdrasil-mtzy.xml`), and opening a `.mtzy` opens its note in Saga: the note whose whole name it has (`x.md.mtzy`), else
  the file the manifest names, else (a container that cannot be read, or a manifest naming a file that is gone) the note its
  own name points to, a Markdown one before a text one.

## Inside

A zip file. Entries are stored (no compression) or deflated; no other compression and no encryption.

| Entry | Compression | What it holds |
| --- | --- | --- |
| `mimetype` | stored, first | The bytes `application/x-yggdrasil-mtzy`, nothing else (no newline). As in ODF and EPUB it is the first entry, uncompressed and without extra fields, so the type is readable at byte 38 of the file. |
| `manifest.json` | deflated | The format's name and version, the text file it belongs to, and what made it. |
| `page.json` | deflated | The page: its look, its ink, its labels, its pictures' places and the paragraphs' fingerprints. |
| `pictures/<name>` | stored (SVG: deflated) | Each picture placed on the page, under the name `page.json` gives it. |
| `preview.svg` | deflated | The ink and labels alone, dark on light, cut to their own size. Optional: a page with only pictures has none. |

Pictures linked in the Markdown text itself (`![](Name.assets/map.png)`) are not in the container; they stay in the note's
`Name.assets` folder, so other Markdown viewers still show them. The container holds only the pictures placed on the page.

The preview is SVG rather than PNG: it is made from the same paths as the ink, needs no renderer, and stays sharp at any size.

### manifest.json

```json
{
  "format": "yggdrasil-mtzy",
  "version": 1,
  "text": "Trip plan.md",
  "created_by": "Saga 1.0.0"
}
```

- `format`: always `yggdrasil-mtzy`.
- `version`: the format's version. A reader leaves a container of a version it does not know alone (it does not read it and
  never writes over it).
- `text`: the note's file name, in the same folder; a plain name, never a path.
- `created_by`: the program and version that wrote it, for people; readers do not act on it.

### page.json

```json
{"w":860.0,"font":"Atkinson Hyperlegible","size":15.5,"paper":"grid","tops":[0.0,38.5,92.0],
 "h":["5d1b0a3c9e2f4471","a0c3f2e1d4b59687","0f1e2d3c4b5a6978"],
 "s":[{"k":"pen","c":"text","w":2.5,"a":2,"p":"AAgQ…"}],
 "l":[{"a":0,"x":5.0,"y":6.0,"t":"North","c":"text","s":16.0}],
 "i":[{"f":"photo.png","a":1,"x":0.0,"y":0.0,"w":320.0,"h":200.0,"m":"inline"}]}
```

Lengths are in points of the page at 100 %, from the page's left edge and from the top of the block a thing belongs to.

- `w`: the page's width. `font`, `size`: the font family and text size the page was made with (the text is laid out with them
  from then on, so ink stays on its words when the system font changes). `paper`: `blank`, `grid` or `dots`.
- `tops`: where each top-level block of the text began when the page was last laid out. A block is a heading, a paragraph, a
  list, a quote, a code block or a table in Markdown; in a `.txt`, a paragraph (lines between blank lines).
- `h`: each of those blocks' fingerprint, in the same order: FNV-1a (64 bits) of the block's source text with the white space
  at its ends trimmed, as 16 lowercase hex digits. Offset basis `cbf29ce484222325`, prime `100000001b3`.
- `s`, strokes: `k` the kind (`pen`, `pencil`, `marker`, `highlighter`, `line`, `arrow`, `rect`, `ellipse`), `c` the colour
  (`text`: the page's text colour, light on a dark page and dark on a light one; else `rrggbbaa` in hex), `w` the width, `f` a
  fill colour (absent: none), `z` closed (absent: false), `a` the index of the block it belongs to (absent: the page itself,
  from the page's top), `p` its points, `v` and `d` what a pen's pressure and tilt made of the line (absent: it is even; see
  Pressure).
- `l`, labels: `a` as above, `x`, `y` where it begins, `t` its text, `c` its colour, `s` its size.
- `i`, pictures: `f` its name in `pictures/`, `a`, `x`, `y` as above, `w`, `h` its size, `m` its place: `inline` (on its own
  between blocks), `left` or `right` (the text wrapped on its other side), `behind` or `front` (of the text).

### Points

A stroke's points are x and y in quarters of a point. The first point is from its block's top-left; every later one is the
difference from the one before. Each number is a zigzag varint (`(v << 1) ^ (v >> 63)`, then 7 bits a byte, low bits first,
the top bit set on every byte but the last), x then y, all bytes together written as standard base64 without padding (`A–Z`,
`a–z`, `0–9`, `+`, `/`). A hand-drawn point takes about three bytes.

### Pressure

A stroke drawn with a pen that knows how hard it is pressed keeps the line it made, not the pressure: `v`, the line's width at
each point, in hundredths of the stroke's width `w` (100: as wide as `w`; from 1 to 1000), and for a pencil `d`, how dark it is
there, in hundredths of the pencil's full darkness (from 1 to 100). Both are written as the points are: the first number, then
each one's difference from the one before, as zigzag varints in base64, one number for each point. Between two points the width
and the darkness change evenly.

- Both are optional. A stroke of the mouse or a finger has neither, and a page without a pen's strokes is written byte for byte as
  Saga 1.0.0 wrote it. `d` is there only when some of the line is lighter than full, and never without `v`.
- Only `pen`, `pencil` and `marker` strokes that are not closed have them. On any other stroke they are read and passed over.
- The format's version stays 1. Saga 1.0.0 passes over keys it does not know: it opens such a page and draws each line `w` wide
  all along. When it writes the page again, after a change made in it, `v` and `d` are gone.
- A line is drawn as one shape with round ends. Where a pencil's line crosses itself it is as dark as the darker of the two, not
  as both together. The broader a pencil's line is against `w` (from 1.3 times on), the softer its edges; that comes from `v` and
  is not kept.

## Ink follows its paragraph

When a note is opened, the fingerprints in `h` are matched against the blocks of the text as it is now (the longest run of
blocks found unchanged, in order; between two found blocks, changed ones take the old ones' places in turn, so an edited
paragraph keeps its ink). Ink on a block found again is drawn at that block's new place; ink whose block is gone stays where
the block last was (`tops`). The same matching runs as the text is typed in Saga, so a paragraph added above carries the ink
below it down.

## Safety

A reader of this format must never let a container stop its note from opening, and Saga does not: a container that cannot be
read leaves the note's text to open as it is, says "The drawing in Name.mtzy can't be read" and why, is never written over or
removed, and drawing on that note is off until the container is put right or moved away. Saga refuses a container when:

- it is larger than 256 MB on the disk, holds more than 2000 entries, or its entries together unpack to more than 256 MB
  (`manifest.json` to more than 64 kB, `page.json` to more than 32 MB); an entry that unpacks to more than it says is refused
  too, so a zip bomb is stopped before it is unpacked;
- any entry's name is absolute, contains `..`, `.`, a backslash, a colon or an empty part, or is not UTF-8;
- an entry is encrypted, `mimetype` is missing, not first, compressed or different, or the manifest is missing, of another
  format, of a version above 1, or names a path rather than a file;
- `page.json` cannot be read whole (a kind, colour or place it does not know, broken points, a `v` or `d` with another number of
  values than the stroke has points or with a value out of its range, a `d` without a `v`, a block index past `tops`, fingerprints
  that do not match `tops` in number, sizes out of range, a number too large to be one, such as `1e39` for a width).

What can be read but lies past what a page can sensibly show does not make a container damaged: see Limits.

Unknown entries with safe names are ignored, so a later version 1 writer may add entries. Picture names in `page.json` are plain
names; a picture the page names but the zip lacks shows as a frame with "Couldn't show NAME".

## Writing

A container is written whole each time: to a temporary file in the same folder (`.Name.mtzy.notes-<pid>.tmp`), flushed to the
disk (fsync), renamed over the old one, and then the folder itself is flushed, so the rename is on the disk too. A crash or a
power cut at any moment leaves either the old container or the new one, never half of one (and a disk too full for it keeps the
old one). The file keeps the old container's
permissions and extended attributes; a new container takes its note's permissions, so a private note's drawing is private too.
There is no backup copy beside it.

Saga does this on a thread of its own, one container after another, so the window never waits for the disk while something is
drawn. Each write holds the page as it was at one moment; a page that has changed again before its turn came is passed over for
the newer one. Before a note is closed, renamed, moved, copied or named, before another program is given a file, and before Saga
ends (its window closed, a log-out, SIGTERM, SIGINT or SIGHUP), the last page is written first. One that cannot be written (a full
disk, a read-only file, a folder that is gone) is said, stays in memory as unsaved, and is tried again after two seconds, then
less and less often, at least once a minute.

## Limits

A page may say more than can be drawn. Saga draws it within these limits, so that no file keeps its window from being used, and
**what is in the file stays as it is**: a number past a limit is written again as it was read, until the thing it belongs to is
itself changed (made larger or smaller, erased in part). Nothing that can be drawn in Saga itself reaches them.

- A line is drawn at most 12,000 points wide, and one of a negative width not at all. (The broadest line in Saga is 26 points
  wide; made larger with a selection's corners again and again, it may come near 10,400.)
- A label's text is drawn from 1 to 200 points large (Saga makes them 6 to 200), and its first 10,000 characters.
- A closed shape of more than 64 corners is filled in rows, each at least a pixel of the screen high, at most 4096 of them, and
  fewer when its sides cross them more than 262,144 times in all: its edge is coarser then. (Saga's own shapes have at most 48
  corners.)
- A line of very many points, or one that covers its own place very often, appears bit by bit while it is worked on, and the page
  can be used meanwhile.
- A page is at most 10,000,000 points tall and is not drawn on beyond that. What a file places further away stays there. Places
  are counted in single precision, so past some millions of points they are no longer exact to a quarter of a point.
- A picture made from an SVG is painted with at most 4096 pixels a side and stretched from there.
- Pictures are copied into the container (at most 64 MB each), so a page with many large photos makes a large file, written
  again as the page changes.
- The preview has no pictures and no text of the note, only the ink and labels. SVG has no line of a changing width, so a pen's
  line is there in even pieces, each about as wide as the line is, and a pencil's line is equally dark all along.
