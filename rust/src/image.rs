//! Image pieces shared by the backend: read-only data, writable state and the linked artifact.

use std::collections::BTreeMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::rc::Rc;

/// Word-wise Fx-style hasher for compiler-internal maps: label names,
/// function and symbol tables are short strings and never attacker-controlled,
/// and hashing 8 bytes per multiply beats byte-at-a-time FNV-1a across the
/// tens of thousands of lookups per compile.
#[derive(Default)]
pub struct FnvHasher(u64);

const FX_K: u64 = 0x517c_c1b7_2722_0a95;

#[inline]
fn fx_mix(hash: u64, word: u64) -> u64 {
    (hash.rotate_left(5) ^ word).wrapping_mul(FX_K)
}

impl Hasher for FnvHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, mut bytes: &[u8]) {
        let mut hash = self.0;
        while bytes.len() >= 8 {
            let word = u64::from_ne_bytes(bytes[..8].try_into().unwrap());
            hash = fx_mix(hash, word);
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            let word = u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64;
            hash = fx_mix(hash, word);
            bytes = &bytes[4..];
        }
        if bytes.len() >= 2 {
            let word = u16::from_ne_bytes(bytes[..2].try_into().unwrap()) as u64;
            hash = fx_mix(hash, word);
            bytes = &bytes[2..];
        }
        if let Some(&byte) = bytes.first() {
            hash = fx_mix(hash, byte as u64);
        }
        self.0 = hash;
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.0 = fx_mix(self.0, i as u64);
    }

    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.0 = fx_mix(self.0, i as u64);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.0 = fx_mix(self.0, i as u64);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.0 = fx_mix(self.0, i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.0 = fx_mix(self.0, i as u64);
    }
}

pub type FastMap<K, V> = std::collections::HashMap<K, V, BuildHasherDefault<FnvHasher>>;

/// Compact linear-scan map backed by `Vec<(K, V)>` for small per-function
/// tables (typically 0-4 entries): zero heap allocation when empty and avoids
/// BTreeMap monomorphization bloat.
#[derive(Clone)]
pub(crate) struct SmallMap<K, V>(Vec<(K, V)>);

impl<K, V> Default for SmallMap<K, V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq, V> SmallMap<K, V> {
    #[inline]
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[inline]
    pub(crate) fn get(&self, key: &K) -> Option<&V> {
        for (k, v) in &self.0 {
            if k == key {
                return Some(v);
            }
        }
        None
    }

    #[inline]
    pub(crate) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        for (k, v) in &mut self.0 {
            if k == key {
                return Some(v);
            }
        }
        None
    }

    #[inline]
    pub(crate) fn contains_key(&self, key: &K) -> bool {
        self.get(key).is_some()
    }

    #[inline]
    pub(crate) fn insert(&mut self, key: K, value: V) {
        for (k, v) in &mut self.0 {
            if *k == key {
                *v = value;
                return;
            }
        }
        self.0.push((key, value));
    }

    #[inline]
    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        for idx in 0..self.0.len() {
            if self.0[idx].0 == *key {
                return Some(self.0.swap_remove(idx).1);
            }
        }
        None
    }

    #[inline]
    pub(crate) fn retain(&mut self, mut predicate: impl FnMut(&K, &mut V) -> bool) {
        self.0.retain_mut(|(k, v)| predicate(k, v));
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    #[inline]
    pub(crate) fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }
}

impl<'a, K, V> IntoIterator for &'a SmallMap<K, V> {
    type Item = &'a (K, V);
    type IntoIter = std::slice::Iter<'a, (K, V)>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<K: PartialEq, V> std::iter::FromIterator<(K, V)> for SmallMap<K, V> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(iter: T) -> Self {
        let mut map = Self::new();
        for (k, v) in iter {
            map.insert(k, v);
        }
        map
    }
}

/// Inline bitset for dense non-negative frame slot indices (0..63 in one u64,
/// spilling to Vec<u64> for larger frames). Replaces BTreeSet<i64> to eliminate
/// per-function heap allocations and O(log N) probes.
#[derive(Default, Clone)]
pub(crate) struct SlotSet {
    low: u64,
    high: Vec<u64>,
}

