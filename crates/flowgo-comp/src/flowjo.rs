//! Matrices in FlowJo's file format.
//!
//! FlowJo writes a matrix as a `transforms:spilloverMatrix` element, in its
//! workspaces (`.wsp`) and in the matrix files (`.mtx`) its matrix editor
//! saves:
//!
//! ```xml
//! <transforms:spilloverMatrix prefix="Comp-" name="Panel 1" suffix="">
//!   <data-type:parameters>
//!     <data-type:parameter data-type:name="FITC-A"/>
//!     <data-type:parameter data-type:name="PE-A"/>
//!   </data-type:parameters>
//!   <transforms:spillover data-type:parameter="FITC-A">
//!     <transforms:coefficient data-type:parameter="FITC-A" transforms:value="1"/>
//!     <transforms:coefficient data-type:parameter="PE-A" transforms:value="0.12"/>
//!   </transforms:spillover>
//!   <transforms:spillover data-type:parameter="PE-A">…</transforms:spillover>
//! </transforms:spilloverMatrix>
//! ```
//!
//! A spectral matrix carries `spectral="1"` and lists more coefficients per
//! row than it has rows: one per detector.
//!
//! [`read_matrices`] finds every such element in a document, so it reads a
//! matrix file and a whole workspace alike. Attributes FlowGo has no use for
//! are kept in [`SpilloverMatrix::attributes`] and written back by
//! [`write_matrix`], so a matrix FlowJo made goes back to FlowJo as it came.

use std::borrow::Cow;
use std::fmt::Write as _;

use crate::error::CompError;
use crate::matrix::{Output, SpilloverMatrix};

const ELEMENT: &str = "spilloverMatrix";

/// FlowGo's own attribute on a matrix's parameter: what the result
/// measures, such as "PE". FlowJo has no place for it, and FlowGo reads it
/// back. It has no prefix, so that no namespace has to be declared for it.
const LABEL: &str = "flowgoLabel";

/// Reads every matrix in `xml`, in document order.
///
/// A FlowJo workspace lists its matrices once under `Matrices` and again
/// inside every sample they are applied to, and all of those are returned.
pub fn read_matrices(xml: &str) -> Result<Vec<SpilloverMatrix>, CompError> {
    let mut matrices = Vec::new();
    let mut from = 0;
    while let Some((start, end)) = next_element(xml, from) {
        matrices.push(read_matrix(&xml[start..end])?);
        from = end;
    }
    Ok(matrices)
}

/// The byte range of the first matrix element at or after `from`, from its
/// `<` to the end of its closing tag. Lets a workspace reader tell which
/// sample a matrix sits in.
///
/// `from` is 0 or the end of an element found before. It must not point
/// into a comment.
pub fn next_element(xml: &str, from: usize) -> Option<(usize, usize)> {
    // Never inside a comment or a CDATA section.
    let mut cursor = from;
    loop {
        let before = xml.get(cursor..)?;
        let at = cursor + before.find(ELEMENT)?;
        let after = at + ELEMENT.len();
        let before = &xml[cursor..at];
        // A mention inside a comment or a CDATA section is not an element.
        let hidden = [("<!--", "-->"), ("<![CDATA[", "]]>")]
            .into_iter()
            .find(|(open, close)| before.rfind(open).is_some_and(|o| !before[o..].contains(close)));
        if let Some((_, close)) = hidden {
            cursor = at + xml[at..].find(close)? + close.len();
            continue;
        }
        // The name must sit in a start tag: "<spilloverMatrix" or
        // "<prefix:spilloverMatrix", followed by a space or the tag's end.
        let start = before.rfind('<').map(|s| cursor + s);
        let lead_ok = start.is_some_and(|start| {
            let lead = &xml[start + 1..at];
            lead.is_empty() || (lead.ends_with(':') && lead[..lead.len() - 1].chars().all(is_name_char))
        });
        let after_ok = xml[after..]
            .chars()
            .next()
            .is_some_and(|c| c.is_whitespace() || c == '>' || c == '/');
        match start {
            Some(start) if lead_ok && after_ok => return Some((start, element_end(xml, start)?)),
            _ => cursor = after,
        }
    }
}

