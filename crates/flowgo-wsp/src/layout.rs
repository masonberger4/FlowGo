//! The plots and text boxes of FlowJo's layout editor as plain values:
//! reading one, changing one, and making new ones.
//!
//! A layout stays the element FlowJo wrote ([`Workspace::sections`]), so
//! whatever FlowGo does not model in it is kept. [`ChartSpec`] is the part
//! FlowGo acts on of a plot, and [`TextSpec`] of a text box.
//! [`update_chart`] and [`update_text`] change an element only where it
//! differs from a spec, and [`new_chart`], [`new_text`], [`new_layout`]
//! and [`new_editor`] make elements with the attributes FlowJo 10.10.1
//! writes.
//!
//! # Measured
//!
//! In two workspaces FlowJo 10.10.1 wrote: a plot is a `ChartData` in the
//! layout's `FigList`; its `x` and `y` are points from the top left corner
//! and its own `WindowPosition` holds the size of the plot's box; a layer
//! is a `DataLayer` naming a `sampleID` and the population's names joined
//! by `/`, with its colour in `LegendSpec`; the y `Axis` of a histogram
//! has `auto="modal"` or `auto="auto"`. All positions are whole numbers.
//! The texts of a new layout's header and footer and of a plot's
//! annotation are FlowJo's defaults, the same in every layout seen.
//!
//! FlowJo opened a workspace this module wrote, without a warning: a plot
//! that was moved, recoloured and had a layer taken away, and a new layout
//! with a histogram overlay and a `Pseudocolor` plot of two parameters,
//! each with its legend. Saved again by FlowJo, that file shows the rest
//! of this section.
//!
//! **A plot's size is a scale.** FlowJo draws a plot in a box of 256 by
//! 256 points times the plot's `scaleH` and `scaleV`. It does not read the
//! size back from `WindowPosition`: a plot written with a smaller window
//! and a scale of 1 was drawn at 256 points, and saved with 256 in its
//! window. A plot dragged larger in FlowJo was saved with `scaleH` 417/256
//! and `scaleV` 298/256 and a window of 417 by 298. The legend's place,
//! counted from the left edge of the box, is read as written, and FlowJo
//! leaves it where it is when the box changes size.
//!
//! When it saves, FlowJo also gives every plot a `width` and `height` of
//! 256 whatever its scale, an `xScale` and `yScale` of 0.01, and a `z` in
//! steps of ten; and it adds the `FigColorLegend` of a plot that has none,
//! five above the plot's `z`. None of these has to be written.
//!
//! A text box is a `StyledText` in the `FigList`: its place and size as
//! attributes and its words as escaped HTML in `Content`. [`TextSpec`],
//! [`new_text`] and [`update_text`] read, make and change one; what was
//! measured of it is in the notes of the `text` module's source.
//!
//! FlowJo 10 opened a workspace whose plots this module made and
//! resized, and drew them at the sizes written: a plot FlowJo had saved,
//! resized here to 240 by 180 points and another to 180 by 240, measured
//! on FlowJo's screen at 72 pixels to the inch.
//!
//! The points count from the corner of the area FlowJo prints, which
//! `PrintLayout` keeps as `imageableX` and `imageableY` inside the sheet
//! (72 points in every layout seen), not from the corner of the sheet.
//!
//! # Not verified against FlowJo
//!
//! What `sampleGMID` counts is not known: a new layer gets the place its
//! caller gives. Fractions of a point are rounded, since FlowJo wrote
//! none. What FlowJo calls a shape, an image or a table on a layout is
//! not known, so those cannot be written.
//!
//! [`Workspace::sections`]: crate::Workspace::sections

use crate::model::XmlNode;

mod text;

pub use text::{TextSpec, new_text, update_text};

/// The text FlowJo puts under a new plot: the sample's name, the
/// population's name and its count, as FlowJo's own markup.
const ANNOTATION: &str = r#"&lt;font face=&quot;SansSerif&quot; color=&quot;#000000&quot; style=&quot;font-size:11pt;&quot;&gt;&#xA;&lt;/font&gt;&#xA;    &lt;p style=&quot;margin-top:0; text-align:left;&quot;&gt;&#xA;      &lt;font face=&quot;SansSerif&quot; color=&quot;#000000&quot; style=&quot;font-size:11pt;&quot;&gt;&lt;input type=&quot;fjml&quot; value=&quot;%3CAnno+name%3D%22fj.anno.samplename%22+%2F%3E&quot; style=&quot;font-family:SansSerif; color:#000000; font-weight:normal; font-style:;&quot;&gt;&#xA;      &#xA;&lt;/font&gt;    &lt;/p&gt;&#xA;    &lt;p style=&quot;margin-top:0; text-align:left;&quot;&gt;&#xA;      &lt;font face=&quot;SansSerif&quot; color=&quot;#000000&quot; style=&quot;font-size:11pt;&quot;&gt;&lt;input type=&quot;fjml&quot; value=&quot;%3CAnno+name%3D%22fj.anno.popname%22+%2F%3E&quot; style=&quot;font-family:SansSerif; color:#000000; font-weight:normal; font-style:;&quot;&gt;&#xA;      &#xA;&lt;/font&gt;    &lt;/p&gt;&#xA;    &lt;p style=&quot;margin-top:0; text-align:left;&quot;&gt;&#xA;      &lt;font face=&quot;SansSerif&quot; color=&quot;#000000&quot; style=&quot;font-size:11pt;&quot;&gt;&lt;input type=&quot;fjml&quot; value=&quot;%3CStatistic+name%3D%22Count%22++id%3D%22%22++ancestor%3D%22%22+%2F%3E&quot; style=&quot;font-family:SansSerif; color:#000000; font-weight:normal; font-style:;&quot;&gt;&#xA;&lt;/font&gt;    &lt;/p&gt;&#xA;"#;

