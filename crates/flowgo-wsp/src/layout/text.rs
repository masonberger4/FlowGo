//! FlowJo's text box, a `StyledText` figure, as plain values.
//!
//! # Measured
//!
//! FlowJo saved a workspace with a text box typed into a layout, and saved
//! it once more after reading it back. The box is a `StyledText` in the
//! layout's `FigList` with its place and size (`x`, `y`, `width`,
//! `height`, in points) and FlowJo's settings of a figure as attributes,
//! a `padding` of 5 points on every side, and one child, `Content`.
//!
//! `Content` holds the words as HTML, written as text: the markup is
//! escaped once more inside the element, as in a plot's `Annotation`. A
//! paragraph is a `p` with a `font` inside it that carries the font's
//! name, the colour and the size (`font-size:11pt`). Line breaks and runs
//! of spaces in the markup are HTML's white space, not the user's: FlowJo
//! breaks the lines of the markup after about 80 characters, and the
//! second save turned such a break into a single space.
//!
//! FlowJo opened a workspace with text boxes this module wrote and
//! changed, and drew them. Measured on its screen at 72 pixels to the
//! inch:
//!
//! * Each `p` is a line of its own, and FlowJo does not wrap words: a box
//!   written 135 points wide around one long line of 14 points was drawn
//!   394 points wide, on one line. A box is never smaller than its words
//!   need (`autoMinimumSize`): the longest line and 16 points across, and
//!   the lines and 16 points down. One line of 12 points made a box 33
//!   points high, and two lines of 11 points are 16 points apart.
//! * The words start 8 points inside the box, not the 5 of `padding`,
//!   and the first baseline is about 1.08 letter heights below that.
//! * A box with `lineWeight="Normal"` has a line around it in the colour
//!   of `stroke`, about 1.5 points wide. That is what FlowJo gives a new
//!   text box. `NoLine` is FlowJo's weight for a figure without a line: it
//!   writes it on the `Annotation` and `Multigraph` of a plot.
//! * The letters are as wide as those of FlowGo's font to within a point
//!   or two a line.
//!
//! # Not verified against FlowJo
//!
//! Reading takes each `br` as a new line too. Whether FlowJo paints the
//! `fill` of a text box over what lies behind it is not known. A box
//! written with `NoLine` has not been opened by FlowJo. Bold, italic, a
//! second font or colour inside one box, and the tokens FlowJo puts in a
//! text for a keyword or a statistic are not modelled: they stay in the
//! file while the words are not changed, and are replaced by plain words
//! when they are.

use super::{FigIds, figure, points};
use crate::model::XmlNode;

/// The font FlowJo gives a new text box.
const FACE: &str = "SansSerif";
/// The letter height FlowJo gives a new text box, in points.
const SIZE: f64 = 11.0;
const BLACK: &str = "#000000";

/// A text box of a layout as plain values.
#[derive(Debug, Clone, PartialEq)]
pub struct TextSpec {
    /// The left edge, the top edge, the width and the height of the box,
    /// in points. The words start `padding` (5 points) inside it.
    pub frame: [f64; 4],
    /// The words. A line break starts a new paragraph.
    pub text: String,
    /// The height of the letters, in points.
    pub size: f64,
    /// The colour of the letters, as FlowJo writes it (`#rrggbb`).
    pub color: String,
    /// The colour of the line around the box, for a box that has one.
    pub border: Option<String>,
}

/// The line weight of a figure without a line around it.
const NO_LINE: &str = "NoLine";
/// The line weight FlowJo gives a new text box.
const NORMAL_LINE: &str = "Normal";

/// What the markup of a text box says.
#[derive(Debug, Default, PartialEq)]
struct Words {
    text: String,
    face: Option<String>,
    color: Option<String>,
    size: Option<f64>,
}

/// The character an HTML entity stands for, for the ones FlowJo writes.
fn entity(name: &str) -> Option<char> {
    Some(match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        _ => {
            let code = match name.strip_prefix("#x").or_else(|| name.strip_prefix("#X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => name.strip_prefix('#')?.parse::<u32>().ok()?,
            };
            char::from_u32(code)?
        }
    })
}

