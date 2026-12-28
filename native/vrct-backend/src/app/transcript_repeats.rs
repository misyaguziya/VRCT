//! Collapse long exact repetitions in ASR text while preserving the rest of the transcript.
use std::borrow::Cow;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MIN_COPIES: usize = 6;
const MIN_RUN_GRAPHEMES: usize = 12;
const KEEP_COPIES: usize = 3;
const MAX_UNIT_GRAPHEMES: usize = 32;

pub(super) fn collapse_repeats(text: &str) -> Cow<'_, str> {
    if text.len() < MIN_RUN_GRAPHEMES {
        return Cow::Borrowed(text);
    }
    let mut removals = Vec::new();
    let mut span_start = 0;
    let mut token_start = 0;
    for token in text.split_inclusive(char::is_whitespace) {
        if protected_token(token.trim_end()) {
            find_removals(text, span_start..token_start, &mut removals);
            span_start = token_start + token.len();
        }
        token_start += token.len();
    }
    find_removals(text, span_start..text.len(), &mut removals);
    if removals.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut collapsed = String::with_capacity(text.len());
    let mut cursor = 0;
    for removed in removals {
        collapsed.push_str(&text[cursor..removed.start]);
        cursor = removed.end;
    }
    collapsed.push_str(&text[cursor..]);
    Cow::Owned(collapsed)
}

// Keep number-bearing tokens, URLs (including bare dotted hosts), and email addresses intact.
fn protected_token(token: &str) -> bool {
    token.chars().any(char::is_numeric)
        || token.contains("://")
        || token.contains('@')
        || token.match_indices('.').any(|(dot, _)| {
            token[..dot].ends_with(char::is_alphanumeric)
                && token[dot + 1..].starts_with(char::is_alphabetic)
        })
}

fn is_space(grapheme: &str) -> bool {
    grapheme.chars().all(char::is_whitespace)
}

fn is_word(grapheme: &str) -> bool {
    grapheme.starts_with(char::is_alphanumeric)
}

fn find_removals(text: &str, span: Range<usize>, removals: &mut Vec<Range<usize>>) {
    if span.len() < MIN_RUN_GRAPHEMES {
        return;
    }
    let graphemes: Vec<_> = text[span.clone()].graphemes(true).collect();
    let mut index = 0;
    let mut byte = span.start;
    while graphemes.len() - index >= MIN_RUN_GRAPHEMES {
        let first = graphemes[index];
        let left_inside_word = index > 0 && is_word(graphemes[index - 1]) && is_word(first);
        if !is_space(first) {
            let remaining = &graphemes[index..];
            if let Some((keep, end)) = repeated_run(remaining, left_inside_word) {
                let start_byte = byte + remaining[..keep].iter().map(|g| g.len()).sum::<usize>();
                let end_byte =
                    start_byte + remaining[keep..end].iter().map(|g| g.len()).sum::<usize>();
                removals.push(start_byte..end_byte);
                byte = end_byte;
                index += end;
                continue;
            }
        }
        index += 1;
        byte += first.len();
    }
}