/// The page header of a new FlowJo layout.
const HEADER: &str = r#"<table width="100%"><tr><td align="left" valign="top">&NBSP&NBSP&NBSP&NBSP<IMG SRC="file:/C:/FlowJo/images/fj_icon.png"></IMG><br/>FlowJo, LLC</td><td align="right" valign="top">Page <PageNumber/></td></tr></table>"#;

/// The page footer of a new FlowJo layout.
const FOOTER: &str = r#"<table width="100%"><tr><td align="left"  valign="bottom"><LongDate/></td><td align="right" valign="bottom"><Version/></td></tr></table>"#;

/// The side of the box FlowJo draws a plot in, in points, before the
/// plot's `scaleH` and `scaleV`.
const BOX: f64 = 256.0;

/// What `scaleH` or `scaleV` is for a box this long.
fn scale(side: f64) -> f64 {
    if side > 0.0 { side / BOX } else { 1.0 }
}

/// How far below a plot's box FlowJo puts its annotation, in points.
const ANNOTATION_BELOW: f64 = 84.0;
/// How far right of a plot's box FlowJo puts its legend, in points.
const LEGEND_RIGHT: f64 = 24.0;
/// The height of a row of a legend, in points.
const LEGEND_ROW: &str = "15";

/// One population drawn in a plot of a layout.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LayerSpec {
    /// The sample's `sampleID`.
    pub sample_id: String,
    /// The population: its names from the top of the sample's gates down,
    /// joined by `/`. Empty for all the events of the sample.
    pub path: String,
    /// The colour, as FlowJo writes it (`#rrggbb`).
    pub color: String,
    /// The text of the legend, or empty for FlowJo's own.
    pub text: String,
    /// Whether the layer is a control, which stays on its sample when the
    /// layout is repeated over a group.
    pub control: bool,
    /// The number written as `sampleGMID` when the layer is new. FlowJo's
    /// meaning of it is not known; see the module's notes.
    pub member: u32,
}

/// A plot of a layout.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChartSpec {
    /// The plot's box on the page: left, top, width and height, in points.
    pub frame: [f64; 4],
    /// The parameter on the x axis, by `$PnN`.
    pub x: String,
    /// The parameter on the y axis, or empty for a histogram.
    pub y: String,
    /// Whether a histogram's y axis is each layer's share of its highest
    /// bin (FlowJo's "Normalized To Mode") and not the count.
    pub modal: bool,
    /// Whether the legend is shown.
    pub legend: bool,
    /// The layers, the first at the back.
    pub layers: Vec<LayerSpec>,
}

fn axis<'a>(chart: &'a XmlNode, dimension: &str) -> Option<&'a XmlNode> {
    chart
        .child("Graph")?
        .children_named("Axis")
        .find(|axis| axis.attr("dimension") == Some(dimension))
}

fn axis_mut<'a>(chart: &'a mut XmlNode, dimension: &str) -> Option<&'a mut XmlNode> {
    chart
        .child_mut("Graph")?
        .children
        .iter_mut()
        .find(|axis| axis.local_name() == "Axis" && axis.attr("dimension") == Some(dimension))
}

fn flag(on: bool) -> &'static str {
    if on { "1" } else { "0" }
}

/// A length as FlowJo writes one on a layout: a whole number of points.
fn points(value: f64) -> f64 {
    if value.is_finite() { value.round() } else { 0.0 }
}

impl LayerSpec {
    /// What a `DataLayer` element holds.
    pub fn of(layer: &XmlNode) -> LayerSpec {
        let legend = layer.child("LegendSpec");
        let text = |name: &str| legend.and_then(|spec| spec.attr(name)).unwrap_or_default();
        LayerSpec {
            sample_id: layer.attr("sampleID").unwrap_or_default().to_owned(),
            path: layer.attr("path").unwrap_or_default().to_owned(),
            color: text("color").to_owned(),
            text: text("text").to_owned(),
            control: text("control") == "1",
            member: layer
                .attr("sampleGMID")
                .and_then(|text| text.trim().parse().ok())
                .unwrap_or(0),
        }
    }
}

