//! Phonetic & Aho-Corasick lexicon matcher, multi-format dictionary importer
//! (Sogou `.scel`, Rime `.dict.yaml`, CSV/TSV), and active workspace symbol radar.

pub mod hanzi_pinyin_table;
pub mod importers;
pub mod phonetic;
pub mod streaming_corrector;
pub mod symbol_radar;
pub mod system_discovery;

pub use importers::*;
pub use phonetic::*;
pub use streaming_corrector::*;
pub use symbol_radar::*;
pub use system_discovery::*;
