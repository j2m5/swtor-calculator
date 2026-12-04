pub(super) struct Words {
    pub text: String,
    ends: Vec<usize>,
    shown: usize,
    per_tick: usize,
}

impl Words {
    pub fn new(text: &str) -> Self {
        let mut ends = Vec::new();
        let mut in_word = false;
        for (index, ch) in text.char_indices() {
            if ch.is_whitespace() && in_word {
                ends.push(index);
            }
            in_word = !ch.is_whitespace();
        }
        if in_word {
            ends.push(text.len());
        }
        if let Some(last) = ends.last_mut() {
            *last = text.len();
        }
        let per_tick = ends.len().div_ceil(120).max(1);
        Self {
            text: text.into(),
            ends,
            shown: 0,
            per_tick,
        }
    }

    pub fn advance(&mut self) -> &str {
        self.shown = (self.shown + self.per_tick).min(self.ends.len());
        let end = self
            .shown
            .checked_sub(1)
            .map(|i| self.ends[i])
            .unwrap_or(self.text.len());
        &self.text[..end]
    }

    pub fn done(&self) -> bool {
        self.shown == self.ends.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveals_whole_unicode_words_and_preserves_every_separator() {
        let text = "  Привет,  Алфе!\n\nТочность ≈ 110% 🎯\n";
        let mut words = Words::new(text);
        assert_eq!(words.advance(), "  Привет,");
        assert_eq!(words.advance(), "  Привет,  Алфе!");
        assert_eq!(words.advance(), "  Привет,  Алфе!\n\nТочность");
        while !words.done() {
            words.advance();
        }
        assert_eq!(words.advance(), text);
    }

    #[test]
    fn long_replies_reach_the_last_word_within_the_animation_budget() {
        let text = "модуль ".repeat(1200);
        let mut words = Words::new(&text);
        for _ in 0..120 {
            words.advance();
        }
        assert!(words.done());
        assert_eq!(words.advance(), text);
        assert!(Words::new("").done());
    }
}
