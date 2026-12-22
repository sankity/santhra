pub const TRANSLATION_CHUNK_WORDS: usize = 28;

const MIN_INCOMPLETE_WORDS: usize = 3;
const MAX_INCOMPLETE_WORDS: usize = 18;
const SPLIT_WORD_RATIO_TOLERANCE: f32 = 0.18;
const SPLIT_CHAR_RATIO_TOLERANCE: f32 = 0.22;
const MIN_TOTAL_LENGTH_RATIO: f32 = 0.40;
const MAX_TOTAL_LENGTH_RATIO: f32 = 2.50;

const OPENING_WRAP: &[char] = &['"', '\'', '“', '‘', '('];
const CLOSING_WRAP: &[char] = &['"', '\'', '”', '’', ')'];
const CLAUSE_TRIM_END: &[char] = &[
    ',', '.', ';', ':', '!', '?', '।', '—', '–', '"', '\'', '”', '’', ')',
];

struct LangRules {
    subordinators: &'static [&'static str],
    conjunctions: &'static [&'static str],
    abbreviations: &'static [&'static str],
    continuation_reject_openers: &'static [&'static str],
    discourse_openers: &'static [(&'static str, &'static str)],
    question_aux_openers: &'static [(&'static str, &'static [&'static str])],
}

const EMPTY_RULES: LangRules = LangRules {
    subordinators: &[],
    conjunctions: &[],
    abbreviations: &[],
    continuation_reject_openers: &[],
    discourse_openers: &[],
    question_aux_openers: &[],
};

const WHEN_AUXILIARIES: &[&str] = &[
    "did", "do", "does", "is", "are", "was", "were", "will", "would", "can", "could", "should",
    "shall", "has", "have", "had",
];

const EN_RULES: LangRules = LangRules {
    subordinators: &[
        "because", "if", "although", "though", "when", "while", "before", "after", "since",
        "unless", "until", "whereas",
    ],
    conjunctions: &[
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
    ],
    abbreviations: &[
        "dr.", "mr.", "mrs.", "ms.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "e.g.", "i.e.",
        "no.", "a.m.", "p.m.",
    ],
    continuation_reject_openers: &["what", "who", "where", "why", "how", "because", "although"],
    discourse_openers: &[
        ("after", "all"),
        ("after", "that"),
        ("before", "that"),
        ("since", "then"),
        ("if", "so"),
        ("even", "so"),
    ],
    question_aux_openers: &[("when", WHEN_AUXILIARIES)],
};

const ID_RULES: LangRules = LangRules {
    subordinators: &[
        "karena", "jika", "kalau", "meskipun", "walaupun", "ketika", "saat", "sebelum", "setelah",
        "selama", "kecuali",
    ],
    conjunctions: &[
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
    ],
    abbreviations: &[
        "dr.", "prof.", "rp.", "no.", "st.", "dsb.", "dll.", "dkk.", "yth.", "sdr.", "sdri.",
    ],
    continuation_reject_openers: &[
        "apa",
        "siapa",
        "dimana",
        "mengapa",
        "kenapa",
        "bagaimana",
        "karena",
        "meskipun",
        "walaupun",
    ],
    discourse_openers: &[
        ("karena", "itu"),
        ("kalau", "begitu"),
        ("setelah", "itu"),
        ("sebelum", "itu"),
        ("meskipun", "begitu"),
        ("meskipun", "demikian"),
        ("walaupun", "begitu"),
        ("walaupun", "demikian"),
    ],
    question_aux_openers: &[],
};

const LEGACY_EN_ID_RULES: LangRules = LangRules {
    subordinators: &[
        "because", "if", "although", "though", "when", "while", "before", "after", "since",
        "unless", "until", "whereas", "karena", "jika", "kalau", "meskipun", "walaupun", "ketika",
        "saat", "sebelum", "setelah", "selama", "kecuali",
    ],
    conjunctions: &[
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
    ],
    abbreviations: &[
        "dr.", "mr.", "mrs.", "ms.", "prof.", "sr.", "jr.", "st.", "vs.", "etc.", "e.g.", "i.e.",
        "no.", "rp.", "a.m.", "p.m.", "dsb.", "dll.", "dkk.", "yth.", "sdr.", "sdri.",
    ],
    continuation_reject_openers: &[
        "what",
        "who",
        "where",
        "why",
        "how",
        "apa",
        "siapa",
        "dimana",
        "mengapa",
        "kenapa",
        "bagaimana",
        "because",
        "although",
        "karena",
        "meskipun",
        "walaupun",
    ],
    discourse_openers: &[
        ("after", "all"),
        ("after", "that"),
        ("before", "that"),
        ("since", "then"),
        ("if", "so"),
        ("even", "so"),
        ("karena", "itu"),
        ("kalau", "begitu"),
        ("setelah", "itu"),
        ("sebelum", "itu"),
        ("meskipun", "begitu"),
        ("meskipun", "demikian"),
        ("walaupun", "begitu"),
        ("walaupun", "demikian"),
    ],
    question_aux_openers: &[("when", WHEN_AUXILIARIES)],
};

const ES_RULES: LangRules = LangRules {
    subordinators: &[
        "porque", "aunque", "cuando", "mientras", "antes", "después", "desde", "hasta", "si",
        "salvo", "excepto",
    ],
    conjunctions: &[
        "y", "e", "pero", "sino", "o", "u", "porque", "aunque", "mientras", "cuando", "donde",
        "si", "entonces", "además", "luego", "que", "cual",
    ],
    // Intentionally excludes "no." because Spanish "no." ends sentences.
    abbreviations: &[
        "dr.", "dra.", "sr.", "sra.", "srta.", "prof.", "etc.", "ej.", "p.ej.", "núm.", "av.",
        "vs.",
    ],
    continuation_reject_openers: &[
        "qué", "quién", "quiénes", "dónde", "cuándo", "por", "cómo", "cuál", "porque", "aunque",
    ],
    discourse_openers: &[("después", "de"), ("antes", "de"), ("si", "no")],
    question_aux_openers: &[],
};

