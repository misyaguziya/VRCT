//! Collapse long exact repetitions in ASR text while preserving the rest of the transcript.
use std::borrow::Cow;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

const MIN_COPIES: usize = 6;
const MIN_RUN_GRAPHEMES: usize = 12;
const MIN_UNSPACED_WORD_RUN_GRAPHEMES: usize = 18;
const KEEP_COPIES: usize = 3;
const MAX_UNIT_GRAPHEMES: usize = 32;
const MAX_SENTENCE_GRAPHEMES: usize = 64;

pub(super) fn collapse_repeats(text: &str) -> Cow<'_, str> {
    if text.len() < MIN_RUN_GRAPHEMES {
        return Cow::Borrowed(text);
    }
    let boundaries: Vec<_> = text
        .grapheme_indices(true)
        .map(|(byte, _)| byte)
        .chain(std::iter::once(text.len()))
        .collect();
    let mut removals = Vec::new();
    let mut span_start = 0;
    let mut protect = |range: Range<usize>| {
        // A link or identifier can start inside a grapheme (for example after a Prepend).
        // Round outward so the complete grapheme stays outside the editable spans.
        let start = boundaries[boundaries.partition_point(|&byte| byte <= range.start) - 1];
        let end = boundaries[boundaries.partition_point(|&byte| byte < range.end)];
        if span_start < start {
            find_removals(text, span_start..start, &mut removals);
        }
        span_start = span_start.max(end);
    };
    let mut token_start = 0;
    for token in text.split_inclusive(char::is_whitespace) {
        let link_start = protected_link_start(token.trim_end());
        let plain = &token[..link_start.unwrap_or(token.len())];
        let mut field_start = 0;
        for (end, separator) in plain
            .match_indices(|c| !identifier_char(c))
            .chain(std::iter::once((plain.len(), "")))
        {
            if plain[field_start..end].chars().any(char::is_numeric) {
                protect(token_start + field_start..token_start + end);
            }
            field_start = end + separator.len();
        }
        if let Some(start) = link_start {
            protect(token_start + start..token_start + token.len());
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

fn identifier_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || c.is_numeric()
        || matches!(
            c,
            'Ａ'..='Ｚ' | 'ａ'..='ｚ' | '-' | '_' | '.' | '+' | '－' | '＿' | '．' | '＋' | '‐' | '‑'
        )
}

// The part before a link can include unspaced speech. Keep the link through the next whitespace.
fn protected_link_start(token: &str) -> Option<usize> {
    if let Some((before, _)) = token.split_once("://") {
        let scheme = before
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && !"+.-".contains(c))
            .next()
            .unwrap_or_default();
        if scheme.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return Some(before.len() - scheme.len());
        }
    }
    if token.contains('@') {
        return Some(0);
    }
    let path_start = token.split_once(['/', '\\']).map(|(before, _)| {
        // With a path separator, preserve the leading path component or host (including
        // internationalized hosts). Nearby sentence punctuation can introduce a path.
        let head = before
            .rsplit([
                '(', '[', '{', '<', '"', '\'', '「', '（', '［', '〈', ',', '!', '?', ';', '、',
                '。', '，', '：', '！', '？', '；',
            ])
            .next()
            .unwrap_or_default();
        // An ASCII colon may introduce a path, or belong to its drive letter or port.
        let head = if let Some((prefix, after)) = head.rsplit_once(':') {
            if (prefix.len() == 1 && prefix.starts_with(|c: char| c.is_ascii_alphabetic()))
                || (!after.is_empty() && after.chars().all(|c| c.is_ascii_digit()))
            {
                head
            } else {
                after
            }
        } else {
            head
        };
        before.len() - head.len()
    });
    // Scheme-less dotted host names are recognized in their ASCII form so prose such as
    // 「いいね.またね」 does not look like a domain. Explicit schemes may contain Unicode hosts.
    let host_start = token.match_indices('.').find_map(|(dot, _)| {
        let label = token[..dot]
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .next()
            .unwrap_or_default();
        let suffix = token[dot + 1..]
            .split(|c: char| !c.is_ascii_alphabetic())
            .next()
            .unwrap_or_default();
        (label.starts_with(|c: char| c.is_ascii_alphanumeric()) && suffix.len() >= 2)
            .then(|| dot - label.len())
    });
    host_start.into_iter().chain(path_start).min()
}

fn sentence_end(grapheme: &str) -> bool {
    matches!(grapheme, "." | "!" | "?" | "。" | "！" | "？" | "؟" | "।")
}

