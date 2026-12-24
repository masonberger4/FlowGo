//! The layout as it is stored in the workspace.
//!
//! Lengths and positions are in points (1/72 inch) from the top left corner
//! of the page, as in a FlowJo layout.

use serde::{Deserialize, Serialize};

/// The most items a layout may hold.
pub const MAX_ITEMS: usize = 500;
/// The most layers a plot may hold.
pub const MAX_LAYERS: usize = 64;
/// The longest side of a page, in points (about 2.5 metres).
pub const MAX_PAGE_POINTS: f64 = 7200.0;
/// The longest text of a text item or a label, in characters.
pub const MAX_TEXT_CHARS: usize = 2000;
/// The room between the edge of a text's box and its words, in points, on
/// every side: FlowJo's padding of 5 points and the 3 its text field adds,
/// measured on a layout FlowJo drew.
pub const TEXT_BOX_PADDING: f64 = 8.0;
/// The shortest side a text's box can be given, in points.
pub const MIN_TEXT_BOX: f64 = 12.0;
/// The distance from one line of a text to the next, in letter heights,
/// as measured on a layout FlowJo drew.
pub const TEXT_LINE_HEIGHT: f64 = 1.42;
/// How far the baseline of a text's first line is below the padding, in
/// letter heights, as measured on a layout FlowJo drew.
pub const TEXT_ASCENT: f64 = 1.08;
/// How wide the line around a text's box is, in points: FlowJo's "Normal"
/// line weight, as measured.
pub const TEXT_BORDER: f64 = 1.5;

/// The colours new layers get, in order. The first is the single-layer
/// colour; the rest are spread around the colour wheel.
pub const PALETTE: [&str; 12] = [
    "#3b6fd4", "#d43b3b", "#2e9e5b", "#e08a1e", "#8a4fd0", "#17a2b8", "#c2369a", "#7a8a1f", "#555555",
    "#f06292", "#00796b", "#a1662f",
];

/// Why a layout cannot be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelError(pub String);

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ModelError {}

/// The size of a page, in points.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// The width.
    pub width: f64,
    /// The height.
    pub height: f64,
}

impl Default for Page {
    /// US Letter upright, FlowJo's default page.
    fn default() -> Page {
        Page {
            width: 612.0,
            height: 792.0,
        }
    }
}

/// What the y axis of a histogram shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YMode {
    /// The number of events in each bin.
    Count,
    /// Each layer as a percentage of its own highest bin, so that samples
    /// of different sizes can be compared. FlowJo's "Normalized To Mode".
    #[default]
    Modal,
}

/// One population drawn in a plot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layer {
    /// The sample's id.
    pub sample: u64,
    /// The population's id in the sample's gates, or nothing for all events.
    #[serde(default)]
    pub population: Option<u64>,
    /// The colour, as `#rrggbb`.
    pub color: String,
    /// The text in the legend. Without one, the sample's and population's
    /// names are shown.
    #[serde(default)]
    pub label: Option<String>,
    /// Whether the layer stays on its own sample when the layout is
    /// repeated over a group. FlowJo's "control" layer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub control: bool,
}

/// A plot on the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlotItem {
    /// The left edge of the plot's box. Axis text hangs outside the box.
    pub x: f64,
    /// The top edge of the box.
    pub y: f64,
    /// The width of the box.
    pub width: f64,
    /// The height of the box.
    pub height: f64,
    /// The parameter on the x axis, by its short name.
    pub x_param: String,
    /// The parameter on the y axis. Without one the plot is a histogram.
    #[serde(default)]
    pub y_param: Option<String>,
    /// What the y axis of a histogram shows.
    #[serde(default)]
    pub y_mode: YMode,
    /// Whether the list of layers is drawn under the plot.
    #[serde(default = "yes")]
    pub legend: bool,
    /// Whether the gates drawn out of the populations shown are on the plot,
    /// each with its share of its parent. Pages stored without this field
    /// have no gates.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gates: bool,
    /// The populations, the first drawn first (at the back).
    #[serde(default)]
    pub layers: Vec<Layer>,
}

fn yes() -> bool {
    true
}

