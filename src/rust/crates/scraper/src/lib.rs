//! Núcleo de ROMKit Scraper: puerto de `scraper_core.py` y `scraper_config.py` de la
//! edición Base (Python 3.13, ya retirada).
//!
//! Las reglas reproducen la semántica exacta de Python de la que dependen las
//! decisiones: `str.casefold`, NFKD, `\w`, `difflib.SequenceMatcher`,
//! `urllib.parse`, `html.parser`, `xml.etree.ElementTree` y `pathlib` en Windows.
//! `tests/parity/reference/scraper-corpus.json`, generado por Base, lo comprueba.

pub mod config;
pub mod difflib;
pub mod export;
pub mod matching;
pub mod migrate;
pub mod pypath;
pub mod sources;
pub mod urls;
pub mod xml;

pub use export::{Export, FRONTENDS};
pub use sources::Candidate;
