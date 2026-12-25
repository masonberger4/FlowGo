//! FlowGo's layout pages.
//!
//! A layout is a page with plots and text placed on it, like a layout of
//! FlowJo's Layout Editor. A plot can hold several layers, one population
//! each, drawn over each other: an overlay.
//!
//! The crate has three parts and knows nothing of samples or events:
//!
//! * [`model`]: the layout as it is stored in the workspace. A layer names
//!   its sample and population; it holds no data.
//! * [`scene`]: a layout with its data filled in: the counts of every layer
//!   and the ticks of every axis. The app builds it from a stored layout.
//! * [`render`]: draws a scene to a PNG file.
//! * [`vector`]: draws a scene to an SVG or a PDF file.
//! * [`pptx`]: puts drawn pages on the slides of a PowerPoint deck.
//!
//! # Memory
//!
//! A layout never holds events. A layer of a scene is the counts of its
//! bins, a few kilobytes whatever the size of its sample. The image is drawn
//! in horizontal bands of a fixed size and each band goes to the file before
//! the next is drawn, so a page at 600 dots per inch takes no more memory
//! than one at 72. See [`render::Options::band_bytes`].
//!
//! # Text
//!
//! Text is drawn with Liberation Sans, which is built into the crate
//! (`assets/`, SIL Open Font License), so a page looks the same on every
//! computer and drawing needs no font of the system.

pub mod jpeg;
pub mod model;
pub mod pptx;
pub mod render;
pub mod scene;
mod text;
pub mod vector;

pub use jpeg::render_jpeg;
pub use model::{
    Item, ItemKind, Layer, LayoutRecord, MAX_LAYERS, ModelError, PALETTE, Page, PlotItem, TEXT_BOX_PADDING,
    TextItem, YMode,
};
pub use render::{Options, RenderError, Rendered, render_png, text_box_size};
pub use scene::{
    AxisScene, Body, LabelScene, LayerScene, OutlineScene, PlotScene, Scene, SceneItem, Shape, ShapeScene,
    ShareScene, TextScene, TickScene,
};
pub use vector::{PdfWriter, render_pdf, render_svg};