/// Reads one matrix element. `xml` must start at the element's `<`.
pub fn read_matrix(xml: &str) -> Result<SpilloverMatrix, CompError> {
    let mut scanner = Scanner { text: xml, at: 0 };
    let root = scanner
        .next_tag()?
        .filter(|tag| tag.kind != Kind::Close && local(tag.name) == ELEMENT)
        .ok_or_else(|| CompError::Parse("the text does not start with a spilloverMatrix element".into()))?;

    let mut name = String::new();
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut spectral = false;
    let mut attributes = Vec::new();
    for (key, value) in root.attributes {
        match key {
            "name" => name = value.into_owned(),
            "prefix" => prefix = value.into_owned(),
            "suffix" => suffix = value.into_owned(),
            "spectral" => spectral = matches!(value.as_ref(), "1" | "true"),
            _ => attributes.push((key.to_string(), value.into_owned())),
        }
    }

    let mut outputs: Vec<Output> = Vec::new();
    // One entry per spillover element: the row's parameter and its
    // coefficients by parameter name.
    let mut rows: Vec<(String, Vec<(String, f64)>)> = Vec::new();
    let mut in_parameters = false;
    let mut in_row = false;
    let mut depth = usize::from(root.kind == Kind::Open);
    while depth > 0 {
        let tag = scanner
            .next_tag()?
            .ok_or_else(|| CompError::Parse(format!("matrix {name:?} is not closed")))?;
        match (tag.kind, local(tag.name)) {
            (Kind::Close, element) => {
                depth -= 1;
                match element {
                    "parameters" => in_parameters = false,
                    "spillover" => in_row = false,
                    _ => {}
                }
            }
            (kind, element) => {
                if kind == Kind::Open {
                    depth += 1;
                }
                match element {
                    "parameters" => in_parameters = kind == Kind::Open,
                    "parameter" if in_parameters => {
                        let detector = tag.attribute("name").ok_or_else(|| {
                            CompError::Parse(format!("a parameter of matrix {name:?} has no name"))
                        })?;
                        outputs.push(Output {
                            detector: detector.into_owned(),
                            label: tag.attribute(LABEL).map(Cow::into_owned),
                            infix: tag.attribute("userProvidedCompInfix").map(Cow::into_owned),
                        });
                    }
                    "spillover" => {
                        let parameter = tag.attribute("parameter").ok_or_else(|| {
                            CompError::Parse(format!("a row of matrix {name:?} has no parameter"))
                        })?;
                        rows.push((parameter.into_owned(), Vec::new()));
                        in_row = kind == Kind::Open;
                    }
                    "coefficient" if in_row => {
                        let parameter = tag.attribute("parameter");
                        let value = tag.attribute("value").and_then(|v| v.trim().parse::<f64>().ok());
                        let (Some(parameter), Some(value), Some(row)) = (parameter, value, rows.last_mut())
                        else {
                            return Err(CompError::Parse(format!(
                                "a coefficient of matrix {name:?} lacks its parameter or its value"
                            )));
                        };
                        row.1.push((parameter.into_owned(), value));
                    }
                    _ => {}
                }
            }
        }
    }

    // A file without a parameter list still says everything in its rows.
    if outputs.is_empty() {
        outputs = rows
            .iter()
            .map(|(parameter, _)| Output::new(parameter.clone()))
            .collect();
    }
    // The detectors are every parameter the rows name, in the order they
    // first appear.
    let mut detectors: Vec<String> = Vec::new();
    for (_, coefficients) in &rows {
        for (parameter, _) in coefficients {
            if !detectors.contains(parameter) {
                detectors.push(parameter.clone());
            }
        }
    }
    let m = detectors.len();
    let mut values = vec![0.0; outputs.len() * m];
    let mut filled = vec![false; outputs.len()];
    for (parameter, coefficients) in &rows {
        let row = outputs
            .iter()
            .position(|o| o.detector == *parameter)
            .filter(|row| !filled[*row])
            .ok_or_else(|| {
                CompError::Parse(format!(
                    "matrix {name:?} has a row for {parameter:?}, which is not one of its parameters or is given twice"
                ))
            })?;
        filled[row] = true;
        for (detector, value) in coefficients {
            if let Some(column) = detectors.iter().position(|d| d == detector) {
                values[row * m + column] = *value;
            }
        }
    }
    if let Some(row) = filled.iter().position(|f| !f) {
        return Err(CompError::Parse(format!(
            "matrix {name:?} has no row for its parameter {:?}",
            outputs[row].detector
        )));
    }

    let mut matrix = SpilloverMatrix::new(name, outputs, detectors, values)
        .map_err(|e| CompError::Parse(e.to_string()))?;
    matrix.prefix = prefix;
    matrix.suffix = suffix;
    matrix.spectral = spectral;
    matrix.attributes = attributes;
    Ok(matrix)
}

