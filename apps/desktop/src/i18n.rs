//! Generated catalog (`build.rs` runs `rune_i18n::codegen`) plus the app-wide
//! translator. `t!`/`tf!` resolve keys in a `const`, so a typo fails the build.

include!(concat!(env!("OUT_DIR"), "/i18n.rs"));

pub static I18N: rune_i18n::I18n = rune_i18n::I18n::new(&CATALOG);

/// Picks the locale for the stored override or the system preference order.
pub fn negotiate_locale(override_language: Option<&str>) -> usize {
    if let Some(locale) = override_language.and_then(|id| I18N.find_locale(id)) {
        return locale;
    }
    let preferred = rune_i18n::system_languages();
    I18N.negotiate(preferred.iter().map(String::as_str))
}

macro_rules! t {
    ($key:literal) => {{
        const KEY: ::rune_i18n::Key = ::rune_i18n::Key::named($crate::i18n::KEYS, $key);
        $crate::i18n::I18N.text(KEY)
    }};
}
pub(crate) use t;

macro_rules! tf {
    ($key:literal, $args:expr $(,)?) => {{
        const KEY: ::rune_i18n::Key = ::rune_i18n::Key::named($crate::i18n::KEYS, $key);
        $crate::i18n::I18N.format(KEY, $args)
    }};
}
pub(crate) use tf;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn catalog_keys(file: &str) -> BTreeSet<String> {
        let path = format!("{}/i18n/app/{file}", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(path).expect("catalog file");
        let mut keys = BTreeSet::new();
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix('"')
                && let Some(end) = rest.find('"')
            {
                keys.insert(rest[..end].to_owned());
            }
        }
        keys
    }

    #[test]
    fn every_english_key_exists_in_indonesian() {
        assert_eq!(
            catalog_keys("en.json"),
            catalog_keys("id.json"),
            "en/id catalogs diverged"
        );
        assert_eq!(CATALOG.locales().len(), 2);
    }

    #[test]
    fn negotiate_falls_back_to_source_and_honors_override() {
        assert_eq!(negotiate_locale(Some("id")), 1);
        assert_eq!(negotiate_locale(Some("en")), 0);
        assert_eq!(negotiate_locale(Some("xx")), negotiate_locale(None));
    }
}