impl ChartSpec {
    /// What a `ChartData` element holds.
    pub fn of(chart: &XmlNode) -> ChartSpec {
        let own = |name: &str| chart.number(name).unwrap_or(0.0);
        // FlowJo keeps the size of the box in the plot's own window
        // position. The plot's width and height are zero or the box
        // before it is scaled.
        let size = |name: &str, scale: &str| {
            chart
                .child("WindowPosition")
                .and_then(|at| at.number(name))
                .filter(|length| *length > 0.0)
                .unwrap_or_else(|| {
                    let side = Some(own(name)).filter(|side| *side > 0.0);
                    let by = chart.number(scale).filter(|by| *by > 0.0);
                    points(side.unwrap_or(BOX) * by.unwrap_or(1.0))
                })
        };
        let kind = chart
            .child("Graph")
            .and_then(|graph| graph.attr("type"))
            .unwrap_or_default();
        let name = |dimension: &str| {
            axis(chart, dimension)
                .and_then(|axis| axis.attr("name"))
                .unwrap_or_default()
        };
        let y = if kind == "Histogram" { "" } else { name("y") };
        ChartSpec {
            frame: [
                own("x"),
                own("y"),
                size("width", "scaleH"),
                size("height", "scaleV"),
            ],
            x: name("x").to_owned(),
            y: y.to_owned(),
            modal: axis(chart, "y")
                .and_then(|axis| axis.attr("auto"))
                .is_some_and(|auto| auto.eq_ignore_ascii_case("modal")),
            legend: chart
                .child("Legend")
                .and_then(|legend| legend.child("WindowPosition"))
                .and_then(|at| at.attr("displayed"))
                != Some("0"),
            layers: layers_of(chart).map(LayerSpec::of).collect(),
        }
    }
}

/// The `DataLayer` elements of a plot, in the order FlowJo draws them. A
/// layer's place in this list is what [`update_chart`] calls its place.
pub fn layers_of(chart: &XmlNode) -> impl Iterator<Item = &XmlNode> {
    chart
        .child("PopModelList")
        .into_iter()
        .flat_map(|list| list.children_named("DataLayer"))
}

/// The ids FlowJo gives the figures of a layout: a class name, a number
/// and the time the figure was made.
#[derive(Debug, Clone)]
pub struct FigIds {
    millis: u64,
    state: u64,
}

impl FigIds {
    /// Ids for figures made at this time, in milliseconds since 1970.
    pub fn at(millis: u64) -> FigIds {
        FigIds {
            millis,
            state: millis ^ 0x9E37_79B9_7F4A_7C15,
        }
    }

    fn next(&mut self, class: &str) -> String {
        // A step of SplitMix64: numbers that do not repeat within a file.
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^= mixed >> 31;
        format!("{class}@{:x}#{}", mixed >> 33, self.millis)
    }
}

/// The attributes every figure of a layout starts with, after its place.
fn figure(
    name: &str,
    line: &str,
    fill: &str,
    stroke: &str,
    aspect_lock: bool,
    id: &str,
    more: &[(&str, &str)],
) -> XmlNode {
    let mut node = XmlNode::new(
        name,
        &[
            ("lineWeight", line),
            ("fill", fill),
            ("stroke", stroke),
            ("lineStyle", "Solid"),
            ("gradientColor", "#808080"),
            ("gradientStyle", "le.gradientstyle.none"),
            ("enabled", "1"),
            ("xScale", "1"),
            ("yScale", "1"),
            ("aspectRatioLock", flag(aspect_lock)),
            ("alpha", "1"),
            ("figID", id),
            ("rotation", "0"),
            ("lock", "0"),
            ("sizeLock", "0"),
            ("contentLock", "0"),
            ("wantsDrops", "0"),
        ],
    );
    for (key, value) in more {
        node.attributes.push(((*key).to_owned(), (*value).to_owned()));
    }
    node
}

fn window(frame: [f64; 4], displayed: bool, state: &str) -> XmlNode {
    let [x, y, width, height] = frame.map(|value| crate::write::number(points(value)));
    XmlNode::new(
        "WindowPosition",
        &[
            ("x", &x),
            ("y", &y),
            ("width", &width),
            ("height", &height),
            ("displayed", flag(displayed)),
            ("panelState", state),
        ],
    )
}

fn size(index: usize, value: &str) -> XmlNode {
    XmlNode::new("Size", &[("index", &index.to_string()), ("value", value)])
}

fn text_traits(size: &str, name: &str) -> XmlNode {
    XmlNode::new(
        "TextTraits",
        &[
            ("font", "SansSerif"),
            ("size", size),
            ("name", name),
            ("style", "plain"),
            ("color", "#000000"),
            ("background", "#00ffffff"),
            ("just", "left"),
        ],
    )
}

fn graph(spec: &ChartSpec) -> XmlNode {
    let histogram = spec.y.is_empty();
    let axis = |dimension: &str, name: &str, auto: &str| {
        XmlNode::new(
            "Axis",
            &[
                ("dimension", dimension),
                ("name", name),
                ("label", ""),
                ("auto", auto),
            ],
        )
    };
    XmlNode::new(
        "Graph",
        &[
            ("smoothing", "13"),
            ("backColor", "#ffffff"),
            ("foreColor", "#000000"),
            ("heatMapStatistic", "Median"),
            ("heatMapStatParameter", "Saturated"),
            ("type", if histogram { "Histogram" } else { "Pseudocolor" }),
            ("fast", "1"),
        ],
    )
    .with(vec![
        axis("x", &spec.x, "auto"),
        axis(
            "y",
            &spec.y,
            if histogram && spec.modal { "modal" } else { "auto" },
        ),
        XmlNode::new(
            "GraphSettings",
            &[
                ("level", "5%"),
                ("smoothingHighResolution", "1"),
                ("contourHighResolution", "1"),
                ("histogramSmoothingCount", "0"),
                ("graphResolution", "256"),
                ("showOutliers", "0"),
                ("drawLargeDots", "0"),
                ("dotsToDraw", "8000"),
                ("tint", "le.chartfill.tinted.40"),
                ("lineWeight", "le.lineweight.normal"),
                ("lineStyle", "le.linestyle.solid"),
            ],
        ),
        XmlNode::new(
            "GraphEnvironment",
            &[
                ("showGrid", "0"),
                ("showAxes", "tnTN"),
                ("showGates", "0"),
                ("showFreqOnPlots", "1"),
                ("showGateNameOnPlots", "1"),
                ("showMedians", "0"),
                ("showUncomped", "0"),
                ("addEventParam", "0"),
                ("lastYAxisName", ""),
            ],
        )
        .with(vec![
            text_traits("11", "Labels"),
            text_traits("11", "LayoutGates"),
            text_traits("9", "Numbers"),
            text_traits("9", "Legend"),
            window([0.0; 4], false, "---"),
        ]),
    ])
}