/// A text on the page, in its box, as FlowJo's text box.
///
/// The words start [`TEXT_BOX_PADDING`] inside the box, and a new line
/// starts only where the text has a line break: words are not wrapped.
/// The box is never smaller than its words need, whatever `width` and
/// `height` say, which is FlowJo's rule too; see
/// [`text_box_size`](crate::text_box_size).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextItem {
    /// The left edge of the box.
    pub x: f64,
    /// The top edge of the box.
    pub y: f64,
    /// The text. A line break starts a new line.
    pub text: String,
    /// The height of the letters, in points.
    pub size: f64,
    /// The width of the box, when it is wider than its words need.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// The height of the box, when it is higher than its words need.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// The colour of the letters, as `#rrggbb`. Black without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// The colour of the line around the box, as `#rrggbb`. No line is
    /// drawn without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border: Option<String>,
}

/// What an item is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ItemKind {
    /// A plot.
    Plot(PlotItem),
    /// A text in its box.
    Text(TextItem),
}

/// One thing on the page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// The item's number, which no other item of the layout has.
    pub id: u64,
    /// What it is.
    #[serde(flatten)]
    pub kind: ItemKind,
}

/// A layout: a named page and the items on it, the first at the back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutRecord {
    /// The version of this form.
    #[serde(default = "one")]
    pub v: u32,
    /// The layout's name.
    pub name: String,
    /// The page.
    #[serde(default)]
    pub page: Page,
    /// The items.
    #[serde(default)]
    pub items: Vec<Item>,
}

fn one() -> u32 {
    1
}

/// A colour written as `#rrggbb`, as red, green and blue.
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let part = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}

fn length(what: &str, value: f64, range: std::ops::RangeInclusive<f64>) -> Result<(), ModelError> {
    if value.is_finite() && range.contains(&value) {
        Ok(())
    } else {
        Err(ModelError(format!(
            "{what} must be between {} and {} points.",
            range.start(),
            range.end()
        )))
    }
}

fn text(what: &str, value: &str) -> Result<(), ModelError> {
    if value.chars().count() > MAX_TEXT_CHARS {
        Err(ModelError(format!(
            "{what} can have at most {MAX_TEXT_CHARS} characters."
        )))
    } else {
        Ok(())
    }
}

impl LayoutRecord {
    /// A new, empty layout on the default page.
    pub fn new(name: &str) -> LayoutRecord {
        LayoutRecord {
            v: 1,
            name: name.to_owned(),
            page: Page::default(),
            items: Vec::new(),
        }
    }

    /// An id no item of the layout has yet.
    pub fn next_item_id(&self) -> u64 {
        self.items
            .iter()
            .map(|item| item.id)
            .max()
            .map_or(1, |id| id.saturating_add(1))
    }

