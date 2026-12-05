//! Paste is plain text, always, so Notes doubles as a way to clean text between apps.
//!
//! Rich text cannot reach the page at all: egui reads the clipboard as text only. On Wayland it asks for
//! `text/plain;charset=utf-8`, `UTF8_STRING` or `text/plain` (smithay-clipboard's `ALLOWED_MIME_TYPES`), on X11 for
//! `UTF8_STRING`, `text/plain` or `STRING` (arboard's `get_text`), and never for `text/html` or `text/rtf`. A browser offers its
//! copied page both as HTML and as plain text, and only the plain text is asked for. What comes in is then cleaned here before
//! the text box sees it: line ends made plain newlines and every control character but tab and newline dropped.

use eframe::egui::Event;

/// `text` with CR LF, lone CR and the Unicode line and paragraph separators made newlines, and the control characters other
/// than tab and newline (and a byte order mark) dropped.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                chars.next_if_eq(&'\n');
                out.push('\n');
            }
            '\u{2028}' | '\u{2029}' => out.push('\n'),
            '\n' | '\t' => out.push(c),
            '\u{feff}' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// This frame's pastes cleaned before any text box sees them; a pasted picture (nothing a note can hold) is dropped.
pub fn clean_events(events: &mut Vec<Event>) {
    events.retain_mut(|e| match e {
        Event::Paste(text) | Event::MiddleClickPaste { text, .. } => {
            *text = plain(text);
            !text.is_empty()
        }
        Event::PasteImage(_) => false,
        _ => true,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_text_is_made_plain() {
        assert_eq!(plain("one\r\ntwo\rthree\nfour"), "one\ntwo\nthree\nfour");
        assert_eq!(plain("a\tb\u{2028}c\u{2029}d"), "a\tb\nc\nd");
        // NUL, bell, escape sequences, DEL, C1 controls and a byte order mark go; letters, emoji and joiners stay
        assert_eq!(plain("\u{feff}x\0y\u{7}\u{1b}[31mred\u{7f}\u{85}z"), "xy[31mredz");
        assert_eq!(plain("café 👩\u{200d}💻 ünï"), "café 👩\u{200d}💻 ünï");
        assert_eq!(plain("\r\n\r\n"), "\n\n");
    }

    #[test]
    fn paste_events_are_cleaned_and_pictures_dropped() {
        let mut ev = vec![
            Event::Paste("a\r\nb\u{1}".into()),
            Event::Paste("\u{0}\u{1}".into()),
            Event::Text("k".into()),
            Event::MiddleClickPaste { pos: Default::default(), text: "x\ry".into() },
        ];
        clean_events(&mut ev);
        assert_eq!(
            ev,
            vec![
                Event::Paste("a\nb".into()),
                Event::Text("k".into()),
                Event::MiddleClickPaste { pos: Default::default(), text: "x\ny".into() }
            ]
        );
    }
}