const FR_RULES: LangRules = LangRules {
    subordinators: &[
        "parce", "puisque", "si", "quand", "lorsque", "pendant", "avant", "après", "depuis",
        "quoique", "tandis", "sauf",
    ],
    // Intentionally excludes "or" to avoid ambiguity with English.
    conjunctions: &[
        "et",
        "mais",
        "ou",
        "donc",
        "car",
        "parce",
        "puisque",
        "quand",
        "lorsque",
        "pendant",
        "si",
        "alors",
        "ensuite",
        "puis",
        "cependant",
        "toutefois",
        "que",
        "qui",
    ],
    abbreviations: &[
        "m.", "mme.", "mlle.", "dr.", "prof.", "etc.", "ex.", "vs.", "st.", "av.",
    ],
    continuation_reject_openers: &[
        "quoi", "qui", "où", "pourquoi", "comment", "quand", "quel", "quelle", "parce", "puisque",
        "quoique",
    ],
    discourse_openers: &[
        ("après", "tout"),
        ("avant", "tout"),
        ("depuis", "lors"),
        ("quand", "même"),
    ],
    question_aux_openers: &[],
};

const DE_RULES: LangRules = LangRules {
    subordinators: &[
        "weil", "da", "wenn", "falls", "obwohl", "obgleich", "während", "bevor", "nachdem", "seit",
        "seitdem", "bis", "sobald", "solange", "sofern", "außer",
    ],
    conjunctions: &[
        "und", "aber", "oder", "denn", "sondern", "weil", "obwohl", "während", "wenn", "falls",
        "bevor", "nachdem", "deshalb", "darum", "jedoch", "dann", "dass", "welche",
    ],
    abbreviations: &[
        "dr.", "prof.", "hr.", "fr.", "usw.", "etc.", "z.b.", "bzw.", "d.h.", "ca.", "nr.", "str.",
        "vs.",
    ],
    continuation_reject_openers: &[
        "was", "wer", "wo", "warum", "wieso", "weshalb", "wie", "wann", "weil", "obwohl",
    ],
    discourse_openers: &[("seit", "dem"), ("wenn", "schon"), ("da", "her")],
    question_aux_openers: &[],
};

const PT_RULES: LangRules = LangRules {
    subordinators: &[
        "porque", "se", "embora", "quando", "enquanto", "antes", "depois", "desde", "até", "caso",
        "salvo", "exceto",
    ],
    conjunctions: &[
        "e", "mas", "porém", "contudo", "ou", "porque", "pois", "embora", "enquanto", "quando",
        "onde", "se", "então", "depois", "logo", "que", "qual",
    ],
    abbreviations: &[
        "dr.", "dra.", "sr.", "sra.", "srta.", "prof.", "etc.", "ex.", "núm.", "av.", "vs.",
    ],
    continuation_reject_openers: &[
        "quem", "onde", "quando", "como", "qual", "quais", "porque", "embora",
    ],
    discourse_openers: &[("depois", "disso"), ("antes", "disso"), ("se", "não")],
    question_aux_openers: &[],
};

const RU_RULES: LangRules = LangRules {
    subordinators: &[
        "потому",
        "если",
        "хотя",
        "когда",
        "пока",
        "перед",
        "после",
        "поскольку",
        "чтобы",
        "прежде",
        "кроме",
    ],
    conjunctions: &[
        "и",
        "а",
        "но",
        "или",
        "однако",
        "потому",
        "поскольку",
        "хотя",
        "когда",
        "пока",
        "если",
        "тогда",
        "потом",
        "затем",
        "поэтому",
        "что",
        "чтобы",
        "который",
    ],
    abbreviations: &[
        "г.",
        "гг.",
        "д.",
        "др.",
        "пр.",
        "т.д.",
        "т.п.",
        "т.е.",
        "проф.",
        "ул.",
        "стр.",
        "руб.",
    ],
    continuation_reject_openers: &[
        "что",
        "кто",
        "где",
        "куда",
        "откуда",
        "почему",
        "зачем",
        "как",
        "когда",
        "какой",
        "потому",
        "хотя",
    ],
    discourse_openers: &[
        ("после", "этого"),
        ("перед", "этим"),
        ("кроме", "того"),
        ("если", "что"),
    ],
    question_aux_openers: &[],
};

const HI_RULES: LangRules = LangRules {
    subordinators: &[
        "क्योंकि",
        "अगर",
        "यदि",
        "हालांकि",
        "यद्यपि",
        "जब",
        "जबकि",
        "जबतक",
        "बल्कि",
        "सिवाय",
    ],
    conjunctions: &[
        "और",
        "तथा",
        "एवं",
        "लेकिन",
        "पर",
        "परंतु",
        "मगर",
        "या",
        "अथवा",
        "क्योंकि",
        "अगर",
        "यदि",
        "हालांकि",
        "जब",
        "जबकि",
        "इसलिए",
        "तो",
        "फिर",
        "कि",
    ],
    abbreviations: &["डॉ.", "प्रो.", "श्री.", "पं.", "इत्यादि.", "आदि."],
    continuation_reject_openers: &[
        "क्या",
        "कौन",
        "कहाँ",
        "कहां",
        "क्यों",
        "कैसे",
        "कब",
        "क्योंकि",
        "हालांकि",
        "यद्यपि",
    ],
    discourse_openers: &[("अगर", "ऐसा"), ("यदि", "ऐसा")],
    question_aux_openers: &[],
};

fn lang_rules(source_lang: &str) -> &'static LangRules {
    let trimmed = source_lang.trim();
    let base = trimmed
        .split(['-', '_'])
        .next()
        .unwrap_or(trimmed)
        .to_ascii_lowercase();
    match base.as_str() {
        "en" => &EN_RULES,
        "id" => &ID_RULES,
        "es" => &ES_RULES,
        "fr" => &FR_RULES,
        "de" => &DE_RULES,
        "pt" => &PT_RULES,
        "ru" => &RU_RULES,
        "hi" => &HI_RULES,
        _ => &EMPTY_RULES,
    }
}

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
    split_for_translation_with_rules(text, TRANSLATION_CHUNK_WORDS, &LEGACY_EN_ID_RULES)
}

pub fn segment_for_translation_for_lang(text: &str, source_lang: &str) -> Vec<String> {
    split_for_translation_with_rules(text, TRANSLATION_CHUNK_WORDS, lang_rules(source_lang))
}