/// The value of an attribute of a start tag, entities replaced.
fn tag_attribute(tag: &str, name: &str) -> Option<String> {
    let mut rest = tag;
    loop {
        let at = rest.to_ascii_lowercase().find(name)?;
        let before = rest[..at].chars().next_back();
        let after = rest[at + name.len()..].trim_start();
        rest = &rest[at + name.len()..];
        // The name must stand alone: `color`, not the `color` in a style.
        if before.is_some_and(|c| !c.is_ascii_whitespace()) || !after.starts_with('=') {
            continue;
        }
        let value = after[1..].trim_start();
        let value = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
            _ => value.split_ascii_whitespace().next().unwrap_or_default(),
        };
        return Some(plain(value));
    }
}

/// Text with its entities replaced.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let replaced = tail[1..]
            .find(';')
            .filter(|len| *len <= 10)
            .and_then(|len| entity(&tail[1..=len]).map(|c| (c, len + 2)));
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
    out
}

/// The length of a `font-size` in a style, in points.
fn font_size(style: &str) -> Option<f64> {
    let lower = style.to_ascii_lowercase();
    let value = lower.split("font-size").nth(1)?.trim_start().strip_prefix(':')?;
    let value = value.split(';').next()?.trim();
    let number = value.trim_end_matches(|c: char| c.is_ascii_alphabetic()).trim();
    number
        .parse::<f64>()
        .ok()
        .filter(|size| size.is_finite() && *size > 0.0)
}

/// Where a tag that starts at the `<` at the head of `html` ends: just
/// past its `>`. A `>` inside a quoted value does not end it.
fn tag_end(html: &str) -> Option<usize> {
    let mut quote = None;
    for (at, c) in html.char_indices().skip(1) {
        match (quote, c) {
            (None, '>') => return Some(at + 1),
            (None, '"' | '\'') => quote = Some(c),
            (Some(open), c) if c == open => quote = None,
            _ => {}
        }
    }
    None
}

/// Reads the HTML of a text box: its words, a line for each paragraph,
/// and the first font, colour and size it names.
fn read(html: &str) -> Words {
    let mut words = Words::default();
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    // White space is one space between words and nothing at the edges of
    // a line, as in HTML.
    let mut space = false;
    let mut hidden: Option<String> = None;
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let tag = rest
            .starts_with('<')
            .then(|| tag_end(rest))
            .flatten()
            .filter(|end| {
                rest[1..*end].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!')
            });
        let Some(end) = tag else {
            // Words, up to the next tag. The first letter is a word's
            // even when it is a "<" that starts no tag.
            let first = rest.chars().next().map_or(1, char::len_utf8);
            let until = rest[first..].find('<').map_or(rest.len(), |at| at + first);
            if hidden.is_none() {
                for c in plain(&rest[..until]).chars() {
                    if matches!(c, ' ' | '\t' | '\n' | '\r') {
                        space = true;
                        continue;
                    }
                    if space && !line.is_empty() {
                        line.push(' ');
                    }
                    space = false;
                    line.push(c);
                }
            }
            rest = &rest[until..];
            continue;
        };
        let inside = rest[1..end - 1].trim().trim_end_matches('/');
        rest = &rest[end..];
        let closing = inside.starts_with('/');
        let name: String = inside
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        if let Some(until) = &hidden {
            if closing && name == *until {
                hidden = None;
            }
            continue;
        }
        match name.as_str() {
            "head" | "style" | "script" | "title" if !closing => hidden = Some(name),
            "br" => {
                lines.push(std::mem::take(&mut line));
                space = false;
            }
            "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                // Words outside a paragraph are a line of their own; a
                // paragraph is a line even when it is empty.
                if closing || !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                }
                space = false;
            }
            "font" | "span" if !closing => {
                if words.face.is_none() {
                    words.face = tag_attribute(inside, "face").filter(|face| !face.is_empty());
                }
                if words.color.is_none() {
                    words.color = tag_attribute(inside, "color").filter(|color| !color.is_empty());
                }
                if words.size.is_none() {
                    words.size = tag_attribute(inside, "style").as_deref().and_then(font_size);
                }
            }
            _ => {}
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    words.text = lines.join("\n");
    words
}

