//! The TEXT segment: a streaming tokenizer and a compact keyword index.
//!
//! TEXT is scanned in fixed-size chunks and never held in memory as a whole.
//! Keyword names and short values are copied into one string arena. A value
//! longer than the inline limit is recorded only as a byte range in the file
//! and read on demand, so a 340 KB vendor blob costs 24 bytes until someone
//! asks for it.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::error::FcsError;
use crate::source::ReadAt;

/// Bytes read from the file per step while scanning TEXT.
const CHUNK: usize = 64 * 1024;
/// A keyword name longer than this means the segment is not really TEXT.
const MAX_KEY_BYTES: usize = 4096;

/// How delimiters inside TEXT were interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DelimiterMode {
    /// The standard rule: a doubled delimiter is a literal delimiter character.
    Escaped,
    /// Fallback for files that write empty values: every delimiter separates.
    Split,
}

/// One token handed to the sink while scanning.
pub(crate) struct Token<'a> {
    /// Absolute file offset of the token's first byte.
    pub offset: u64,
    /// Length in the file, counting each escaped delimiter as two bytes.
    pub raw_len: u64,
    /// True when the token contains at least one doubled delimiter.
    pub escaped: bool,
    /// Unescaped bytes, or `None` when the token is longer than its cap.
    pub content: Option<&'a [u8]>,
}

struct Pending {
    start: u64,
    raw_len: u64,
    escaped: bool,
    overflow: bool,
    buf: Vec<u8>,
}

impl Pending {
    fn reset(&mut self, start: u64) {
        self.start = start;
        self.raw_len = 0;
        self.escaped = false;
        self.overflow = false;
        self.buf.clear();
    }

    fn extend(&mut self, bytes: &[u8], cap: usize) {
        self.raw_len += bytes.len() as u64;
        if !self.overflow {
            if self.buf.len() + bytes.len() > cap {
                self.overflow = true;
                self.buf.clear();
            } else {
                self.buf.extend_from_slice(bytes);
            }
        }
    }
}

/// Scans the byte range `[begin, end)` as a TEXT segment.
///
/// Calls `sink(is_key, token)` for each token in file order and returns the
/// delimiter byte. Memory use is bounded by `CHUNK` plus the larger cap.
pub(crate) fn scan<S: ReadAt + ?Sized>(
    src: &S,
    begin: u64,
    end: u64,
    mode: DelimiterMode,
    value_cap: usize,
    sink: &mut dyn FnMut(bool, Token<'_>) -> Result<(), FcsError>,
) -> Result<u8, FcsError> {
    if end <= begin {
        return Err(FcsError::BadText("segment is empty".into()));
    }
    let mut first = [0u8; 1];
    src.read_exact_at(begin, &mut first)?;
    let delim = first[0];

    let total = end - begin - 1;
    let mut chunk = vec![0u8; CHUNK.min(usize::try_from(total).unwrap_or(CHUNK)).max(1)];
    let mut pos = begin + 1;
    let mut tok = Pending {
        start: pos,
        raw_len: 0,
        escaped: false,
        overflow: false,
        buf: Vec::new(),
    };
    let mut is_key = true;
    // In escaped mode, a delimiter was seen and the next byte decides whether
    // it ends the token or is the first half of a literal delimiter.
    let mut undecided = false;

    let mut emit = |tok: &Pending, is_key: &mut bool| -> Result<(), FcsError> {
        let token = Token {
            offset: tok.start,
            raw_len: tok.raw_len,
            escaped: tok.escaped,
            content: if tok.overflow { None } else { Some(&tok.buf) },
        };
        let result = sink(*is_key, token);
        *is_key = !*is_key;
        result
    };

    while pos < end {
        let want = usize::try_from(end - pos).unwrap_or(usize::MAX).min(chunk.len());
        src.read_exact_at(pos, &mut chunk[..want])?;
        let bytes = &chunk[..want];
        let mut i = 0usize;
        while i < bytes.len() {
            let cap = if is_key { MAX_KEY_BYTES } else { value_cap };
            if undecided {
                undecided = false;
                if bytes[i] == delim {
                    tok.extend(&[delim], cap);
                    tok.raw_len += 1;
                    tok.escaped = true;
                    i += 1;
                    continue;
                }
                emit(&tok, &mut is_key)?;
                tok.reset(pos + i as u64);
                continue;
            }
            let rest = &bytes[i..];
            match rest.iter().position(|&b| b == delim) {
                None => {
                    tok.extend(rest, cap);
                    i = bytes.len();
                }
                Some(k) => {
                    tok.extend(&rest[..k], cap);
                    i += k + 1;
                    match mode {
                        DelimiterMode::Escaped => undecided = true,
                        DelimiterMode::Split => {
                            emit(&tok, &mut is_key)?;
                            tok.reset(pos + i as u64);
                        }
                    }
                }
            }
        }
        pos += want as u64;
    }
    // A final delimiter closes the last token. A token left open by a missing
    // final delimiter is still delivered.
    if undecided || tok.raw_len > 0 {
        emit(&tok, &mut is_key)?;
    }
    Ok(delim)
}

#[derive(Clone, Copy, Debug)]
enum ValueLoc {
    Inline { start: u32, len: u32 },
    File { offset: u64, len: u64, escaped: bool },
}

#[derive(Clone, Copy, Debug)]
struct Entry {
    key_start: u32,
    key_len: u32,
    value: ValueLoc,
}

/// Things noticed while building the index that may mean the wrong
/// [`DelimiterMode`] was used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ScanIssues {
    pub dangling_key: bool,
    pub empty_key: bool,
    pub key_with_delimiter: bool,
}

