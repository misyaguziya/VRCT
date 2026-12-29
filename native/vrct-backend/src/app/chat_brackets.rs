//! Protect inline text before chat translation, then verify every marker before publishing the result.
use regex::Regex;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

const MARKER_PREFIX: &str = "ZXQ";
// Spaced Xs extend the prefix only when followed by an ID or a recognizable
// suffix. Otherwise an ordinary word such as "ZXQ xylophone" stays separate.
static MARKER_LITERALS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"Z\s*X\s*Q(?:(?:\s*X)*\s*(?:",
        r"\p{Nd}+(?:\s+\p{Nd}+)*(?:\s*(?:Q(?:\s*X)?(?:\s*Z)?|X(?:\s*Z)?|Z)(?-u:\b))?",
        r"|Q\s*X\s*Z(?-u:\b))|X*)",
    ))
    .expect("valid marker syntax")
});

pub(super) struct ChatBrackets<'a> {
    pub original: String,
    pub masked: String,
    pub needs_translation: bool,
    prefix: String,
    input_literals: HashMap<String, usize>,
    parts: Vec<Part<'a>>,
}

struct Part<'a> {
    text: &'a str,
    trim_before: bool,
    trim_after: bool,
    bracket: Option<DisplayBracket>,
}

#[derive(Clone, Copy)]
enum DisplayBracket {
    Open,
    Close(Option<usize>),
}

/// For detection only. Restoration still requires exact ASCII markers.
fn normalize_marker_text(text: &str) -> String {
    text.chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180e}'
                | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            )
        })
        .map(|c| match c {
            '０'..='９' | 'Ａ'..='Ｚ' | 'ａ'..='ｚ' => {
                // The fullwidth ASCII range has a fixed offset from ASCII.
                ((c as u32 - 0xfee0) as u8 as char).to_ascii_uppercase()
            }
            _ => c.to_ascii_uppercase(),
        })
        .collect()
}

fn marker_literals(normalized: &str) -> impl Iterator<Item = String> + '_ {
    MARKER_LITERALS.find_iter(normalized).map(|literal| {
        literal
            .as_str()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    })
}

fn count_literals(plain: &str, counts: &mut HashMap<String, usize>) {
    for literal in marker_literals(&normalize_marker_text(plain)) {
        *counts.entry(literal).or_default() += 1;
    }
}

