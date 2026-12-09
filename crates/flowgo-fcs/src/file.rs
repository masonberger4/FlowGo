//! An open FCS data set: keywords, parameters and event access.

use std::borrow::Cow;
use std::fs::File;
use std::ops::Range;
use std::path::Path;

use crate::error::{FcsError, Warning, WarningKind, clip, warn};
use crate::header::{HEADER_LEN, Header, Segment, Version, parse_header};
use crate::layout::{
    ByteOrder, Codec, DataLayout, DataType, IntegerMask, MAX_ASCII_WIDTH, Sample, integer_mask,
};
use crate::source::ReadAt;
use crate::text::{DelimiterMode, Keyword, Keywords};

/// Raw bytes read per block by [`FcsFile::events`].
const DEFAULT_BLOCK_BYTES: usize = 1 << 20;

/// Settings for opening a file. Start from [`ReadOptions::default`].
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ReadOptions {
    /// Keyword values longer than this many bytes stay in the file and are
    /// read on demand. Default 1024.
    pub inline_value_limit: usize,
    /// Refuse files with more keywords than this. Default 250,000.
    pub max_keywords: usize,
    /// Which high bits of stored integers are cleared.
    pub integer_mask: IntegerMask,
    /// Read keywords from a supplemental TEXT segment too. Default true.
    pub supplemental_text: bool,
}

impl Default for ReadOptions {
    fn default() -> Self {
        ReadOptions {
            inline_value_limit: 1024,
            max_keywords: 250_000,
            integer_mask: IntegerMask::default(),
            supplemental_text: true,
        }
    }
}

/// The amplification a parameter was recorded with, from `$PnE`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Amplification {
    /// Linear, `$PnE = 0,0`.
    Linear,
    /// Logarithmic over `decades`, with channel 0 standing for `offset`.
    Log {
        /// Number of decades the stored range covers.
        decades: f64,
        /// Scale value of the lowest channel.
        offset: f64,
    },
}

/// One measured parameter (a column of the event table).
#[derive(Clone, Debug, PartialEq)]
pub struct Parameter {
    /// The `n` of this parameter's `$Pn…` keywords, starting at 1.
    pub number: u32,
    /// Short name from `$PnN`.
    pub name: String,
    /// Longer label from `$PnS`, when present and not blank.
    pub label: Option<String>,
    /// Storage type, from `$PnDATATYPE` or else `$DATATYPE`.
    pub data_type: DataType,
    /// `$PnB`: bits per value, or characters for ASCII data.
    pub bits: u32,
    /// `$PnR`: one more than the largest value the parameter can hold.
    pub range: f64,
    /// `$PnE`.
    pub amplification: Amplification,
    /// `$PnG`: linear amplifier gain, 1 when absent.
    pub gain: f64,
}

/// An open FCS data set.
///
/// Opening reads the HEADER and scans TEXT. It does not read any events and
/// does not keep long keyword values in memory. Events are pulled in blocks
/// with [`FcsFile::events`], or a column at a time with
/// [`FcsFile::read_column`].
#[derive(Debug)]
pub struct FcsFile<S> {
    src: S,
    size: u64,
    base: u64,
    header: Header,
    keywords: Keywords,
    parameters: Vec<Parameter>,
    layout: DataLayout,
    data_offset: u64,
    events: u64,
    next_dataset: Option<u64>,
    warnings: Vec<Warning>,
}

impl FcsFile<File> {
    /// Opens a file with default options.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, FcsError> {
        Self::open_with(path, &ReadOptions::default())
    }

    /// Opens a file. The file is opened read-only and is never modified.
    pub fn open_with(path: impl AsRef<Path>, options: &ReadOptions) -> Result<Self, FcsError> {
        let file = File::open(path)?;
        Self::from_source(file, options)
    }
}

fn trim(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_whitespace() || c == '\0')
}

fn parse_u64(value: &str) -> Option<u64> {
    let t = trim(value);
    if let Ok(v) = t.parse::<u64>() {
        return Some(v);
    }
    // Some writers put "1024.0" where an integer belongs.
    let f = t.parse::<f64>().ok()?;
    (f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f < 1.8e19).then_some(f as u64)
}