/// The HTML FlowJo keeps in `Content`, from the element's text. FlowJo
/// escapes the markup; markup that is not escaped is taken as it is.
fn html_of(content: &str) -> String {
    if content.contains('<') {
        return content.to_owned();
    }
    match crate::xml::decode(content.as_bytes(), false, 0) {
        Ok(html) => html.into_owned(),
        Err(_) => content.to_owned(),
    }
}

/// The text of a `Content` element for these words: FlowJo's markup of a
/// paragraph for each line, escaped the way FlowJo escapes it.
fn content(text: &str, face: &str, color: &str, size: f64) -> String {
    let mut html = String::new();
    let quoted = |value: &str| value.replace('&', "&amp;").replace('"', "&quot;");
    let font = format!(
        "<font face=\"{}\" color=\"{}\" style=\"font-size:{}pt;\">",
        quoted(face),
        quoted(color),
        crate::write::number(size)
    );
    let lines: Vec<&str> = if text.is_empty() {
        vec![""]
    } else {
        text.split('\n').collect()
    };
    for line in lines {
        html.push_str("    <p style=\"margin-top:0;\">\n      ");
        html.push_str(&font);
        for c in line.chars() {
            match c {
                '&' => html.push_str("&amp;"),
                '<' => html.push_str("&lt;"),
                '>' => html.push_str("&gt;"),
                '"' => html.push_str("&quot;"),
                '\u{a0}' => html.push_str("&nbsp;"),
                '\t' => html.push(' '),
                c if c.is_control() => {}
                // FlowJo writes a letter outside ASCII as its number.
                c if !c.is_ascii() => html.push_str(&format!("&#{};", u32::from(c))),
                c => html.push(c),
            }
        }
        html.push_str("</font>\n    </p>\n");
    }
    let mut escaped = String::with_capacity(html.len() * 2);
    for c in html.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\n' => escaped.push_str("&#xA;"),
            c => escaped.push(c),
        }
    }
    escaped
}

fn words_of(text: &XmlNode) -> Words {
    read(&html_of(
        text.child("Content").map_or("", |content| content.text.as_str()),
    ))
}

impl TextSpec {
    /// What a `StyledText` element holds. Words in several fonts, sizes or
    /// colours are read as the first of each.
    pub fn of(text: &XmlNode) -> TextSpec {
        let own = |name: &str| text.number(name).unwrap_or(0.0);
        let words = words_of(text);
        TextSpec {
            frame: [own("x"), own("y"), own("width"), own("height")],
            text: words.text,
            size: words.size.unwrap_or(SIZE),
            color: words.color.unwrap_or_else(|| BLACK.to_owned()),
            border: text
                .attr("lineWeight")
                .filter(|weight| !weight.trim().is_empty() && !weight.trim().eq_ignore_ascii_case(NO_LINE))
                .map(|_| text.attr("stroke").unwrap_or(BLACK).to_owned()),
        }
    }
}

/// A new `StyledText` element: a text box as FlowJo 10.10.1 writes one,
/// in FlowJo's font, with a line around it when the spec has a border.
/// `z` is its place in the layout's stack of figures.
pub fn new_text(spec: &TextSpec, z: u32, ids: &mut FigIds) -> XmlNode {
    let number = crate::write::number;
    let [x, y, width, height] = spec.frame.map(points);
    let mut text = XmlNode::new(
        "StyledText",
        &[
            ("x", &number(x)),
            ("y", &number(y)),
            ("width", &number(width)),
            ("height", &number(height)),
        ],
    );
    let rest = figure(
        "StyledText",
        if spec.border.is_some() {
            NORMAL_LINE
        } else {
            NO_LINE
        },
        "#ffffff",
        spec.border.as_deref().unwrap_or(BLACK),
        false,
        &ids.next("com.treestar.layout.presentation.FigStyledText"),
        &[
            ("autoFitContents", "0"),
            ("autoMinimumSize", "1"),
            ("padding", "5,5,5,5"),
            ("z", &z.to_string()),
        ],
    );
    text.attributes.extend(rest.attributes);
    let mut words = XmlNode::new("Content", &[]);
    words.text = content(&spec.text, FACE, &spec.color, spec.size);
    text.children.push(words);
    text
}

