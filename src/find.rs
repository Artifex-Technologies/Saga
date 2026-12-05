//! Find and replace in a tab's text. Matches are counted in characters (where the editor's cursor is) and in bytes (where the
//! text is cut); they never overlap, and without "Match case" letters match in either case.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub chars: Range<usize>,
    pub bytes: Range<usize>,
}

fn fold(c: char, case: bool) -> char {
    if case {
        return c;
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// Every match of `query` in `text`, first to last.
pub fn find_all(text: &str, query: &str, case: bool) -> Vec<Match> {
    let q: Vec<char> = query.chars().map(|c| fold(c, case)).collect();
    if q.is_empty() {
        return vec![];
    }
    let t: Vec<char> = text.chars().map(|c| fold(c, case)).collect();
    let mut found = vec![];
    let mut i = 0;
    while i + q.len() <= t.len() {
        if t[i..i + q.len()] == q[..] {
            found.push(i..i + q.len());
            i += q.len();
        } else {
            i += 1;
        }
    }
    // the byte offsets, in one walk through the text (the matches come in order)
    let mut offsets = text.char_indices().map(|(b, _)| b).chain([text.len()]);
    let (mut next, mut last) = (0, 0);
    let mut byte_of = |c: usize| {
        while next <= c {
            last = offsets.next().unwrap_or(text.len());
            next += 1;
        }
        last
    };
    found
        .into_iter()
        .map(|r| {
            let bytes = byte_of(r.start)..byte_of(r.end);
            Match { chars: r, bytes }
        })
        .collect()
}

/// `text` with every match of `query` replaced by `with`, and how many there were.
pub fn replace_all(text: &str, query: &str, with: &str, case: bool) -> (String, usize) {
    let hits = find_all(text, query, case);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for m in &hits {
        out.push_str(&text[at..m.bytes.start]);
        out.push_str(with);
        at = m.bytes.end;
    }
    out.push_str(&text[at..]);
    (out, hits.len())
}

/// The match to start from: the first at or after the cursor (character `from`), else the first of all.
pub fn first_from(hits: &[Match], from: usize) -> usize {
    hits.iter().position(|m| m.chars.start >= from).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_are_found_in_characters_and_bytes() {
        let text = "Ünï cat, CAT, cät and cat";
        let hits = find_all(text, "cat", false);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].chars, 4..7);
        assert_eq!(&text[hits[0].bytes.clone()], "cat");
        assert_eq!(&text[hits[1].bytes.clone()], "CAT");
        assert_eq!(&text[hits[2].bytes.clone()], "cat");
        assert_eq!(hits[2].chars.start, text.chars().count() - 3);
        assert_eq!(find_all(text, "cat", true).len(), 2);
        assert_eq!(find_all(text, "ÜNÏ", false)[0].bytes, 0..5);
        assert!(find_all(text, "", false).is_empty());
        // matches never overlap
        assert_eq!(find_all("aaaa", "aa", true).len(), 2);
    }

    #[test]
    fn replace_all_counts_and_keeps_the_rest() {
        assert_eq!(replace_all("one two One", "one", "1", false), ("1 two 1".into(), 2));
        assert_eq!(replace_all("one two One", "one", "1", true), ("1 two One".into(), 1));
        assert_eq!(replace_all("äbä", "ä", "ae", true), ("aebae".into(), 2));
        assert_eq!(replace_all("abc", "x", "y", true), ("abc".into(), 0));
    }

    #[test]
    fn the_first_match_is_the_one_after_the_cursor() {
        let hits = find_all("x a x a x", "x", true);
        assert_eq!(first_from(&hits, 0), 0);
        assert_eq!(first_from(&hits, 3), 1);
        assert_eq!(first_from(&hits, 9), 0);
    }
}