impl SlotSet {
    #[inline]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub(crate) fn insert(&mut self, slot: i64) {
        if slot < -1 {
            return;
        }
        let idx = (slot + 1) as usize;
        if idx < 64 {
            self.low |= 1u64 << idx;
        } else {
            let word = (idx - 64) / 64;
            if word >= self.high.len() {
                self.high.resize(word + 1, 0);
            }
            self.high[word] |= 1u64 << ((idx - 64) & 63);
        }
    }

    #[inline]
    pub(crate) fn remove(&mut self, slot: &i64) {
        if *slot < -1 {
            return;
        }
        let idx = (*slot + 1) as usize;
        if idx < 64 {
            self.low &= !(1u64 << idx);
        } else {
            let word = (idx - 64) / 64;
            if let Some(entry) = self.high.get_mut(word) {
                *entry &= !(1u64 << ((idx - 64) & 63));
            }
        }
    }

    #[inline]
    pub(crate) fn contains(&self, slot: &i64) -> bool {
        if *slot < -1 {
            return false;
        }
        let idx = (*slot + 1) as usize;
        if idx < 64 {
            (self.low >> idx) & 1 != 0
        } else {
            let word = (idx - 64) / 64;
            self.high
                .get(word)
                .is_some_and(|w| (*w >> ((idx - 64) & 63)) & 1 != 0)
        }
    }

    #[inline]
    pub(crate) fn any(&self, mut predicate: impl FnMut(i64) -> bool) -> bool {
        let mut word = self.low;
        while word != 0 {
            let bit = word.trailing_zeros() as i64;
            if predicate(bit - 1) {
                return true;
            }
            word &= word - 1;
        }
        for (index, &bits) in self.high.iter().enumerate() {
            let mut word = bits;
            let base = ((index + 1) * 64) as i64 - 1;
            while word != 0 {
                let bit = word.trailing_zeros() as i64;
                if predicate(base + bit) {
                    return true;
                }
                word &= word - 1;
            }
        }
        false
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        self.low.count_ones() as usize
            + self.high.iter().map(|w| w.count_ones() as usize).sum::<usize>()
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.low == 0 && self.high.iter().all(|&w| w == 0)
    }

    #[inline]
    pub(crate) fn clear(&mut self) {
        self.low = 0;
        self.high.clear();
    }
}

impl std::iter::FromIterator<i64> for SlotSet {
    fn from_iter<T: IntoIterator<Item = i64>>(iter: T) -> Self {
        let mut set = Self::default();
        for slot in iter {
            set.insert(slot);
        }
        set
    }
}

/// The default DLL: an `extern` without a qualifier imports from here.
pub const IMPORT_DLL: &str = "kernel32.dll";

/// The label of the entry stub.
pub const ENTRY_LABEL: &str = "cairn.entry";

/// The imported functions, in IAT order.
pub const IMPORTS: &[&str] = &[
    "GetStdHandle",
    "WriteFile",
    "ReadFile",
    "GetCommandLineA",
    "ExitProcess",
];

/// One imported function: the DLL it comes from and its name there (ADR-613).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub dll: String,
    pub name: String,
}

impl Import {
    /// An import from an explicitly named DLL.
    pub fn new(dll: &str, name: &str) -> Self {
        Self { dll: dll.to_string(), name: name.to_string() }
    }

    /// An import from the default DLL.
    pub fn kernel32(name: &str) -> Self {
        Self::new(IMPORT_DLL, name)
    }
}

/// The linker name of one import address table slot.
pub fn iat_label(function: &str) -> String {
    iat_label_for(IMPORT_DLL, function)
}

/// The slot label for an import from a named DLL. The kernel32 form keeps the
/// legacy `iat.<name>` spelling; any other DLL is lower-cased into the label
/// so the same function name imported from two DLLs cannot alias one slot.
pub fn iat_label_for(dll: &str, function: &str) -> String {
    let mut label = String::with_capacity(4 + function.len()
        + if dll.eq_ignore_ascii_case(IMPORT_DLL) { 0 } else { dll.len() + 1 });
    label.push_str("iat.");
    if !dll.eq_ignore_ascii_case(IMPORT_DLL) {
        label.push_str(&dll.to_ascii_lowercase());
        label.push('!');
    }
    label.push_str(function);
    label
}

fn align_buffer(data: &mut Vec<u8>, boundary: usize) {
    assert!(boundary > 0, "alignment boundary must be positive");
    let padding = (data.len().wrapping_neg()) % boundary;
    data.resize(data.len() + padding, 0);
}

