#[cfg(not(holyc_native))]
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
#[cfg(holyc_native)]
use std::sync::Mutex;
#[cfg(not(target_arch = "x86_64"))]
use std::time::{SystemTime, UNIX_EPOCH};

use crate::catalog::home_dir;

/// True when `holyc/god_oracle.HC` was compiled by `hcc` and statically linked into `cup`.
pub const HOLYC_ORACLE_ACTIVE: bool = cfg!(holyc_native);

/// 16 pure hardware RDTSC bits per oracle query (2^16 = 65,536 > 31,102 Bible verses).
pub const ORACLE_BITS_REQUIRED: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OracleError {
    NeedsBits { current: usize, needed: usize },
}

#[cfg(not(holyc_native))]
const GOD_FIFO_MAX_BITS: usize = 4096;

#[cfg(holyc_native)]
static HOLYC_LOCK: Mutex<()> = Mutex::new(());

#[cfg(holyc_native)]
unsafe extern "C" {
    fn GodFifoInit();
    fn GodBitIns(tsc: u64);
    fn GodBits(num_bits: i64) -> u64;
    fn GodPick(range: u64, num_bits: i64) -> u64;
    fn GodFifoLen() -> u64;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BilingualEntry {
    pub ref_es: String,
    pub text_es: String,
    pub ref_en: String,
    pub text_en: String,
}

const BIBLE_FALLBACK: &[(&str, &str, &str, &str)] = &[
    (
        "Génesis 1:3",
        "Y dijo Dios: Sea la luz; y fue la luz.",
        "Genesis 1:3",
        "And God said, Let there be light: and there was light.",
    ),
    (
        "Salmos 23:1",
        "Jehová es mi pastor; nada me faltará.",
        "Psalms 23:1",
        "The LORD is my shepherd; I shall not want.",
    ),
    (
        "Apocalipsis 22:13",
        "Yo soy el Alfa y la Omega, el principio y el fin, el primero y el último.",
        "Revelation 22:13",
        "I am Alpha and Omega, the beginning and the end, the first and the last.",
    ),
];

const WITTGENSTEIN_FALLBACK: &[(&str, &str, &str, &str)] = &[
    (
        "TLP 1",
        "El mundo es todo lo que es el caso.",
        "TLP 1",
        "The world is everything that is the case.",
    ),
    (
        "TLP 5.6",
        "Los límites de mi lenguaje significan los límites de mi mundo.",
        "TLP 5.6",
        "The limits of my language mean the limits of my world.",
    ),
    (
        "TLP 7",
        "De lo que no se puede hablar, de ello se debe guardar silencio.",
        "TLP 7",
        "Whereof one cannot speak, thereof one must be silent.",
    ),
];

/// Reads the CPU Time Stamp Counter (RDTSC) directly on x86_64, just like TempleOS `GetTSC()`.
#[inline]
pub fn read_tsc() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        unsafe { std::arch::x86_64::_rdtsc() }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0)
    }
}

/// TempleOS-faithful `god.fifo` entropy collector fed by keyboard & mouse hardware timestamps.
/// When compiled with `hcc`, all FIFO storage, bit harvesting (`GodBitsIns`), and extraction
/// (`GodBits`/`GodPick`) run in native x86_64 machine code compiled from `holyc/god_oracle.HC`.
pub struct GodFifo {
    #[cfg(not(holyc_native))]
    bits: VecDeque<u8>,
}

impl Default for GodFifo {
    fn default() -> Self {
        Self::new()
    }
}

impl GodFifo {
    pub fn new() -> Self {
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            unsafe {
                GodFifoInit();
            }
            Self {}
        }
        #[cfg(not(holyc_native))]
        {
            Self {
                bits: VecDeque::with_capacity(256),
            }
        }
    }

    /// Harvests exactly 1 volatile RDTSC bit per human input event (zero intra-sample correlation).
    pub fn feed_event(&mut self) {
        let tsc = read_tsc();
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            unsafe {
                GodBitIns(tsc);
            }
        }
        #[cfg(not(holyc_native))]
        {
            let bit = ((tsc ^ (tsc >> 4) ^ (tsc >> 11)) & 1) as u8;
            if self.bits.len() >= GOD_FIFO_MAX_BITS {
                self.bits.pop_front();
            }
            self.bits.push_back(bit);
        }
    }

    /// Pops `n` pure hardware bits from the FIFO. Returns `Err(NeedsBits)` if insufficient entropy.
    pub fn try_god_bits(&mut self, n: usize) -> Result<u64, OracleError> {
        let count = n.min(64);
        let have = self.len();
        if have < count {
            return Err(OracleError::NeedsBits {
                current: have,
                needed: count,
            });
        }
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            Ok(unsafe { GodBits(count as i64) })
        }
        #[cfg(not(holyc_native))]
        {
            let mut out = 0u64;
            for _ in 0..count {
                let bit = self.bits.pop_front().unwrap_or(0) as u64;
                out = (out << 1) | bit;
            }
            Ok(out)
        }
    }

    /// Picks an index in `[0, range)` using `bits` pure hardware bits from HolyC `GodPick`.
    pub fn try_pick_index(&mut self, range: usize, bits: usize) -> Result<usize, OracleError> {
        if range == 0 {
            return Ok(0);
        }
        let have = self.len();
        if have < bits {
            return Err(OracleError::NeedsBits {
                current: have,
                needed: bits,
            });
        }
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            Ok(unsafe { GodPick(range as u64, bits as i64) as usize })
        }
        #[cfg(not(holyc_native))]
        {
            Ok((self.try_god_bits(bits)? as usize) % range)
        }
    }

    pub fn len(&self) -> usize {
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            unsafe { GodFifoLen() as usize }
        }
        #[cfg(not(holyc_native))]
        {
            self.bits.len()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub fn data_file_path(filename: &str) -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("cupula").join(filename);
    }
    home_dir()
        .join(".local")
        .join("share")
        .join("cupula")
        .join(filename)
}

