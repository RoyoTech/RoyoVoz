use crate::storage::DictionaryEntry;

/// Deterministic post-processing options. Never calls an LLM.
#[derive(Debug, Clone)]
pub struct PostProcessOptions {
    /// Convert `\r`, `\n`, and tab runs into single spaces so live injection never triggers Enter/submit.
    pub strip_newlines: bool,
    /// Normalize excessive whitespace.
    pub collapse_spaces: bool,
}

impl Default for PostProcessOptions {
    fn default() -> Self {
        Self {
            strip_newlines: true,
            collapse_spaces: true,
        }
    }
}

/// Applies deterministic formatting and custom dictionary replacements while strictly preserving the user's intent.
pub fn postprocess_text(input: &str, dictionary: &[DictionaryEntry], opts: &PostProcessOptions) -> String {
    if input.is_empty() {
        return String::new();
    }

    let mut text = if opts.strip_newlines {
        input.replace(['\r', '\n', '\t'], " ")
    } else {
        input.to_string()
    };

    if opts.collapse_spaces {
        let mut collapsed = String::with_capacity(text.len());
        let mut prev_space = false;
        for ch in text.chars() {
            if ch == ' ' {
                if !prev_space {
                    collapsed.push(' ');
                }
                prev_space = true;
            } else {
                collapsed.push(ch);
                prev_space = false;
            }
        }
        text = collapsed;
    }

    // Remove stray spaces before Spanish closing punctuation marks.
    for punct in [",", ".", ";", ":", "!", "?"] {
        let spaced = format!(" {punct}");
        if text.contains(&spaced) {
            text = text.replace(&spaced, punct);
        }
    }

    // Deterministic custom dictionary replacements (case-insensitive word-boundary matching).
    for entry in dictionary {
        if !entry.enabled {
            continue;
        }
        let target = entry.replacement.trim();
        if target.is_empty() {
            continue;
        }
        let needle = entry.spoken.trim();
        if needle.is_empty() {
            continue;
        }
        text = replace_whole_phrase_ci(&text, needle, target);
    }

    text.trim().to_string()
}

/// Joins ASR words respecting `join` flag (no space before tokens marked `join`).
pub fn join_words<'a>(words: impl IntoIterator<Item = (&'a str, bool)>) -> String {
    let mut out = String::new();
    for (text, join) in words {
        if text.is_empty() {
            continue;
        }
        if !out.is_empty() && !join {
            // Avoid extra space directly before closing punctuation.
            let first = text.chars().next().unwrap_or(' ');
            let is_closing_punct = matches!(first, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}');
            let prev_open = out.ends_with(['¿', '¡', '(', '[', '{']);
            if !is_closing_punct && !prev_open {
                out.push(' ');
            }
        }
        out.push_str(text);
    }
    out
}

/// Replaces occurrences of `needle` (case-insensitive, word boundaries) with `replacement`.
pub fn replace_whole_phrase_ci(text: &str, needle: &str, replacement: &str) -> String {
    let needle_lower = needle.to_lowercase();
    let needle_chars: Vec<char> = needle_lower.chars().collect();
    if needle_chars.is_empty() {
        return text.to_string();
    }

    let orig_chars: Vec<char> = text.chars().collect();
    let lower_chars: Vec<char> = orig_chars
        .iter()
        .flat_map(|c| c.to_lowercase())
        .collect();

    // Only use exact char-index alignment when lowercasing preserves char count (always true for ES/EN).
    if lower_chars.len() != orig_chars.len() {
        return text.to_string();
    }

    let nlen = needle_chars.len();
    if lower_chars.len() < nlen {
        return text.to_string();
    }

    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < orig_chars.len() {
        if i + nlen <= orig_chars.len() && lower_chars[i..i + nlen] == needle_chars[..] {
            let left_ok = i == 0 || !orig_chars[i - 1].is_alphanumeric();
            let right_ok =
                i + nlen == orig_chars.len() || !orig_chars[i + nlen].is_alphanumeric();
            if left_ok && right_ok {
                out.push_str(replacement);
                i += nlen;
                continue;
            }
        }
        out.push(orig_chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dict(spoken: &str, replacement: &str) -> DictionaryEntry {
        DictionaryEntry {
            id: 1,
            spoken: spoken.to_string(),
            replacement: replacement.to_string(),
            notes: String::new(),
            enabled: true,
        }
    }

    #[test]
    fn strips_newlines_for_safety() {
        let out = postprocess_text("hola\nmundo\r\nprueba", &[], &PostProcessOptions::default());
        assert_eq!(out, "hola mundo prueba");
        assert!(!out.contains('\n'));
    }

    #[test]
    fn applies_dictionary_with_word_boundaries() {
        let entries = vec![
            dict("royo voz", "RoyoVoz"),
            dict("open code", "OpenCode"),
            dict("api", "API"),
        ];
        let out = postprocess_text(
            "abre royo voz y open code para probar la api rápida",
            &entries,
            &PostProcessOptions::default(),
        );
        assert_eq!(out, "abre RoyoVoz y OpenCode para probar la API rápida");
    }

    #[test]
    fn does_not_replace_substrings_inside_words() {
        let entries = vec![dict("api", "API")];
        let out = postprocess_text("capitalizar api en terapia", &entries, &PostProcessOptions::default());
        assert_eq!(out, "capitalizar API en terapia");
    }

    #[test]
    fn removes_stray_spaces_before_punctuation() {
        let out = postprocess_text("hola , cómo estás ?", &[], &PostProcessOptions::default());
        assert_eq!(out, "hola, cómo estás?");
    }

    #[test]
    fn joins_spanish_opening_marks_cleanly() {
        let out = join_words([("¿", false), ("Cómo", false), ("estás", false), ("?", false)]);
        assert_eq!(out, "¿Cómo estás?");
    }
}