    /// Checks that the layout can be stored and drawn: sizes are real
    /// numbers within bounds, ids are not repeated, colours can be read.
    pub fn check(&self) -> Result<(), ModelError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(ModelError("A layout needs a name.".to_owned()));
        }
        if name.chars().count() > 200 {
            return Err(ModelError(
                "A layout's name can have at most 200 characters.".to_owned(),
            ));
        }
        length("The page's width", self.page.width, 36.0..=MAX_PAGE_POINTS)?;
        length("The page's height", self.page.height, 36.0..=MAX_PAGE_POINTS)?;
        if self.items.len() > MAX_ITEMS {
            return Err(ModelError(format!(
                "A layout can hold at most {MAX_ITEMS} items."
            )));
        }
        let mut ids = std::collections::BTreeSet::new();
        let place = -MAX_PAGE_POINTS..=2.0 * MAX_PAGE_POINTS;
        for item in &self.items {
            if !ids.insert(item.id) {
                return Err(ModelError(format!(
                    "Two items of the layout have the number {}.",
                    item.id
                )));
            }
            match &item.kind {
                ItemKind::Plot(plot) => {
                    length("A plot's position", plot.x, place.clone())?;
                    length("A plot's position", plot.y, place.clone())?;
                    length("A plot's width", plot.width, 24.0..=MAX_PAGE_POINTS)?;
                    length("A plot's height", plot.height, 24.0..=MAX_PAGE_POINTS)?;
                    text("A parameter's name", &plot.x_param)?;
                    if let Some(y) = &plot.y_param {
                        text("A parameter's name", y)?;
                    }
                    if plot.layers.len() > MAX_LAYERS {
                        return Err(ModelError(format!(
                            "A plot can hold at most {MAX_LAYERS} layers."
                        )));
                    }
                    for layer in &plot.layers {
                        if parse_color(&layer.color).is_none() {
                            return Err(ModelError(format!(
                                "{} is not a colour. A colour is written like #3b6fd4.",
                                layer.color
                            )));
                        }
                        if let Some(label) = &layer.label {
                            text("A layer's label", label)?;
                        }
                    }
                }
                ItemKind::Text(item) => {
                    length("A text's position", item.x, place.clone())?;
                    length("A text's position", item.y, place.clone())?;
                    length("A text's size", item.size, 4.0..=400.0)?;
                    text("A text", &item.text)?;
                    for side in [item.width, item.height].into_iter().flatten() {
                        length("A text box's side", side, MIN_TEXT_BOX..=MAX_PAGE_POINTS)?;
                    }
                    for color in [&item.color, &item.border].into_iter().flatten() {
                        if parse_color(color).is_none() {
                            return Err(ModelError(format!(
                                "{color} is not a colour. A colour is written like #3b6fd4."
                            )));
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plot() -> PlotItem {
        PlotItem {
            x: 72.0,
            y: 72.0,
            width: 200.0,
            height: 200.0,
            x_param: "FSC-A".to_owned(),
            y_param: None,
            y_mode: YMode::Modal,
            legend: true,
            gates: true,
            layers: vec![Layer {
                sample: 3,
                population: Some(9),
                color: "#3b6fd4".to_owned(),
                label: None,
                control: false,
            }],
        }
    }

    #[test]
    fn a_layout_round_trips_through_json() {
        let mut layout = LayoutRecord::new("Overlays");
        layout.items.push(Item {
            id: 1,
            kind: ItemKind::Plot(plot()),
        });
        layout.items.push(Item {
            id: 2,
            kind: ItemKind::Text(TextItem {
                x: 10.0,
                y: 10.0,
                text: "Title".to_owned(),
                size: 14.0,
                width: None,
                height: None,
                color: None,
                border: None,
            }),
        });
        layout.items.push(Item {
            id: 3,
            kind: ItemKind::Text(TextItem {
                x: 300.0,
                y: 10.0,
                text: "Two lines\nin a box".to_owned(),
                size: 11.0,
                width: Some(164.0),
                height: Some(60.0),
                color: Some("#d43b3b".to_owned()),
                border: Some("#000000".to_owned()),
            }),
        });
        let json = serde_json::to_string(&layout).unwrap();
        assert!(json.contains("\"kind\":\"plot\""));
        // A text without a box of its own is stored as it was before text boxes.
        assert!(json.contains(r#"{"id":2,"kind":"text","x":10.0,"y":10.0,"text":"Title","size":14.0}"#));
        let back: LayoutRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, layout);
        assert_eq!(back.next_item_id(), 4);
        back.check().unwrap();
    }

    #[test]
    fn bad_layouts_are_refused() {
        let mut layout = LayoutRecord::new(" ");
        assert!(layout.check().is_err());
        layout.name = "A".to_owned();
        layout.check().unwrap();

        let mut bad = plot();
        bad.width = f64::NAN;
        layout.items = vec![Item {
            id: 1,
            kind: ItemKind::Plot(bad),
        }];
        assert!(layout.check().is_err());

        let mut bad = plot();
        bad.layers[0].color = "blue".to_owned();
        layout.items = vec![Item {
            id: 1,
            kind: ItemKind::Plot(bad),
        }];
        assert!(layout.check().is_err());

        layout.items = vec![
            Item {
                id: 1,
                kind: ItemKind::Plot(plot()),
            },
            Item {
                id: 1,
                kind: ItemKind::Plot(plot()),
            },
        ];
        assert!(layout.check().is_err());

        let text = |width: Option<f64>, color: Option<&str>, border: Option<&str>| Item {
            id: 1,
            kind: ItemKind::Text(TextItem {
                x: 10.0,
                y: 10.0,
                text: String::new(),
                size: 11.0,
                width,
                height: width,
                color: color.map(str::to_owned),
                border: border.map(str::to_owned),
            }),
        };
        layout.items = vec![text(Some(MIN_TEXT_BOX), Some("#000000"), Some("#808080"))];
        layout.check().unwrap();
        layout.items = vec![text(Some(2.0), None, None)];
        assert!(layout.check().is_err());
        layout.items = vec![text(None, Some("black"), None)];
        assert!(layout.check().is_err());
        layout.items = vec![text(None, None, Some("line"))];
        assert!(layout.check().is_err());
    }

    #[test]
    fn colours_are_read() {
        assert_eq!(parse_color("#ff0080"), Some([255, 0, 128]));
        assert_eq!(parse_color("ff0080"), None);
        assert_eq!(parse_color("#ff008"), None);
        assert_eq!(parse_color("#ff00é"), None);
        for colour in PALETTE {
            assert!(parse_color(colour).is_some());
        }
    }
}
