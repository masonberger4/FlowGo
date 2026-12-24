//! A layout with its data filled in, ready to draw.
//!
//! The app builds a scene from a stored layout: it counts each layer's
//! events into bins and works out each axis's ticks. A scene holds no
//! events, so its size does not depend on the size of the samples.

use crate::model::YMode;

/// One tick mark of an axis.
#[derive(Debug, Clone, PartialEq)]
pub struct TickScene {
    /// Where the tick is along the axis, from 0 at its start to 1 at its end.
    pub at: f64,
    /// The text beside the tick. Minor ticks have none.
    pub label: Option<String>,
}

/// One axis of a plot.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AxisScene {
    /// The text along the axis.
    pub title: String,
    /// The tick marks.
    pub ticks: Vec<TickScene>,
}

/// One layer of a plot.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerScene {
    /// The text in the legend.
    pub label: String,
    /// The colour: red, green, blue.
    pub color: [u8; 3],
    /// The events drawn.
    pub events: u64,
    /// The count of every bin. For a histogram, along the x axis. For a
    /// density plot, row by row, the row of the lowest y first.
    pub counts: Vec<u32>,
}

/// What is drawn inside a plot's box.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// Histograms drawn over each other, the first at the back.
    Histograms {
        /// The layers.
        layers: Vec<LayerScene>,
        /// What the y axis shows.
        mode: YMode,
    },
    /// A density plot of one population on two parameters.
    Density {
        /// The population. Its counts are `bins` by `bins`.
        layer: LayerScene,
        /// The bins along each axis.
        bins: usize,
        /// The y axis.
        y: AxisScene,
    },
}

/// A share written beside a gate.
#[derive(Debug, Clone, PartialEq)]
pub struct ShareScene {
    /// The share in percent, to find the lowest and the highest of many.
    pub percent: f64,
    /// The share, such as `12.3%`.
    pub text: String,
    /// The colour of its letters: that of its layer when a plot has several.
    pub color: [u8; 3],
}

/// The outline of a gate on a plot, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct OutlineScene {
    /// The gate's name, drawn at the outline's upper left.
    pub label: String,
    /// The corners, each as fractions of the box: `[0, 0]` is the lower
    /// left and `[1, 1]` the upper right. A corner outside the box is drawn
    /// on its edge.
    pub points: Vec<[f64; 2]>,
    /// Whether the last corner joins the first.
    pub closed: bool,
    /// The colour of the line.
    pub color: [u8; 3],
    /// Whether the line is dashed, which marks a gate that keeps the events
    /// outside it.
    pub dashed: bool,
    /// The gate's shares, one per layer that has it, beside or under its
    /// name. They are never cut short, as a long name is.
    pub shares: Vec<ShareScene>,
}

/// A plot, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct PlotScene {
    /// The left edge of the box, in points.
    pub x: f64,
    /// The top edge of the box.
    pub y: f64,
    /// The width of the box.
    pub width: f64,
    /// The height of the box.
    pub height: f64,
    /// The x axis.
    pub x_axis: AxisScene,
    /// What is inside the box.
    pub body: Body,
    /// Whether the list of layers is drawn under the plot.
    pub legend: bool,
    /// The gates drawn over the data.
    pub outlines: Vec<OutlineScene>,
    /// A line shown in the box instead of data, when the plot cannot be
    /// drawn (no layers yet, a missing sample).
    pub note: Option<String>,
}

/// A text, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct TextScene {
    /// The left edge of the box, in points. The words start
    /// [`TEXT_BOX_PADDING`](crate::model::TEXT_BOX_PADDING) inside it.
    pub x: f64,
    /// The top edge of the box.
    pub y: f64,
    /// The text.
    pub text: String,
    /// The height of the letters, in points.
    pub size: f64,
    /// The width of the box, when it is wider than the words need.
    pub width: Option<f64>,
    /// The height of the box, when it is higher than the words need.
    pub height: Option<f64>,
    /// The colour of the letters.
    pub color: [u8; 3],
    /// The colour of the line around the box, when it has one.
    pub border: Option<[u8; 3]>,
}

/// The outline of a [`ShapeScene`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// The box itself.
    Rectangle,
    /// The ellipse that fills the box.
    Ellipse,
}

/// A plain shape, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeScene {
    /// The left edge of the box, in points.
    pub x: f64,
    /// The top edge of the box.
    pub y: f64,
    /// The width of the box.
    pub width: f64,
    /// The height of the box.
    pub height: f64,
    /// The outline.
    pub shape: Shape,
    /// The colour inside, when it has one.
    pub fill: Option<[u8; 3]>,
    /// The colour and the width of its line, when it has one.
    pub line: Option<([u8; 3], f64)>,
}

/// One line of words without a box, placed by its baseline.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelScene {
    /// The point the words are placed by, in points.
    pub x: f64,
    /// The baseline.
    pub y: f64,
    /// The words.
    pub text: String,
    /// The height of the letters, in points.
    pub size: f64,
    /// 0 when the words start at `x`, 0.5 when they are centred on it and 1
    /// when they end at it.
    pub anchor: f64,
    /// The colour of the letters.
    pub color: [u8; 3],
    /// The most width the words may take. Longer ones are cut short.
    pub room: f64,
}

/// One thing to draw.
#[derive(Debug, Clone, PartialEq)]
pub enum SceneItem {
    /// A plot.
    Plot(PlotScene),
    /// A text.
    Text(TextScene),
    /// A plain shape.
    Shape(ShapeScene),
    /// One line of words without a box.
    Label(LabelScene),
}

/// A page, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// The page's width, in points.
    pub width: f64,
    /// The page's height.
    pub height: f64,
    /// The items, the first at the back.
    pub items: Vec<SceneItem>,
}

impl PlotScene {
    /// The layers the legend lists.
    pub fn layers(&self) -> &[LayerScene] {
        match &self.body {
            Body::Histograms { layers, .. } => layers,
            Body::Density { layer, .. } => std::slice::from_ref(layer),
        }
    }
}