/// A new `DataLayer` element.
fn new_layer(spec: &LayerSpec) -> XmlNode {
    XmlNode::new(
        "DataLayer",
        &[
            ("path", &spec.path),
            ("panelValue", "1"),
            ("discriminatorValue", ""),
            ("sampleGMID", &spec.member.to_string()),
            ("sampleID", &spec.sample_id),
        ],
    )
    .with(vec![legend_spec(spec)])
}

/// How a layer is drawn and named in the legend, with FlowJo's defaults.
fn legend_spec(spec: &LayerSpec) -> XmlNode {
    XmlNode::new(
        "LegendSpec",
        &[
            ("color", &spec.color),
            ("text", &spec.text),
            ("chartFill", "le.chartfill.tinted.40"),
            ("lineWeight", "Normal"),
            ("lineStyle", "Solid"),
            ("control", flag(spec.control)),
        ],
    )
}

/// A new `ChartData` element: a plot as FlowJo 10.10.1 writes one, with
/// FlowJo's default annotation and a legend of sample and population
/// names. `z` is its place in the layout's stack of figures.
pub fn new_chart(spec: &ChartSpec, z: u32, ids: &mut FigIds) -> XmlNode {
    const BLACK: &str = "#000000";
    const WHITE: &str = "#ffffff";
    let [x, y, width, height] = spec.frame.map(points);
    let rows = spec.layers.len() + 1;
    let columns = ["15", "78", "66"];
    let legend_width: f64 = 159.0;
    let number = crate::write::number;
    let mut chart = XmlNode::new(
        "ChartData",
        &[
            ("x", &number(x)),
            ("y", &number(y)),
            ("width", "0"),
            ("height", "0"),
        ],
    );
    let rest = figure(
        "ChartData",
        "Hairline",
        WHITE,
        BLACK,
        false,
        &ids.next("com.treestar.flowjo.charting.FigChartBox"),
        &[
            ("dependents", "1"),
            ("showSampleName", "1"),
            ("showFullPath", "1"),
            ("showFreq", "0"),
            ("showCount", "1"),
            ("showPopulationName", "1"),
            ("showGraphTitle", "0"),
            ("showMedians", "0"),
            ("useShortName", "1"),
            ("showKeyword", "0"),
            ("keyword", ""),
            ("showStatistic", "0"),
            ("statistic", ""),
            ("offsetHistograms", "0"),
            ("offsetX", "0"),
            ("offsetY", "0"),
            ("flipH", "0"),
            ("flipV", "0"),
            ("showAdjunctHistograms", "0"),
            ("scaleH", &number(scale(width))),
            ("scaleV", &number(scale(height))),
            ("panelIndex", "-1"),
            ("z", &z.to_string()),
        ],
    );
    chart.attributes.extend(rest.attributes);

    let mut annotation = figure(
        "Annotation",
        "NoLine",
        WHITE,
        "#808080",
        false,
        &ids.next("com.treestar.flowjo.charting.FigChartAnnotation"),
        &[
            ("autoFitContents", "0"),
            ("autoMinimumSize", "1"),
            ("padding", "5,5,5,5"),
        ],
    );
    let mut content = XmlNode::new("Content", &[]);
    ANNOTATION.clone_into(&mut content.text);
    annotation.children = vec![
        content,
        window([0.0, height + ANNOTATION_BELOW, 98.0, 64.0], false, ""),
    ];

    let legend = figure(
        "Legend",
        "Hairline",
        WHITE,
        BLACK,
        false,
        &ids.next("com.treestar.flowjo.charting.legend.FigLegend"),
        &[
            ("rows", &rows.to_string()),
            ("columns", &columns.len().to_string()),
            ("drawGrid", "1"),
            ("autoFitContents", "0"),
            ("showHeader", "1"),
        ],
    )
    .with(vec![
        XmlNode::new("RowSizes", &[]).with((0..rows).map(|row| size(row, LEGEND_ROW)).collect()),
        XmlNode::new("ColSizes", &[]).with(
            columns
                .iter()
                .enumerate()
                .map(|(column, width)| size(column, width))
                .collect(),
        ),
        window(
            [width + LEGEND_RIGHT, 0.0, legend_width, 15.0 * rows as f64],
            spec.legend,
            "",
        ),
        XmlNode::new("Columns", &[]).with(vec![
            XmlNode::new("Anno", &[("name", "fj.anno.samplename")]),
            XmlNode::new("Anno", &[("name", "fj.anno.popname")]),
        ]),
    ]);

    let hidden = || window([0.0, 0.0, 0.0, 1.0], false, "");
    let ancestry = figure(
        "Ancestry",
        "Hairline",
        WHITE,
        BLACK,
        false,
        &ids.next("com.treestar.flowjo.charting.FigChartRow"),
        &[
            ("backgating", "0"),
            ("horizontal", "0"),
            ("backgatingLargeDots", "0"),
            ("backgatingContours", "0"),
        ],
    )
    .with(vec![hidden()]);
    let multigraph = figure(
        "Multigraph",
        "NoLine",
        "#00ffffff",
        BLACK,
        true,
        &ids.next("com.treestar.flowjo.charting.FigChartGrid"),
        &[
            ("annoOffsetX", "0"),
            ("annoOffsetY", "0"),
            ("type", "NONE"),
            ("displayType", "DotPlot"),
            ("rows", "0"),
            ("columns", "0"),
        ],
    )
    .with(vec![hidden(), XmlNode::new("Parameters", &[])]);

    chart.children = vec![
        graph(spec),
        annotation,
        legend,
        ancestry,
        multigraph,
        XmlNode::new("PopModelList", &[]).with(spec.layers.iter().map(new_layer).collect()),
        window([x, y, width, height], true, ""),
    ];
    chart
}

