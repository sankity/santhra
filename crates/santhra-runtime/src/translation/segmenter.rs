pub const TRANSLATION_CHUNK_WORDS: usize = 28;

const OPENING_WRAP: &[char] = &['"', '\'', '“', '‘', '('];
const CLOSING_WRAP: &[char] = &['"', '\'', '”', '’', ')'];
const CLAUSE_TRIM_END: &[char] = &[
    ',', '.', ';', ':', '!', '?', '—', '–', '"', '\'', '”', '’', ')',
];

const ABBREVIATIONS: &[&str] = &[
    "dr.", "mr.", "mrs.", "ms.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "e.g.", "i.e.",
    "no.", "rp.", "a.m.", "p.m.",
];

const CONJUNCTIONS: &[&str] = &[
    "and",
    "but",
    "or",
    "so",
    "because",
    "although",
    "though",
    "while",
    "when",
    "where",
    "if",
    "unless",
    "otherwise",
    "however",
    "then",
    "that",
    "which",
    "dan",
    "tetapi",
    "tapi",
    "atau",
    "karena",
    "soalnya",
    "meskipun",
    "walaupun",
    "ketika",
    "saat",
    "sementara",
    "kalau",
    "jika",
    "sehingga",
    "lalu",
    "kemudian",
];

pub fn normalize_source_for_mt(text: &str) -> String {
    let word_count = text.split_whitespace().count();
    let mut letters = 0usize;
    let mut uppercase = 0usize;
    for ch in text.chars() {
        if ch.is_alphabetic() {
            letters += 1;
            if ch.is_uppercase() {
                uppercase += 1;
            }
        }
    }
    if word_count >= 2 && letters >= 8 && uppercase * 10 >= letters * 6 {
        return text.to_lowercase();
    }
    text.to_owned()
}

pub fn segment_for_translation(text: &str) -> Vec<String> {
    split_for_translation(text, TRANSLATION_CHUNK_WORDS)
}