/// Writes `matrix` as a `transforms:spilloverMatrix` element, the way FlowJo
/// does: one line per tag, the Gating-ML prefixes `transforms` and
/// `data-type`, and every detector listed in every row.
///
/// The element is a fragment. The document it goes into must declare the two
/// prefixes, as FlowJo workspaces and matrix files do on their root element.
/// An output's label is written as an attribute of FlowGo's own, and a
/// matrix without labels has none of them. Weights are not written.
pub fn write_matrix(matrix: &SpilloverMatrix) -> String {
    let mut xml = String::new();
    xml.push_str("<transforms:spilloverMatrix");
    if matrix.spectral {
        xml.push_str(" spectral=\"1\"");
    }
    push_attribute(&mut xml, "prefix", &matrix.prefix);
    push_attribute(&mut xml, "name", &matrix.name);
    for (key, value) in &matrix.attributes {
        let modelled = matches!(key.as_str(), "name" | "prefix" | "suffix" | "spectral");
        if !modelled && !key.is_empty() && key.chars().all(is_name_char) {
            push_attribute(&mut xml, key, value);
        }
    }
    push_attribute(&mut xml, "suffix", &matrix.suffix);
    xml.push_str(">\n<data-type:parameters>\n");
    for output in matrix.outputs() {
        xml.push_str("<data-type:parameter");
        push_attribute(&mut xml, "data-type:name", &output.detector);
        if let Some(infix) = &output.infix {
            push_attribute(&mut xml, "userProvidedCompInfix", infix);
        }
        if let Some(label) = &output.label {
            push_attribute(&mut xml, LABEL, label);
        }
        xml.push_str("/>\n");
    }
    xml.push_str("</data-type:parameters>\n");
    let m = matrix.detectors().len();
    for (row, output) in matrix.outputs().iter().enumerate() {
        xml.push_str("<transforms:spillover");
        push_attribute(&mut xml, "data-type:parameter", &output.detector);
        if let Some(infix) = &output.infix {
            push_attribute(&mut xml, "userProvidedCompInfix", infix);
        }
        xml.push_str(">\n");
        for (column, detector) in matrix.detectors().iter().enumerate() {
            xml.push_str("<transforms:coefficient");
            push_attribute(&mut xml, "data-type:parameter", detector);
            // Rust prints the shortest text that reads back as the same
            // number, never with an exponent.
            push_attribute(
                &mut xml,
                "transforms:value",
                &matrix.values()[row * m + column].to_string(),
            );
            xml.push_str("/>\n");
        }
        xml.push_str("</transforms:spillover>\n");
    }
    xml.push_str("</transforms:spilloverMatrix>");
    xml
}