/// Makes the legend of a plot as long as its layers: FlowJo keeps a row
/// for the header and one for each layer.
fn fit_legend(chart: &mut XmlNode, layers: usize) {
    let Some(legend) = chart.child_mut("Legend") else {
        return;
    };
    let rows = layers + 1;
    if legend.attr("rows").is_some() {
        legend.set("rows", &rows.to_string());
    }
    if let Some(sizes) = legend.child_mut("RowSizes") {
        let height = sizes
            .children
            .last()
            .and_then(|size| size.attr("value"))
            .unwrap_or(LEGEND_ROW)
            .to_owned();
        sizes.children.truncate(rows);
        while sizes.children.len() < rows {
            sizes.children.push(size(sizes.children.len(), &height));
        }
    }
}

/// Brings a `ChartData` element up to date with `now`, changing only what
/// the element holds differently, so that everything else about the plot
/// stays as FlowJo wrote it.
///
/// `origins` says where each layer of `now` came from: its place among
/// the plot's layers ([`layers_of`]), or `None` for a new layer. `known`
/// lists the places of the layers the caller knows about: one of them
/// that no layer of `now` came from is removed, and a layer that is not
/// among them stays where it is.
pub fn update_chart(chart: &mut XmlNode, now: &ChartSpec, origins: &[Option<usize>], known: &[usize]) {
    let was = ChartSpec::of(chart);
    let frame = now.frame.map(points);
    if was.frame != frame {
        chart.set_number("x", frame[0]);
        chart.set_number("y", frame[1]);
        match chart.child_mut("WindowPosition") {
            Some(at) => {
                for (name, value) in ["x", "y", "width", "height"].into_iter().zip(frame) {
                    at.set_number(name, value);
                }
            }
            None => {
                chart.set_number("width", frame[2]);
                chart.set_number("height", frame[3]);
            }
        }
        // The size FlowJo draws is the scale, not the window.
        if was.frame[2] != frame[2] {
            chart.set_number("scaleH", scale(frame[2]));
            // A legend beside the box stays beside it.
            if let Some(at) = chart
                .child_mut("Legend")
                .and_then(|legend| legend.child_mut("WindowPosition"))
            {
                if at.number("x") == Some(was.frame[2] + LEGEND_RIGHT) {
                    at.set_number("x", frame[2] + LEGEND_RIGHT);
                }
            }
        }
        if was.frame[3] != frame[3] {
            chart.set_number("scaleV", scale(frame[3]));
        }
    }
    if was.x != now.x {
        if let Some(axis) = axis_mut(chart, "x") {
            axis.set("name", &now.x);
        }
    }
    if was.y != now.y {
        // Another kind of plot with two parameters stays the kind it is.
        let kind = match (was.y.is_empty(), now.y.is_empty()) {
            (_, true) => Some("Histogram"),
            (true, false) => Some("Pseudocolor"),
            (false, false) => None,
        };
        if let (Some(kind), Some(graph)) = (kind, chart.child_mut("Graph")) {
            graph.set("type", kind);
        }
        if let Some(axis) = axis_mut(chart, "y") {
            axis.set("name", &now.y);
            if !now.y.is_empty() {
                axis.set("auto", "auto");
            }
        }
    }
    if now.y.is_empty() && (was.modal != now.modal || !was.y.is_empty()) {
        if let Some(axis) = axis_mut(chart, "y") {
            axis.set("auto", if now.modal { "modal" } else { "auto" });
        }
    }
    if was.legend != now.legend {
        if let Some(at) = chart
            .child_mut("Legend")
            .and_then(|legend| legend.child_mut("WindowPosition"))
        {
            at.set("displayed", flag(now.legend));
        }
    }

    // The layers: the ones that stay keep their elements.
    let old: Vec<XmlNode> = layers_of(chart).cloned().collect();
    let mut layers: Vec<XmlNode> = Vec::with_capacity(now.layers.len());
    for (spec, origin) in now.layers.iter().zip(origins) {
        let Some(mut layer) = origin.and_then(|place| old.get(place)).cloned() else {
            layers.push(new_layer(spec));
            continue;
        };
        let held = LayerSpec::of(&layer);
        if held.sample_id != spec.sample_id {
            layer.set("sampleID", &spec.sample_id);
        }
        if held.path != spec.path {
            layer.set("path", &spec.path);
        }
        let color = !held.color.eq_ignore_ascii_case(&spec.color);
        let text = held.text != spec.text;
        let control = held.control != spec.control;
        match layer.child_mut("LegendSpec") {
            Some(legend) => {
                if color {
                    legend.set("color", &spec.color);
                }
                if text {
                    legend.set("text", &spec.text);
                }
                if control {
                    legend.set("control", flag(spec.control));
                }
            }
            None if color || text || control => layer.children.push(legend_spec(spec)),
            None => {}
        }
        layers.push(layer);
    }
    for (place, layer) in old.iter().enumerate() {
        if !known.contains(&place) {
            layers.insert(place.min(layers.len()), layer.clone());
        }
    }
    if layers == old {
        return;
    }
    let count = layers.len();
    match chart.child_mut("PopModelList") {
        Some(list) => {
            let mut layers = layers.into_iter();
            let mut children = Vec::with_capacity(list.children.len());
            // Anything else FlowJo keeps in the list stays in its place.
            for child in std::mem::take(&mut list.children) {
                if child.local_name() != "DataLayer" {
                    children.push(child);
                } else if let Some(layer) = layers.next() {
                    children.push(layer);
                }
            }
            children.extend(layers);
            list.children = children;
        }
        None => {
            let list = XmlNode::new("PopModelList", &[]).with(layers);
            let before = chart
                .children
                .iter()
                .rposition(|child| child.local_name() == "WindowPosition")
                .unwrap_or(chart.children.len());
            chart.children.insert(before, list);
        }
    }
    if count != old.len() {
        fit_legend(chart, count);
    }
}