pub fn split_for_translation(text: &str, max_words: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if max_words == 0 {
        return vec![trimmed.to_owned()];
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let mut out = Vec::new();
    let mut start = 0;
    for idx in 0..words.len() {
        if idx + 1 < words.len() && is_sentence_boundary(words[idx], words[idx + 1]) {
            split_long_sentence(&words[start..=idx], max_words, &mut out);
            start = idx + 1;
        }
    }
    split_long_sentence(&words[start..], max_words, &mut out);
    out
}

pub fn normalize_translation(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    let mut previous: Option<char> = None;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if previous == Some(ch) && ch != '.' && matches!(ch, ',' | ';' | '!' | '?' | ':') {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
        previous = Some(ch);
    }
    out
}

fn is_sentence_boundary(word: &str, next: &str) -> bool {
    let stripped = word.trim_end_matches(CLOSING_WRAP);
    let Some(last) = stripped.chars().last() else {
        return false;
    };
    match last {
        '?' | '!' => true,
        '…' => starts_sentence(next),
        '.' => {
            if stripped.ends_with("..") {
                return starts_sentence(next);
            }
            let core = stripped
                .trim_start_matches(OPENING_WRAP)
                .to_ascii_lowercase();
            !ABBREVIATIONS.contains(&core.as_str())
        }
        _ => false,
    }
}

fn starts_sentence(word: &str) -> bool {
    word.trim_start_matches(OPENING_WRAP)
        .chars()
        .next()
        .is_some_and(|ch| ch.is_uppercase())
}

fn split_long_sentence(mut words: &[&str], max_words: usize, out: &mut Vec<String>) {
    while words.len() > max_words {
        let split_at = choose_split(words, max_words);
        out.push(words[..split_at].join(" "));
        words = &words[split_at..];
    }
    if !words.is_empty() {
        out.push(words.join(" "));
    }
}

fn choose_split(words: &[&str], max_words: usize) -> usize {
    let len = words.len();
    let n_chunks = len.div_ceil(max_words);
    let balanced = len.div_ceil(n_chunks);
    let min_side = 5.min(max_words / 2).max(1);
    let min_for_count = len.saturating_sub((n_chunks - 1) * max_words);
    let hi = max_words.min(len.saturating_sub(min_side));
    let target = if n_chunks == 2 {
        balanced
    } else {
        (max_words * 3 / 4).max(balanced)
    };

    let punct_lo = (max_words / 3).max(min_side).max(min_for_count);
    if let Some(idx) = best_split(punct_lo, hi, target, |i| {
        ends_with_clause_punct(words[i - 1])
    }) {
        return idx;
    }

    let conj_lo = (max_words / 2).max(min_side).max(min_for_count);
    if let Some(idx) = best_split(conj_lo, hi, target, |i| is_conjunction(words[i])) {
        return idx;
    }

    balanced
}

fn best_split(
    lo: usize,
    hi: usize,
    target: usize,
    predicate: impl Fn(usize) -> bool,
) -> Option<usize> {
    if lo > hi {
        return None;
    }
    (lo..=hi)
        .filter(|&i| predicate(i))
        .min_by_key(|&i| (i.abs_diff(target), std::cmp::Reverse(i)))
}

fn ends_with_clause_punct(word: &str) -> bool {
    word.trim_end_matches(CLOSING_WRAP)
        .chars()
        .last()
        .is_some_and(|ch| matches!(ch, ',' | ';' | ':' | '—' | '–'))
}

fn is_conjunction(word: &str) -> bool {
    let core = word
        .trim_start_matches(OPENING_WRAP)
        .trim_end_matches(CLAUSE_TRIM_END)
        .to_ascii_lowercase();
    CONJUNCTIONS.contains(&core.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_multiple_sentences_even_when_short() {
        assert_eq!(
            split_for_translation("Hi there? Let's go.", TRANSLATION_CHUNK_WORDS),
            vec!["Hi there?", "Let's go."]
        );
        assert_eq!(
            segment_for_translation(
                "Eh, nanti sore jadi makan bareng nggak? Kalau hujan, kita cari tempat yang dekat stasiun aja biar nggak basah kuyup."
            ),
            vec![
                "Eh, nanti sore jadi makan bareng nggak?",
                "Kalau hujan, kita cari tempat yang dekat stasiun aja biar nggak basah kuyup.",
            ]
        );
    }

    #[test]
    fn handles_closing_quotes_and_parens_at_sentence_end() {
        assert_eq!(
            segment_for_translation("He said \"Stop!\" Then he left."),
            vec!["He said \"Stop!\"", "Then he left."]
        );
        assert_eq!(
            segment_for_translation("(Wait.) Okay then."),
            vec!["(Wait.)", "Okay then."]
        );
    }

    #[test]
    fn preserves_abbreviations_decimals_times_versions_and_mid_clause_ellipsis() {
        let single = "Dr. Smith arrived at 14.00 with v1.0.0.";
        assert_eq!(segment_for_translation(single), vec![single]);

        let abbrevs = "Mr. and Mrs. Lee vs. Prof. Tan, e.g. at 9 a.m. or 5 p.m. for Rp. 10.000, No. 3, etc. are here.";
        assert_eq!(segment_for_translation(abbrevs), vec![abbrevs]);

        assert_eq!(
            segment_for_translation("We use HTTP/2 over TLS 1.3 and pi is 3.14 today."),
            vec!["We use HTTP/2 over TLS 1.3 and pi is 3.14 today."]
        );

        assert_eq!(
            segment_for_translation("Wait... and then we left."),
            vec!["Wait... and then we left."]
        );
        assert_eq!(
            segment_for_translation("Wait... Then we left."),
            vec!["Wait...", "Then we left."]
        );
        assert_eq!(
            segment_for_translation("Satu… dua tiga."),
            vec!["Satu… dua tiga."]
        );
        assert_eq!(
            segment_for_translation("Satu… Dua tiga."),
            vec!["Satu…", "Dua tiga."]
        );
    }

    #[test]
    fn splits_long_punctuated_sentence_at_clause_without_orphan_tail() {
        let text = "When the deployment finished after midnight on Friday morning, the engineers carefully checked every dashboard and log stream to verify latency remained stable across all regions.";
        let chunks = segment_for_translation(text);
        assert_eq!(chunks.len(), 1); // 26 words <= 28

        let longer = "When the deployment finally finished after midnight on Friday morning following a long rollback review, the engineers carefully checked every dashboard and log stream to verify latency remained stable across all production regions worldwide.";
        let chunks = segment_for_translation(longer);
        assert_eq!(chunks.len(), 2);
        assert!(chunks[0].ends_with(','));
        for chunk in &chunks {
            let count = chunk.split_whitespace().count();
            assert!(
                (5..=TRANSLATION_CHUNK_WORDS).contains(&count),
                "chunk={chunk:?} ({count})"
            );
        }
        assert_eq!(chunks.join(" "), longer);
    }

    #[test]
    fn rejects_late_comma_that_would_leave_orphan_tail() {
        // 30 words total, comma only at word 28 (would leave 2-word tail).
        let text = "one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty twentyone twentytwo twentythree twentyfour twentyfive twentysix twentyseven twentyeight, twentynine thirty";
        let chunks = split_for_translation(text, 28);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].split_whitespace().count(), 15);
        assert_eq!(chunks[1].split_whitespace().count(), 15);
    }

    #[test]
    fn splits_long_unpunctuated_en_and_id_speech_at_conjunctions() {
        let en = "we walked through the crowded market looking for fresh vegetables and warm bread because the guests were arriving early in the evening and we had nothing ready to serve on the table tonight";
        let en_chunks = split_for_translation(en, 20);
        assert_eq!(en_chunks.len(), 2);
        assert!(en_chunks[1].starts_with("because "));
        for chunk in &en_chunks {
            let count = chunk.split_whitespace().count();
            assert!((5..=20).contains(&count), "chunk={chunk:?} ({count})");
        }
        assert_eq!(en_chunks.join(" "), en);

        let id = "kami tadi sudah menunggu cukup lama di depan stasiun sambil minum kopi hangat karena kereta dari arah timur mengalami keterlambatan yang cukup parah akibat gangguan sinyal di jalur utama";
        let id_chunks = split_for_translation(id, 20);
        assert_eq!(id_chunks.len(), 2);
        assert!(id_chunks[1].starts_with("karena "));
        for chunk in &id_chunks {
            let count = chunk.split_whitespace().count();
            assert!((5..=20).contains(&count), "chunk={chunk:?} ({count})");
        }
        assert_eq!(id_chunks.join(" "), id);
    }

    #[test]
    fn balances_word_split_without_tiny_tails_and_respects_bound() {
        for total in [21usize, 29, 36, 42, 57, 70] {
            let text = (1..=total)
                .map(|n| format!("w{n}"))
                .collect::<Vec<_>>()
                .join(" ");
            for max_words in [20usize, 28, 30] {
                let chunks = split_for_translation(&text, max_words);
                assert_eq!(chunks.join(" "), text);
                for chunk in &chunks {
                    let count = chunk.split_whitespace().count();
                    assert!(
                        count <= max_words,
                        "total={total} max={max_words} count={count}"
                    );
                    if total > max_words {
                        assert!(
                            count >= 5,
                            "orphan tail for total={total} max={max_words}: {chunks:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn handles_blank_and_zero_max_words() {
        assert!(split_for_translation("   \t\n ", 28).is_empty());
        assert_eq!(split_for_translation("  one two  ", 0), vec!["one two"]);
    }

    #[test]
    fn normalize_source_preserves_acronyms_and_lowercases_all_caps_asr() {
        assert_eq!(normalize_source_for_mt("API"), "API");
        assert_eq!(normalize_source_for_mt("CPU"), "CPU");
        assert_eq!(normalize_source_for_mt("HTTP/2"), "HTTP/2");
        assert_eq!(normalize_source_for_mt("SQL"), "SQL");
        assert_eq!(normalize_source_for_mt("TCP/UDP"), "TCP/UDP");
        assert_eq!(
            normalize_source_for_mt("The Yellow Lamps"),
            "The Yellow Lamps"
        );
        assert_eq!(
            normalize_source_for_mt("THE YELLOW LAMPS WOULD LIGHT UP"),
            "the yellow lamps would light up"
        );
    }
}