fn single_sentence(core: &[&str]) -> bool {
    let terminal = core.iter().rposition(|g| !sentence_end(g));
    terminal.is_some_and(|last| {
        last + 1 < core.len()
            && core[..=last].iter().all(|g| !sentence_end(g))
            && core[..=last].iter().any(|g| is_word(g))
    })
}

fn number_part(word: &str) -> bool {
    word.chars().all(|c| {
        c.is_numeric()
            || "〇零一二兩两三四五六七八九十百千萬万億亿兆壹貳贰參叁肆伍陸陆柒捌玖拾佰仟廿卅卌"
                .contains(c)
    }) || matches!(
        word,
        "zero"
            | "oh"
            | "one"
            | "two"
            | "three"
            | "four"
            | "five"
            | "six"
            | "seven"
            | "eight"
            | "nine"
            | "れい"
            | "ゼロ"
            | "ぜろ"
            | "いち"
            | "に"
            | "さん"
            | "よん"
            | "し"
            | "ご"
            | "ろく"
            | "なな"
            | "しち"
            | "はち"
            | "きゅう"
            | "く"
            | "영"
            | "공"
            | "일"
            | "이"
            | "삼"
            | "사"
            | "오"
            | "육"
            | "칠"
            | "팔"
            | "구"
            | "ศูนย์"
            | "หนึ่ง"
            | "สอง"
            | "สาม"
            | "สี่"
            | "ห้า"
            | "หก"
            | "เจ็ด"
            | "แปด"
            | "เก้า"
    )
}