impl<'a> ChatBrackets<'a> {
    /// Invalid syntax leaves the whole input untouched. Outside a protected span,
    /// a backslash before either bracket quotes that bracket.
    pub fn parse(input: &'a str) -> Result<Option<Self>, ()> {
        let mut replacements: Vec<(Range<usize>, Part<'_>)> = Vec::new();
        let mut chars = input.char_indices().peekable();
        while let Some((start, ch)) = chars.next() {
            match ch {
                '\\' if matches!(chars.peek(), Some((_, '[' | ']'))) => {
                    let (bracket, _) = chars.next().unwrap();
                    replacements.push((
                        start..bracket + 1,
                        Part {
                            text: &input[bracket..bracket + 1],
                            trim_before: input[..start].ends_with(|c: char| !c.is_whitespace()),
                            trim_after: input[bracket + 1..]
                                .starts_with(|c: char| !c.is_whitespace()),
                            bracket: None,
                        },
                    ));
                }
                '[' => {
                    let mut end = None;
                    for (index, inner) in chars.by_ref() {
                        match inner {
                            '[' => return Err(()),
                            ']' => {
                                end = Some(index);
                                break;
                            }
                            _ => {}
                        }
                    }
                    let end = end.ok_or(())?;
                    let part = &input[start + 1..end];
                    if part.trim().is_empty() {
                        return Err(());
                    }
                    replacements.push((
                        start..end + 1,
                        Part {
                            text: part,
                            trim_before: false,
                            trim_after: false,
                            bracket: None,
                        },
                    ));
                }
                ']' => return Err(()),
                _ => {}
            }
        }
        if replacements.is_empty() {
            return Ok(None);
        }

        // Reserve beyond every input prefix recognized by the same rules as the response.
        let extension = marker_literals(&normalize_marker_text(input))
            .map(|literal| {
                literal.as_bytes()[MARKER_PREFIX.len()..]
                    .iter()
                    .take_while(|&&c| c == b'X')
                    .count()
                    + 1
            })
            .max()
            .unwrap_or(0);
        let prefix = format!("{MARKER_PREFIX}{}", "X".repeat(extension));
        let mut original = String::new();
        let mut masked = String::new();
        let mut input_literals = HashMap::new();
        let mut parts: Vec<Part<'_>> = Vec::new();
        let mut opens: Vec<usize> = Vec::new();
        let mut needs_translation = false;
        let mut cursor = 0;
        for (range, mut part) in replacements {
            let plain = &input[cursor..range.start];
            if prefix != MARKER_PREFIX {
                count_literals(plain, &mut input_literals);
            }
            original.push_str(plain);
            original.push_str(part.text);
            masked.push_str(plain);
            if masked.ends_with(|c: char| !c.is_whitespace()) {
                masked.push(' ');
            }
            // Backends see each marker as a separate word, even next to CJK text.
            match part.text {
                "[" => {
                    opens.push(parts.len());
                    part.bracket = Some(DisplayBracket::Open);
                }
                "]" => {
                    part.bracket = Some(DisplayBracket::Close(opens.pop()));
                }
                _ => {}
            }
            parts.push(part);
            masked.push_str(&format!("{prefix}{:03}QXZ", parts.len()));
            if input[range.end..].starts_with(|c: char| !c.is_whitespace()) {
                masked.push(' ');
            }
            needs_translation |= plain.chars().any(char::is_alphanumeric);
            cursor = range.end;
        }
        let tail = &input[cursor..];
        if prefix != MARKER_PREFIX {
            count_literals(tail, &mut input_literals);
        }
        original.push_str(tail);
        masked.push_str(tail);
        needs_translation |= tail.chars().any(char::is_alphanumeric);
        Ok(Some(Self {
            original,
            masked,
            needs_translation,
            prefix,
            input_literals,
            parts,
        }))
    }

    pub fn restore(&self, translated: &str) -> Option<String> {
        let mut out = String::new();
        let mut seen = vec![false; self.parts.len()];
        let mut opens = Vec::new();
        let mut remaining_literals = self.input_literals.clone();
        let mut cursor = 0;
        let mut trim_after = false;
        for (start, _) in translated.match_indices(&self.prefix) {
            let tail = &translated[start + self.prefix.len()..];
            let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
            let id = tail[..digits].parse::<usize>().ok()?;
            let index = id.checked_sub(1)?;
            let part = self.parts.get(index)?;
            let marker = format!("{}{:03}QXZ", self.prefix, id);
            if !translated[start..].starts_with(&marker) {
                return None;
            }
            let end = start + marker.len();
            let bytes = translated.as_bytes();
            if start
                .checked_sub(1)
                .is_some_and(|i| bytes[i].is_ascii_alphanumeric())
                || bytes.get(end).is_some_and(u8::is_ascii_alphanumeric)
                || std::mem::replace(&mut seen[index], true)
            {
                return None;
            }
            match part.bracket {
                Some(DisplayBracket::Open) => opens.push(index),
                Some(DisplayBracket::Close(open)) => {
                    if opens.pop() != open {
                        return None;
                    }
                }
                None => {}
            }
            let plain = &translated[cursor..start];
            self.validate_plain(plain, &mut remaining_literals)?;
            let plain = if trim_after {
                plain.trim_start()
            } else {
                plain
            };
            out.push_str(if part.trim_before {
                plain.trim_end()
            } else {
                plain
            });
            out.push_str(part.text);
            cursor = end;
            trim_after = part.trim_after;
        }
        let tail = &translated[cursor..];
        if seen.contains(&false) {
            return None;
        }
        self.validate_plain(tail, &mut remaining_literals)?;
        if translated.trim() == self.masked.trim() {
            // Same-language translation can return the input verbatim.
            return Some(self.original.clone());
        }
        out.push_str(if trim_after { tail.trim_start() } else { tail });
        Some(out)
    }

    fn validate_plain(
        &self,
        plain: &str,
        remaining_literals: &mut HashMap<String, usize>,
    ) -> Option<()> {
        // Keep the chosen prefix reserved, even without an ID or suffix. Shorter
        // forms may occur only as often as they reached the engine.
        for literal in marker_literals(&normalize_marker_text(plain)) {
            if literal.starts_with(&self.prefix) {
                return None;
            }
            let remaining = remaining_literals.get_mut(&literal)?;
            *remaining = remaining.checked_sub(1)?;
        }
        Some(())
    }
}