/// Brings a `StyledText` element up to date with `now`, changing only what
/// the element holds differently. A box that is moved or resized keeps its
/// `Content` as FlowJo wrote it. Changed words, or a changed size or
/// colour of the letters, are written as plain paragraphs in the font the
/// box had. A box that gets a line keeps the weight of the line it had,
/// or gets FlowJo's usual one.
pub fn update_text(text: &mut XmlNode, now: &TextSpec) {
    let was = TextSpec::of(text);
    let frame = now.frame.map(points);
    for ((name, before), value) in ["x", "y", "width", "height"]
        .into_iter()
        .zip(was.frame)
        .zip(frame)
    {
        if before != value {
            text.set_number(name, value);
        }
    }
    if was.border != now.border {
        match &now.border {
            Some(color) => {
                if was.border.is_none() {
                    text.set("lineWeight", NORMAL_LINE);
                }
                text.set("stroke", color);
            }
            None => text.set("lineWeight", NO_LINE),
        }
    }
    if was.text == now.text && was.size == now.size && was.color == now.color {
        return;
    }
    let face = words_of(text).face.unwrap_or_else(|| FACE.to_owned());
    let written = content(&now.text, &face, &now.color, now.size);
    match text.child_mut("Content") {
        Some(words) => words.text = written,
        None => {
            let mut words = XmlNode::new("Content", &[]);
            words.text = written;
            text.children.insert(0, words);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The markup of a text box as FlowJo first saved one, with words of
    /// our own: the lines of the markup are broken inside the words.
    const TYPED: &str = "&lt;p style=&quot;margin-top:0;&quot;&gt;&#xA;&#xA;      &lt;font face=&quot;SansSerif&quot; color=&quot;#000000&quot; style=&quot;font-size:11pt;&quot;&gt;first &#xA;&#xA;      words of a text box&#xA;&#xA;&lt;/font&gt;    &lt;/p&gt;&#xA;&#xA;";

    /// The same box after FlowJo read it and saved it again.
    const SAVED_AGAIN: &str = "&#xA;&#xA;    &lt;p style=&quot;margin-top:0;&quot;&gt;&#xA;      &lt;font color=&quot;#000000&quot; face=&quot;SansSerif&quot; style=&quot;font-size:11pt;&quot;&gt;first &#xA;      words of a text box &lt;/font&gt;&#xA;    &lt;/p&gt;&#xA;";

    /// A `StyledText` with the attributes FlowJo wrote, in its order.
    fn flowjo_box(content: &str) -> XmlNode {
        let mut text = XmlNode::new(
            "StyledText",
            &[
                ("x", "550"),
                ("y", "221"),
                ("width", "164"),
                ("height", "220"),
                ("lineWeight", "Normal"),
                ("fill", "#ffffff"),
                ("stroke", "#000000"),
                ("lineStyle", "Solid"),
                ("gradientColor", "#808080"),
                ("gradientStyle", "le.gradientstyle.none"),
                ("enabled", "1"),
                ("xScale", "1"),
                ("yScale", "1"),
                ("aspectRatioLock", "0"),
                ("alpha", "1"),
                (
                    "figID",
                    "com.treestar.layout.presentation.FigStyledText@1a2b3c4#1790000000000",
                ),
                ("rotation", "0"),
                ("lock", "0"),
                ("sizeLock", "0"),
                ("contentLock", "0"),
                ("wantsDrops", "0"),
                ("autoFitContents", "0"),
                ("autoMinimumSize", "1"),
                ("padding", "5,5,5,5"),
                ("z", "20"),
            ],
        );
        let mut words = XmlNode::new("Content", &[]);
        content.clone_into(&mut words.text);
        text.children.push(words);
        text
    }

    fn spec(text: &str) -> TextSpec {
        TextSpec {
            frame: [550.0, 221.0, 164.0, 220.0],
            text: text.to_owned(),
            size: 11.0,
            color: "#000000".to_owned(),
            border: Some("#000000".to_owned()),
        }
    }

    #[test]
    fn flowjos_text_box_is_read() {
        for content in [TYPED, SAVED_AGAIN] {
            assert_eq!(
                TextSpec::of(&flowjo_box(content)),
                spec("first words of a text box")
            );
        }
        assert_eq!(words_of(&flowjo_box(TYPED)).face.as_deref(), Some("SansSerif"));
    }

    #[test]
    fn a_new_text_box_has_flowjos_attributes_and_reads_back() {
        let mut ids = FigIds::at(1_790_000_000_000);
        let made = new_text(&spec("first words of a text box"), 20, &mut ids);
        let flowjo = flowjo_box(TYPED);
        let names = |node: &XmlNode| -> Vec<String> {
            node.attributes.iter().map(|(name, _)| name.clone()).collect()
        };
        assert_eq!(names(&made), names(&flowjo));
        for ((name, ours), (_, theirs)) in made.attributes.iter().zip(&flowjo.attributes) {
            if name == "figID" {
                assert!(ours.starts_with("com.treestar.layout.presentation.FigStyledText@"));
                assert!(ours.ends_with("#1790000000000"));
            } else {
                assert_eq!(ours, theirs, "{name}");
            }
        }
        assert_eq!(TextSpec::of(&made), spec("first words of a text box"));

        // Lines, an empty line, letters HTML and XML set apart, and
        // letters outside ASCII all come back.
        let hard = TextSpec {
            frame: [10.4, 20.5, 300.0, 80.0],
            text: "CD3+ & CD4 < \"CD8\"\n\n5 µm > 1\u{a0}nm &amp; so on".to_owned(),
            size: 14.5,
            color: "#d43b3b".to_owned(),
            border: None,
        };
        let made = new_text(&hard, 0, &mut ids);
        let read = TextSpec::of(&made);
        // Without a border the box has the line weight of a figure
        // without a line, and reads back without one.
        assert_eq!(made.attr("lineWeight"), Some("NoLine"));
        assert_eq!(read.border, None);
        assert_eq!(read.frame, [10.0, 21.0, 300.0, 80.0]);
        assert_eq!(
            (read.text, read.size, read.color),
            (hard.text, hard.size, hard.color)
        );
        let written = &made.child("Content").unwrap().text;
        assert!(written.is_ascii() && !written.contains(['<', '>', '"', '\n']));
        assert!(written.contains("&amp;#181;m"));
        assert_eq!(written.matches("&lt;p style").count(), 3);

        let empty = new_text(&spec(""), 0, &mut ids);
        assert_eq!(TextSpec::of(&empty).text, "");
    }

    #[test]
    fn an_update_writes_only_what_differs() {
        let flowjo = flowjo_box(TYPED);
        let mut same = flowjo.clone();
        update_text(&mut same, &TextSpec::of(&flowjo));
        assert_eq!(same, flowjo);

        // A moved and resized box keeps the words as FlowJo wrote them.
        let mut moved = flowjo.clone();
        let mut now = TextSpec::of(&flowjo);
        now.frame = [72.0, 221.0, 200.0, 40.0];
        update_text(&mut moved, &now);
        assert_eq!(moved.children, flowjo.children);
        let changed: Vec<&str> = moved
            .attributes
            .iter()
            .zip(&flowjo.attributes)
            .filter(|(new, old)| new != old)
            .map(|((name, _), _)| name.as_str())
            .collect();
        assert_eq!(changed, ["x", "width", "height"]);
        assert_eq!(TextSpec::of(&moved), now);

        // New words are written in the font the box had.
        let mut serif = flowjo_box(&TYPED.replace("SansSerif", "Serif"));
        let before = serif.clone();
        now = TextSpec::of(&serif);
        now.text = "other words\nsecond line".to_owned();
        now.color = "#0000ff".to_owned();
        update_text(&mut serif, &now);
        assert_eq!(serif.attributes, before.attributes);
        assert_eq!(TextSpec::of(&serif), now);
        assert_eq!(words_of(&serif).face.as_deref(), Some("Serif"));

        // The line around a box goes, comes back and changes colour, and
        // nothing else of the box changes.
        let mut lined = flowjo.clone();
        let mut now = TextSpec::of(&flowjo);
        now.border = None;
        update_text(&mut lined, &now);
        assert_eq!(lined.attr("lineWeight"), Some("NoLine"));
        assert_eq!(TextSpec::of(&lined), now);
        now.border = Some("#808080".to_owned());
        update_text(&mut lined, &now);
        assert_eq!(
            (lined.attr("lineWeight"), lined.attr("stroke")),
            (Some("Normal"), Some("#808080"))
        );
        assert_eq!(lined.children, flowjo.children);
        // A line of another weight keeps its weight when its colour changes.
        let mut thick = flowjo.clone();
        thick.set("lineWeight", "Thick");
        now.border = Some("#ff0000".to_owned());
        update_text(&mut thick, &now);
        assert_eq!(
            (thick.attr("lineWeight"), thick.attr("stroke")),
            (Some("Thick"), Some("#ff0000"))
        );
    }

    #[test]
    fn no_markup_makes_reading_fail() {
        // Pieces of markup in every order a simple generator gives: the
        // reader must take whatever a file holds.
        const PIECES: [&str; 24] = [
            "<",
            ">",
            "&",
            ";",
            "\"",
            "'",
            "/",
            "=",
            " ",
            "\n",
            "p",
            "font",
            "br",
            "style",
            "head",
            "color",
            "#",
            "x41",
            "amp",
            "µ",
            "日",
            "<!--",
            "-->",
            "font-size:9pt",
        ];
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        for _ in 0..4000 {
            let mut markup = String::new();
            for _ in 0..(state % 23) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                markup.push_str(PIECES[(state % 24) as usize]);
            }
            state = state.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let words = read(&markup);
            assert!(words.text.chars().count() <= markup.chars().count());
            let mut node = flowjo_box(&markup);
            let spec = TextSpec::of(&node);
            // What was read can be written, and reads back the same.
            update_text(
                &mut node,
                &TextSpec {
                    size: 12.0,
                    ..spec.clone()
                },
            );
            assert_eq!(TextSpec::of(&node).text, spec.text, "{markup:?}");
        }
    }

    #[test]
    fn markup_other_than_flowjos_plain_paragraph_is_read_as_words() {
        let words = read(concat!(
            "<html><head><title>no</title><style>p { color: red }</style></head><body>",
            "<!-- <p>not this</p> -->",
            "<p style=\"margin-top:0; text-align:left;\">\n  <FONT COLOR='#ff0000' style=\"font-family:Serif; font-size:9.5pt\">",
            "one <b>bold</b>\r\n   and <i>two</i><br>next&nbsp;&nbsp;line</font></p>",
            "<p>\n</p>",
            "<p><font color=\"#00ff00\" face=\"Dialog\">a &lt; b &amp;amp; 5 &#181;m &#x3b1; &unknown; <input type=\"fjml\" value=\"%3CAnno+name%3D%22a%3Eb%22+%2F%3E\" style=\"x > y\">end</font></p>",
            "tail</body></html>"
        ));
        assert_eq!(
            words.text,
            "one bold and two\nnext\u{a0}\u{a0}line\n\na < b &amp; 5 µm α &unknown; end\ntail"
        );
        assert_eq!(words.color.as_deref(), Some("#ff0000"));
        assert_eq!(words.size, Some(9.5));
        assert_eq!(words.face.as_deref(), Some("Dialog"));

        // Markup that is not escaped is read as it is, and a box without
        // words or without content is empty.
        let raw = flowjo_box("<p><font style=\"font-size:8pt;\">a &amp; b</font></p>");
        assert_eq!(TextSpec::of(&raw).text, "a & b");
        assert_eq!(TextSpec::of(&raw).size, 8.0);
        let mut bare = flowjo_box("");
        assert_eq!(TextSpec::of(&bare).text, "");
        bare.children.clear();
        assert_eq!(TextSpec::of(&bare), spec(""));
        update_text(&mut bare, &spec("now with words"));
        assert_eq!(TextSpec::of(&bare), spec("now with words"));
        // A lone "<" is a letter, not a tag.
        assert_eq!(read("a < b and c <").text, "a < b and c <");
        // Letters outside ASCII that are written as themselves are read
        // too, wherever they stand.
        assert_eq!(read("<p>µm <b>α</b>β</p>é<br>日本").text, "µm αβ\né\n日本");
        assert_eq!(read("µ").text, "µ");
        let raw = flowjo_box("&lt;p&gt;5 µm &amp;amp; ½&lt;/p&gt;");
        assert_eq!(TextSpec::of(&raw).text, "5 µm & ½");
    }
}