pub fn split_for_translation(text: &str, max_words: usize) -> Vec<String> {
    split_for_translation_with_rules(text, max_words, &LEGACY_EN_ID_RULES)
}

pub fn split_for_translation_for_lang(
    text: &str,
    max_words: usize,
    source_lang: &str,
) -> Vec<String> {
    split_for_translation_with_rules(text, max_words, lang_rules(source_lang))
}

fn split_for_translation_with_rules(
    text: &str,
    max_words: usize,
    rules: &LangRules,
) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if max_words == 0 {
        return vec![trimmed.to_owned()];
    }

    let words: Vec<&str> = trimmed.split_whitespace().collect();
    let mut out = Vec::new();
    if is_cjk_dominant(trimmed) {
        let max_cjk_chars = max_words.saturating_mul(2).max(16);
        split_cjk_for_translation(trimmed, max_cjk_chars, &mut out);
        return out;
    }
    let mut start = 0;
    for idx in 0..words.len() {
        if idx + 1 < words.len() && is_sentence_boundary(words[idx], words[idx + 1], rules) {
            split_long_sentence(&words[start..=idx], max_words, rules, &mut out);
            start = idx + 1;
        }
    }
    split_long_sentence(&words[start..], max_words, rules, &mut out);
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

pub fn has_internal_clause_punct(text: &str) -> bool {
    let stripped = text.trim().trim_end_matches(CLOSING_WRAP);
    let stripped = stripped.strip_suffix([',', ';']).unwrap_or(stripped);
    stripped.contains([',', ';'])
}

pub fn is_incomplete_clause(text: &str) -> bool {
    is_incomplete_clause_with_rules(text, &LEGACY_EN_ID_RULES)
}

pub fn is_incomplete_clause_for_lang(text: &str, source_lang: &str) -> bool {
    is_incomplete_clause_with_rules(text, lang_rules(source_lang))
}

fn is_incomplete_clause_with_rules(text: &str, rules: &LangRules) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || has_internal_clause_punct(trimmed) {
        return false;
    }
    if trimmed
        .trim_end_matches(CLOSING_WRAP)
        .chars()
        .last()
        .is_some_and(|ch| matches!(ch, '.' | '?' | '!' | '…' | '।'))
    {
        return false;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if !(MIN_INCOMPLETE_WORDS..=MAX_INCOMPLETE_WORDS).contains(&words.len()) {
        return false;
    }
    let first = normalize_word(words[0]);
    if rules.subordinators.contains(&first.as_str()) {
        let non_clause_opener = words.get(1).is_some_and(|w| {
            let second = normalize_word(w);
            is_question_aux_opener(rules, &first, &second)
                || is_discourse_opener(rules, &first, &second)
        });
        if !non_clause_opener {
            return true;
        }
    }
    let last = words[words.len() - 1];
    last.trim_end_matches(CLOSING_WRAP).ends_with([',', ';'])
}

pub fn is_contextual_continuation_candidate(text: &str) -> bool {
    is_contextual_continuation_candidate_with_rules(text, &LEGACY_EN_ID_RULES)
}

pub fn is_contextual_continuation_candidate_for_lang(text: &str, source_lang: &str) -> bool {
    is_contextual_continuation_candidate_with_rules(text, lang_rules(source_lang))
}

fn is_contextual_continuation_candidate_with_rules(text: &str, rules: &LangRules) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || has_internal_clause_punct(trimmed) {
        return false;
    }
    if trimmed.trim_end_matches(CLOSING_WRAP).ends_with('?') {
        return false;
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() < 2 {
        return false;
    }
    let first = normalize_word(words[0]);
    !rules.continuation_reject_openers.contains(&first.as_str())
}

pub fn join_incomplete_clause(first: &str, second: &str) -> String {
    let first = first.trim();
    let second = second.trim();
    if first.ends_with([',', ';', ':']) {
        format!("{first} {second}")
    } else {
        format!("{first}, {second}")
    }
}

pub fn split_contextual_translation(
    combined: &str,
    first_source: &str,
    second_source: &str,
) -> Option<(String, String)> {
    let combined = combined.trim();
    let first_source = first_source.trim();
    let second_source = second_source.trim();
    if has_internal_clause_punct(first_source) || has_internal_clause_punct(second_source) {
        return None;
    }
    let first_words = first_source.split_whitespace().count();
    let second_words = second_source.split_whitespace().count();
    let first_chars = first_source.chars().count();
    let second_chars = second_source.chars().count();
    if first_words < 2 || second_words < 2 || first_chars == 0 || second_chars == 0 {
        return None;
    }
    let words: Vec<&str> = combined.split_whitespace().collect();
    if words.len() < 4 {
        return None;
    }
    let total_src_chars = (first_chars + second_chars) as f32;
    let total_tgt_chars = combined.chars().count() as f32;
    let len_ratio = total_tgt_chars / total_src_chars;
    if !(MIN_TOTAL_LENGTH_RATIO..=MAX_TOTAL_LENGTH_RATIO).contains(&len_ratio) {
        return None;
    }
    let all_boundaries: Vec<usize> = (1..words.len())
        .filter(|&i| {
            words[i - 1]
                .trim_end_matches(CLOSING_WRAP)
                .ends_with([',', ';'])
        })
        .collect();
    if all_boundaries.len() != 1 {
        return None;
    }
    let idx = all_boundaries[0];
    if idx < 2
        || words.len() - idx < 2
        || !has_at_least_two_alnum_words(&words[..idx])
        || !has_at_least_two_alnum_words(&words[idx..])
    {
        return None;
    }
    let target_word_ratio = first_words as f32 / (first_words + second_words) as f32;
    let actual_word_ratio = idx as f32 / words.len() as f32;
    if (actual_word_ratio - target_word_ratio).abs() > SPLIT_WORD_RATIO_TOLERANCE {
        return None;
    }
    let left_text = words[..idx].join(" ");
    let right_text = words[idx..].join(" ");
    let target_char_ratio = first_chars as f32 / total_src_chars;
    let actual_char_ratio = left_text.chars().count() as f32
        / (left_text.chars().count() + right_text.chars().count()) as f32;
    if (actual_char_ratio - target_char_ratio).abs() > SPLIT_CHAR_RATIO_TOLERANCE {
        return None;
    }
    Some((left_text, right_text))
}