fn preserve_repeated_unit(core: &[&str]) -> bool {
    let text = core.concat().to_ascii_lowercase();
    let mut number_parts = text
        .split(|c: char| c.is_whitespace() || ",.!?、。！？-−+，．：()[]\"'「」（）".contains(c))
        .filter(|part| !part.is_empty())
        .peekable();
    if number_parts.peek().is_some() && number_parts.all(number_part) {
        return true;
    }
    text.split_whitespace().any(|part| {
        let word = part.trim_matches([',', '.', '!', '?', '、', '。', '！', '？']);
        matches!(word, "heh" | "lol" | "ฮ่า" | "ฮะ" | "ドキ" | "どき")
            || (!word.is_empty()
                && word
                    .chars()
                    .all(|c| "wｗはハへヘ哈哈呵嘿嘻ㅋㅎ😂🤣".contains(c)))
            || [
                "ha", "ah", "he", "eh", "hi", "ih", "ho", "ja", "aj", "je", "ej",
            ]
            .iter()
            .any(|laugh| {
                !word.is_empty()
                    && word.len() % laugh.len() == 0
                    && word
                        .as_bytes()
                        .chunks_exact(laugh.len())
                        .all(|part| part == laugh.as_bytes())
            })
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
                if keep < end {
                    removals.push(start_byte..end_byte);
                }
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
    let max_width = MAX_SENTENCE_GRAPHEMES.min((graphemes.len() - 1) / (MIN_COPIES - 1));
    for width in 1..=max_width {
        if graphemes[0] != graphemes[width] {
            continue;
        }
        let unit = &graphemes[..width];
        let core_len = unit.iter().rposition(|g| !is_space(g)).unwrap() + 1;
        let core = &unit[..core_len];
        let spaced = unit.iter().any(|g| is_space(g));
        let long_unit = width > MAX_UNIT_GRAPHEMES;
        if (spaced || long_unit) && left_inside_word || long_unit && !single_sentence(core) {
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
            let short_unspaced_word_run = !spaced
                && core_len > 1
                && core.iter().all(|g| is_word(g))
                && end < MIN_UNSPACED_WORD_RUN_GRAPHEMES;
            if short_unspaced_word_run || preserve_repeated_unit(core) {
                // Skip the whole run so the same expression is not retried from a shifted start.
                return Some((end, end));
            }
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
        for unit in ["x", "あ", "啊", "!", "e\u{301}", "👩‍🚀"] {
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
            let prefix = format!("前 {}、後", [unit; 9].join(separator));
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
        // The longer search requires one sentence per repeat, not a block of sentences.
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

    #[test]
    fn keeps_laughter_and_short_reduplicated_utterances() {
        for text in [
            "ドキドキドキドキドキドキしてきた。",
            "Hahahahahahahaha, that was good.",
            "哈哈哈哈哈哈哈哈哈哈哈哈，我笑死了。",
            "ㅋㅋㅋㅋㅋㅋㅋㅋㅋㅋㅋㅋ 너무 웃겨",
            "ฮ่าฮ่าฮ่าฮ่าฮ่าฮ่า ตลกมาก",
            "はははははははははははは",
        ] {
            assert_eq!(collapse_repeats(text), text);
        }
    }

    #[test]
    fn keeps_repeated_ideographic_and_spoken_numbers() {
        for text in [
            "一二三一二三一二三一二三一二三一二三",
            "電話番号の下は一一一一一一一一一一一一です",
            "壹貳參壹貳參壹貳參壹貳參壹貳參壹貳參",
            "れい れい れい れい れい れい",
            "one two three one two three one two three one two three one two three one two three",
        ] {
            assert_eq!(collapse_repeats(text), text);
        }
    }

    #[test]
    fn numbers_and_sentence_punctuation_do_not_hide_nearby_repeats() {
        for (unit, tail, copies) in [
            ("はい", "、12時です", 12),
            ("对", "，3点见", 12),
            ("ใช่", "ตอน3โมง", 12),
            ("いいね", ".またね", 6),
        ] {
            let text = format!("{}{tail}", unit.repeat(copies));
            assert_eq!(collapse_repeats(&text), format!("{}{tail}", unit.repeat(3)));
        }
    }

    #[test]
    fn shortens_longer_repetitions_at_sentence_boundaries() {
        for sentence in [
            "Thanks for watching our video!!!",
            "Thank you very much for watching.",
        ] {
            let text = [sentence; 8].join(" ");
            assert_eq!(collapse_repeats(&text), [sentence; 3].join(" "));
            let short = [sentence; 3].join(" ");
            assert_eq!(collapse_repeats(&short), short);
        }
    }

    #[test]
    fn keeps_paths_with_repeated_components() {
        for path in [
            "/aaaaaaaaaaaaaaaa",
            "./aaaaaaaaaaaaaaaa",
            "../aaaaaaaaaaaaaaaa",
            "~/aaaaaaaaaaaaaaaa",
        ] {
            let text = format!("{path} no no no no no no");
            assert_eq!(collapse_repeats(&text), format!("{path} no no no"));
        }
    }

    #[test]
    fn keeps_numeric_identifiers_in_unspaced_speech() {
        for identifier in [
            "ABABABABABABABABAB12",
            "xxxxxxxxxxxx2026",
            "ABABABABABABABABAB-12",
            "ＡＢＡＢＡＢＡＢＡＢＡＢＡＢＡＢＡＢ－１２",
            "12_abcdefghabcdefghabcdefghabcdefghabcdefghabcdefgh",
            "xxxxxxxxxxxx２０２６",
        ] {
            let text = format!("いいねいいねいいねいいねいいねいいね、型番は{identifier}です");
            assert_eq!(
                collapse_repeats(&text),
                format!("いいねいいねいいね、型番は{identifier}です")
            );
        }
    }

    #[test]
    fn keeps_international_hosts_and_paths_after_punctuation() {
        let repeat = "いいね".repeat(6);
        for (prefix, path) in [
            ("", "例え.テスト/ああああああああああああ"),
            ("", "aaaaaaaaaaaaaaaa.example?key=/aaaaaaaaaaaaaaaa"),
            ("、", "/aaaaaaaaaaaaaaaa"),
            ("。", "../aaaaaaaaaaaaaaaa"),
            (":", "assets/aaaaaaaaaaaaaaaa"),
            ("、", "例え.テスト/ああああああああああああ"),
        ] {
            let text = if prefix.is_empty() {
                path.to_owned()
            } else {
                format!("{repeat}{prefix}{path}")
            };
            let expected = if prefix.is_empty() {
                path.to_owned()
            } else {
                format!("{}{}{}", "いいね".repeat(3), prefix, path)
            };
            assert_eq!(collapse_repeats(&text), expected);
        }
    }

    #[test]
    fn shortens_non_numeric_phrases_containing_a_number_word_or_character() {
        for (phrase, separator, copies) in [
            ("一緒に行きましょう。", "", 24),
            ("Oh my goodness!", " ", 13),
            ("one more time", " ", 16),
        ] {
            let text = vec![phrase; copies].join(separator);
            assert_eq!(collapse_repeats(&text), [phrase; 3].join(separator));
        }
    }

    #[test]
    fn keeps_removals_outside_graphemes_that_cross_a_url_boundary() {
        let repeated = "\u{0600}\n";
        let url = "\u{0600}https://example.org";
        assert_eq!(
            collapse_repeats(&format!("{}{url}", repeated.repeat(8))),
            format!("{}{url}", repeated.repeat(3))
        );
    }
}