/// A new, empty `Layout` element as FlowJo 10.10.1 writes one. `page` is
/// the paper's width and height in points, and `group` the group FlowJo
/// repeats the layout over.
pub fn new_layout(name: &str, page: [f64; 2], group: &str) -> XmlNode {
    let [width, height] = page.map(points);
    let number = crate::write::number;
    let [header, footer] = [("header", HEADER), ("footer", FOOTER)].map(|(name, text)| {
        let mut section = XmlNode::new("PageSection", &[("sectionName", name)]);
        text.clone_into(&mut section.text);
        section
    });
    XmlNode::new(
        "Layout",
        &[
            ("name", name),
            ("outputFile", ""),
            ("color", "#00ffffff"),
            ("isBatch", "0"),
            ("showGrid", "0"),
            ("showRulers", "1"),
            ("showDebugOutput", "0"),
            ("showGuides", "0"),
            ("showPageBreaks", "1"),
            ("scale", "1"),
        ],
    )
    .with(vec![
        XmlNode::new(
            "PrintLayout",
            &[
                ("flipPattern0", "0"),
                ("rows", "1"),
                ("columns", "1"),
                ("padding", "36"),
                ("header", ""),
                ("footer", ""),
                ("headerActive", "0"),
                ("footerActive", "0"),
                ("scalingMode", "fj.print.scale.none"),
                ("scaling", "1"),
                // Upright, or on its side when the page is wider than high.
                ("orientation", if width > height { "0" } else { "1" }),
                ("width", &number(width)),
                ("height", &number(height)),
                ("imageableX", "72"),
                ("imageableY", "72"),
                ("imageableWidth", &number((width - 144.0).max(0.0))),
                ("imageableHeight", &number((height - 144.0).max(0.0))),
            ],
        ),
        header,
        footer,
        XmlNode::new(
            "Iteration",
            &[
                ("iterationType", "OFF"),
                ("iterationValue", ""),
                ("iterationKeyword", ""),
                ("discriminator", ""),
                ("panelSize", "1"),
                ("groupName", group),
            ],
        ),
        XmlNode::new(
            "BatchSettings",
            &[
                ("useCurrentGroup", "1"),
                ("length", "3"),
                ("name", ""),
                ("order", "ACROSS"),
                ("direction", "COLUMNS"),
                ("append", "0"),
                ("destination", "toLayout"),
                ("separatePages", "0"),
                ("launchApp", "1"),
                ("header", "0"),
                ("footer", "0"),
                ("commandLineBatch", "0"),
            ],
        ),
        XmlNode::new("FigList", &[]),
    ])
}

/// Sets the paper size of a `Layout` element, in points.
pub fn set_page(layout: &mut XmlNode, page: [f64; 2]) {
    let [width, height] = page.map(points);
    if let Some(print) = layout.child_mut("PrintLayout") {
        print.set_number("width", width);
        print.set_number("height", height);
        if print.attr("imageableWidth").is_some() {
            let left = print.number("imageableX").unwrap_or(72.0);
            let top = print.number("imageableY").unwrap_or(72.0);
            print.set_number("imageableWidth", (width - 2.0 * left).max(0.0));
            print.set_number("imageableHeight", (height - 2.0 * top).max(0.0));
        }
    }
}