// Return the retained and original end positions, both at full grapheme boundaries.
fn repeated_run(graphemes: &[&str], left_inside_word: bool) -> Option<(usize, usize)> {
    let max_width = MAX_UNIT_GRAPHEMES.min((graphemes.len() - 1) / (MIN_COPIES - 1));
    for width in 1..=max_width {
        if graphemes[0] != graphemes[width] {
            continue;
        }
        let unit = &graphemes[..width];
        let core_len = unit.iter().rposition(|g| !is_space(g)).unwrap() + 1;
        let core = &unit[..core_len];
        let spaced = unit.iter().any(|g| is_space(g));
        if spaced && left_inside_word {
            continue;
        }
        let mut copies = 0;
        let mut end = 0;
        for start in (0..graphemes.len()).step_by(width) {
            if !graphemes[start..].starts_with(core) {
                break;
            }
            let next_end = start + core_len;
            // A spaced word or phrase must end on a word boundary, even on its final copy.
            if spaced
                && is_word(core[core_len - 1])
                && graphemes.get(next_end).is_some_and(|g| is_word(g))
            {
                break;
            }
            copies += 1;
            end = next_end;
            if !graphemes[end..].starts_with(&unit[core_len..]) {
                break;
            }
        }
        if copies >= MIN_COPIES && end >= MIN_RUN_GRAPHEMES {
            return Some(((KEEP_COPIES - 1) * width + core_len, end));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::collapse_repeats;

    #[test]
    fn shortens_long_runs_of_one_visible_character() {
        for unit in ["w", "は", "啊", "ㅋ", "!", "e\u{301}", "👩‍🚀"] {
            let run = unit.repeat(12);
            assert_eq!(collapse_repeats(&run), unit.repeat(3), "{unit}");
            let below_threshold = unit.repeat(11);
            assert_eq!(
                collapse_repeats(&below_threshold),
                below_threshold,
                "{unit}"
            );
        }
    }

    #[test]
    fn shortens_six_or_more_identical_words_and_phrases() {
        for (unit, separator) in [
            ("hello", " "),
            ("Thank you!", " "),
            ("はい", ""),
            ("好的", ""),
            ("그래", ""),
            ("ใช่", ""),
            ("oui", "\t"),
        ] {
            let prefix = format!("前 {}、後", [unit; 6].join(separator));
            let expected = format!("前 {}、後", [unit; 3].join(separator));
            assert_eq!(collapse_repeats(&prefix), expected, "{unit}");
            let below_threshold = [unit; 5].join(separator);
            assert_eq!(
                collapse_repeats(&below_threshold),
                below_threshold,
                "{unit}"
            );
        }
        assert_eq!(
            collapse_repeats(
                "Well, hello hello hello hello hello hello, and bye bye bye bye bye bye."
            ),
            "Well, hello hello hello, and bye bye bye."
        );
    }

    #[test]
    fn keeps_ordinary_speech_and_short_repeats() {
        for text in [
            "",
            "   \t  ",
            "はいはい、あとではははと笑いました。はいはいはい、わかりました。",
            "Yes, yes, yes! I really really really want to go.",
            "对对对，我们今天去公园好吗？",
            "네네네, 오늘은 날씨가 좋아요.",
            "ใช่ใช่ใช่พรุ่งนี้เราไปตลาดด้วยกันไหม",
            "Muito, muito bom!",
            "نعم نعم نعم، أراك غدًا.",
            "Thank you for watching!",
            "go go go go go goodbye",
            "Indigo go go go go go",
            "いいいいいい",
        ] {
            assert_eq!(collapse_repeats(text), text);
        }
        let long_sentence =
            "これは長くても同じ語が連続しない通常の文です。明日も図書館へ行って、本を借ります。 "
                .repeat(6);
        // The repeat unit exceeds the bounded search for short words and phrases.
        assert_eq!(collapse_repeats(&long_sentence), long_sentence);
    }

    #[test]
    fn keeps_numbers_and_links_and_still_shortens_nearby_speech() {
        let protected = concat!(
            "1111111111111111 １２３１２３１２３１２３１２３１２３ ",
            "١١١١١١١١١١١١ 080-111111111111 1 1 1 1 1 1 ",
            "https://example.org/aaaaaaaaaaaaaaaa ftp://localhost/aaaaaaaaaaaaaaaa ",
            "www.example.org/aaaaaaaaaaaaaaaa example.org/aaaaaaaaaaaaaaaa ",
            "aaaaaaaaaaaaaaaa@example.org https://例え.テスト/ああああああああああああ "
        );
        let text = format!("{protected}no no no no no no");
        assert_eq!(collapse_repeats(&text), format!("{protected}no no no"));
    }
}
