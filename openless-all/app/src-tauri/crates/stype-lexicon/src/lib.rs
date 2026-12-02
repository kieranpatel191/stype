//! Phonetic & Aho-Corasick lexicon matcher, multi-format dictionary importer
//! (Sogou `.scel`, Rime `.dict.yaml`, CSV/TSV), and active workspace symbol radar.

pub mod hanzi_pinyin_table;
pub mod importers;
pub mod phonetic;
pub mod symbol_radar;

pub use importers::*;
pub use phonetic::*;
pub use symbol_radar::*;