/// A new `LayoutEditor` element without layouts, for a workspace that has
/// none. `file` is the workspace's file name, which FlowJo shows in the
/// editor's title.
pub fn new_editor(file: &str) -> XmlNode {
    XmlNode::new(
        "LayoutEditor",
        &[
            ("title", &format!("FlowJo Layouts: {file}")),
            ("current", ""),
            ("showGrid", "0"),
            ("showPageBreaks", "0"),
            ("showGuides", "0"),
            ("showDebugOutput", "0"),
        ],
    )
    .with(vec![XmlNode::new(
        "WindowPosition",
        &[("x", "0"), ("y", "0"), ("width", "900"), ("height", "600")],
    )])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(sample: &str, path: &str, color: &str) -> LayerSpec {
        LayerSpec {
            sample_id: sample.to_owned(),
            path: path.to_owned(),
            color: color.to_owned(),
            ..LayerSpec::default()
        }
    }

    fn overlay() -> ChartSpec {
        ChartSpec {
            frame: [94.0, 77.0, 256.0, 256.0],
            x: "FL1-A".to_owned(),
            y: String::new(),
            modal: true,
            legend: true,
            layers: vec![
                layer("1", "Cells/Singlets", "#cccccc"),
                layer("2", "Cells/Singlets", "#ff0000"),
                layer("3", "", "#0000ff"),
            ],
        }
    }

    #[test]
    fn a_new_chart_reads_back_as_its_spec() {
        let mut ids = FigIds::at(1_793_135_746_949);
        let chart = new_chart(&overlay(), 0, &mut ids);
        assert_eq!(ChartSpec::of(&chart), overlay());
        let legend = chart.child("Legend").unwrap();
        assert_eq!(legend.attr("rows"), Some("4"));
        assert_eq!(legend.child("RowSizes").unwrap().children.len(), 4);
        // Every figure has an id of its own.
        let mut seen: Vec<&str> = std::iter::once(&chart)
            .chain(&chart.children)
            .filter_map(|node| node.attr("figID"))
            .collect();
        assert_eq!(seen.len(), 5);
        assert!(seen.iter().all(|id| id.ends_with("#1793135746949")));
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), 5);

        let mut dots = overlay();
        dots.y = "SSC-A".to_owned();
        dots.modal = false;
        dots.legend = false;
        let chart = new_chart(&dots, 3, &mut ids);
        assert_eq!(ChartSpec::of(&chart), dots);
        assert_eq!(chart.child("Graph").unwrap().attr("type"), Some("Pseudocolor"));
        assert_eq!(chart.attr("z"), Some("3"));
    }

    #[test]
    fn an_update_with_what_a_chart_holds_changes_nothing() {
        let chart = new_chart(&overlay(), 0, &mut FigIds::at(7));
        let mut same = chart.clone();
        update_chart(&mut same, &overlay(), &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(same, chart);
    }

    #[test]
    fn a_plot_keeps_its_size_as_a_scale_of_flowjos_box() {
        let legend_at = |chart: &XmlNode| {
            let legend = chart.child("Legend").unwrap();
            legend.child("WindowPosition").unwrap().number("x")
        };
        // FlowJo's own size is a scale of one.
        let chart = new_chart(&overlay(), 0, &mut FigIds::at(7));
        assert_eq!(chart.attr("scaleH"), Some("1"));
        assert_eq!(chart.attr("scaleV"), Some("1"));
        assert_eq!(legend_at(&chart), Some(280.0));

        // The numbers FlowJo saved for a plot dragged to 417 by 298 points.
        let mut dragged = overlay();
        dragged.frame = [72.0, 72.0, 417.0, 298.0];
        let made = new_chart(&dragged, 0, &mut FigIds::at(7));
        assert_eq!(made.attr("scaleH"), Some("1.62890625"));
        assert_eq!(made.attr("scaleV"), Some("1.1640625"));
        assert_eq!(legend_at(&made), Some(441.0));
        assert_eq!(ChartSpec::of(&made), dragged);

        // Moving a plot leaves its scale alone, and resizing one moves the
        // legend that sat beside it.
        let mut moved = chart.clone();
        let mut now = overlay();
        now.frame = [10.0, 20.0, 256.0, 256.0];
        update_chart(&mut moved, &now, &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(moved.attr("scaleH"), Some("1"));
        assert_eq!(legend_at(&moved), Some(280.0));
        now.frame = [10.0, 20.0, 216.0, 256.0];
        update_chart(&mut moved, &now, &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(moved.attr("scaleH"), Some("0.84375"));
        assert_eq!(moved.attr("scaleV"), Some("1"));
        assert_eq!(legend_at(&moved), Some(240.0));

        // A legend FlowJo's user put elsewhere stays there.
        let mut placed = chart.clone();
        let legend = placed.child_mut("Legend").unwrap();
        legend.child_mut("WindowPosition").unwrap().set("x", "12");
        update_chart(&mut placed, &now, &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(placed.attr("scaleH"), Some("0.84375"));
        assert_eq!(legend_at(&placed), Some(12.0));

        // Without a window the size is the box times the scale.
        let mut bare = made.clone();
        bare.children
            .retain(|child| child.local_name() != "WindowPosition");
        assert_eq!(ChartSpec::of(&bare).frame, [72.0, 72.0, 417.0, 298.0]);
        bare.set("width", "256");
        bare.set("height", "256");
        assert_eq!(ChartSpec::of(&bare).frame, [72.0, 72.0, 417.0, 298.0]);
    }

    #[test]
    fn an_update_writes_only_what_differs() {
        let chart = new_chart(&overlay(), 0, &mut FigIds::at(7));
        let mut moved = chart.clone();
        let mut now = overlay();
        now.frame = [10.4, 20.6, 300.0, 200.0];
        now.modal = false;
        now.legend = false;
        now.layers[1].color = "#00FF00".to_owned();
        // Upper case is the same colour.
        now.layers[0].color = "#CCCCCC".to_owned();
        update_chart(&mut moved, &now, &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(moved.attr("x"), Some("10"));
        assert_eq!(moved.attr("y"), Some("21"));
        assert_eq!(moved.attr("width"), Some("0"));
        let held = ChartSpec::of(&moved);
        assert_eq!(held.frame, [10.0, 21.0, 300.0, 200.0]);
        // FlowJo draws the size from the scale of its box of 256 points.
        assert_eq!(moved.attr("scaleH"), Some("1.171875"));
        assert_eq!(moved.attr("scaleV"), Some("0.78125"));
        assert!(!held.modal && !held.legend);
        assert_eq!(held.layers[0].color, "#cccccc");
        assert_eq!(held.layers[1].color, "#00FF00");
        // What the spec does not speak of is as it was.
        for name in ["Annotation", "Ancestry", "Multigraph"] {
            assert_eq!(moved.child(name), chart.child(name));
        }
        assert_eq!(
            moved.child("Graph").unwrap().child("GraphSettings"),
            chart.child("Graph").unwrap().child("GraphSettings")
        );
    }

    #[test]
    fn layers_are_added_removed_and_kept() {
        let chart = new_chart(&overlay(), 0, &mut FigIds::at(7));
        let old: Vec<XmlNode> = layers_of(&chart).cloned().collect();

        // The caller knows the first two layers; the third is not its own.
        let mut now = overlay();
        now.layers = vec![
            layer("2", "Cells/Singlets", "#ff0000"),
            LayerSpec {
                member: 5,
                ..layer("9", "Cells", "#123456")
            },
        ];
        let mut changed = chart.clone();
        update_chart(&mut changed, &now, &[Some(1), None], &[0, 1]);
        let layers: Vec<&XmlNode> = layers_of(&changed).collect();
        assert_eq!(layers.len(), 3);
        assert_eq!(layers[0], &old[1]);
        assert_eq!(layers[1].attr("sampleID"), Some("9"));
        assert_eq!(layers[1].attr("sampleGMID"), Some("5"));
        assert_eq!(layers[2], &old[2]);
        assert_eq!(changed.child("Legend").unwrap().attr("rows"), Some("4"));

        // Taking a layer away shortens the legend.
        let mut fewer = chart.clone();
        let mut now = overlay();
        now.layers.remove(0);
        update_chart(&mut fewer, &now, &[Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(layers_of(&fewer).count(), 2);
        let legend = fewer.child("Legend").unwrap();
        assert_eq!(legend.attr("rows"), Some("3"));
        assert_eq!(legend.child("RowSizes").unwrap().children.len(), 3);
    }

    #[test]
    fn a_histogram_becomes_a_plot_of_two_parameters_and_back() {
        let mut chart = new_chart(&overlay(), 0, &mut FigIds::at(7));
        let mut now = overlay();
        now.y = "SSC-A".to_owned();
        update_chart(&mut chart, &now, &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(chart.child("Graph").unwrap().attr("type"), Some("Pseudocolor"));
        assert_eq!(axis(&chart, "y").unwrap().attr("auto"), Some("auto"));
        assert_eq!(ChartSpec::of(&chart).y, "SSC-A");

        // A kind FlowGo does not have stays when the parameters change.
        chart.child_mut("Graph").unwrap().set("type", "Contour");
        now.y = "FSC-A".to_owned();
        update_chart(&mut chart, &now, &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(chart.child("Graph").unwrap().attr("type"), Some("Contour"));

        update_chart(&mut chart, &overlay(), &[Some(0), Some(1), Some(2)], &[0, 1, 2]);
        assert_eq!(ChartSpec::of(&chart), overlay());
    }

    #[test]
    fn a_new_layout_has_flowjos_page() {
        let layout = new_layout("Overlays", [612.0, 792.0], "All Samples");
        let print = layout.child("PrintLayout").unwrap();
        assert_eq!(print.attr("orientation"), Some("1"));
        assert_eq!(print.attr("imageableWidth"), Some("468"));
        assert_eq!(print.attr("imageableHeight"), Some("648"));
        assert!(layout.child("FigList").unwrap().children.is_empty());
        assert_eq!(layout.children_named("PageSection").count(), 2);
        assert!(layout.child("PageSection").unwrap().text.starts_with("<table"));

        let mut wide = layout.clone();
        set_page(&mut wide, [792.0, 612.0]);
        let print = wide.child("PrintLayout").unwrap();
        assert_eq!(print.attr("width"), Some("792"));
        assert_eq!(print.attr("imageableWidth"), Some("648"));
        assert_eq!(
            new_editor("Plate.wsp").attr("title"),
            Some("FlowJo Layouts: Plate.wsp")
        );
    }
}