fn push_attribute(xml: &mut String, key: &str, value: &str) {
    xml.push(' ');
    xml.push_str(key);
    xml.push_str("=\"");
    for c in value.chars() {
        match c {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            c if c.is_control() => {
                let _ = write!(xml, "&#{};", u32::from(c));
            }
            c => xml.push(c),
        }
    }
    xml.push('"');
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':')
}

/// The part of a tag or attribute name after its namespace prefix.
fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

/// Where the element starting at `start` ends.
fn element_end(xml: &str, start: usize) -> Option<usize> {
    let mut scanner = Scanner { text: xml, at: start };
    let mut depth = 0usize;
    loop {
        let tag = scanner.next_tag().ok()??;
        match tag.kind {
            Kind::Open => depth += 1,
            Kind::Close => depth = depth.checked_sub(1)?,
            Kind::Empty => {}
        }
        if depth == 0 {
            return Some(scanner.at);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// `<name …>`
    Open,
    /// `</name>`
    Close,
    /// `<name …/>`
    Empty,
}

struct Tag<'a> {
    kind: Kind,
    name: &'a str,
    attributes: Vec<(&'a str, Cow<'a, str>)>,
}

impl<'a> Tag<'a> {
    /// The value of the attribute whose name, without prefix, is `name`.
    fn attribute(&self, name: &str) -> Option<Cow<'a, str>> {
        self.attributes
            .iter()
            .find(|(key, _)| local(key) == name)
            .map(|(_, value)| value.clone())
    }
}

/// Walks the tags of an XML text. It reads what a matrix element needs:
/// tags and attributes. Text between tags, comments, processing
/// instructions and CDATA sections are skipped.
struct Scanner<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Scanner<'a> {
    fn next_tag(&mut self) -> Result<Option<Tag<'a>>, CompError> {
        loop {
            let Some(open) = self.text[self.at..].find('<') else {
                self.at = self.text.len();
                return Ok(None);
            };
            let start = self.at + open;
            let rest = &self.text[start..];
            let skip_to = |end: &str| rest.find(end).map(|at| start + at + end.len());
            let skipped = if rest.starts_with("<!--") {
                Some(skip_to("-->"))
            } else if rest.starts_with("<![CDATA[") {
                Some(skip_to("]]>"))
            } else if rest.starts_with("<?") {
                Some(skip_to("?>"))
            } else if rest.starts_with("<!") {
                Some(skip_to(">"))
            } else {
                None
            };
            match skipped {
                Some(Some(end)) => self.at = end,
                Some(None) => return Err(CompError::Parse("a comment or declaration is not closed".into())),
                None => {
                    self.at = start + 1;
                    return self.tag().map(Some);
                }
            }
        }
    }

    /// Reads a tag. `self.at` is just past its `<`.
    fn tag(&mut self) -> Result<Tag<'a>, CompError> {
        let unfinished = || CompError::Parse("a tag is not closed".into());
        let close = self.text[self.at..].starts_with('/');
        if close {
            self.at += 1;
        }
        let name = self.name();
        if name.is_empty() {
            return Err(CompError::Parse("a tag has no name".into()));
        }
        let mut attributes = Vec::new();
        loop {
            self.skip_space();
            let rest = &self.text[self.at..];
            if rest.starts_with("/>") {
                self.at += 2;
                return Ok(Tag {
                    kind: Kind::Empty,
                    name,
                    attributes,
                });
            }
            if rest.starts_with('>') {
                self.at += 1;
                let kind = if close { Kind::Close } else { Kind::Open };
                return Ok(Tag {
                    kind,
                    name,
                    attributes,
                });
            }
            let key = self.name();
            if key.is_empty() {
                return Err(if rest.is_empty() {
                    unfinished()
                } else {
                    CompError::Parse(format!("tag {name:?} holds something that is not an attribute"))
                });
            }
            self.skip_space();
            if !self.text[self.at..].starts_with('=') {
                return Err(CompError::Parse(format!("attribute {key:?} has no value")));
            }
            self.at += 1;
            self.skip_space();
            let quote = self.text[self.at..]
                .chars()
                .next()
                .filter(|c| matches!(c, '"' | '\''));
            let Some(quote) = quote else {
                return Err(CompError::Parse(format!(
                    "the value of attribute {key:?} is not quoted"
                )));
            };
            self.at += 1;
            let length = self.text[self.at..].find(quote).ok_or_else(unfinished)?;
            let raw = &self.text[self.at..self.at + length];
            self.at += length + 1;
            attributes.push((key, unescape(raw)));
        }
    }

    fn name(&mut self) -> &'a str {
        let rest = &self.text[self.at..];
        let length = rest.find(|c: char| !is_name_char(c)).unwrap_or(rest.len());
        self.at += length;
        &rest[..length]
    }

    fn skip_space(&mut self) {
        let rest = &self.text[self.at..];
        self.at += rest.len() - rest.trim_start().len();
    }
}