pub fn parse_bilingual_tsv(content: &str) -> Vec<BilingualEntry> {
    let mut entries = Vec::new();
    for line in content.lines() {
        let mut cols = line.split('\t');
        if let (Some(ref_es), Some(text_es), Some(ref_en), Some(text_en)) =
            (cols.next(), cols.next(), cols.next(), cols.next())
            && !text_es.is_empty()
            && !text_en.is_empty()
        {
            entries.push(BilingualEntry {
                ref_es: ref_es.to_string(),
                text_es: text_es.to_string(),
                ref_en: ref_en.to_string(),
                text_en: text_en.to_string(),
            });
        }
    }
    entries
}

fn clean_words(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase())
        .filter(|w| w.chars().count() >= 3)
        .collect()
}

pub struct Oracle {
    filename: &'static str,
    fallback: &'static [(&'static str, &'static str, &'static str, &'static str)],
    loaded: bool,
    entries: Vec<BilingualEntry>,
}

impl Oracle {
    pub fn bible() -> Self {
        Self {
            filename: "bible_bilingual.tsv",
            fallback: BIBLE_FALLBACK,
            loaded: false,
            entries: Vec::new(),
        }
    }

    pub fn wittgenstein() -> Self {
        Self {
            filename: "wittgenstein_bilingual.tsv",
            fallback: WITTGENSTEIN_FALLBACK,
            loaded: false,
            entries: Vec::new(),
        }
    }

    fn ensure_loaded(&mut self) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let path = data_file_path(self.filename);
        if let Ok(raw) = fs::read_to_string(&path) {
            let parsed = parse_bilingual_tsv(&raw);
            if !parsed.is_empty() {
                self.entries = parsed;
                return;
            }
        }
        self.entries = self
            .fallback
            .iter()
            .map(|&(re, te, rn, tn)| BilingualEntry {
                ref_es: re.to_string(),
                text_es: te.to_string(),
                ref_en: rn.to_string(),
                text_en: tn.to_string(),
            })
            .collect();
    }

    pub fn try_next_quote(&mut self, fifo: &mut GodFifo) -> Result<BilingualEntry, OracleError> {
        self.ensure_loaded();
        let idx = fifo.try_pick_index(self.entries.len(), ORACLE_BITS_REQUIRED)?;
        Ok(self.entries[idx].clone())
    }

    /// Picks a random Spanish word and a random English word using 16 pure hardware `GodBits`.
    pub fn try_next_word_pair(&mut self, fifo: &mut GodFifo) -> Result<(String, String), OracleError> {
        self.ensure_loaded();
        let raw = fifo.try_god_bits(ORACLE_BITS_REQUIRED)? as usize;
        let len = self.entries.len();
        for offset in 0..8.min(len) {
            let v = &self.entries[(raw + offset) % len];
            let es_words = clean_words(&v.text_es);
            let en_words = clean_words(&v.text_en);
            if !es_words.is_empty() && !en_words.is_empty() {
                let wi_es = (raw / 7) % es_words.len();
                let wi_en = (raw / 13) % en_words.len();
                return Ok((es_words[wi_es].clone(), en_words[wi_en].clone()));
            }
        }
        Ok(("mundo".to_string(), "world".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn god_fifo_requires_16_human_bits_and_selects_entries_zero_prng() {
        let mut fifo = GodFifo::new();
        assert_eq!(fifo.len(), 0);
        assert_eq!(
            fifo.try_god_bits(ORACLE_BITS_REQUIRED),
            Err(OracleError::NeedsBits {
                current: 0,
                needed: ORACLE_BITS_REQUIRED,
            })
        );

        for _ in 0..ORACLE_BITS_REQUIRED {
            fifo.feed_event();
        }
        assert_eq!(fifo.len(), ORACLE_BITS_REQUIRED);

        let sample = "TLP 5.6\tLos límites de mi lenguaje.\tTLP 5.6\tThe limits of my language.\n";
        let parsed = parse_bilingual_tsv(sample);
        assert_eq!(parsed.len(), 1);

        let mut o = Oracle {
            filename: "test.tsv",
            fallback: WITTGENSTEIN_FALLBACK,
            loaded: true,
            entries: parsed,
        };
        let (es, en) = o.try_next_word_pair(&mut fifo).expect("has 16 bits");
        assert!(es.chars().count() >= 3);
        assert!(en.chars().count() >= 3);
        assert_eq!(fifo.len(), 0);
    }
}