impl ScanIssues {
    pub(crate) fn any(&self) -> bool {
        self.dangling_key || self.empty_key || self.key_with_delimiter
    }
}

/// The keywords of one data set, in file order, with case-insensitive lookup.
///
/// Values up to the inline limit are held in memory. Longer values are
/// *deferred*: only their position in the file is kept, and
/// [`crate::FcsFile::keyword`] reads them when asked.
#[derive(Clone, Debug)]
pub struct Keywords {
    arena: String,
    entries: Vec<Entry>,
    /// Entry indices ordered by case-insensitive name, ties in file order.
    sorted: Vec<u32>,
    delimiter: u8,
    mode: DelimiterMode,
}

/// Where a keyword's value lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueRef<'a> {
    /// The value is in memory.
    Inline(&'a str),
    /// The value was left in the file.
    Deferred {
        /// Absolute offset of the value's first byte.
        offset: u64,
        /// Length in the file in bytes.
        len: u64,
        /// True when the stored bytes contain doubled delimiters.
        escaped: bool,
    },
}

/// One keyword, as returned by [`Keywords::iter`] and [`Keywords::get`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Keyword<'a> {
    /// Name as written in the file, including any `$` prefix.
    pub key: &'a str,
    /// The value or its location.
    pub value: ValueRef<'a>,
}

impl<'a> Keyword<'a> {
    /// The value if it is held in memory.
    pub fn inline_value(&self) -> Option<&'a str> {
        match self.value {
            ValueRef::Inline(s) => Some(s),
            ValueRef::Deferred { .. } => None,
        }
    }

    /// True when the value was left in the file.
    pub fn is_deferred(&self) -> bool {
        matches!(self.value, ValueRef::Deferred { .. })
    }

    /// Size of the value in bytes as stored.
    pub fn stored_len(&self) -> u64 {
        match self.value {
            ValueRef::Inline(s) => s.len() as u64,
            ValueRef::Deferred { len, .. } => len,
        }
    }
}

fn cmp_ignore_case(a: &str, b: &str) -> Ordering {
    let a = a.bytes().map(|c| c.to_ascii_uppercase());
    let b = b.bytes().map(|c| c.to_ascii_uppercase());
    a.cmp(b)
}

/// Decodes TEXT bytes: UTF-8 when valid, otherwise Latin-1, which is what
/// pre-3.1 instruments wrote and maps every byte to a character.
fn push_decoded(arena: &mut String, bytes: &[u8]) {
    match std::str::from_utf8(bytes) {
        Ok(s) => arena.push_str(s),
        Err(_) => arena.extend(bytes.iter().map(|&b| b as char)),
    }
}

pub(crate) fn decode_owned(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    }
}

impl Keywords {
    /// Scans `[begin, end)` and builds the index.
    pub(crate) fn scan<S: ReadAt + ?Sized>(
        src: &S,
        begin: u64,
        end: u64,
        mode: DelimiterMode,
        inline_limit: usize,
        max_keywords: usize,
    ) -> Result<(Keywords, ScanIssues), FcsError> {
        let mut kw = Keywords {
            arena: String::new(),
            entries: Vec::new(),
            sorted: Vec::new(),
            delimiter: 0,
            mode,
        };
        let mut issues = ScanIssues::default();
        let delimiter = kw.scan_into(src, begin, end, inline_limit, max_keywords, &mut issues)?;
        kw.delimiter = delimiter;
        kw.rebuild_order();
        Ok((kw, issues))
    }