fn parse_f64(value: &str) -> Option<f64> {
    trim(value).parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_amplification(value: &str) -> Option<Amplification> {
    let (a, b) = value.split_once(',')?;
    let (decades, offset) = (parse_f64(a)?, parse_f64(b)?);
    if decades <= 0.0 {
        return Some(Amplification::Linear);
    }
    // "4,0" is invalid but common. FCS 3.1 says to read the offset as 1.
    let offset = if offset > 0.0 { offset } else { 1.0 };
    Some(Amplification::Log { decades, offset })
}

impl<S: ReadAt> FcsFile<S> {
    /// Reads the first data set of `src`.
    pub fn from_source(src: S, options: &ReadOptions) -> Result<Self, FcsError> {
        Self::from_source_at(src, 0, options)
    }

    /// Reads the data set whose HEADER starts at byte `base` of `src`.
    ///
    /// Use this with [`FcsFile::next_dataset_offset`] to walk a file that
    /// holds several data sets.
    pub fn from_source_at(src: S, base: u64, options: &ReadOptions) -> Result<Self, FcsError> {
        let size = src.size()?;
        if base >= size {
            return Err(FcsError::NotFcs);
        }
        let mut head = [b' '; HEADER_LEN];
        let avail = usize::try_from(size - base).unwrap_or(HEADER_LEN).min(HEADER_LEN);
        src.read_exact_at(base, &mut head[..avail])?;
        let header = parse_header(&head[..avail])?;
        let mut warnings = Vec::new();

        // TEXT.
        if header.text.is_empty() {
            return Err(FcsError::BadHeader("TEXT segment offsets are empty".into()));
        }
        let (text_begin, text_end) = absolute(base, header.text, size)
            .ok_or_else(|| FcsError::BadHeader("TEXT segment lies outside the file".into()))?;
        if text_end < base.saturating_add(header.text.end).saturating_add(1) {
            warn(
                &mut warnings,
                WarningKind::SegmentPastEnd,
                "TEXT segment runs past the end of the file",
            );
        }
        let inline = options.inline_value_limit;
        let limit = options.max_keywords;
        let scan = |mode| Keywords::scan(&src, text_begin, text_end, mode, inline, limit);
        let mut keywords = match scan(DelimiterMode::Escaped) {
            Ok((keywords, issues)) if !issues.any() => keywords,
            standard => {
                // Doubled delimiters did not read cleanly as escapes. Many
                // writers produce them for empty values instead, so try that
                // reading, and keep it only if it is clean.
                match (scan(DelimiterMode::Split), standard) {
                    (Ok((alt, alt_issues)), _) if !alt_issues.any() => {
                        warn(
                            &mut warnings,
                            WarningKind::EmptyValueDelimiters,
                            "TEXT has empty values; doubled delimiters were not read as escapes",
                        );
                        alt
                    }
                    (_, Ok((keywords, issues))) => {
                        if issues.dangling_key {
                            warn(
                                &mut warnings,
                                WarningKind::DanglingKeyword,
                                "TEXT ends with a keyword that has no value",
                            );
                        }
                        keywords
                    }
                    (_, Err(e)) => return Err(e),
                }
            }
        };

        // Supplemental TEXT.
        let number = |kw: &Keywords, key: &str| kw.get_inline(key).and_then(parse_u64);
        if let (Some(b), Some(e)) = (number(&keywords, "$BEGINSTEXT"), number(&keywords, "$ENDSTEXT")) {
            let seg = Segment { begin: b, end: e };
            let overlaps = b <= header.text.end && e >= header.text.begin;
            if options.supplemental_text && !seg.is_empty() && !overlaps {
                let scanned = absolute(base, seg, size)
                    .ok_or_else(|| FcsError::BadText("supplemental TEXT lies outside the file".into()))
                    .and_then(|(b, e)| keywords.scan_supplemental(&src, b, e, inline, limit));
                if let Err(e) = scanned {
                    warn(
                        &mut warnings,
                        WarningKind::IgnoredKeyword,
                        format!("supplemental TEXT was skipped: {e}"),
                    );
                }
            }
        }

        // Parameters and the event layout.
        if let Some(mode) = keywords.get_inline("$MODE") {
            if !trim(mode).eq_ignore_ascii_case("L") {
                return Err(FcsError::Unsupported(format!(
                    "$MODE {:?}; only list mode is supported",
                    clip(mode)
                )));
            }
        }
        let (parameters, layout) = read_parameters(&src, &keywords, options, &mut warnings)?;

        // DATA.
        let declared = number(&keywords, "$TOT");
        let row = layout.row_bytes as u64;
        let from_text = match (number(&keywords, "$BEGINDATA"), number(&keywords, "$ENDDATA")) {
            (Some(begin), Some(end)) => Segment { begin, end },
            _ => Segment::default(),
        };
        if !header.data.is_empty() && !from_text.is_empty() && header.data != from_text {
            warn(
                &mut warnings,
                WarningKind::DataOffsetMismatch,
                format!(
                    "HEADER places DATA at {}..{}, TEXT at {}..{}",
                    header.data.begin, header.data.end, from_text.begin, from_text.end
                ),
            );
        }
        let needed = declared.unwrap_or(0).saturating_mul(row);
        let located: Vec<Located> = [header.data, from_text]
            .iter()
            .filter_map(|seg| Located::find(base, *seg, size))
            .collect();
        // Prefer the HEADER, unless only the TEXT offsets hold all events.
        let chosen = located
            .iter()
            .find(|l| l.end - l.begin >= needed)
            .or(located.first());
        let (data_offset, data_len) = match chosen {
            Some(l) => {
                // An end offset one byte past the file is a known off-by-one
                // (Bio-Rad ZE5) and is not worth a warning.
                if l.overrun > 1 {
                    warn(
                        &mut warnings,
                        WarningKind::SegmentPastEnd,
                        "DATA segment runs past the end of the file",
                    );
                }
                (l.begin, l.end - l.begin)
            }
            None => (size, 0),
        };
        let available = data_len.checked_div(row).unwrap_or(0);
        let events = match declared {
            Some(tot) if tot > available => {
                warn(
                    &mut warnings,
                    WarningKind::EventCountMismatch,
                    format!("$TOT is {tot} but DATA holds {available} whole events"),
                );
                available
            }
            Some(tot) => {
                if available > tot && row > 0 {
                    warn(
                        &mut warnings,
                        WarningKind::EventCountMismatch,
                        format!("$TOT is {tot} but DATA has room for {available} events"),
                    );
                }
                tot
            }
            None => {
                warn(
                    &mut warnings,
                    WarningKind::DefaultedKeyword,
                    "$TOT is missing; the event count comes from the DATA size",
                );
                available
            }
        };

        let next_dataset = number(&keywords, "$NEXTDATA")
            .filter(|&n| n > 0)
            .and_then(|n| base.checked_add(n))
            .filter(|&n| n < size);

        keywords.shrink();
        Ok(FcsFile {
            src,
            size,
            base,
            header,
            keywords,
            parameters,
            layout,
            data_offset,
            events,
            next_dataset,
            warnings,
        })
    }

    /// The FCS version declared in the HEADER.
    pub fn version(&self) -> Version {
        self.header.version
    }

    /// The parsed HEADER segment.
    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Size of the underlying file in bytes.
    pub fn file_size(&self) -> u64 {
        self.size
    }

    /// The keyword index.
    pub fn keywords(&self) -> &Keywords {
        &self.keywords
    }

    /// Reads a keyword's value by name, ignoring ASCII case.
    ///
    /// Short values are returned without touching the file. A deferred value
    /// is read from the file on each call.
    pub fn keyword(&self, key: &str) -> Result<Option<Cow<'_, str>>, FcsError> {
        match self.keywords.get(key) {
            Some(k) => self.keyword_value(k).map(Some),
            None => Ok(None),
        }
    }

    /// Reads the value of a keyword obtained from [`FcsFile::keywords`].
    pub fn keyword_value<'a>(&'a self, keyword: Keyword<'a>) -> Result<Cow<'a, str>, FcsError> {
        self.keywords.load(&self.src, keyword)
    }

    /// Reads a per-parameter keyword such as `$P3V`.
    ///
    /// `param` is the 0-based parameter index and `suffix` the part after the
    /// number. Vendor keywords written without `$` (BD's `P3KIND`) are found
    /// too.
    pub fn parameter_keyword(&self, param: usize, suffix: &str) -> Result<Option<Cow<'_, str>>, FcsError> {
        let Some(p) = self.parameters.get(param) else {
            return Ok(None);
        };
        let standard = format!("$P{}{}", p.number, suffix);
        if let Some(k) = self.keywords.get(&standard) {
            return self.keyword_value(k).map(Some);
        }
        match self.keywords.get(&standard[1..]) {
            Some(k) => self.keyword_value(k).map(Some),
            None => Ok(None),
        }
    }

    /// The parameters in file order.
    pub fn parameters(&self) -> &[Parameter] {
        &self.parameters
    }

    /// Index of the parameter whose `$PnN` is exactly `name`.
    pub fn parameter_index(&self, name: &str) -> Option<usize> {
        self.parameters.iter().position(|p| p.name == name)
    }

    /// The byte layout of one event.
    pub fn layout(&self) -> &DataLayout {
        &self.layout
    }

    /// Number of events that can be read.
    pub fn event_count(&self) -> u64 {
        self.events
    }

    /// Deviations from the standard that were worked around while opening.
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// Offset of the next data set in the same file, if `$NEXTDATA` names one.
    pub fn next_dataset_offset(&self) -> Option<u64> {
        self.next_dataset
    }

    /// Offset this data set starts at within the file.
    pub fn dataset_offset(&self) -> u64 {
        self.base
    }

    /// Gives back the underlying source.
    pub fn into_source(self) -> S {
        self.src
    }

    /// A reader over all events, in blocks of about 1 MiB.
    pub fn events(&self) -> EventReader<'_, S> {
        let per_block = DEFAULT_BLOCK_BYTES / self.layout.row_bytes.max(1);
        EventReader {
            file: self,
            next: 0,
            end: self.events,
            block_events: per_block.max(1),
            buf: Vec::new(),
        }
    }

    /// A reader over the events in `range`, `block_events` at a time.
    pub fn events_in(&self, range: Range<u64>, block_events: usize) -> Result<EventReader<'_, S>, FcsError> {
        if range.start > range.end || range.end > self.events {
            return Err(FcsError::OutOfRange(format!(
                "events {}..{} of {}",
                range.start, range.end, self.events
            )));
        }
        if block_events == 0 {
            return Err(FcsError::OutOfRange("block size of zero events".into()));
        }
        Ok(EventReader {
            file: self,
            next: range.start,
            end: range.end,
            block_events,
            buf: Vec::new(),
        })
    }

    /// Reads one whole parameter into memory as `f32` or `f64`.
    ///
    /// Stored 32-bit floats convert to either type without loss. Integers
    /// above 2^24 lose precision as `f32`, and above 2^53 as `f64`.
    pub fn read_column<T: Sample>(&self, param: usize) -> Result<Vec<T>, FcsError> {
        let mut columns = self.read_columns(&[param])?;
        columns
            .pop()
            .ok_or_else(|| FcsError::OutOfRange("no column".into()))
    }

    /// Reads several whole parameters in one pass over the file.
    pub fn read_columns<T: Sample>(&self, params: &[usize]) -> Result<Vec<Vec<T>>, FcsError> {
        for &p in params {
            if p >= self.parameters.len() {
                return Err(FcsError::OutOfRange(format!(
                    "parameter index {p} of {}",
                    self.parameters.len()
                )));
            }
        }
        let mut out: Vec<Vec<T>> = params.iter().map(|_| Vec::new()).collect();
        let mut reader = self.events();
        while let Some(block) = reader.next_block()? {
            for (column, &p) in out.iter_mut().zip(params) {
                block.column(p, column)?;
            }
        }
        Ok(out)
    }
}