/// A byte blob with named offsets, placed in the `.rdata` section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadOnlyData {
    pub data: Vec<u8>,
    pub labels: BTreeMap<String, usize>,
}

impl ReadOnlyData {
    pub fn label(&mut self, name: &str) {
        assert!(!self.labels.contains_key(name), "duplicate rodata label {}", name);
        self.labels.insert(name.to_string(), self.data.len());
    }

    pub fn add(&mut self, name: &str, payload: &[u8]) {
        self.label(name);
        self.data.extend_from_slice(payload);
    }

    pub fn align(&mut self, boundary: usize) {
        align_buffer(&mut self.data, boundary);
    }
}

/// A byte blob with named offsets, placed after the IAT in the writable `.data`.
/// `size` tracks the logical reservation (most of it BSS zero bytes) while
/// `data` holds only explicitly initialized bytes, so reserving the 16 MiB
/// arena does not allocate or zero its 16 MiB on the compile path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WritableData {
    pub data: Vec<u8>,
    pub labels: BTreeMap<String, usize>,
    size: usize,
}

impl WritableData {
    pub fn len(&self) -> usize {
        self.size
    }

    pub fn is_empty(&self) -> bool {
        self.size == 0
    }

    pub fn label(&mut self, name: &str) {
        assert!(!self.labels.contains_key(name), "duplicate writable-data label {}", name);
        self.labels.insert(name.to_string(), self.size);
    }

    pub fn reserve(&mut self, name: &str, size: usize) {
        assert!(size > 0, "reserved state must be positive");
        self.label(name);
        self.size += size;
    }

    pub fn align(&mut self, boundary: usize) {
        assert!(boundary > 0, "alignment boundary must be positive");
        let padding = (self.size.wrapping_neg()) % boundary;
        self.size += padding;
        if self.data.len() < self.size {
            self.data.resize(self.size, 0);
        }
    }
}

/// One function in the `--debug-info` side-car line map (ADR-748): its
/// name, source base name, declaration line, assembler label, `.text`
/// offset and byte size (up to the next function label or the end of
/// `.text`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugFunction {
    pub name: String,
    pub file: String,
    pub line: u32,
    pub label: String,
    pub offset: usize,
    pub size: usize,
}

/// Everything the PE writer needs: code, fixups, data and the entry label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub text: Vec<u8>,
    /// Logical .text length when the check path does not materialise bytes.
    pub text_size: Option<usize>,
    pub text_labels: FastMap<Rc<str>, usize>,
    /// Text label names in binding order, for stable tie-breaking in listings.
    pub text_label_order: Vec<Rc<str>>,
    pub fixups: Vec<(usize, Rc<str>)>,
    pub rodata: ReadOnlyData,
    pub entry: String,
    /// Imports in declaration order; the PE writer groups them by DLL.
    pub imports: Vec<Import>,
    pub writable: Vec<u8>,
    /// Logical writable segment size including the zero BSS tail. `writable`
    /// holds only the explicitly initialized bytes when the generator runs.
    pub writable_size: usize,
    pub writable_labels: BTreeMap<String, usize>,
    /// Function entries for the `--debug-info` side-car line map (ADR-748);
    /// empty for every default build, so the artifact equality and the
    /// golden outputs stay unchanged.
    pub debug_functions: Vec<DebugFunction>,
}

impl Artifact {
    /// File-backed prefix of the writable segment; the zero tail beyond it is
    /// BSS the loader supplies.
    pub fn writable_file_len(&self) -> usize {
        self.writable.iter().rposition(|byte| *byte != 0).map_or(0, |index| index + 1)
    }

    /// Logical size of the writable segment (initialized bytes plus BSS).
    pub fn writable_len(&self) -> usize {
        self.writable_size.max(self.writable.len())
    }
}
impl Default for Artifact {
    fn default() -> Self {
        Self {
            text: Vec::new(),
            text_size: None,
            text_labels: FastMap::default(),
            text_label_order: Vec::new(),
            fixups: Vec::new(),
            rodata: ReadOnlyData::default(),
            entry: ENTRY_LABEL.to_string(),
            imports: IMPORTS.iter().map(|name| Import::kernel32(name)).collect(),
            writable: Vec::new(),
            writable_size: 0,
            writable_labels: BTreeMap::new(),
            debug_functions: Vec::new(),
        }
    }
}