    /// Scans a supplemental TEXT segment. Keywords already present keep their
    /// primary values, as the standard requires.
    pub(crate) fn scan_supplemental<S: ReadAt + ?Sized>(
        &mut self,
        src: &S,
        begin: u64,
        end: u64,
        inline_limit: usize,
        max_keywords: usize,
    ) -> Result<(), FcsError> {
        let primary_len = self.entries.len();
        let arena_len = self.arena.len();
        let mut issues = ScanIssues::default();
        let result = self.scan_into(src, begin, end, inline_limit, max_keywords, &mut issues);
        if result.is_err() || issues.any() {
            // A broken supplemental segment must not damage the primary index.
            self.entries.truncate(primary_len);
            self.arena.truncate(arena_len);
            result?;
            return Err(FcsError::BadText("supplemental TEXT is malformed".into()));
        }
        // Drop supplemental entries that repeat a primary keyword.
        let mut keep = Vec::new();
        for i in primary_len..self.entries.len() {
            let key = self.key_of(i);
            if self.find(key).is_none() {
                keep.push(self.entries[i]);
            }
        }
        self.entries.truncate(primary_len);
        self.entries.extend(keep);
        self.rebuild_order();
        Ok(())
    }

    fn scan_into<S: ReadAt + ?Sized>(
        &mut self,
        src: &S,
        begin: u64,
        end: u64,
        inline_limit: usize,
        max_keywords: usize,
        issues: &mut ScanIssues,
    ) -> Result<u8, FcsError> {
        let mode = self.mode;
        let mut pending_key: Option<(u32, u32)> = None;
        let arena = &mut self.arena;
        let entries = &mut self.entries;
        let mut sink = |is_key: bool, tok: Token<'_>| -> Result<(), FcsError> {
            let arena_pos = |arena: &String| {
                u32::try_from(arena.len())
                    .map_err(|_| FcsError::LimitExceeded("TEXT holds over 4 GiB of keywords".into()))
            };
            if is_key {
                let Some(bytes) = tok.content else {
                    return Err(FcsError::BadText(format!(
                        "keyword name of {} bytes at offset {}",
                        tok.raw_len, tok.offset
                    )));
                };
                if bytes.is_empty() {
                    issues.empty_key = true;
                }
                if tok.escaped {
                    issues.key_with_delimiter = true;
                }
                let start = arena_pos(arena)?;
                push_decoded(arena, bytes);
                let len = arena_pos(arena)? - start;
                pending_key = Some((start, len));
                return Ok(());
            }
            let Some((key_start, key_len)) = pending_key.take() else {
                return Ok(());
            };
            if entries.len() >= max_keywords {
                return Err(FcsError::LimitExceeded(format!(
                    "TEXT holds more than {max_keywords} keywords"
                )));
            }
            let value = match tok.content {
                Some(bytes) => {
                    let start = arena_pos(arena)?;
                    push_decoded(arena, bytes);
                    let len = arena_pos(arena)? - start;
                    ValueLoc::Inline { start, len }
                }
                None => ValueLoc::File {
                    offset: tok.offset,
                    len: tok.raw_len,
                    escaped: tok.escaped,
                },
            };
            entries.push(Entry {
                key_start,
                key_len,
                value,
            });
            Ok(())
        };
        let delimiter = scan(src, begin, end, mode, inline_limit, &mut sink)?;
        if let Some((start, len)) = pending_key {
            // A name with no value. Padding after the last delimiter is
            // harmless; anything else suggests a misparse.
            let key = &self.arena[start as usize..(start + len) as usize];
            let padding = key.chars().all(|c| c.is_whitespace() || c == '\0');
            self.arena.truncate(start as usize);
            if !padding {
                issues.dangling_key = true;
            }
        }
        Ok(delimiter)
    }

    fn rebuild_order(&mut self) {
        let mut sorted: Vec<u32> = (0..self.entries.len() as u32).collect();
        // Stable, so equal names stay in file order and the last one wins.
        sorted.sort_by(|&a, &b| cmp_ignore_case(self.key_of(a as usize), self.key_of(b as usize)));
        self.sorted = sorted;
    }

    fn key_of(&self, index: usize) -> &str {
        let e = &self.entries[index];
        &self.arena[e.key_start as usize..(e.key_start + e.key_len) as usize]
    }

    fn view(&self, index: usize) -> Keyword<'_> {
        let e = &self.entries[index];
        let value = match e.value {
            ValueLoc::Inline { start, len } => {
                ValueRef::Inline(&self.arena[start as usize..(start + len) as usize])
            }
            ValueLoc::File { offset, len, escaped } => ValueRef::Deferred { offset, len, escaped },
        };
        Keyword {
            key: self.key_of(index),
            value,
        }
    }

    fn find(&self, key: &str) -> Option<usize> {
        let after = self
            .sorted
            .partition_point(|&i| cmp_ignore_case(self.key_of(i as usize), key) != Ordering::Greater);
        let candidate = *self.sorted.get(after.checked_sub(1)?)? as usize;
        (cmp_ignore_case(self.key_of(candidate), key) == Ordering::Equal).then_some(candidate)
    }

    /// Number of keywords, counting repeated names once per occurrence.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the data set has no keywords.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The delimiter byte this TEXT segment uses.
    pub fn delimiter(&self) -> u8 {
        self.delimiter
    }

    /// How delimiters were interpreted.
    pub fn delimiter_mode(&self) -> DelimiterMode {
        self.mode
    }

    /// Looks a keyword up by name, ignoring ASCII case.
    ///
    /// When a name occurs more than once the last occurrence is returned.
    pub fn get(&self, key: &str) -> Option<Keyword<'_>> {
        self.find(key).map(|i| self.view(i))
    }

    /// True when a keyword with this name exists.
    pub fn contains(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    /// The value of `key` when it is held in memory.
    ///
    /// Returns `None` both for a missing keyword and for a deferred value.
    pub fn get_inline(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(|k| k.inline_value())
    }

    /// All keywords in file order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = Keyword<'_>> + '_ {
        (0..self.entries.len()).map(|i| self.view(i))
    }

    /// Approximate heap memory held by this index, in bytes.
    pub fn resident_bytes(&self) -> usize {
        self.arena.capacity()
            + self.entries.capacity() * std::mem::size_of::<Entry>()
            + self.sorted.capacity() * std::mem::size_of::<u32>()
    }

    pub(crate) fn shrink(&mut self) {
        self.arena.shrink_to_fit();
        self.entries.shrink_to_fit();
        self.sorted.shrink_to_fit();
    }

    /// Reads a keyword's value, fetching it from `src` if it was deferred.
    pub(crate) fn load<'a, S: ReadAt + ?Sized>(
        &'a self,
        src: &S,
        keyword: Keyword<'a>,
    ) -> Result<Cow<'a, str>, FcsError> {
        match keyword.value {
            ValueRef::Inline(s) => Ok(Cow::Borrowed(s)),
            ValueRef::Deferred { offset, len, escaped } => {
                let len = usize::try_from(len)
                    .map_err(|_| FcsError::LimitExceeded("keyword value too large".into()))?;
                let mut raw = Vec::new();
                raw.try_reserve_exact(len)
                    .map_err(|_| FcsError::LimitExceeded("keyword value too large".into()))?;
                raw.resize(len, 0);
                src.read_exact_at(offset, &mut raw)?;
                if escaped {
                    let delim = self.delimiter;
                    let mut out = Vec::with_capacity(raw.len());
                    let mut i = 0;
                    while i < raw.len() {
                        out.push(raw[i]);
                        i += if raw[i] == delim && raw.get(i + 1) == Some(&delim) {
                            2
                        } else {
                            1
                        };
                    }
                    raw = out;
                }
                Ok(Cow::Owned(decode_owned(raw)))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(text: &[u8], mode: DelimiterMode, inline: usize) -> (Keywords, ScanIssues) {
        Keywords::scan(text, 0, text.len() as u64, mode, inline, 1000).expect("scan")
    }

    fn pairs(kw: &Keywords, src: &[u8]) -> Vec<(String, String)> {
        kw.iter()
            .map(|k| (k.key.to_owned(), kw.load(src, k).expect("load").into_owned()))
            .collect()
    }

    #[test]
    fn plain_pairs() {
        let text = b"/$TOT/100/$PAR/2/";
        let (kw, issues) = index(text, DelimiterMode::Escaped, 64);
        assert!(!issues.any());
        assert_eq!(kw.delimiter(), b'/');
        assert_eq!(kw.len(), 2);
        assert_eq!(kw.get_inline("$tot"), Some("100"));
        assert_eq!(kw.get_inline("$PAR"), Some("2"));
        assert!(kw.get("$NOPE").is_none());
    }

    #[test]
    fn doubled_delimiter_is_literal() {
        let text = b"/PATH/C://data//x/NEXT/1/";
        let (kw, issues) = index(text, DelimiterMode::Escaped, 64);
        assert!(!issues.any());
        assert_eq!(kw.get_inline("PATH"), Some("C:/data/x"));
        assert_eq!(kw.get_inline("NEXT"), Some("1"));
    }

    #[test]
    fn missing_final_delimiter_and_padding() {
        let (kw, issues) = index(b"|A|1|B|2", DelimiterMode::Escaped, 64);
        assert!(!issues.any());
        assert_eq!(kw.get_inline("B"), Some("2"));
        let (kw, issues) = index(b"|A|1|B|2|   \0", DelimiterMode::Escaped, 64);
        assert!(!issues.any());
        assert_eq!(kw.len(), 2);
    }

    #[test]
    fn empty_values_need_split_mode() {
        let text = b"/A//B/2/C//";
        let (_, issues) = index(text, DelimiterMode::Escaped, 64);
        assert!(issues.any());
        let (kw, issues) = index(text, DelimiterMode::Split, 64);
        assert!(!issues.any());
        assert_eq!(
            pairs(&kw, text),
            vec![
                ("A".to_owned(), String::new()),
                ("B".to_owned(), "2".to_owned()),
                ("C".to_owned(), String::new())
            ]
        );
    }

    #[test]
    fn long_values_are_deferred_and_load_on_demand() {
        let mut text = b"\r$TOT\r5\rBLOB\r".to_vec();
        let blob: String = (0..5000).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
        text.extend_from_slice(blob.replace('k', "k\r\r").as_bytes());
        text.extend_from_slice(b"\rAFTER\rx\r");
        let (kw, issues) = index(&text, DelimiterMode::Escaped, 32);
        assert!(!issues.any());
        let k = kw.get("blob").expect("present");
        assert!(k.is_deferred());
        assert!(kw.resident_bytes() < 1024, "index must not hold the blob");
        let loaded = kw.load(text.as_slice(), k).expect("load");
        assert_eq!(loaded, blob.replace('k', "k\r"));
        assert_eq!(kw.get_inline("AFTER"), Some("x"));
    }

    #[test]
    fn last_duplicate_wins_and_lookup_ignores_case() {
        let (kw, _) = index(b",k,1,K,2,k,3,", DelimiterMode::Escaped, 64);
        assert_eq!(kw.len(), 3);
        assert_eq!(kw.get_inline("K"), Some("3"));
    }

    #[test]
    fn latin1_bytes_are_kept() {
        let (kw, _) = index(b"/UNIT/\xb5m/", DelimiterMode::Escaped, 64);
        assert_eq!(kw.get_inline("UNIT"), Some("µm"));
    }

    #[test]
    fn tokens_spanning_chunks() {
        // Put an escaped delimiter exactly on the chunk boundary.
        let mut text = vec![b'/'];
        text.extend_from_slice(b"BIG/");
        let fill = CHUNK - text.len();
        text.extend(std::iter::repeat_n(b'x', fill));
        text.extend_from_slice(b"//tail/Z/9/");
        let (kw, issues) = index(&text, DelimiterMode::Escaped, 1 << 20);
        assert!(!issues.any());
        let v = kw.get_inline("BIG").expect("inline");
        assert_eq!(v.len(), fill + 5);
        assert!(v.ends_with("x/tail"));
        assert_eq!(kw.get_inline("Z"), Some("9"));
    }

    #[test]
    fn keyword_limit_is_enforced() {
        let text = b"/a/1/b/2/c/3/";
        let r = Keywords::scan(
            text.as_slice(),
            0,
            text.len() as u64,
            DelimiterMode::Escaped,
            8,
            2,
        );
        assert!(matches!(r, Err(FcsError::LimitExceeded(_))));
    }

    #[test]
    fn supplemental_does_not_override() {
        let primary = b"/A/1/B/2/";
        let extra = b"/B/9/C/3/";
        let mut all = primary.to_vec();
        all.extend_from_slice(extra);
        let (mut kw, _) = Keywords::scan(
            all.as_slice(),
            0,
            primary.len() as u64,
            DelimiterMode::Escaped,
            64,
            100,
        )
        .expect("scan");
        kw.scan_supplemental(all.as_slice(), primary.len() as u64, all.len() as u64, 64, 100)
            .expect("supplemental");
        assert_eq!(kw.get_inline("B"), Some("2"));
        assert_eq!(kw.get_inline("C"), Some("3"));
        assert_eq!(kw.len(), 3);
    }
}
