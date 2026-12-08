//! Find and replace in a tab's text, as Ctrl+F's box finds it: without regard to case (there is no Match case switch).
//! Matches are counted in characters (where the editor's cursor is) and in bytes (where the text is cut); they never overlap,
//! and the next one is looked for after the end of the one before, as VS Code counts them.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub chars: Range<usize>,
    pub bytes: Range<usize>,
}

/// A letter in lower case when that is one letter too (so "ß" or "İ" stay as they are, and a match never changes length).
fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// Every match of `query` in `text`, first to last, letters in either case alike. None for an empty query.
pub fn find_all(text: &str, query: &str) -> Vec<Match> {
    let q: Vec<char> = query.chars().map(fold).collect();
    if q.is_empty() {
        return vec![];
    }
    let t: Vec<char> = text.chars().map(fold).collect();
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
pub fn replace_all(text: &str, query: &str, with: &str) -> (String, usize) {
    let hits = find_all(text, query);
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

/// `text` with the one match `m` replaced by `with`, and the character after the replacement (where the next match is looked
/// for). None when `m` is not where the text can be cut (the text changed since it was found).
pub fn replace_one(text: &str, m: &Match, with: &str) -> Option<(String, usize)> {
    text.get(m.bytes.clone())?;
    let mut out = text.to_string();
    out.replace_range(m.bytes.clone(), with);
    Some((out, m.chars.start + with.chars().count()))
}

/// The match to start from: the first at or after the cursor (character `from`), else the first of all.
pub fn first_from(hits: &[Match], from: usize) -> usize {
    hits.iter().position(|m| m.chars.start >= from).unwrap_or(0)
}

/// The next match (or the one before) of `count`, round the end: after the last comes the first again.
pub fn step(current: usize, count: usize, forward: bool) -> usize {
    match count {
        0 => 0,
        n if forward => (current + 1) % n,
        n => (current.min(n - 1) + n - 1) % n,
    }
}

/// What the box says beside the field: "3 of 4", or "No results".
pub fn count_label(current: usize, count: usize) -> String {
    match count {
        0 => "No results".into(),
        n => format!("{} of {n}", current.min(n - 1) + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_are_counted_in_either_case_in_characters_and_bytes() {
        let text = "Ünï cat, CAT, cät and cat";
        let hits = find_all(text, "cat");
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].chars, 4..7);
        assert_eq!(&text[hits[0].bytes.clone()], "cat");
        assert_eq!(&text[hits[1].bytes.clone()], "CAT");
        assert_eq!(&text[hits[2].bytes.clone()], "cat");
        assert_eq!(hits[2].chars.start, text.chars().count() - 3);
        assert_eq!(count_label(0, hits.len()), "1 of 3");
    }

    #[test]
    fn unicode_letters_match_in_either_case_and_are_cut_whole() {
        let text = "ÜNÏ ünï Straße STRASSE ☕ café CAFÉ";
        let hits = find_all(text, "ünï");
        assert_eq!(hits.iter().map(|m| &text[m.bytes.clone()]).collect::<Vec<_>>(), ["ÜNÏ", "ünï"]);
        assert_eq!(hits[0].bytes, 0..5);
        assert_eq!(hits[1].chars, 4..7);
        // "ß" has no one-letter capital: it matches itself, not "SS"
        assert_eq!(find_all(text, "straße").len(), 1);
        assert_eq!(find_all(text, "café").len(), 2);
        let cup = find_all(text, "☕");
        assert_eq!(&text[cup[0].bytes.clone()], "☕");
        assert_eq!(replace_all(text, "CAFÉ", "tea").0, "ÜNÏ ünï Straße STRASSE ☕ tea tea");
    }

    #[test]
    fn an_empty_query_finds_nothing() {
        assert!(find_all("anything", "").is_empty());
        assert_eq!(replace_all("anything", "", "x"), ("anything".into(), 0));
        assert_eq!(count_label(0, 0), "No results");
        assert_eq!(step(0, 0, true), 0);
    }

    #[test]
    fn overlapping_matches_count_once_from_the_left() {
        assert_eq!(find_all("aaaa", "aa").iter().map(|m| m.chars.clone()).collect::<Vec<_>>(), [0..2, 2..4]);
        assert_eq!(find_all("aaa", "aa").len(), 1);
        assert_eq!(find_all("abababa", "aba").iter().map(|m| m.chars.start).collect::<Vec<_>>(), [0, 4]);
        assert_eq!(replace_all("aaaa", "aa", "b"), ("bb".into(), 2));
    }

    #[test]
    fn next_and_previous_go_round_the_end() {
        assert_eq!(step(0, 4, true), 1);
        assert_eq!(step(3, 4, true), 0, "after the last comes the first");
        assert_eq!(step(0, 4, false), 3, "before the first comes the last");
        assert_eq!(step(2, 4, false), 1);
        assert_eq!(step(0, 1, true), 0);
        // a count that shrank (a replacement) still lands on a match
        assert_eq!(step(7, 3, false), 1);
        assert_eq!(count_label(3, 4), "4 of 4");
        assert_eq!(count_label(9, 2), "2 of 2");
    }

    #[test]
    fn replace_all_counts_and_keeps_the_rest() {
        assert_eq!(replace_all("one two One", "one", "1"), ("1 two 1".into(), 2));
        assert_eq!(replace_all("äbä", "Ä", "ae"), ("aebae".into(), 2));
        assert_eq!(replace_all("abc", "x", "y"), ("abc".into(), 0));
        assert_eq!(replace_all("a.b.c", ".", ""), ("abc".into(), 2));
    }

    #[test]
    fn replace_one_changes_only_that_match_and_says_where_to_go_on() {
        let text = "cat cät cat";
        let hits = find_all(text, "cat");
        let (out, next) = replace_one(text, &hits[0], "lion").unwrap();
        assert_eq!(out, "lion cät cat");
        assert_eq!(next, 4);
        // the next search finds the cat after the replacement, not the lion
        let again = find_all(&out, "cat");
        assert_eq!(again[first_from(&again, next)].chars.start, 9);
        assert!(replace_one("short", &hits[1], "x").is_none(), "a match the text no longer has");
    }

    #[test]
    fn the_first_match_is_the_one_after_the_cursor() {
        let hits = find_all("x a x a x", "x");
        assert_eq!(first_from(&hits, 0), 0);
        assert_eq!(first_from(&hits, 3), 1);
        assert_eq!(first_from(&hits, 9), 0);
    }
}