/// Turns a segment relative to `base` into an absolute `[begin, end)` range
/// clipped to the file, or `None` when it starts outside the file.
fn absolute(base: u64, seg: Segment, size: u64) -> Option<(u64, u64)> {
    let begin = base.checked_add(seg.begin)?;
    let end = base.checked_add(seg.end)?.checked_add(1)?.min(size);
    (begin < size && begin < end).then_some((begin, end))
}

/// A segment resolved against the file: `[begin, end)` after clipping, and
/// how many bytes the declared end lay beyond the file.
struct Located {
    begin: u64,
    end: u64,
    overrun: u64,
}

impl Located {
    fn find(base: u64, seg: Segment, size: u64) -> Option<Located> {
        if seg.is_empty() {
            return None;
        }
        let (begin, end) = absolute(base, seg, size)?;
        let declared_end = base.saturating_add(seg.end).saturating_add(1);
        Some(Located {
            begin,
            end,
            overrun: declared_end.saturating_sub(end),
        })
    }
}

fn read_parameters<S: ReadAt>(
    src: &S,
    keywords: &Keywords,
    options: &ReadOptions,
    warnings: &mut Vec<Warning>,
) -> Result<(Vec<Parameter>, DataLayout), FcsError> {
    let value = |key: &str| -> Result<Option<Cow<'_, str>>, FcsError> {
        match keywords.get(key) {
            Some(k) => keywords.load(src, k).map(Some),
            None => Ok(None),
        }
    };
    let bad = |key: &str, value: &str| FcsError::BadKeyword {
        key: key.to_owned(),
        value: clip(value),
    };

    let par_text = value("$PAR")?.ok_or_else(|| FcsError::MissingKeyword("$PAR".into()))?;
    let par = parse_u64(&par_text).ok_or_else(|| bad("$PAR", &par_text))?;
    // Every parameter needs at least a $PnB keyword, so this bounds memory.
    if par > keywords.len() as u64 {
        return Err(bad("$PAR", &par_text));
    }
    let default_type = match value("$DATATYPE")? {
        Some(v) => DataType::parse(&v).ok_or_else(|| bad("$DATATYPE", &v))?,
        None => return Err(FcsError::MissingKeyword("$DATATYPE".into())),
    };
    let order = match value("$BYTEORD")? {
        Some(v) => Some(ByteOrder::parse(&v).ok_or_else(|| bad("$BYTEORD", &v))?),
        None => None,
    };
    let mut order_defaulted = false;

    let mut parameters = Vec::new();
    let mut layout = DataLayout::new();
    for n in 1..=par as u32 {
        let key = |suffix: &str| format!("$P{n}{suffix}");

        let data_type = match value(&key("DATATYPE"))? {
            Some(v) => DataType::parse(&v).ok_or_else(|| bad(&key("DATATYPE"), &v))?,
            None => default_type,
        };
        let bits_key = key("B");
        let bits_text = value(&bits_key)?.ok_or_else(|| FcsError::MissingKeyword(bits_key.clone()))?;
        if trim(&bits_text) == "*" {
            return Err(FcsError::Unsupported("delimited ASCII data ($PnB = *)".into()));
        }
        let bits = parse_u64(&bits_text)
            .and_then(|b| u32::try_from(b).ok())
            .ok_or_else(|| bad(&bits_key, &bits_text))?;
        let range = match value(&key("R"))? {
            Some(v) => parse_f64(&v).unwrap_or_else(|| {
                warn(
                    warnings,
                    WarningKind::IgnoredKeyword,
                    format!("{} is not a number", key("R")),
                );
                0.0
            }),
            None => {
                warn(
                    warnings,
                    WarningKind::DefaultedKeyword,
                    format!("{} is missing", key("R")),
                );
                0.0
            }
        };

        let mut byte_order = |multi_byte: bool, warnings: &mut Vec<Warning>| -> ByteOrder {
            match order {
                Some(o) => o,
                None => {
                    if multi_byte && !order_defaulted {
                        order_defaulted = true;
                        warn(
                            warnings,
                            WarningKind::DefaultedKeyword,
                            "$BYTEORD is missing; little-endian was assumed",
                        );
                    }
                    ByteOrder::Little
                }
            }
        };
        let float_big = |o: ByteOrder| -> Result<bool, FcsError> {
            match o {
                ByteOrder::Little => Ok(false),
                ByteOrder::Big => Ok(true),
                ByteOrder::Mixed { .. } => Err(FcsError::Unsupported(
                    "floating-point data with a mixed $BYTEORD".into(),
                )),
            }
        };
        let (width, codec) = match data_type {
            DataType::Float | DataType::Double => {
                let width = if data_type == DataType::Float { 4 } else { 8 };
                if bits as usize != width * 8 {
                    warn(
                        warnings,
                        WarningKind::IgnoredKeyword,
                        format!("{bits_key} is {bits} for {}-bit floating-point data", width * 8),
                    );
                }
                let big = float_big(byte_order(true, warnings))?;
                let codec = if width == 4 {
                    Codec::F32 { big }
                } else {
                    Codec::F64 { big }
                };
                (width, codec)
            }
            DataType::Integer => {
                if bits == 0 || bits > 64 || bits % 8 != 0 {
                    return Err(FcsError::Unsupported(format!(
                        "integer data of {bits} bits; only whole bytes up to 64 bits are supported"
                    )));
                }
                let bytes = (bits / 8) as u8;
                let mask = integer_mask(options.integer_mask, bits, range);
                let codec = match byte_order(bytes > 1, warnings) {
                    ByteOrder::Little => Codec::UInt {
                        bytes,
                        big: false,
                        mask,
                    },
                    ByteOrder::Big => Codec::UInt {
                        bytes,
                        big: true,
                        mask,
                    },
                    ByteOrder::Mixed { .. } if bytes == 1 => Codec::UInt {
                        bytes,
                        big: false,
                        mask,
                    },
                    ByteOrder::Mixed { order, len } if len == bytes => {
                        Codec::UIntMixed { bytes, order, mask }
                    }
                    ByteOrder::Mixed { len, .. } => {
                        return Err(FcsError::Unsupported(format!(
                            "{bits}-bit integers with a {len}-byte mixed $BYTEORD"
                        )));
                    }
                };
                (usize::from(bytes), codec)
            }
            DataType::Ascii => {
                if bits == 0 || bits > MAX_ASCII_WIDTH {
                    return Err(FcsError::Unsupported(format!(
                        "ASCII data {bits} characters wide"
                    )));
                }
                (bits as usize, Codec::Ascii)
            }
        };
        layout.push(width, codec)?;

        let name = match value(&key("N"))? {
            Some(v) if !trim(&v).is_empty() => v.into_owned(),
            _ => format!("P{n}"),
        };
        let label = value(&key("S"))?
            .filter(|v| !trim(v).is_empty())
            .map(Cow::into_owned);
        let amplification = match value(&key("E"))? {
            Some(v) => parse_amplification(&v).unwrap_or_else(|| {
                warn(
                    warnings,
                    WarningKind::IgnoredKeyword,
                    format!("{} is {:?}; linear was assumed", key("E"), clip(&v)),
                );
                Amplification::Linear
            }),
            None => Amplification::Linear,
        };
        let gain = value(&key("G"))?
            .and_then(|v| parse_f64(&v))
            .filter(|g| *g > 0.0)
            .unwrap_or(1.0);

        parameters.push(Parameter {
            number: n,
            name,
            label,
            data_type,
            bits,
            range,
            amplification,
            gain,
        });
    }
    Ok((parameters, layout))
}

