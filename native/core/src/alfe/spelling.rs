/// Returns a small spelling distance for token matching.
///
/// Equal tokens always match exactly. For non-equal tokens, this accepts one
/// edit, or two edits when the shorter token has at least nine characters.
/// Only alphabetic tokens written in one common Latin or Cyrillic script are
/// compared.
pub fn typo_distance(typed: &str, expected: &str) -> Option<usize> {
    if typed == expected {
        return Some(0);
    }

    if typed.len() > MAX_CHARS * 4 || expected.len() > MAX_CHARS * 4 {
        return None;
    }
    let typed_len = typed.chars().take(MAX_CHARS + 1).count();
    let expected_len = expected.chars().take(MAX_CHARS + 1).count();
    if typed_len < 4 || expected_len < 4 || typed_len > MAX_CHARS || expected_len > MAX_CHARS {
        return None;
    }

    let limit = if typed_len.min(expected_len) >= 9 {
        2
    } else {
        1
    };
    if typed_len.abs_diff(expected_len) > limit {
        return None;
    }

    let mut typed_chars = ['\0'; MAX_CHARS];
    let mut expected_chars = ['\0'; MAX_CHARS];
    for (slot, ch) in typed_chars.iter_mut().zip(typed.chars()) {
        *slot = ch;
    }
    for (slot, ch) in expected_chars.iter_mut().zip(expected.chars()) {
        *slot = ch;
    }

    let script = token_script(&typed_chars[..typed_len])?;
    if token_script(&expected_chars[..expected_len])? != script {
        return None;
    }

    // Optimal string alignment distance. Three rolling rows keep storage
    // bounded and avoid initializing a full matrix for every candidate.
    let cap = (limit + 1) as u8;
    let mut prevprev = [cap; MAX_CHARS + 1];
    let mut prev = [cap; MAX_CHARS + 1];
    let mut curr = [cap; MAX_CHARS + 1];
    for j in 0..=expected_len {
        prev[j] = j.min(cap as usize) as u8;
    }
    for i in 1..=typed_len {
        curr[0] = i.min(cap as usize) as u8;
        for j in 1..=expected_len {
            let substitution =
                prev[j - 1].saturating_add(u8::from(typed_chars[i - 1] != expected_chars[j - 1]));
            curr[j] = substitution
                .min(prev[j].saturating_add(1))
                .min(curr[j - 1].saturating_add(1))
                .min(cap);
            if i > 1
                && j > 1
                && typed_chars[i - 1] == expected_chars[j - 2]
                && typed_chars[i - 2] == expected_chars[j - 1]
            {
                curr[j] = curr[j].min(prevprev[j - 2].saturating_add(1));
            }
        }
        prevprev = prev;
        prev = curr;
    }

    let distance = prev[expected_len] as usize;
    (distance <= limit).then_some(distance)
}

const MAX_CHARS: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Latin,
    Cyrillic,
}

fn token_script(chars: &[char]) -> Option<Script> {
    let mut found = None;
    for &ch in chars {
        if !ch.is_alphabetic() {
            return None;
        }
        let script = if is_cyrillic(ch) {
            Script::Cyrillic
        } else if is_latin(ch) {
            Script::Latin
        } else {
            return None;
        };
        if found.is_some_and(|prior| prior != script) {
            return None;
        }
        found = Some(script);
    }
    found
}

fn is_cyrillic(ch: char) -> bool {
    matches!(ch as u32,
        0x0400..=0x052F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF |
        0xA640..=0xA69F | 0xFE2E..=0xFE2F)
}

fn is_latin(ch: char) -> bool {
    matches!(ch as u32,
        0x0041..=0x005A | 0x0061..=0x007A | 0x00C0..=0x00D6 |
        0x00D8..=0x00F6 | 0x00F8..=0x02B8 | 0x1D00..=0x1D7F |
        0x1D80..=0x1DBF | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F |
        0xA720..=0xA7FF | 0xAB30..=0xAB6F | 0xFB00..=0xFB06 |
        0xFF21..=0xFF3A | 0xFF41..=0xFF5A | 0x10780..=0x107BF |
        0x1DF00..=0x1DFFF)
}

#[cfg(test)]
mod tests {
    use super::typo_distance;

    #[test]
    fn exact_match_includes_short_and_numeric_tokens() {
        assert_eq!(typo_distance("12", "12"), Some(0));
        assert_eq!(typo_distance("ё", "ё"), Some(0));
    }

    #[test]
    fn accepts_one_edit_and_adjacent_transposition() {
        assert_eq!(typo_distance("котик", "котикс"), Some(1));
        assert_eq!(typo_distance("котик", "ктоик"), Some(1));
        assert_eq!(typo_distance("planet", "planat"), Some(1));
    }

    #[test]
    fn allows_two_edits_only_for_longer_tokens() {
        assert_eq!(typo_distance("abcdefghij", "abxdxfghij"), Some(2));
        assert_eq!(typo_distance("planet", "plxnety"), None);
    }

    #[test]
    fn rejects_short_nonmatches_and_nonalphabetic_tokens() {
        assert_eq!(typo_distance("кот", "код"), None);
        assert_eq!(typo_distance("abcd", "abc1"), None);
        assert_eq!(typo_distance("1234", "1235"), None);
        assert_eq!(typo_distance("abcd", "абсд"), None);
    }

    #[test]
    fn rejects_words_over_length_cap() {
        let long = "a".repeat(49);
        assert_eq!(typo_distance(&long, "a".repeat(48).as_str()), None);
    }

    #[test]
    fn rolling_rows_match_reference_for_short_words_and_transpositions() {
        fn reference(a: &[u8], b: &[u8]) -> usize {
            let mut d = vec![vec![0; b.len() + 1]; a.len() + 1];
            for (i, row) in d.iter_mut().enumerate() {
                row[0] = i;
            }
            for j in 0..=b.len() {
                d[0][j] = j;
            }
            for i in 1..=a.len() {
                for j in 1..=b.len() {
                    d[i][j] = (d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]))
                        .min(d[i - 1][j] + 1)
                        .min(d[i][j - 1] + 1);
                    if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                        d[i][j] = d[i][j].min(d[i - 2][j - 2] + 1);
                    }
                }
            }
            d[a.len()][b.len()]
        }

        let mut words = Vec::new();
        for len in 4..=6 {
            for bits in 0..(1usize << len) {
                let word: String = (0..len)
                    .map(|i| if bits & (1 << i) == 0 { 'a' } else { 'b' })
                    .collect();
                words.push(word);
            }
        }
        for a in &words {
            for b in &words {
                let distance = reference(a.as_bytes(), b.as_bytes());
                let limit = if a.len().min(b.len()) >= 9 { 2 } else { 1 };
                let expected = (distance <= limit).then_some(distance);
                assert_eq!(typo_distance(a, b), expected, "{a} vs {b}");
            }
        }
    }
}
