//! Little-endian writing and reading for the objects this crate stores.
//!
//! The same shape as the private writer and reader of `flowgo-gate`'s
//! codec: every number has a fixed width, every text and list starts with
//! its length, and a reader checks each length against the bytes that are
//! left, so damaged bytes are an error and never a panic or a large
//! allocation.

/// Why bytes could not be read, as a sentence fragment.
pub(crate) type Why = String;

/// Appends values to a byte vector.
pub(crate) struct Writer(Vec<u8>);

impl Writer {
    /// A writer whose first byte is `version`.
    pub(crate) fn versioned(version: u8) -> Writer {
        Writer(vec![version])
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    pub(crate) fn flag(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn count(&mut self, count: usize) {
        self.u64(count as u64);
    }

    /// The eight bytes of the number, so that it reads back exactly.
    pub(crate) fn f64(&mut self, value: f64) {
        self.u64(value.to_bits());
    }

    pub(crate) fn blob(&mut self, bytes: &[u8]) {
        self.count(bytes.len());
        self.0.extend_from_slice(bytes);
    }

    pub(crate) fn text(&mut self, text: &str) {
        self.blob(text.as_bytes());
    }

    pub(crate) fn optional_text(&mut self, text: Option<&str>) {
        self.flag(text.is_some());
        if let Some(text) = text {
            self.text(text);
        }
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.0
    }
}

/// Reads values back, checking every length against the bytes that are
/// left.
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    /// A reader of bytes that must start with `version`.
    pub(crate) fn versioned(bytes: &'a [u8], version: u8) -> Result<Reader<'a>, Why> {
        let mut reader = Reader { bytes };
        match reader.u8()? {
            found if found == version => Ok(reader),
            found => Err(format!("version {found} is not one this FlowGo reads")),
        }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], Why> {
        let (taken, rest) = self
            .bytes
            .split_at_checked(count)
            .ok_or_else(|| Why::from("the bytes end too soon"))?;
        self.bytes = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Why> {
        let mut array = [0; N];
        array.copy_from_slice(self.take(N)?);
        Ok(array)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Why> {
        Ok(self.array::<1>()?[0])
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Why> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(format!("{other} is not a yes or a no")),
        }
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Why> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub(crate) fn f64(&mut self) -> Result<f64, Why> {
        Ok(f64::from_bits(self.u64()?))
    }

    /// A count of items of at least `item_bytes` each. It is checked
    /// against what is left, so a damaged count cannot ask for memory.
    pub(crate) fn count(&mut self, item_bytes: usize) -> Result<usize, Why> {
        usize::try_from(self.u64()?)
            .ok()
            .filter(|count| {
                count
                    .checked_mul(item_bytes)
                    .is_some_and(|needed| needed <= self.bytes.len())
            })
            .ok_or_else(|| Why::from("a count is larger than the bytes that follow"))
    }

    pub(crate) fn blob(&mut self) -> Result<&'a [u8], Why> {
        let len = self.count(1)?;
        self.take(len)
    }

    pub(crate) fn text(&mut self) -> Result<String, Why> {
        let text = std::str::from_utf8(self.blob()?).map_err(|_| Why::from("a name is not text"))?;
        Ok(text.to_owned())
    }

    pub(crate) fn optional_text(&mut self) -> Result<Option<String>, Why> {
        Ok(if self.flag()? { Some(self.text()?) } else { None })
    }

    /// `value`, once nothing is left to read.
    pub(crate) fn finish<T>(self, value: T) -> Result<T, Why> {
        if self.bytes.is_empty() {
            Ok(value)
        } else {
            Err(format!("{} bytes follow the definition", self.bytes.len()))
        }
    }
}