/// Pulls events from the file one block at a time.
///
/// Memory use is one block, however large the file is.
#[derive(Debug)]
pub struct EventReader<'a, S> {
    file: &'a FcsFile<S>,
    next: u64,
    end: u64,
    block_events: usize,
    buf: Vec<u8>,
}

impl<S: ReadAt> EventReader<'_, S> {
    /// Reads the next block, or returns `None` after the last event.
    pub fn next_block(&mut self) -> Result<Option<EventBlock<'_>>, FcsError> {
        if self.next >= self.end {
            return Ok(None);
        }
        let row = self.file.layout.row_bytes;
        let count = usize::try_from(self.end - self.next)
            .unwrap_or(usize::MAX)
            .min(self.block_events);
        let too_big = || FcsError::LimitExceeded("event block does not fit in memory".into());
        let bytes = count.checked_mul(row).ok_or_else(too_big)?;
        if bytes > self.buf.len() {
            self.buf
                .try_reserve_exact(bytes - self.buf.len())
                .map_err(|_| too_big())?;
        }
        self.buf.resize(bytes, 0);
        let offset = self
            .next
            .checked_mul(row as u64)
            .and_then(|o| o.checked_add(self.file.data_offset))
            .ok_or_else(|| FcsError::BadData("event offset overflows".into()))?;
        self.file.src.read_exact_at(offset, &mut self.buf)?;
        let first_event = self.next;
        self.next += count as u64;
        Ok(Some(EventBlock {
            layout: &self.file.layout,
            raw: &self.buf,
            first_event,
            events: count,
        }))
    }

    /// Events not yet read.
    pub fn remaining(&self) -> u64 {
        self.end - self.next
    }
}

