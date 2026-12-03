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

#[cfg(not(holyc_native))]
const GOD_FIFO_MAX_BITS: usize = 4096;

#[cfg(holyc_native)]
static HOLYC_LOCK: Mutex<()> = Mutex::new(());

#[cfg(holyc_native)]
unsafe extern "C" {
    fn GodFifoInit();
    fn GodBitsIns(num_bits: i64, tsc: u64);
    fn GodBits(num_bits: i64, fallback_tsc: u64) -> u64;
    fn GodPick(range: u64, fallback_tsc: u64) -> u64;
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
                GodBitsIns(4, read_tsc());
            }
            Self {}
        }
        #[cfg(not(holyc_native))]
        {
            let mut fifo = Self {
                bits: VecDeque::with_capacity(256),
            };
            fifo.feed_event();
            fifo
        }
    }

    /// Equivalent to TempleOS `GodBitsIns`: harvests low volatile RDTSC bits on each input event.
    pub fn feed_event(&mut self) {
        let tsc = read_tsc();
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            unsafe {
                GodBitsIns(4, tsc);
            }
        }
        #[cfg(not(holyc_native))]
        {
            let sample = tsc ^ (tsc >> 4) ^ (tsc >> 11);
            for shift in 0..4 {
                if self.bits.len() >= GOD_FIFO_MAX_BITS {
                    self.bits.pop_front();
                }
                self.bits.push_back(((sample >> shift) & 1) as u8);
            }
        }
    }

    /// Equivalent to TempleOS `GodBits(n)`: pops `n` bits from the FIFO, falling back to live RDTSC.
    pub fn god_bits(&mut self, n: usize) -> u64 {
        let count = n.min(64);
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            unsafe { GodBits(count as i64, read_tsc()) }
        }
        #[cfg(not(holyc_native))]
        {
            let mut out = 0u64;
            for _ in 0..count {
                let bit = match self.bits.pop_front() {
                    Some(b) => b as u64,
                    None => {
                        let t = read_tsc();
                        (t ^ (t >> 3) ^ (t >> 7)) & 1
                    }
                };
                out = (out << 1) | bit;
            }
            out
        }
    }

    /// Picks an index in `[0, range)` using HolyC `GodPick` (`GodBits(32) % range`).
    pub fn pick_index(&mut self, range: usize) -> usize {
        if range == 0 {
            return 0;
        }
        #[cfg(holyc_native)]
        {
            let _g = HOLYC_LOCK.lock().ok();
            unsafe { GodPick(range as u64, read_tsc()) as usize }
        }
        #[cfg(not(holyc_native))]
        {
            (self.god_bits(32) as usize) % range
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

    pub fn next_quote(&mut self, fifo: &mut GodFifo) -> BilingualEntry {
        self.ensure_loaded();
        let idx = fifo.pick_index(self.entries.len());
        self.entries[idx].clone()
    }

    /// Picks a random Spanish word and a random English word from the same entry using `GodBits`.
    pub fn next_word_pair(&mut self, fifo: &mut GodFifo) -> (String, String) {
        self.ensure_loaded();
        for _ in 0..8 {
            let idx = fifo.pick_index(self.entries.len());
            let v = &self.entries[idx];
            let es_words = clean_words(&v.text_es);
            let en_words = clean_words(&v.text_en);
            if !es_words.is_empty() && !en_words.is_empty() {
                let wi_es = fifo.pick_index(es_words.len());
                let wi_en = fifo.pick_index(en_words.len());
                return (es_words[wi_es].clone(), en_words[wi_en].clone());
            }
        }
        ("mundo".to_string(), "world".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn god_fifo_harvests_tsc_bits_and_selects_entries() {
        let mut fifo = GodFifo::new();
        for _ in 0..10 {
            fifo.feed_event();
        }
        assert!(fifo.len() >= 40);
        let _ = fifo.god_bits(20);

        let sample = "TLP 5.6\tLos límites de mi lenguaje.\tTLP 5.6\tThe limits of my language.\n";
        let parsed = parse_bilingual_tsv(sample);
        assert_eq!(parsed.len(), 1);

        let mut o = Oracle {
            filename: "test.tsv",
            fallback: WITTGENSTEIN_FALLBACK,
            loaded: true,
            entries: parsed,
        };
        let (es, en) = o.next_word_pair(&mut fifo);
        assert!(es.chars().count() >= 3);
        assert!(en.chars().count() >= 3);
    }
}
