//! Offline ranking of already-decoded, displayable text. Does not read images.
#![forbid(unsafe_code)]

use lingua::{Language, LanguageDetector, LanguageDetectorBuilder};

const LANGUAGES: [Language; 11] = [
    Language::English,
    Language::Spanish,
    Language::French,
    Language::Italian,
    Language::German,
    Language::Portuguese,
    Language::Dutch,
    Language::Japanese,
    Language::Russian,
    Language::Chinese,
    Language::Korean,
];
const MAX_CHARS: usize = 4096;
const MIN_LATIN_WORDS: usize = 3;
const MIN_LETTERS: usize = 12;
// Provisional thresholds. Calibrate on held-out games before production.
const MIN_SCORE: f64 = 0.80;
const MIN_MARGIN: f64 = 0.20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    English,
    Other,
    Review,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Ranked,
    InsufficientText,
    LooksTechnical,
    TooLong,
    Ambiguous,
    MissingEnglishEvidence,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Assessment {
    pub verdict: Verdict,
    pub reason: Reason,
    pub best_language: Option<Language>,
    pub best_score: Option<f64>,
    pub margin: Option<f64>,
}
impl Assessment {
    fn review(reason: Reason) -> Self {
        Self {
            verdict: Verdict::Review,
            reason,
            best_language: None,
            best_score: None,
            margin: None,
        }
    }
}

pub struct Detector(LanguageDetector);
impl Default for Detector {
    fn default() -> Self {
        Self(LanguageDetectorBuilder::from_languages(&LANGUAGES).build())
    }
}
impl Detector {
    /// Pass only visible fragments (omit control tokens using the format adapter).
    /// The original text and metadata are not modified.
    pub fn classify(&self, visible: &str) -> Assessment {
        if visible.chars().take(MAX_CHARS + 1).count() > MAX_CHARS {
            return Assessment::review(Reason::TooLong);
        }
        let visible = visible.trim();
        if visible
            .chars()
            .any(|c| c.is_control() && !c.is_whitespace())
            || looks_technical(visible)
        {
            return Assessment::review(Reason::LooksTechnical);
        }
        let letter_count = visible.chars().filter(|c| c.is_alphabetic()).count();
        let words: Vec<_> = visible
            .split(|c: char| !c.is_alphabetic())
            .filter(|s| !s.is_empty())
            .collect();
        let has_cjk = visible.chars().any(|c| {
            matches!(
                c,
                '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' |
                '\u{ac00}'..='\u{d7a3}' | '\u{ff66}'..='\u{ff9d}'
            )
        });
        if letter_count < MIN_LETTERS || (!has_cjk && words.len() < MIN_LATIN_WORDS) {
            return Assessment::review(Reason::InsufficientText);
        }
        let scores = self.0.compute_language_confidence_values(visible);
        let Some((best, score)) = scores.first().copied() else {
            return Assessment::review(Reason::Ambiguous);
        };
        let margin = score - scores.get(1).map_or(0.0, |(_, value)| *value);
        let (verdict, reason) = if score < MIN_SCORE || margin < MIN_MARGIN {
            (Verdict::Review, Reason::Ambiguous)
        } else if best != Language::English {
            (Verdict::Other, Reason::Ranked)
        } else if english_evidence(&words, has_cjk) {
            (Verdict::English, Reason::Ranked)
        } else {
            (Verdict::Review, Reason::MissingEnglishEvidence)
        };
        Assessment {
            verdict,
            reason,
            best_language: Some(best),
            best_score: Some(score),
            margin: Some(margin),
        }
    }
}

fn looks_technical(text: &str) -> bool {
    let chunks = text.split_whitespace();
    for token in chunks {
        // Count only reliable markers, not normal dialogue punctuation.
        if token.starts_with("http://")
            || token.starts_with("https://")
            || token.contains('\\')
            || token.contains('_')
            || token.contains('/')
            || (token.len() >= 8 && token.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return true;
        }
    }
    false
}

fn english_evidence(words: &[&str], has_cjk: bool) -> bool {
    // A conservative veto, not a standalone classifier.
    !has_cjk
        && words.iter().any(|word| {
            matches!(
                word.to_ascii_lowercase().as_str(),
                "the"
                    | "you"
                    | "your"
                    | "this"
                    | "that"
                    | "have"
                    | "with"
                    | "will"
                    | "would"
                    | "from"
                    | "they"
                    | "there"
                    | "please"
                    | "until"
                    | "before"
                    | "after"
                    | "should"
                    | "my"
                    | "of"
                    | "and"
                    | "are"
                    | "can"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::OnceLock;

    fn detector() -> &'static Detector {
        static D: OnceLock<Detector> = OnceLock::new();
        D.get_or_init(Detector::default)
    }

    #[test]
    fn ambiguous_menu_items_and_technical_strings_abstain() {
        for s in [
            "OK",
            "No",
            "Save",
            "New Game",
            "00A1C2F3",
            "/PSP_GAME/SYSDIR",
            "ID_UI_START",
            "",
        ] {
            assert_eq!(detector().classify(s).verdict, Verdict::Review, "{s}");
        }
        assert_eq!(
            detector().classify(&"a".repeat(4097)).reason,
            Reason::TooLong
        );
    }

    #[test]
    fn accepts_clear_english_dialogue() {
        let s = "Please wait here until the guard returns with your map.";
        assert_eq!(detector().classify(s).verdict, Verdict::English, "{s}");
    }

    #[test]
    fn contrasting_languages_are_not_english() {
        for s in [
            "Debes esperar aquí hasta que el guardia regrese con tu mapa.",
            "Bitte warte hier, bis die Wache mit deiner Karte zurückkommt.",
            "Attendez ici jusqu’au retour du garde avec votre carte.",
            "番人があなたの地図を持って戻るまでここで待ってください。",
        ] {
            assert_ne!(detector().classify(s).verdict, Verdict::English, "{s}");
        }
    }
}