/// Replaces the XML character references in an attribute value. One that is
/// not known is left as it is.
fn unescape(raw: &str) -> Cow<'_, str> {
    if !raw.contains('&') {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let replaced = rest.find(';').and_then(|end| {
            let body = &rest[1..end];
            let c = match body {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let code = match body.strip_prefix("#x").or_else(|| body.strip_prefix("#X")) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok(),
                        None => body.strip_prefix('#').and_then(|decimal| decimal.parse().ok()),
                    };
                    code.and_then(char::from_u32)
                }
            };
            c.map(|c| (c, end + 1))
        });
        match replaced {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPENSATION: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<gating:gatingML xmlns:transforms="t" xmlns:data-type="d">
  <!-- a comment with a <transforms:spilloverMatrix name="decoy"> in it -->
  <transforms:spilloverMatrix prefix="Comp-" name="Panel &amp; &quot;1&quot;" editable="1" color="#00ccff" version="FlowJo-10.10.1" status="FINALIZED" transforms:id="6a8c5b0e" suffix="" >
    <data-type:parameters>
      <data-type:parameter data-type:name="FITC-A"/>
      <data-type:parameter data-type:name='PE-A' />
    </data-type:parameters>
    <transforms:spillover data-type:parameter="FITC-A">
      <transforms:coefficient data-type:parameter="FITC-A" transforms:value="1"/>
      <transforms:coefficient data-type:parameter="PE-A" transforms:value="0.125"/>
    </transforms:spillover>
    <transforms:spillover data-type:parameter="PE-A">
      <transforms:coefficient data-type:parameter="FITC-A" transforms:value="2.5E-2"/>
      <transforms:coefficient data-type:parameter="PE-A" transforms:value="1"/>
    </transforms:spillover>
  </transforms:spilloverMatrix>
  <Keyword name="note" value="spilloverMatrix is only a word here"/>
</gating:gatingML>"##;

    const SPECTRAL: &str = r##"<transforms:spilloverMatrix spectral="1" weightOptAlgorithmType="OLS" prefix="Comp-" name="Example" editable="0" suffix="">
<data-type:parameters>
<data-type:parameter data-type:name="B5 (575)-A" userProvidedCompInfix="Comp-B5 (575)-A"/>
<data-type:parameter data-type:name="V6 (515)-A" userProvidedCompInfix="Comp-V6 (515)-A"/>
</data-type:parameters>
<transforms:spillover data-type:parameter="B5 (575)-A" userProvidedCompInfix="Comp-B5 (575)-A">
<transforms:coefficient data-type:parameter="B4 (545)-A" transforms:value="0.1"/>
<transforms:coefficient data-type:parameter="B5 (575)-A" transforms:value="1"/>
<transforms:coefficient data-type:parameter="V6 (515)-A" transforms:value="0"/>
</transforms:spillover>
<transforms:spillover data-type:parameter="V6 (515)-A" userProvidedCompInfix="Comp-V6 (515)-A">
<transforms:coefficient data-type:parameter="B4 (545)-A" transforms:value="0.0123456789012"/>
<transforms:coefficient data-type:parameter="B5 (575)-A" transforms:value="0"/>
<transforms:coefficient data-type:parameter="V6 (515)-A" transforms:value="1"/>
</transforms:spillover>
</transforms:spilloverMatrix>"##;

    #[test]
    fn a_compensation_matrix_is_read() {
        let matrices = read_matrices(COMPENSATION).unwrap();
        assert_eq!(matrices.len(), 1);
        let matrix = &matrices[0];
        assert_eq!(matrix.name, "Panel & \"1\"");
        assert_eq!((matrix.prefix.as_str(), matrix.suffix.as_str()), ("Comp-", ""));
        assert!(!matrix.spectral);
        assert_eq!(matrix.detectors(), ["FITC-A", "PE-A"]);
        assert_eq!(matrix.values(), [1.0, 0.125, 0.025, 1.0]);
        assert_eq!(matrix.attribute("transforms:id"), Some("6a8c5b0e"));
        assert_eq!(matrix.attribute("color"), Some("#00ccff"));
        assert_eq!(matrix.attributes.len(), 5);
    }

    #[test]
    fn a_spectral_matrix_is_read() {
        let matrix = read_matrix(SPECTRAL).unwrap();
        assert!(matrix.spectral);
        assert_eq!(matrix.attribute("weightOptAlgorithmType"), Some("OLS"));
        assert_eq!(matrix.detectors(), ["B4 (545)-A", "B5 (575)-A", "V6 (515)-A"]);
        assert_eq!(matrix.outputs().len(), 2);
        assert_eq!(matrix.outputs()[1].infix.as_deref(), Some("Comp-V6 (515)-A"));
        assert_eq!(matrix.row(1), Some(&[0.0123456789012, 0.0, 1.0][..]));
        assert_eq!(matrix.output_names(), ["Comp-B5 (575)-A", "Comp-V6 (515)-A"]);
    }

    #[test]
    fn writing_and_reading_give_the_same_matrix() {
        for text in [COMPENSATION, SPECTRAL] {
            let matrix = read_matrices(text).unwrap().remove(0);
            let written = write_matrix(&matrix);
            assert_eq!(read_matrix(&written).unwrap(), matrix);
            // Writing is stable, too.
            assert_eq!(write_matrix(&read_matrix(&written).unwrap()), written);
        }
    }

    #[test]
    fn what_a_result_measures_is_kept() {
        let outputs = vec![Output::labelled("B5-A", "PE & \"co\""), Output::new("V6-A")];
        let detectors = vec!["B5-A".to_string(), "V6-A".to_string(), "V7-A".to_string()];
        let matrix =
            SpilloverMatrix::spectral("x", outputs, detectors, vec![1.0, 0.1, 0.0, 0.0, 1.0, 0.2]).unwrap();
        let written = write_matrix(&matrix);
        assert_eq!(written.matches("flowgoLabel").count(), 1);
        assert_eq!(read_matrix(&written).unwrap(), matrix);
    }

    #[test]
    fn a_written_spectral_matrix_looks_like_flowjos() {
        let written = write_matrix(&read_matrix(SPECTRAL).unwrap());
        let mut lines = written.lines();
        assert_eq!(
            lines.next(),
            Some(
                r#"<transforms:spilloverMatrix spectral="1" prefix="Comp-" name="Example" weightOptAlgorithmType="OLS" editable="0" suffix="">"#
            )
        );
        assert_eq!(lines.next(), Some("<data-type:parameters>"));
        assert_eq!(
            lines.next(),
            Some(
                r#"<data-type:parameter data-type:name="B5 (575)-A" userProvidedCompInfix="Comp-B5 (575)-A"/>"#
            )
        );
        assert!(written.contains(
            r#"<transforms:coefficient data-type:parameter="B4 (545)-A" transforms:value="0.0123456789012"/>"#
        ));
        assert!(written.ends_with("</transforms:spillover>\n</transforms:spilloverMatrix>"));
    }

    #[test]
    fn every_matrix_of_a_document_is_found() {
        let document = format!(
            "<Workspace><Matrices>{SPECTRAL}</Matrices><Sample>{SPECTRAL}\n{COMPENSATION}</Sample></Workspace>"
        );
        let matrices = read_matrices(&document).unwrap();
        assert_eq!(matrices.len(), 3);
        assert_eq!(matrices[0], matrices[1]);
        assert_eq!(matrices[2].name, "Panel & \"1\"");
        let (start, end) = next_element(&document, 0).unwrap();
        assert_eq!(&document[start..end], SPECTRAL);
        assert!(read_matrices("<Workspace/>").unwrap().is_empty());
    }

    #[test]
    fn names_with_markup_characters_survive() {
        let detectors = vec!["A<1> & \"B\"".to_string(), "C'\t".to_string()];
        let mut matrix =
            SpilloverMatrix::compensation("x > y", detectors, vec![1.0, 1e-7, -0.5, 1.0]).unwrap();
        matrix.suffix = "-fixed".into();
        let written = write_matrix(&matrix);
        assert!(written.contains("transforms:value=\"0.0000001\""));
        assert_eq!(read_matrix(&written).unwrap(), matrix);
    }

    #[test]
    fn a_matrix_without_a_parameter_list_is_read_from_its_rows() {
        let text = r#"<spilloverMatrix name="bare"><spillover parameter="A"><coefficient parameter="A" value="1"/><coefficient parameter="B" value="0.5"/></spillover><spillover parameter="B"><coefficient parameter="B" value="1"/></spillover></spilloverMatrix>"#;
        let matrix = read_matrix(text).unwrap();
        assert_eq!(matrix.detectors(), ["A", "B"]);
        // A coefficient that is not listed is zero.
        assert_eq!(matrix.values(), [1.0, 0.5, 0.0, 1.0]);
    }

    #[test]
    fn broken_matrices_are_errors_not_panics() {
        let cases = [
            "<transforms:spilloverMatrix name=\"open\">",
            "<transforms:spilloverMatrix name=\"x\"><transforms:spillover data-type:parameter=\"A\"><transforms:coefficient data-type:parameter=\"A\" transforms:value=\"one\"/></transforms:spillover></transforms:spilloverMatrix>",
            "<transforms:spilloverMatrix name=\"x\"><data-type:parameters><data-type:parameter data-type:name=\"A\"/><data-type:parameter data-type:name=\"B\"/></data-type:parameters><transforms:spillover data-type:parameter=\"A\"><transforms:coefficient data-type:parameter=\"A\" transforms:value=\"1\"/><transforms:coefficient data-type:parameter=\"B\" transforms:value=\"0\"/></transforms:spillover></transforms:spilloverMatrix>",
            "<transforms:spilloverMatrix name=\"x\"><transforms:spillover data-type:parameter=\"A\"><transforms:coefficient data-type:parameter=\"A\" transforms:value=\"1\"/></transforms:spillover><transforms:spillover data-type:parameter=\"A\"><transforms:coefficient data-type:parameter=\"A\" transforms:value=\"1\"/></transforms:spillover></transforms:spilloverMatrix>",
            "<transforms:spilloverMatrix name=\"x\"></transforms:spilloverMatrix>",
            "<transforms:spilloverMatrix name=x></transforms:spilloverMatrix>",
            "<transforms:spilloverMatrix name=\"x",
            "<other/>",
        ];
        for text in cases {
            assert!(read_matrix(text).is_err(), "{text:?} was accepted");
        }
        // An element that never closes is not found, and what was found before it is kept.
        assert!(
            read_matrices("<a><transforms:spilloverMatrix name=\"open\"><b>")
                .unwrap()
                .is_empty()
        );
    }
}
