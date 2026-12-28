/// Incremental text replacement edit computed from the longest common Unicode prefix (LCP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    /// Number of Unicode scalar values (`VK_BACK` presses) to remove from the end of our own open buffer.
    pub backspaces: usize,
    /// New suffix text to insert immediately after those backspaces.
    pub insert: String,
}

impl TextEdit {
    pub fn is_empty(&self) -> bool {
        self.backspaces == 0 && self.insert.is_empty()
    }
}

/// Computes the minimal edit to transform `previously_emitted` into `desired`, bounded safely so we never
/// backspace past `max_backspaces` characters (protecting committed text and any manual edits).
pub fn compute_safe_edit(previously_emitted: &str, desired: &str, max_backspaces: usize) -> TextEdit {
    if previously_emitted == desired {
        return TextEdit {
            backspaces: 0,
            insert: String::new(),
        };
    }

    let mut common_chars = 0usize;
    let mut byte_idx_new = 0usize;
    let mut prev_chars = previously_emitted.chars();
    let mut next_chars = desired.chars();

    loop {
        match (prev_chars.next(), next_chars.next()) {
            (Some(a), Some(b)) if a == b => {
                common_chars += 1;
                byte_idx_new += b.len_utf8();
            }
            _ => break,
        }
    }

    let total_prev_chars = previously_emitted.chars().count();
    let needed_backspaces = total_prev_chars.saturating_sub(common_chars);

    // If the required rollback exceeds our safety budget (e.g., user edited manually or buffer anchored),
    // never delete past the allowed boundary: append only what's safely new or skip destructive overwrite.
    if needed_backspaces > max_backspaces {
        let safe_insert = if desired.len() > previously_emitted.len()
            && desired.starts_with(previously_emitted)
        {
            desired[previously_emitted.len()..].to_string()
        } else {
            // Better to avoid destructive backspacing over unknown text; caller retains full text in recovery.
            String::new()
        };
        return TextEdit {
            backspaces: 0,
            insert: safe_insert,
        };
    }

    TextEdit {
        backspaces: needed_backspaces,
        insert: desired[byte_idx_new..].to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_when_prefix_matches() {
        let e = compute_safe_edit("hola", "hola mundo", 4);
        assert_eq!(e.backspaces, 0);
        assert_eq!(e.insert, " mundo");
    }

    #[test]
    fn replaces_only_divergent_tail() {
        let e = compute_safe_edit("vamos a desplegar", "vamos a compilar hoy", 17);
        assert_eq!(e.backspaces, 9); // "desplegar"
        assert_eq!(e.insert, "compilar hoy");
    }

    #[test]
    fn handles_spanish_unicode_properly() {
        let e = compute_safe_edit("configuración", "configuración rápida", 13);
        assert_eq!(e.backspaces, 0);
        assert_eq!(e.insert, " rápida");

        let e2 = compute_safe_edit("acción", "accióne", 6);
        assert_eq!(e2.backspaces, 0);
        assert_eq!(e2.insert, "e");

        let e3 = compute_safe_edit("mañana", "manzana", 6);
        assert_eq!(e3.backspaces, 4); // "ñana"
        assert_eq!(e3.insert, "nzana");
    }

    #[test]
    fn refuses_to_backspace_past_safety_budget() {
        // Suppose user manually edited so max_backspaces is 0
        let e = compute_safe_edit("texto previo", "otro texto", 0);
        assert_eq!(e.backspaces, 0);
        assert_eq!(e.insert, "");

        // Appending still works with budget 0
        let e2 = compute_safe_edit("texto", "texto nuevo", 0);
        assert_eq!(e2.backspaces, 0);
        assert_eq!(e2.insert, " nuevo");
    }

    #[test]
    fn identical_text_produces_empty_edit() {
        assert!(compute_safe_edit("igual", "igual", 5).is_empty());
    }
}
