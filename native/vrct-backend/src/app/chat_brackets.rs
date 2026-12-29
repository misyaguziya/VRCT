//! Protect inline text before chat translation, then verify every marker before publishing the result.
use std::ops::Range;

pub(super) struct ChatBrackets<'a> {
    pub original: String,
    pub masked: String,
    pub needs_translation: bool,
    prefix: String,
    parts: Vec<Part<'a>>,
}

struct Part<'a> {
    text: &'a str,
    trim_before: bool,
    trim_after: bool,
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

        // Reserve a case-insensitive namespace absent from the user's input.
        let input_upper = input.to_ascii_uppercase();
        let mut prefix = String::from("ZXQ");
        while input_upper.contains(&prefix) {
            prefix.push('X');
        }
        let mut original = String::new();
        let mut masked = String::new();
        let mut parts = Vec::new();
        let mut needs_translation = false;
        let mut cursor = 0;
        for (range, part) in replacements {
            let plain = &input[cursor..range.start];
            original.push_str(plain);
            original.push_str(part.text);
            masked.push_str(plain);
            if masked.ends_with(|c: char| !c.is_whitespace()) {
                masked.push(' ');
            }
            // Backends see each marker as a separate word, even next to CJK text.
            parts.push(part);
            masked.push_str(&format!("{prefix}{:03}QXZ", parts.len()));
            if input[range.end..].starts_with(|c: char| !c.is_whitespace()) {
                masked.push(' ');
            }
            needs_translation |= plain.chars().any(char::is_alphanumeric);
            cursor = range.end;
        }
        let tail = &input[cursor..];
        original.push_str(tail);
        masked.push_str(tail);
        needs_translation |= tail.chars().any(char::is_alphanumeric);
        Ok(Some(Self {
            original,
            masked,
            needs_translation,
            prefix,
            parts,
        }))
    }

    pub fn restore(&self, translated: &str) -> Option<String> {
        if translated.trim() == self.masked.trim() {
            // Same-language translation can return the input verbatim.
            return Some(self.original.clone());
        }
        let upper = translated.to_ascii_uppercase();
        let mut out = String::new();
        let mut seen = vec![false; self.parts.len()];
        let mut cursor = 0;
        let mut trim_after = false;
        for (start, _) in upper.match_indices(&self.prefix) {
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
            let plain = &translated[cursor..start];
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
        if seen.contains(&false) {
            return None;
        }
        out.push_str(if trim_after {
            translated[cursor..].trim_start()
        } else {
            &translated[cursor..]
        });
        Some(out)
    }
}