fn is_question_aux_opener(rules: &LangRules, first: &str, second: &str) -> bool {
    rules
        .question_aux_openers
        .iter()
        .any(|(opener, auxes)| *opener == first && auxes.contains(&second))
}

fn is_discourse_opener(rules: &LangRules, first: &str, second: &str) -> bool {
    rules
        .discourse_openers
        .iter()
        .any(|(a, b)| *a == first && *b == second)
}

fn has_at_least_two_alnum_words(words: &[&str]) -> bool {
    words
        .iter()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count()
        >= 2
}

fn normalize_word(word: &str) -> String {
    word.trim_start_matches(OPENING_WRAP)
        .trim_end_matches(CLAUSE_TRIM_END)
        .to_lowercase()
}

fn is_sentence_boundary(word: &str, next: &str, rules: &LangRules) -> bool {
    let stripped = word.trim_end_matches(CLOSING_WRAP);
    let Some(last) = stripped.chars().last() else {
        return false;
    };
    match last {
        '?' | '!' | '।' => true,
        '…' => starts_sentence(next),
        '.' => {
            if stripped.ends_with("..") {
                return starts_sentence(next);
            }
            let core = stripped.trim_start_matches(OPENING_WRAP).to_lowercase();
            !rules.abbreviations.contains(&core.as_str())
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

fn split_long_sentence(
    mut words: &[&str],
    max_words: usize,
    rules: &LangRules,
    out: &mut Vec<String>,
) {
    while words.len() > max_words {
        let split_at = choose_split(words, max_words, rules);
        out.push(words[..split_at].join(" "));
        words = &words[split_at..];
    }
    if !words.is_empty() {
        out.push(words.join(" "));
    }
}

fn choose_split(words: &[&str], max_words: usize, rules: &LangRules) -> usize {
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
    if let Some(idx) = best_split(conj_lo, hi, target, |i| is_conjunction(words[i], rules)) {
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

fn is_cjk_ideograph_or_kana(ch: char) -> bool {
    matches!(
        ch,
        '\u{4E00}'..='\u{9FFF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{3040}'..='\u{309F}'
            | '\u{30A0}'..='\u{30FF}'
    )
}

fn is_cjk(ch: char) -> bool {
    is_cjk_ideograph_or_kana(ch) || matches!(ch, '\u{3000}'..='\u{303F}' | '\u{FF00}'..='\u{FFEF}')
}

fn is_cjk_dominant(text: &str) -> bool {
    let mut has_cjk_script = false;
    let mut cjk_chars = 0usize;
    let mut non_ws_chars = 0usize;
    for ch in text.chars() {
        if ch.is_whitespace() {
            continue;
        }
        non_ws_chars += 1;
        if is_cjk(ch) {
            cjk_chars += 1;
            if is_cjk_ideograph_or_kana(ch) {
                has_cjk_script = true;
            }
        }
    }
    has_cjk_script && cjk_chars * 2 >= non_ws_chars
}

fn is_cjk_sentence_end(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '!' | '?')
}

fn is_cjk_closing_quote(ch: char) -> bool {
    matches!(ch, '」' | '』' | '”' | '）' | ')' | '"')
}

fn is_cjk_clause_punct(ch: char) -> bool {
    matches!(ch, '，' | '、' | '；' | '：' | ',' | ';')
}

fn trim_char_slice(mut chars: &[char]) -> &[char] {
    while let Some((first, rest)) = chars.split_first() {
        if first.is_whitespace() {
            chars = rest;
        } else {
            break;
        }
    }
    while let Some((last, rest)) = chars.split_last() {
        if last.is_whitespace() {
            chars = rest;
        } else {
            break;
        }
    }
    chars
}

fn split_cjk_for_translation(text: &str, max_cjk_chars: usize, out: &mut Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    let mut start = 0;
    let mut i = 0;
    while i < chars.len() {
        if is_cjk_sentence_end(chars[i]) {
            while i + 1 < chars.len()
                && (is_cjk_sentence_end(chars[i + 1]) || is_cjk_closing_quote(chars[i + 1]))
            {
                i += 1;
            }
            split_long_cjk_sentence(&chars[start..=i], max_cjk_chars, out);
            start = i + 1;
        }
        i += 1;
    }
    if start < chars.len() {
        split_long_cjk_sentence(&chars[start..], max_cjk_chars, out);
    }
}

fn split_long_cjk_sentence(chars: &[char], max_cjk_chars: usize, out: &mut Vec<String>) {
    let mut rest = trim_char_slice(chars);
    while rest.len() > max_cjk_chars {
        let len = rest.len();
        let n_chunks = len.div_ceil(max_cjk_chars);
        let balanced = len.div_ceil(n_chunks);
        let min_side = 8.min(max_cjk_chars / 2).max(1);
        let min_for_count = len.saturating_sub((n_chunks - 1) * max_cjk_chars);
        let lo = min_side.max(min_for_count);
        let hi = max_cjk_chars.min(len.saturating_sub(min_side));
        let split_at =
            best_split(lo, hi, balanced, |i| is_cjk_clause_punct(rest[i - 1])).unwrap_or(balanced);
        let chunk = trim_char_slice(&rest[..split_at]);
        if !chunk.is_empty() {
            out.push(chunk.iter().collect());
        }
        rest = trim_char_slice(&rest[split_at..]);
    }
    if !rest.is_empty() {
        out.push(rest.iter().collect());
    }
}

fn is_conjunction(word: &str, rules: &LangRules) -> bool {
    let core = word
        .trim_start_matches(OPENING_WRAP)
        .trim_end_matches(CLAUSE_TRIM_END)
        .to_lowercase();
    rules.conjunctions.contains(&core.as_str())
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

    #[test]
    fn detects_incomplete_en_and_id_clauses() {
        // Subordinators (EN & ID)
        assert!(is_incomplete_clause("Because the server crashed"));
        assert!(is_incomplete_clause("(When we arrived early"));
        assert!(is_incomplete_clause("Karena hujan turun deras"));
        assert!(is_incomplete_clause("Kalau kita berangkat pagi"));
        assert!(is_incomplete_clause("Meskipun sudah malam"));

        // Trailing comma or semicolon (with optional closing wrap)
        assert!(is_incomplete_clause("we checked the logs,"));
        assert!(is_incomplete_clause("we checked the logs;"));
        assert!(is_incomplete_clause("he said \"wait,\""));

        // Rejects empty, terminal punctuation, colon, out-of-range word counts, and plain clauses
        assert!(!is_incomplete_clause(""));
        assert!(!is_incomplete_clause("   "));
        assert!(!is_incomplete_clause("note the value:"));
        assert!(!is_incomplete_clause("Because it rained."));
        assert!(!is_incomplete_clause("When did you leave?"));
        assert!(!is_incomplete_clause("If only we knew!"));
        assert!(!is_incomplete_clause("Because we waited…"));
        assert!(!is_incomplete_clause("Because we waited.\""));
        assert!(!is_incomplete_clause("because it"));
        assert!(!is_incomplete_clause(
            "because one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen"
        ));
        assert!(!is_incomplete_clause("the meeting started early"));
    }

    #[test]
    fn joins_incomplete_clause_with_single_separator() {
        assert_eq!(
            join_incomplete_clause("  Because it rained ", " we stayed home  "),
            "Because it rained, we stayed home"
        );
        assert_eq!(
            join_incomplete_clause("Because it rained,", "we stayed home"),
            "Because it rained, we stayed home"
        );
        assert_eq!(
            join_incomplete_clause("First part;", "second part"),
            "First part; second part"
        );
        assert_eq!(
            join_incomplete_clause("Remember this:", "always verify"),
            "Remember this: always verify"
        );
    }

    #[test]
    fn splits_contextual_translation_at_single_clause_boundary() {
        assert_eq!(
            split_contextual_translation(
                "Karena servernya mati, kami langsung memuat ulang",
                "Because the server crashed",
                "we reloaded it right away"
            ),
            Some((
                "Karena servernya mati,".into(),
                "kami langsung memuat ulang".into()
            ))
        );

        // Semicolon and closing wrap before split
        assert_eq!(
            split_contextual_translation(
                "dia bilang \"tunggu;\" kita pergi dulu",
                "he said \"wait\"",
                "we leave first"
            ),
            Some(("dia bilang \"tunggu;\"".into(), "kita pergi dulu".into()))
        );
    }

    #[test]
    fn different_source_target_word_ratios() {
        let first = "Because the deployment pipeline failed";
        let second = "we paused the rollout immediately";

        // Moderate EN->ID contraction succeeds within word/char tolerances.
        assert_eq!(
            split_contextual_translation(
                "Karena pipeline gagal, kami langsung hentikan rilis sekarang",
                first,
                second
            ),
            Some((
                "Karena pipeline gagal,".into(),
                "kami langsung hentikan rilis sekarang".into()
            ))
        );

        // Extreme word-ratio distortion is rejected.
        assert_eq!(
            split_contextual_translation(
                "Karena gagal, kami segera menghentikan seluruh proses rilis layanan produksi",
                first,
                second
            ),
            None
        );

        // Balanced word ratio but extreme char-ratio distortion is rejected.
        assert_eq!(
            split_contextual_translation(
                "x y, supercalifragilisticexpialidocious extraordinary",
                "alpha bravo charlie delta",
                "echo foxtrot golf hotel"
            ),
            None
        );
    }

    #[test]
    fn short_contextual_clauses_and_no_one_word_split() {
        assert_eq!(
            split_contextual_translation(
                "karena hujan turun, kami pulang cepat",
                "because it rained",
                "we went home"
            ),
            Some(("karena hujan turun,".into(), "kami pulang cepat".into()))
        );

        // One-word target halves are rejected.
        assert_eq!(
            split_contextual_translation(
                "karena, kami pulang lebih cepat",
                "because it",
                "we went home"
            ),
            None
        );
        assert_eq!(
            split_contextual_translation(
                "karena hujan turun deras, pulang",
                "because it rained",
                "we left"
            ),
            None
        );

        // One-word source halves are rejected.
        assert_eq!(
            split_contextual_translation("karena hujan, kami pulang", "because", "we went home"),
            None
        );
        assert_eq!(
            split_contextual_translation("karena hujan, pulang cepat", "because it rained", "home"),
            None
        );
    }

    #[test]
    fn long_contextual_clauses() {
        let first =
            "Because the production database server unexpectedly ran out of available disk space";
        let second = "the engineering team quickly paused background workers and notified every affected customer service desk";
        assert_eq!(first.split_whitespace().count(), 12);
        assert_eq!(second.split_whitespace().count(), 14);

        let left = "Karena server basis data produksi tiba-tiba kehabisan ruang penyimpanan yang tersedia malam ini,";
        let right = "tim rekayasa segera menghentikan seluruh pekerja latar belakang lalu menghubungi setiap meja layanan pelanggan yang terdampak";
        let combined = format!("{left} {right}");

        assert_eq!(
            split_contextual_translation(&combined, first, second),
            Some((left.into(), right.into()))
        );
    }

    #[test]
    fn clauses_with_internal_punctuation_are_not_joined_or_split() {
        assert!(has_internal_clause_punct("well, we arrived late"));
        assert!(has_internal_clause_punct("first step; second step"));
        assert!(has_internal_clause_punct("double comma,,"));
        assert!(!has_internal_clause_punct("we checked the logs,"));
        assert!(!has_internal_clause_punct("he said \"wait;\""));

        assert!(!is_incomplete_clause(
            "Because, honestly, the server crashed"
        ));
        assert!(!is_incomplete_clause("first step; then we stopped"));
        assert!(!is_incomplete_clause("we checked the logs,,"));

        assert_eq!(
            split_contextual_translation(
                "karena jujur servernya mati, kami langsung memuat ulang",
                "Because, honestly, the server crashed",
                "we reloaded it now"
            ),
            None
        );
        assert_eq!(
            split_contextual_translation(
                "karena servernya mati, kami segera memuat ulang",
                "Because the server crashed",
                "we reloaded, then verified"
            ),
            None
        );
        assert_eq!(
            split_contextual_translation(
                "karena servernya mati, kami segera memuat ulang",
                "Because the server crashed",
                "we reloaded; then verified"
            ),
            None
        );
    }

    #[test]
    fn conjunction_and_preposition_tails_do_not_trigger_contextual_join() {
        for phrase in [
            "We tested the service with",
            "I went to the store and",
            "Kami menguji layanan di",
            "kami pergi ke pasar untuk",
            "this is the file that",
            "the packet arrived from",
            "she looked at the door or",
        ] {
            assert!(
                !is_incomplete_clause(phrase),
                "expected dangling tail not to trigger join: {phrase:?}"
            );
        }
    }

    #[test]
    fn missing_or_multiple_commas_in_target_returns_none() {
        let first = "Because the server crashed";
        let second = "we restarted the service now";

        // Missing comma/semicolon
        assert_eq!(
            split_contextual_translation(
                "karena server mati kami menyalakan layanan sekarang",
                first,
                second
            ),
            None
        );

        // Two or more commas
        assert_eq!(
            split_contextual_translation(
                "karena server mati, kami segera, menyalakan layanan sekarang",
                first,
                second
            ),
            None
        );

        // Truncated output (len_ratio < 0.40)
        assert_eq!(
            split_contextual_translation("mati, ya", first, second),
            None
        );

        // Overlong output (len_ratio > 2.50)
        let bloated = format!(
            "karena {} mati, kami {} layanan",
            "sangat ".repeat(12),
            "menyalakan ".repeat(12)
        );
        assert_eq!(split_contextual_translation(&bloated, first, second), None);
    }

    #[test]
    fn adversarial_dangling_conjunctions_and_prepositions_en_and_id() {
        for phrase in [
            // Dangling EN conjunctions
            "We prepared the release and",
            "The build passed locally but",
            "We can restart now or",
            "We stopped the job because",
            // Dangling ID conjunctions
            "Kami menyiapkan rilis dan",
            "Proses berhasil berjalan tetapi",
            "Kami menghentikan layanan karena",
            "Ini adalah berkas yang",
            // Preposition tails (EN & ID)
            "She forwarded the report to",
            "We tested the service with",
            "The patch was written for",
            "Kami menguji layanan di",
            "Dia mengirim data ke",
            "Kami menyiapkan ini untuk",
        ] {
            assert!(
                !is_incomplete_clause(phrase),
                "expected dangling tail not to trigger incomplete clause: {phrase:?}"
            );
        }
    }

    #[test]
    fn interrogative_when_questions_do_not_trigger_incomplete_clause() {
        for question in [
            "When did the meeting start",
            "When do we ship this",
            "When does the timer reset",
            "When is the release",
            "When are the tests running",
            "When was it deployed",
            "When were the logs rotated",
            "When will the server restart",
            "When would it finish",
            "When can we deploy",
            "When could you review this",
            "When should we roll back",
            "When shall we begin",
            "When has it happened",
            "When have they arrived",
            "When had the backup completed",
            "\"When did the meeting start",
        ] {
            assert!(
                !is_incomplete_clause(question),
                "expected interrogative when-question not to trigger incomplete clause: {question:?}"
            );
        }

        // Genuine subordinate clauses starting with "when" still trigger.
        assert!(is_incomplete_clause("When we arrived early"));
        assert!(is_incomplete_clause("When the server restarts"));
    }

    #[test]
    fn standalone_discourse_openers_do_not_trigger_incomplete_clause() {
        for phrase in [
            // EN
            "After all we tried yesterday",
            "After that we restarted everything",
            "Before that it worked fine",
            "Since then everything works fine",
            "If so we can stop now",
            "Even so it works fine",
            // ID
            "Karena itu kita lanjut saja",
            "Kalau begitu kita mulai sekarang",
            "Setelah itu kami langsung pulang",
            "Sebelum itu dia menunggu lama",
            "Meskipun begitu tetap berjalan baik",
            "Meskipun demikian hasilnya tetap baik",
            "Walaupun begitu kita lanjut saja",
            "Walaupun demikian layanan aman saja",
        ] {
            assert!(
                !is_incomplete_clause(phrase),
                "expected standalone discourse opener not to trigger incomplete clause: {phrase:?}"
            );
        }

        // Explicit trailing comma/semicolon still signals continuation.
        assert!(is_incomplete_clause("Karena itu kita lanjut,"));
        assert!(is_incomplete_clause("After all we tried;"));
    }

    #[test]
    fn abbreviations_and_decimals_in_incomplete_and_segmented_clauses() {
        assert!(!is_incomplete_clause("Because Dr. Smith arrived at 14.00."));
        assert!(is_incomplete_clause("Because Dr. Smith arrived at 14.00"));
        assert_eq!(
            segment_for_translation("Because Dr. Smith arrived at 14.00"),
            vec!["Because Dr. Smith arrived at 14.00"]
        );
    }

    #[test]
    fn contextual_continuation_candidate_filters_questions_and_new_clauses() {
        // Normal continuations
        assert!(is_contextual_continuation_candidate(
            "we had to restart the capture pipeline immediately."
        ));
        assert!(is_contextual_continuation_candidate(
            "kami harus segera memulai ulang layanan perekaman."
        ));
        assert!(is_contextual_continuation_candidate(
            "the new settings will not take effect until a restart."
        ));
        assert!(is_contextual_continuation_candidate("we checked the logs,"));

        // Empty, whitespace, short, internal punctuation, questions, and subordinator openers
        for rejected in [
            "",
            "   \t\n ",
            "restart",
            "is it ready?",
            "he asked \"is it ready?\"",
            "What happened next",
            "Who broke the build",
            "Where did it go",
            "Why did it stop",
            "How does this work",
            "Apa yang terjadi selanjutnya",
            "Siapa yang mengubah konfigurasi",
            "Dimana berkas itu disimpan",
            "Mengapa layanan ini berhenti",
            "Kenapa build ini gagal",
            "Bagaimana cara memperbaiki ini",
            "Because we had already left",
            "Although the server recovered",
            "Karena hujan turun deras",
            "Meskipun sudah diperbaiki",
            "Walaupun hasilnya baik",
            "we restarted, then verified",
            "first step; second step",
        ] {
            assert!(
                !is_contextual_continuation_candidate(rejected),
                "expected continuation candidate to be rejected: {rejected:?}"
            );
        }
    }

    #[test]
    fn split_contextual_translation_rejects_adversarial_inputs() {
        let first = "Because the server crashed";
        let second = "we restarted the service";

        // Empty and whitespace-only outputs
        assert_eq!(split_contextual_translation("", first, second), None);
        assert_eq!(
            split_contextual_translation("   \t\n  ", first, second),
            None
        );

        // Punctuation-only or single-alnum halves
        assert_eq!(
            split_contextual_translation(
                "-- --, kami menyalakan ulang layanan",
                "alpha bravo",
                "we restarted the service"
            ),
            None
        );
        assert_eq!(
            split_contextual_translation(
                "satu --, kami menyalakan ulang",
                "one two",
                "we restarted now"
            ),
            None
        );
        assert_eq!(
            split_contextual_translation(
                "karena server mati, -- --",
                "because server crashed",
                "two three"
            ),
            None
        );
        assert_eq!(
            split_contextual_translation(
                "karena server mati, — ok",
                "because server crashed",
                "two three"
            ),
            None
        );

        // Extreme short and extreme long outputs
        assert_eq!(
            split_contextual_translation("a b, c d", first, second),
            None
        );
        let very_long = format!(
            "{} mati, {} layanan",
            "sangat ".repeat(20),
            "ulang ".repeat(20)
        );
        assert_eq!(
            split_contextual_translation(&very_long, first, second),
            None
        );

        // Sentence reordering causing word/char ratio failure
        assert_eq!(
            split_contextual_translation(
                "kami segera menyalakan kembali seluruh layanan produksi, mati",
                "Because the server crashed abruptly yesterday",
                "it died"
            ),
            None
        );

        // EN↔ID punctuation differences: single semicolon works; missing or mixed comma+semicolon -> None
        assert_eq!(
            split_contextual_translation("Karena server mati; kami ulang layanan", first, second),
            Some(("Karena server mati;".into(), "kami ulang layanan".into()))
        );
        assert_eq!(
            split_contextual_translation("Karena server mati kami ulang layanan", first, second),
            None
        );
        assert_eq!(
            split_contextual_translation("Karena server mati, kami; ulang layanan", first, second),
            None
        );
    }

    #[test]
    fn splits_cjk_sentences_on_fullwidth_punctuation() {
        let zh = "你好世界。今天天气很好！你想去哪里？";
        assert_eq!(
            segment_for_translation(zh),
            vec!["你好世界。", "今天天气很好！", "你想去哪里？"]
        );

        let ja = "こんにちは。「大丈夫ですか？」はい、元気です。";
        assert_eq!(
            segment_for_translation(ja),
            vec!["こんにちは。", "「大丈夫ですか？」", "はい、元気です。"]
        );
    }

    #[test]
    fn splits_long_cjk_sentence_on_clause_punctuation_and_char_budget() {
        let punctuated = "今天的会议讨论了系统的整体架构和未来的扩展计划，然后团队一起确认了下一季度的开发重点，以及各个模块之间如何进行高效协作与测试验证。";
        let chunks = segment_for_translation(punctuated);
        assert!(chunks.len() >= 2, "chunks={chunks:?}");
        assert!(
            chunks[0].ends_with('，'),
            "expected split at CJK comma, got {:?}",
            chunks[0]
        );
        let max_cjk_chars = TRANSLATION_CHUNK_WORDS * 2;
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.chars().count() <= max_cjk_chars),
            "chunks={chunks:?}"
        );
        assert_eq!(chunks.concat(), punctuated);

        let unpunctuated = "这是一个没有标点符号的非常长的中文句子用于测试在没有逗号或者句号的情况下是否能够按照字符数量均衡切分避免超过模型输入长度限制导致翻译质量下降或者被截断丢失重要信息";
        let chunks = segment_for_translation(unpunctuated);
        assert_eq!(chunks.len(), 2, "chunks={chunks:?}");
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.chars().count() <= max_cjk_chars),
            "chunks={chunks:?}"
        );
        assert_eq!(chunks.concat(), unpunctuated);
    }

    #[test]
    fn normalize_source_for_mt_leaves_cjk_and_devanagari_untouched() {
        let zh = "你好世界今天天气真好";
        let ja = "今日はとても良い天気です";
        let hi = "नमस्ते दुनिया आज मौसम अच्छा है";
        assert_eq!(normalize_source_for_mt(zh), zh);
        assert_eq!(normalize_source_for_mt(ja), ja);
        assert_eq!(normalize_source_for_mt(hi), hi);
    }

    #[test]
    fn splits_per_language_conjunctions_and_cjk_for_lang() {
        let cases = [
            (
                "es",
                "estamos revisando todos los registros del servidor principal ahora mismo porque necesitamos confirmar cada detalle técnico antes del cierre",
                "porque ",
            ),
            (
                "fr",
                "nous vérifions tous les journaux du serveur principal maintenant parce qu'il faut confirmer chaque détail technique ce soir",
                "parce ",
            ),
            (
                "de",
                "wir prüfen gerade alle protokolle auf dem zentralen server weil gestern nacht unerwartet ein kritischer fehler aufgetreten ist",
                "weil ",
            ),
            (
                "pt",
                "nós revisamos todos os registros do servidor principal agora mesmo porque precisamos confirmar cada detalhe técnico antes da reunião",
                "porque ",
            ),
            (
                "ru",
                "мы внимательно проверили все журналы основного сервера вчера вечером потому что нужно было быстро найти причину сбоя системы",
                "потому ",
            ),
            (
                "hi",
                "हम लोग आज सुबह मुख्य सर्वर के सभी लॉग क्योंकि हमें कल रात हुई गंभीर तकनीकी खराबी जाननी थी",
                "क्योंकि ",
            ),
        ];

        for (lang, text, expected_prefix) in cases {
            let chunks = split_for_translation_for_lang(text, 12, lang);
            assert_eq!(chunks.len(), 2, "lang={lang} chunks={chunks:?}");
            assert!(
                chunks[1].starts_with(expected_prefix),
                "lang={lang} expected second chunk to start with {expected_prefix:?}, got {:?}",
                chunks[1]
            );
            assert_eq!(chunks.join(" "), text, "lang={lang}");
        }

        // Case-insensitive Cyrillic conjunction split via Unicode to_lowercase().
        let ru_upper = "мы внимательно проверили все журналы основного сервера вчера вечером ПОТОМУ что нужно было быстро найти причину сбоя системы";
        let ru_chunks = split_for_translation_for_lang(ru_upper, 12, "ru");
        assert_eq!(ru_chunks.len(), 2);
        assert!(ru_chunks[1].starts_with("ПОТОМУ "));

        // CJK segmentation still works through _for_lang.
        assert_eq!(
            segment_for_translation_for_lang("你好世界。今天天气很好！", "zh-CN"),
            vec!["你好世界。", "今天天气很好！"]
        );
        assert_eq!(
            segment_for_translation_for_lang("こんにちは。元気ですか？", "ja_JP"),
            vec!["こんにちは。", "元気ですか？"]
        );
    }

    #[test]
    fn preserves_per_language_abbreviations_and_handles_spanish_no_and_hindi_danda() {
        for (lang, text) in [
            ("de", "Das gilt z.B. für Dr. Müller."),
            ("fr", "Mme. Laurent parle avec Dr. Bernard."),
            ("es", "Srta. Gómez llegó temprano hoy."),
            ("ru", "Мы купили книги, журналы и Т.Д. вчера."),
            ("hi", "डॉ. शर्मा कल सुबह आएंगे।"),
        ] {
            assert_eq!(
                segment_for_translation_for_lang(text, lang),
                vec![text],
                "lang={lang}"
            );
        }

        // Spanish "no." ends sentences, whereas English "No." is an abbreviation.
        assert_eq!(
            segment_for_translation_for_lang("Dijo que no. Luego se fue.", "es"),
            vec!["Dijo que no.", "Luego se fue."]
        );
        assert_eq!(
            segment_for_translation_for_lang("Room No. 3 is open.", "en"),
            vec!["Room No. 3 is open."]
        );

        // Hindi danda splits sentences and terminates incomplete clauses.
        assert_eq!(
            segment_for_translation_for_lang("क्योंकि बारिश हो रही थी। हम घर पर रहे।", "hi"),
            vec!["क्योंकि बारिश हो रही थी।", "हम घर पर रहे।"]
        );
        assert!(!is_incomplete_clause_for_lang(
            "क्योंकि बारिश हो रही थी।",
            "hi"
        ));
        assert!(is_incomplete_clause_for_lang("क्योंकि बारिश हो रही थी", "hi"));
    }

    #[test]
    fn per_language_incomplete_and_continuation_rules() {
        for (name, rules) in [
            ("es", &ES_RULES),
            ("fr", &FR_RULES),
            ("de", &DE_RULES),
            ("pt", &PT_RULES),
            ("ru", &RU_RULES),
            ("hi", &HI_RULES),
            ("id", &ID_RULES),
        ] {
            for &(first, _) in rules.discourse_openers {
                assert!(
                    rules.subordinators.contains(&first),
                    "unreachable discourse_opener first={first:?} in {name}"
                );
            }
        }

        for (lang, incomplete, discourse, normal_cont, rejected_cont) in [
            (
                "es",
                "porque el servidor se cayó",
                "después de todo funcionó bien",
                "lo reiniciamos de inmediato",
                "qué pasó después ayer",
            ),
            (
                "fr",
                "parce que le serveur plante",
                "après tout nous avons essayé",
                "nous avons redémarré vite",
                "pourquoi le serveur plante",
            ),
            (
                "de",
                "weil der Server abgestürzt ist",
                "seit dem Tag läuft alles",
                "haben wir ihn neu gestartet",
                "warum der Server abstürzte",
            ),
            (
                "pt",
                "porque o servidor caiu agora",
                "depois disso reiniciamos tudo",
                "reiniciamos o serviço rápido",
                "onde está o registro",
            ),
            (
                "ru",
                "потому что сервер внезапно упал",
                "после этого всё заработало",
                "мы сразу перезапустили службу",
                "почему сервер внезапно упал",
            ),
            (
                "hi",
                "क्योंकि सर्वर अचानक बंद हुआ",
                "अगर ऐसा है तो ठीक",
                "हमने सेवा तुरंत चालू की",
                "क्या यह सेवा चालू हुई",
            ),
        ] {
            let first = normalize_word(discourse.split_whitespace().next().unwrap());
            assert!(
                lang_rules(lang).subordinators.contains(&first.as_str()),
                "discourse test for lang={lang} must start with a subordinator: {discourse:?}"
            );
            assert!(
                is_incomplete_clause_for_lang(incomplete, lang),
                "expected incomplete for lang={lang}: {incomplete:?}"
            );
            assert!(
                !is_incomplete_clause_for_lang(discourse, lang),
                "expected discourse opener rejected for lang={lang}: {discourse:?}"
            );
            assert!(
                is_contextual_continuation_candidate_for_lang(normal_cont, lang),
                "expected continuation accepted for lang={lang}: {normal_cont:?}"
            );
            assert!(
                !is_contextual_continuation_candidate_for_lang(rejected_cont, lang),
                "expected continuation rejected for lang={lang}: {rejected_cont:?}"
            );
        }
    }

    #[test]
    fn isolates_rules_across_languages_and_normalizes_locale_tags() {
        // French "or" must not trigger English conjunction split.
        let or_text = "alpha beta gamma delta epsilon zeta eta or theta iota kappa lambda mu nu xi omicron pi rho";
        let fr_chunks = split_for_translation_for_lang(or_text, 12, "fr");
        assert_eq!(fr_chunks.len(), 2);
        assert!(
            !fr_chunks[1].starts_with("or "),
            "unexpected EN 'or' split in fr: {fr_chunks:?}"
        );
        let en_chunks = split_for_translation_for_lang(or_text, 12, "en-US");
        assert_eq!(en_chunks.len(), 2);
        assert!(en_chunks[1].starts_with("or "));

        // Subordinators do not leak across languages.
        assert!(!is_incomplete_clause_for_lang(
            "because the server crashed",
            "es"
        ));
        assert!(!is_incomplete_clause_for_lang(
            "because the server crashed",
            "fr"
        ));
        assert!(!is_incomplete_clause_for_lang(
            "karena hujan turun deras",
            "en"
        ));
        assert!(is_incomplete_clause_for_lang(
            "because the server crashed",
            "EN_gb"
        ));
        assert!(is_incomplete_clause_for_lang(
            "karena hujan turun deras",
            "id-ID"
        ));
        assert!(!is_incomplete_clause_for_lang(
            "because the server crashed",
            "zh"
        ));
    }
}