/// A run of consecutive events held as raw bytes.
#[derive(Clone, Copy, Debug)]
pub struct EventBlock<'a> {
    layout: &'a DataLayout,
    raw: &'a [u8],
    first_event: u64,
    events: usize,
}

impl EventBlock<'_> {
    /// Number of events in the block.
    pub fn len(&self) -> usize {
        self.events
    }

    /// True when the block holds no events.
    pub fn is_empty(&self) -> bool {
        self.events == 0
    }

    /// Index within the file of the block's first event.
    pub fn first_event(&self) -> u64 {
        self.first_event
    }

    /// The events exactly as stored.
    pub fn raw(&self) -> &[u8] {
        self.raw
    }

    /// Decodes one parameter for every event in the block, appending to `out`.
    pub fn column<T: Sample>(&self, param: usize, out: &mut Vec<T>) -> Result<(), FcsError> {
        self.layout.decode_column(self.raw, param, out)
    }

    /// Decodes a single value.
    pub fn value(&self, event: usize, param: usize) -> Result<f64, FcsError> {
        let row = self.layout.row_bytes;
        let bytes = event
            .checked_mul(row)
            .and_then(|start| self.raw.get(start..start.checked_add(row)?))
            .filter(|_| event < self.events)
            .ok_or_else(|| FcsError::OutOfRange(format!("event {event} of {}", self.events)))?;
        self.layout.decode_value(bytes, param)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_parsing_tolerates_padding() {
        assert_eq!(parse_u64("0000006417"), Some(6417));
        assert_eq!(parse_u64("      58"), Some(58));
        assert_eq!(parse_u64("1024.0"), Some(1024));
        assert_eq!(parse_u64("10.5"), None);
        assert_eq!(parse_u64("-1"), None);
        assert_eq!(parse_u64("nan"), None);
        assert_eq!(parse_f64(" 262144 "), Some(262144.0));
        assert_eq!(parse_f64("inf"), None);
    }

    #[test]
    fn amplification_values() {
        assert_eq!(parse_amplification("0,0"), Some(Amplification::Linear));
        assert_eq!(parse_amplification("0.0,0.0"), Some(Amplification::Linear));
        assert_eq!(
            parse_amplification("4,1"),
            Some(Amplification::Log {
                decades: 4.0,
                offset: 1.0
            })
        );
        assert_eq!(
            parse_amplification("4.0,0"),
            Some(Amplification::Log {
                decades: 4.0,
                offset: 1.0
            })
        );
        assert_eq!(parse_amplification("junk"), None);
    }

    #[test]
    fn absolute_ranges_are_clipped() {
        let seg = Segment { begin: 10, end: 19 };
        assert_eq!(absolute(0, seg, 100), Some((10, 20)));
        assert_eq!(absolute(5, seg, 100), Some((15, 25)));
        assert_eq!(absolute(0, seg, 15), Some((10, 15)));
        assert_eq!(absolute(0, seg, 10), None);
        assert_eq!(absolute(u64::MAX, seg, 100), None);
    }
}
