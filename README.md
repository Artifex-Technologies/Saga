<p align="center"><img src="docs/icon.svg" width="112" alt="Saga icon"></p>

<h1 align="center">Saga</h1>

<p align="center">Notes that are never lost: plain text in tabs, Markdown you can read, and pages you can draw on.</p>

<p align="center">
  <a href="#try-it">Try it</a> ·
  <a href="docs/FEATURES.md">Everything it does</a> ·
  <a href="docs/KEYS.md">Keyboard shortcuts</a> ·
  <a href="docs/BUILDING.md">Build it</a>
</p>

<p align="center"><a href="LICENSE"><img src="https://img.shields.io/badge/license-MPL--2.0-blue.svg" alt="License"></a></p>

<p align="center"><img src="docs/pictures/notes.png" width="860" alt="A formatted note beside the sidebar with pinned and recent notes, folders, and tags"></p>

Saga is the notepad of the [Yggdrasil](https://github.com/Artifex-Technologies/Yggdrasil) desktop, where it is called Notes.
**It never asks you to save.** What you type is on the disk half a second later, and every tab comes back after a restart, an update,
or a crash, with the cursor where it was.

## What it does

- **Tabs**, also side by side, saved to a file or not.
- **Markdown** opens formatted. Ctrl+E shows the source, and Ctrl+Shift+E shows both, scrolling together.
- **Drawing.** Pen, pencil, highlighter, shapes, ruler, and pictures, on any note. The pen's pressure and tilt count.
- **A sidebar** with search, pinned and recent notes, your folders, and colored tags.
- **Paste is plain text, always.** Colors and fonts from a web page stay behind.
- **Your files stay yours.** Notes are ordinary `.md` and `.txt` files in `~/Documents/Notes` or anywhere else.

It fetches nothing from the web, and it does no work while you do none. An idle window takes about 150 MB of memory, of which
40 to 60 MB are its own ([measured](docs/BUILDING.md#how-fast-it-types-and-its-memory) in a release build drawn without a graphics
card).

## What it looks like

<p align="center"><img src="docs/pictures/draw.png" width="860" alt="A note with a vegetable bed drawn on it, with labels and arrows"></p>
<p align="center"><sub>Drawn on a note. The text file is not changed: the drawing lies beside it, in an <a href="docs/MTZY.md">open format</a>.</sub></p>

<p align="center"><img src="docs/pictures/both.png" width="860" alt="A note's source on the left and its formatted page on the right"></p>
<p align="center"><sub>Both views of one note.</sub></p>

<p align="center"><img src="docs/pictures/light.png" width="860" alt="The same note in the light style"></p>
<p align="center"><sub>Light, dark, and the font follow the desktop.</sub></p>

## Try it

Labyrinth OS has it already: open Notes. Anywhere else, with stable Rust:

```
cargo build --release --locked
target/release/saga
```

It runs on Wayland and X11. What it needs is in [Building](docs/BUILDING.md).

## Good to know

- Notes in `~/Documents/Notes` are written to their files as you type. A file from anywhere else gets your changes with Ctrl+S; until
  then they are kept with the tab.
- The formatted page of a Markdown file over about 1 MB is slow. Its text is not.
- Files over 8 MB and files that are not UTF-8 text are not opened.
- An untitled tab cannot be drawn on until it has a file.
- Other programs show a note without its drawing.
- On X11 the pen draws like a mouse, without pressure.

The full list is under [known limitations](docs/FEATURES.md#known-limitations).

## More

| | |
| --- | --- |
| Where your tabs are kept | [The folder and its files](docs/FEATURES.md#where-the-tabs-are-kept) |
| The drawing's file format | [`.mtzy`](docs/MTZY.md), for other programs to read and write |
| How it is tested | [Building](docs/BUILDING.md#how-it-is-tested) |
