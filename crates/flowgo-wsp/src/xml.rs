//! A streaming XML reader, just large enough for FlowJo workspaces.
//!
//! It hands out one token at a time, borrowed from a buffer that only ever
//! holds the token being read and the rest of the chunk it came in, so a
//! 137 MB workspace is read in a few hundred kilobytes. Every token knows
//! its byte range in the file, which is what lets the workspace be written
//! back unchanged.
//!
//! What it does not do, because FlowJo does not write it: document type
//! declarations (refused, since they can define entities), encodings other
//! than UTF-8, and namespace resolution. Elements are told apart by their
//! local name, the part after the prefix.

use std::borrow::Cow;
use std::io::{self, Read};

use crate::error::WspError;
use crate::model::Span;

/// Bytes asked of the source at a time.
const CHUNK: usize = 256 * 1024;

/// Deepest nesting of elements accepted.
pub(crate) const MAX_DEPTH: usize = 1024;

/// What a token is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A start tag. An element written as `<a/>` gives a start and then an
    /// end.
    Start,
    /// An end tag.
    End,
    /// Character data between tags, entities not yet decoded.
    Text,
    /// A CDATA section, markers included.
    CData,
    /// A comment, a processing instruction or the XML declaration.
    Other,
}

/// One piece of the document, borrowed from the reader.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Token<'a> {
    pub(crate) kind: Kind,
    /// The bytes of the token as they are in the file.
    pub(crate) raw: &'a [u8],
    name: &'a [u8],
    attrs: &'a [u8],
    /// Where the token is in the file.
    pub(crate) span: Span,
}

impl<'a> Token<'a> {
    /// The name of a start tag as written, prefix included.
    pub(crate) fn name(&self) -> Result<&'a str, WspError> {
        std::str::from_utf8(self.name)
            .map_err(|_| WspError::xml(self.span.start, "a tag name that is not UTF-8"))
    }

    /// The name of a start tag without its prefix.
    pub(crate) fn local(&self) -> &'a [u8] {
        local(self.name)
    }

    /// The attributes of a start tag, in order, values not yet decoded.
    pub(crate) fn attrs(&self) -> Attrs<'a> {
        Attrs {
            rest: self.attrs,
            offset: self.span.start,
        }
    }

    /// The character data of a text or CDATA token.
    pub(crate) fn text(&self) -> Result<Cow<'a, str>, WspError> {
        match self.kind {
            Kind::Text => decode(self.raw, false, self.span.start),
            Kind::CData => {
                let inner = self
                    .raw
                    .get(9..self.raw.len().saturating_sub(3))
                    .unwrap_or_default();
                std::str::from_utf8(inner)
                    .map(Cow::Borrowed)
                    .map_err(|_| WspError::xml(self.span.start, "text that is not UTF-8"))
            }
            _ => Ok(Cow::Borrowed("")),
        }
    }
}

/// The part of a name after its prefix.
pub(crate) fn local(name: &[u8]) -> &[u8] {
    match name.iter().position(|&b| b == b':') {
        Some(colon) => &name[colon + 1..],
        None => name,
    }
}

/// The attributes of one start tag.
pub(crate) struct Attrs<'a> {
    rest: &'a [u8],
    offset: u64,
}

impl<'a> Attrs<'a> {
    fn fail(&mut self) -> Option<<Self as Iterator>::Item> {
        self.rest = &[];
        Some(Err(WspError::xml(
            self.offset,
            "an attribute without a quoted value",
        )))
    }
}

impl<'a> Iterator for Attrs<'a> {
    /// The name as written and the raw value.
    type Item = Result<(&'a [u8], &'a [u8]), WspError>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = trim_start(self.rest);
        if rest.is_empty() {
            self.rest = rest;
            return None;
        }
        let name_len = rest
            .iter()
            .position(|&b| b == b'=' || b.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let name = &rest[..name_len];
        let after = trim_start(&rest[name_len..]);
        if name.is_empty() || after.first() != Some(&b'=') {
            return self.fail();
        }
        let after = trim_start(&after[1..]);
        let quote = match after.first() {
            Some(&q) if q == b'"' || q == b'\'' => q,
            _ => return self.fail(),
        };
        let body = &after[1..];
        let Some(len) = body.iter().position(|&b| b == quote) else {
            return self.fail();
        };
        self.rest = &body[len + 1..];
        Some(Ok((name, &body[..len])))
    }
}

fn trim_start(bytes: &[u8]) -> &[u8] {
    let skip = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    &bytes[skip..]
}

fn trim_end(bytes: &[u8]) -> &[u8] {
    let keep = bytes
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(0, |i| i + 1);
    &bytes[..keep]
}

/// Turns raw character data or a raw attribute value into text: checks that
/// it is UTF-8 and replaces the five named entities and numeric character
/// references. In an attribute value a literal tab or line break becomes a
/// space, as XML says. An entity this reader does not know is left as it is
/// written.
pub(crate) fn decode(raw: &[u8], attribute: bool, offset: u64) -> Result<Cow<'_, str>, WspError> {
    let text = std::str::from_utf8(raw).map_err(|_| WspError::xml(offset, "text that is not UTF-8"))?;
    let special = |c: char| c == '&' || (attribute && matches!(c, '\t' | '\n' | '\r'));
    if !text.contains(special) {
        return Ok(Cow::Borrowed(text));
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(special) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if !tail.starts_with('&') {
            out.push(' ');
            rest = &tail[1..];
            continue;
        }
        let replaced = tail[1..]
            .find(';')
            .filter(|&len| len <= 10)
            .and_then(|len| entity(&tail[1..1 + len]).map(|c| (c, len + 2)));
        match replaced {
            Some((c, used)) => {
                out.push(c);
                rest = &tail[used..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    Ok(Cow::Owned(out))
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let code = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => name.strip_prefix('#')?.parse::<u32>().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

fn find_bytes(hay: &[u8], pattern: &[u8]) -> Option<usize> {
    match pattern {
        [] => Some(0),
        [one] => hay.iter().position(|b| b == one),
        [first, ..] => {
            let mut from = 0;
            while let Some(i) = hay.get(from..)?.iter().position(|b| b == first) {
                let at = from + i;
                if hay[at..].starts_with(pattern) {
                    return Some(at);
                }
                from = at + 1;
            }
            None
        }
    }
}

/// The reader. See the module documentation.
pub(crate) struct XmlReader<R> {
    src: R,
    buf: Vec<u8>,
    /// Index in `buf` of the first byte not yet handed out.
    pos: usize,
    /// Offset in the file of `buf[0]`.
    base: u64,
    eof: bool,
    started: bool,
    max_token: usize,
    /// Index in `buf` of the token handed out last. Valid until the next
    /// call of `next`.
    last: usize,
    /// An end is owed for an element written as `<a/>`.
    pending_end: bool,
    /// The names of the open elements, end to end, and where each starts.
    names: Vec<u8>,
    marks: Vec<usize>,
    root_closed: bool,
    capture: Option<Vec<u8>>,
}

impl<R: Read> XmlReader<R> {
    /// A reader over `src` that refuses any single tag or run of text
    /// longer than `max_token` bytes.
    pub(crate) fn new(src: R, max_token: usize) -> XmlReader<R> {
        XmlReader {
            src,
            buf: Vec::new(),
            pos: 0,
            base: 0,
            eof: false,
            started: false,
            max_token: max_token.max(1024),
            last: 0,
            pending_end: false,
            names: Vec::new(),
            marks: Vec::new(),
            root_closed: false,
            capture: None,
        }
    }

    /// Offset in the file of the next byte to be read.
    pub(crate) fn offset(&self) -> u64 {
        self.base + self.pos as u64
    }

    /// How many elements are open.
    pub(crate) fn depth(&self) -> usize {
        self.marks.len()
    }

    /// Starts keeping the raw bytes of every token, beginning with the one
    /// handed out last.
    pub(crate) fn capture_from_last(&mut self) {
        self.capture = Some(self.buf.get(self.last..self.pos).unwrap_or_default().to_vec());
    }

    /// Stops keeping raw bytes and returns what was kept.
    pub(crate) fn end_capture(&mut self) -> Vec<u8> {
        self.capture.take().unwrap_or_default()
    }

    /// The next token, or `None` at the end of the file.
    pub(crate) fn next(&mut self) -> Result<Option<Token<'_>>, WspError> {
        if self.pending_end {
            self.pending_end = false;
            self.pop_name();
            let at = self.offset();
            return Ok(Some(Token {
                kind: Kind::End,
                raw: &[],
                name: &[],
                attrs: &[],
                span: Span { start: at, end: at },
            }));
        }
        if self.pos >= CHUNK {
            self.buf.drain(..self.pos);
            self.base += self.pos as u64;
            self.pos = 0;
        }
        if !self.started {
            self.started = true;
            self.skip_byte_order_mark()?;
        }
        if !self.ensure(1)? {
            if let Some(&mark) = self.marks.last() {
                let name = String::from_utf8_lossy(&self.names[mark..]).into_owned();
                return Err(WspError::xml(
                    self.offset(),
                    format!("the file ends inside <{name}>"),
                ));
            }
            return Ok(None);
        }
        let start = self.pos;
        let (mut kind, end) = if self.buf[start] == b'<' {
            self.markup_end(start)?
        } else {
            (Kind::Text, self.text_end(start)?)
        };
        self.last = start;
        self.pos = end;
        let span = Span {
            start: self.base + start as u64,
            end: self.base + end as u64,
        };
        let (mut name, mut attrs) = (start..start, start..start);
        match kind {
            Kind::Start => {
                let mut inner_end = end - 1;
                let empty = inner_end > start + 1 && self.buf[inner_end - 1] == b'/';
                if empty {
                    inner_end -= 1;
                }
                let name_start = start + 1;
                let name_len = self.buf[name_start..inner_end]
                    .iter()
                    .position(u8::is_ascii_whitespace)
                    .unwrap_or(inner_end - name_start);
                if name_len == 0 {
                    return Err(WspError::xml(span.start, "a tag without a name"));
                }
                if self.root_closed {
                    return Err(WspError::xml(span.start, "a second root element"));
                }
                if self.marks.len() >= MAX_DEPTH {
                    return Err(WspError::xml(
                        span.start,
                        format!("elements nested more than {MAX_DEPTH} deep"),
                    ));
                }
                name = name_start..name_start + name_len;
                attrs = name.end..inner_end;
                self.marks.push(self.names.len());
                self.names.extend_from_slice(&self.buf[name.clone()]);
                self.pending_end = empty;
            }
            Kind::End => {
                let closing = trim_end(&self.buf[start + 2..end - 1]);
                let Some(&mark) = self.marks.last() else {
                    return Err(WspError::xml(span.start, "an end tag with nothing open"));
                };
                if &self.names[mark..] != closing {
                    let open = String::from_utf8_lossy(&self.names[mark..]).into_owned();
                    let closing = String::from_utf8_lossy(closing).into_owned();
                    return Err(WspError::xml(span.start, format!("</{closing}> closes <{open}>")));
                }
                self.pop_name();
            }
            Kind::Text if self.marks.is_empty() => kind = Kind::Other,
            _ => {}
        }
        if let Some(kept) = &mut self.capture {
            kept.extend_from_slice(&self.buf[start..end]);
        }
        Ok(Some(Token {
            kind,
            raw: &self.buf[start..end],
            name: &self.buf[name],
            attrs: &self.buf[attrs],
            span,
        }))
    }

    /// Reads to the end of the element whose start tag was handed out last
    /// (or of any element `levels` deep) and returns the offset just past
    /// its end tag.
    pub(crate) fn skip_to_depth(&mut self, depth: usize) -> Result<u64, WspError> {
        loop {
            match self.next()? {
                Some(token) => {
                    let end = token.span.end;
                    if token.kind == Kind::End && self.depth() <= depth {
                        return Ok(end);
                    }
                }
                None => return Err(WspError::xml(self.offset(), "the file ends early")),
            }
        }
    }

    fn pop_name(&mut self) {
        if let Some(mark) = self.marks.pop() {
            self.names.truncate(mark);
            if self.marks.is_empty() {
                self.root_closed = true;
            }
        }
    }

    fn skip_byte_order_mark(&mut self) -> Result<(), WspError> {
        self.ensure(3)?;
        let head = &self.buf[self.pos..];
        if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
            self.pos += 3;
        } else if head.starts_with(&[0xFE, 0xFF]) || head.starts_with(&[0xFF, 0xFE]) {
            return Err(WspError::Unsupported(
                "the file is UTF-16 text, and only UTF-8 workspaces are read".into(),
            ));
        }
        Ok(())
    }

    /// Makes `count` bytes available from `pos` on. False when the file
    /// ends first.
    fn ensure(&mut self, count: usize) -> Result<bool, WspError> {
        while self.buf.len() - self.pos < count {
            if !self.more()? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Reads another chunk. False at the end of the file.
    fn more(&mut self) -> Result<bool, WspError> {
        if self.eof {
            return Ok(false);
        }
        if self.buf.len() - self.pos > self.max_token {
            return Err(WspError::Unsupported(format!(
                "one tag or text at byte {} is longer than {} bytes",
                self.offset(),
                self.max_token
            )));
        }
        let old = self.buf.len();
        self.buf.resize(old + CHUNK, 0);
        let read = loop {
            match self.src.read(&mut self.buf[old..]) {
                Ok(read) => break read,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => {
                    self.buf.truncate(old);
                    return Err(e.into());
                }
            }
        };
        self.buf.truncate(old + read);
        self.eof = read == 0;
        Ok(read > 0)
    }

    fn ends_early(&self, what: &str) -> WspError {
        WspError::xml(self.offset(), format!("the file ends inside {what}"))
    }

    /// Index in `buf` of `pattern` at or after `from`.
    fn find(&mut self, mut from: usize, pattern: &[u8], what: &str) -> Result<usize, WspError> {
        loop {
            let len = self.buf.len();
            if let Some(i) = find_bytes(&self.buf[from.min(len)..], pattern) {
                return Ok(from.min(len) + i);
            }
            from = from.max(len.saturating_sub(pattern.len() - 1));
            if !self.more()? {
                return Err(self.ends_early(what));
            }
        }
    }

    /// The kind of the markup at `start` and the index just past it.
    fn markup_end(&mut self, start: usize) -> Result<(Kind, usize), WspError> {
        if !self.ensure(2)? {
            return Err(self.ends_early("a tag"));
        }
        match self.buf[start + 1] {
            b'?' => {
                let end = self.find(start + 2, b"?>", "a processing instruction")? + 2;
                if self.base == 0 && self.buf[start..end].starts_with(b"<?xml") {
                    check_encoding(&self.buf[start..end])?;
                }
                Ok((Kind::Other, end))
            }
            b'!' => {
                self.ensure(9)?;
                let head = &self.buf[start..];
                if head.starts_with(b"<!--") {
                    Ok((Kind::Other, self.find(start + 4, b"-->", "a comment")? + 3))
                } else if head.starts_with(b"<![CDATA[") {
                    Ok((Kind::CData, self.find(start + 9, b"]]>", "a CDATA section")? + 3))
                } else {
                    Err(WspError::Unsupported(
                        "the file has a document type declaration, which FlowJo does not write".into(),
                    ))
                }
            }
            b'/' => Ok((Kind::End, self.find(start + 2, b">", "an end tag")? + 1)),
            _ => Ok((Kind::Start, self.tag_end(start + 1)?)),
        }
    }

    /// Index just past the `>` that ends the start tag, which is the first
    /// one outside a quoted attribute value.
    fn tag_end(&mut self, mut at: usize) -> Result<usize, WspError> {
        let mut quote = 0u8;
        loop {
            let hay = &self.buf[at..];
            let found = if quote == 0 {
                hay.iter().position(|&b| b == b'>' || b == b'"' || b == b'\'')
            } else {
                hay.iter().position(|&b| b == quote)
            };
            match found {
                Some(i) => {
                    let byte = hay[i];
                    at += i + 1;
                    if quote != 0 {
                        quote = 0;
                    } else if byte == b'>' {
                        return Ok(at);
                    } else {
                        quote = byte;
                    }
                }
                None => {
                    at = self.buf.len();
                    if !self.more()? {
                        return Err(self.ends_early("a tag"));
                    }
                }
            }
        }
    }

    /// Index of the `<` that ends the text starting at `start`, or of the
    /// end of the file.
    fn text_end(&mut self, start: usize) -> Result<usize, WspError> {
        let mut at = start;
        loop {
            if let Some(i) = self.buf[at..].iter().position(|&b| b == b'<') {
                return Ok(at + i);
            }
            at = self.buf.len();
            if !self.more()? {
                return Ok(at);
            }
        }
    }
}

/// Refuses an XML declaration that names an encoding other than UTF-8.
fn check_encoding(declaration: &[u8]) -> Result<(), WspError> {
    let Some(at) = find_bytes(declaration, b"encoding") else {
        return Ok(());
    };
    let rest = &declaration[at + 8..];
    let Some(open) = rest.iter().position(|&b| b == b'"' || b == b'\'') else {
        return Ok(());
    };
    let value = &rest[open + 1..];
    let len = value.iter().position(|&b| b == rest[open]).unwrap_or(value.len());
    let name = String::from_utf8_lossy(&value[..len]).to_ascii_lowercase();
    if matches!(name.as_str(), "utf-8" | "utf8" | "us-ascii" | "ascii") {
        Ok(())
    } else {
        Err(WspError::Unsupported(format!(
            "the file is {name} text, and only UTF-8 workspaces are read"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A source that gives one byte per read, to put every boundary inside
    /// every kind of token.
    struct Trickle<'a>(&'a [u8]);

    impl Read for Trickle<'_> {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            match self.0.split_first() {
                Some((&byte, rest)) if !out.is_empty() => {
                    out[0] = byte;
                    self.0 = rest;
                    Ok(1)
                }
                _ => Ok(0),
            }
        }
    }

    fn tokens(source: impl Read) -> Result<Vec<String>, WspError> {
        let mut reader = XmlReader::new(source, 1 << 20);
        let mut out = Vec::new();
        while let Some(token) = reader.next()? {
            let mut line = match token.kind {
                Kind::Start => format!("<{}", token.name()?),
                Kind::End => "/".to_owned(),
                Kind::Text => format!("T{}", token.text()?),
                Kind::CData => format!("C{}", token.text()?),
                Kind::Other => continue,
            };
            for attr in token.attrs() {
                let (name, value) = attr?;
                line.push_str(&format!(
                    " {}={}",
                    String::from_utf8_lossy(name),
                    decode(value, true, 0)?
                ));
            }
            out.push(line);
        }
        Ok(out)
    }

    const DOC: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- a > b -->\n<a x=\"1 &lt; 2\"  y='say \"hi\" > now'><b:c d:e=\"&#65;&#x42;&amp;NBSP\"/>one &amp; two<![CDATA[<raw>]]></a>\n";

    #[test]
    fn reads_tags_attributes_text_and_cdata() {
        let got = tokens(DOC.as_bytes()).unwrap();
        assert_eq!(
            got,
            [
                "<a x=1 < 2 y=say \"hi\" > now",
                "<b:c d:e=AB&NBSP",
                "/",
                "Tone & two",
                "C<raw>",
                "/"
            ]
        );
    }

    #[test]
    fn chunk_boundaries_do_not_matter() {
        assert_eq!(
            tokens(Trickle(DOC.as_bytes())).unwrap(),
            tokens(DOC.as_bytes()).unwrap()
        );
    }

    #[test]
    fn spans_cover_the_file() {
        let mut reader = XmlReader::new(DOC.as_bytes(), 1 << 20);
        let mut at = 3; // after the byte order mark
        while let Some(token) = reader.next().unwrap() {
            assert_eq!(token.span.start, at);
            assert_eq!(
                token.raw,
                &DOC.as_bytes()[token.span.start as usize..token.span.end as usize]
            );
            at = token.span.end;
        }
        assert_eq!(at as usize, DOC.len());
    }

    #[test]
    fn capture_returns_an_element_as_written() {
        let mut reader = XmlReader::new(DOC.as_bytes(), 1 << 20);
        loop {
            let token = reader.next().unwrap().unwrap();
            if token.kind == Kind::Start && token.local() == b"c" {
                break;
            }
        }
        reader.capture_from_last();
        let depth = reader.depth() - 1;
        reader.skip_to_depth(depth).unwrap();
        assert_eq!(reader.end_capture(), b"<b:c d:e=\"&#65;&#x42;&amp;NBSP\"/>");
    }

    #[test]
    fn damaged_documents_are_errors() {
        for bad in [
            "<a><b></a></b>",
            "<a>",
            "<a",
            "<a x=1/>",
            "</a>",
            "<a/><b/>",
            "<!DOCTYPE a><a/>",
            "<a><!-- </a>",
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?><a/>",
            "<>",
        ] {
            assert!(tokens(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn every_truncation_ends_without_a_panic() {
        for cut in 0..DOC.len() {
            let _ = tokens(&DOC.as_bytes()[..cut]);
        }
    }

    #[test]
    fn a_tag_longer_than_the_limit_is_refused() {
        let doc = format!("<a x=\"{}\"/>", "y".repeat(3 * CHUNK));
        let mut reader = XmlReader::new(doc.as_bytes(), CHUNK);
        assert!(matches!(reader.next(), Err(WspError::Unsupported(_))));
    }

    #[test]
    fn nesting_is_limited() {
        let doc = "<a>".repeat(MAX_DEPTH + 1);
        assert!(tokens(doc.as_bytes()).is_err());
    }
}
