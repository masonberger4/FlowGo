//! Layouts between a FlowJo workspace and the open workspace.
//!
//! An import makes a FlowGo layout of every layout of the FlowJo
//! workspace: its page, and each plot with its box, parameters and layers.
//! A layer names a sample and a population of the FlowJo workspace, so it
//! comes in when that sample and that population do. Each layout leaves a
//! [`LayoutLink`] behind, which holds the layout as it was imported and
//! where each plot and layer is in the FlowJo file.
//!
//! A save compares each layout with its link. A layout nobody touched is
//! not written: it goes back to FlowJo exactly as FlowJo wrote it. Of a
//! changed layout only the plots that were changed are brought up to date,
//! and of those only what differs, so FlowJo's own settings of a plot
//! (fonts, smoothing, the annotation) stay. Plots and layouts made in
//! FlowGo are added, and the ones removed in FlowGo are taken out.
//!
//! # What does not come in
//!
//! Figures other than plots (FlowJo's colour legend of a heat map, and
//! text, shapes, images and tables, whose form in a workspace is not
//! known) stay in the FlowJo file and are not shown in FlowGo. So do the
//! layers of samples and populations the import left out, and FlowJo's
//! iteration and batch settings.
//!
//! # Not verified against FlowJo
//!
//! FlowJo opened a workspace with a layout changed here and a layout made
//! here, and drew both. A text item made in FlowGo is not written yet:
//! FlowJo's text box is a `StyledText`, which is not read or written. See
//! `flowgo_wsp::layout` for what was measured.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use flowgo_analysis::TreeDef;
use flowgo_gate::PopulationId;
use flowgo_journal::{CommandError, Edit};
use flowgo_layout::model::{MAX_ITEMS, MAX_LAYERS, MAX_PAGE_POINTS, MAX_TEXT_CHARS, PALETTE, parse_color};
use flowgo_layout::{Item, ItemKind, Layer, LayoutRecord, Page, PlotItem, YMode};
use flowgo_wsp::layout::{
    ChartSpec, FigIds, LayerSpec, new_chart, new_editor, new_layout, set_page, update_chart,
};
use flowgo_wsp::{Sample, Section, Span, Workspace, XmlNode};
use serde::{Deserialize, Serialize};

use crate::groups::ALL_SAMPLES;
use crate::layout::LAYOUT_KIND;
use crate::sample::SampleRecord;

/// The journal kind that ties an imported layout to its layout in the
/// FlowJo workspace. The id is the layout's id.
pub const LAYOUT_LINK_KIND: &str = "flowjo.layout";

/// Where an imported plot is in the FlowJo workspace.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlotLink {
    /// The plot's item id in the FlowGo layout.
    pub item: u64,
    /// Its place among the figures of the FlowJo layout.
    pub figure: usize,
    /// For each layer of the plot as it was imported, in order: its place
    /// among the layers of FlowJo's plot.
    pub layers: Vec<usize>,
}

/// Which layout of a FlowJo workspace a FlowGo layout was imported from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutLink {
    /// The version of this record's layout. Currently 1.
    pub v: u32,
    /// The id of the [`OriginRecord`](super::OriginRecord).
    pub origin: u64,
    /// The layout's name in the FlowJo workspace, as written there.
    pub name: String,
    /// Its place among the layouts of the FlowJo workspace.
    pub place: usize,
    /// The layout as the import stored it.
    pub record: LayoutRecord,
    /// The plots that were imported.
    #[serde(default)]
    pub plots: Vec<PlotLink>,
}

/// A layer of a FlowJo plot, ready to import.
#[derive(Debug)]
struct ImportLayer {
    /// Its place among the layers of FlowJo's plot.
    place: usize,
    /// The `sampleID`.
    sample: String,
    /// The population's place in the sample's populations, or nothing
    /// for all events.
    population: Option<usize>,
    color: String,
    label: Option<String>,
    control: bool,
}

/// A plot of a FlowJo layout, ready to import.
#[derive(Debug)]
struct ImportPlot {
    /// Its place among the figures of FlowJo's layout.
    figure: usize,
    /// The plot without its layers.
    plot: PlotItem,
    layers: Vec<ImportLayer>,
}

/// One layout of a FlowJo workspace, ready to import.
#[derive(Debug)]
pub(crate) struct ImportLayout {
    /// The name as FlowJo wrote it.
    wsp_name: String,
    place: usize,
    name: String,
    page: Page,
    plots: Vec<ImportPlot>,
}

fn shortened(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

fn clamped(value: f64, low: f64, high: f64, otherwise: f64) -> f64 {
    if value.is_finite() {
        value.clamp(low, high)
    } else {
        otherwise
    }
}

/// FlowJo's colour as FlowGo's `#rrggbb`. FlowJo also writes colours
/// with the opacity first (`#aarrggbb`).
fn colour_of(text: &str) -> Option<String> {
    let digits = text.trim().strip_prefix('#')?;
    let rgb = match digits.len() {
        6 => digits,
        8 if digits.is_ascii() => &digits[2..],
        _ => return None,
    };
    let colour = format!("#{}", rgb.to_ascii_lowercase());
    parse_color(&colour).map(|_| colour)
}

/// The populations of a sample by their names joined with `/`, as a
/// layer of a FlowJo layout names them. The first of a name wins.
fn paths_of(sample: &Sample) -> HashMap<String, usize> {
    let mut paths = HashMap::new();
    for place in 0..sample.populations.len() {
        paths.entry(sample.path(place).join("/")).or_insert(place);
    }
    paths
}

/// The places of a sample's populations that an import stores: a
/// population is left out when one it is made from is.
pub(crate) fn stored_places(populations: &[(usize, super::import::StoredDraft)]) -> BTreeSet<usize> {
    let mut places = BTreeSet::new();
    for (place, draft) in populations {
        if draft
            .stored(|at| places.contains(&at).then_some(PopulationId(0)))
            .is_some()
        {
            places.insert(*place);
        }
    }
    places
}

fn plural(count: usize, one: &str, many: &str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// The layouts of a FlowJo workspace, ready to import, and one line for
/// each thing that is left out. `stored` holds, for the `sampleID` of
/// every sample the import brings in, the places of its populations that
/// are stored. `already` holds the places of the layouts an earlier
/// import of the same file brought in.
pub(crate) fn import_layouts(
    workspace: &Workspace,
    stored: &HashMap<&str, BTreeSet<usize>>,
    already: &HashSet<usize>,
) -> (Vec<ImportLayout>, Vec<String>) {
    let mut layouts = Vec::new();
    let mut notes = Vec::new();
    let mut paths: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let mut other_kinds: BTreeMap<String, usize> = BTreeMap::new();
    for (place, layout) in workspace.layouts().into_iter().enumerate() {
        let wsp_name = layout.name();
        let name = match shortened(wsp_name.trim(), 200) {
            name if name.is_empty() => format!("Layout {}", place + 1),
            name => name,
        };
        if already.contains(&place) {
            notes.push(format!(
                "layout \"{name}\": it is in the workspace from an earlier import and was not changed"
            ));
            continue;
        }
        let print = layout.node().child("PrintLayout");
        let side = |key: &str, otherwise: f64| {
            print
                .and_then(|print| print.number(key))
                .filter(|length| (36.0..=MAX_PAGE_POINTS).contains(length))
                .unwrap_or(otherwise)
        };
        let page = Page {
            width: side("width", Page::default().width),
            height: side("height", Page::default().height),
        };
        let figures = layout
            .node()
            .child("FigList")
            .map_or(&[][..], |list| list.children.as_slice());
        let mut plots = Vec::new();
        let (mut no_sample, mut no_population, mut too_many, mut no_axis, mut over) = (0, 0, 0, 0, 0);
        for (figure, node) in figures.iter().enumerate() {
            if node.local_name() != "ChartData" {
                *other_kinds.entry(node.local_name().to_owned()).or_default() += 1;
                continue;
            }
            let spec = ChartSpec::of(node);
            if spec.x.trim().is_empty() {
                no_axis += 1;
                continue;
            }
            if plots.len() >= MAX_ITEMS {
                over += 1;
                continue;
            }
            let place_on_page = -MAX_PAGE_POINTS..=2.0 * MAX_PAGE_POINTS;
            let [x, y, width, height] = spec.frame;
            let mut layers = Vec::new();
            for (at, layer) in spec.layers.iter().enumerate() {
                let Some(places) = stored.get(layer.sample_id.as_str()) else {
                    no_sample += 1;
                    continue;
                };
                let population = if layer.path.is_empty() {
                    None
                } else {
                    let known = paths.entry(layer.sample_id.clone()).or_insert_with(|| {
                        workspace
                            .sample(&layer.sample_id)
                            .map(paths_of)
                            .unwrap_or_default()
                    });
                    match known.get(&layer.path).filter(|place| places.contains(place)) {
                        Some(place) => Some(*place),
                        None => {
                            no_population += 1;
                            continue;
                        }
                    }
                };
                if layers.len() >= MAX_LAYERS {
                    too_many += 1;
                    continue;
                }
                layers.push(ImportLayer {
                    place: at,
                    sample: layer.sample_id.clone(),
                    population,
                    color: colour_of(&layer.color)
                        .unwrap_or_else(|| PALETTE[layers.len() % PALETTE.len()].to_owned()),
                    label: Some(shortened(&layer.text, MAX_TEXT_CHARS)).filter(|text| !text.is_empty()),
                    control: layer.control,
                });
            }
            plots.push(ImportPlot {
                figure,
                plot: PlotItem {
                    x: clamped(x, *place_on_page.start(), *place_on_page.end(), 0.0),
                    y: clamped(y, *place_on_page.start(), *place_on_page.end(), 0.0),
                    width: clamped(width, 24.0, MAX_PAGE_POINTS, 256.0),
                    height: clamped(height, 24.0, MAX_PAGE_POINTS, 256.0),
                    x_param: shortened(&spec.x, MAX_TEXT_CHARS),
                    y_param: Some(shortened(&spec.y, MAX_TEXT_CHARS)).filter(|y| !y.is_empty()),
                    y_mode: if spec.modal { YMode::Modal } else { YMode::Count },
                    legend: spec.legend,
                    layers: Vec::new(),
                },
                layers,
            });
        }
        let mut left_out = Vec::new();
        if no_sample > 0 {
            left_out.push(format!(
                "{} of samples that were not imported",
                plural(no_sample, "layer", "layers")
            ));
        }
        if no_population > 0 {
            left_out.push(format!(
                "{} of populations that were not imported",
                plural(no_population, "layer", "layers")
            ));
        }
        if too_many > 0 {
            left_out.push(format!(
                "{} beyond the {MAX_LAYERS} a plot can hold",
                plural(too_many, "layer", "layers")
            ));
        }
        if no_axis > 0 {
            left_out.push(format!(
                "{} without a parameter",
                plural(no_axis, "plot", "plots")
            ));
        }
        if over > 0 {
            left_out.push(format!(
                "{} beyond the {MAX_ITEMS} a layout can hold",
                plural(over, "plot", "plots")
            ));
        }
        if !left_out.is_empty() {
            notes.push(format!("layout \"{name}\": left out {}", left_out.join(", ")));
        }
        layouts.push(ImportLayout {
            wsp_name: wsp_name.to_owned(),
            place,
            name,
            page,
            plots,
        });
    }
    if !other_kinds.is_empty() {
        let kinds: Vec<String> = other_kinds
            .iter()
            .map(|(kind, count)| format!("{count} {kind}"))
            .collect();
        notes.push(format!(
            "layouts: figures FlowGo does not draw were left out ({}); they stay in the FlowJo file",
            kinds.join(", ")
        ));
    }
    (layouts, notes)
}

/// Stores the layouts of an import. `sample_of` gives the new sample for
/// a FlowJo `sampleID`, and `populations` the new population for each
/// place in a FlowJo sample's populations.
pub(crate) fn put_layouts(
    edit: &mut Edit<'_>,
    origin: u64,
    layouts: &[ImportLayout],
    sample_of: &HashMap<&str, (u64, &SampleRecord)>,
    populations: &HashMap<&str, BTreeMap<usize, PopulationId>>,
) -> Result<(), CommandError> {
    for layout in layouts {
        let mut record = LayoutRecord::new(&layout.name);
        record.page = layout.page;
        let mut plots = Vec::new();
        for (number, plot) in layout.plots.iter().enumerate() {
            let mut item = plot.plot.clone();
            let mut places = Vec::new();
            for layer in &plot.layers {
                let Some((sample, _)) = sample_of.get(layer.sample.as_str()) else {
                    continue;
                };
                let population = match layer.population {
                    None => None,
                    Some(place) => {
                        let made = populations
                            .get(layer.sample.as_str())
                            .and_then(|ids| ids.get(&place));
                        match made {
                            Some(id) => Some(id.0),
                            None => continue,
                        }
                    }
                };
                item.layers.push(Layer {
                    sample: *sample,
                    population,
                    color: layer.color.clone(),
                    label: layer.label.clone(),
                    control: layer.control,
                });
                places.push(layer.place);
            }
            let id = number as u64 + 1;
            record.items.push(Item {
                id,
                kind: ItemKind::Plot(item),
            });
            plots.push(PlotLink {
                item: id,
                figure: plot.figure,
                layers: places,
            });
        }
        if record.check().is_err() {
            // Nothing the import builds should fail the check; a layout
            // that does is left in the FlowJo file rather than stored
            // in a form the layouts screen could not change.
            continue;
        }
        let id = edit.new_id();
        edit.put(LAYOUT_KIND, &id.to_string(), &serde_json::to_vec(&record)?)?;
        let link = LayoutLink {
            v: 1,
            origin,
            name: layout.wsp_name.clone(),
            place: layout.place,
            record,
            plots,
        };
        edit.put(LAYOUT_LINK_KIND, &id.to_string(), &serde_json::to_vec(&link)?)?;
    }
    Ok(())
}

/// What a save needs to know of the open workspace's layouts.
pub(crate) struct LayoutsNow<'a> {
    /// Every layout by id.
    pub(crate) layouts: &'a BTreeMap<u64, LayoutRecord>,
    /// The links of imported layouts by layout id.
    pub(crate) links: &'a BTreeMap<u64, LayoutLink>,
    /// The samples' gates by sample id.
    pub(crate) trees: &'a BTreeMap<u64, TreeDef>,
    /// The `sampleID` each sample is written under.
    pub(crate) wsp_of: &'a BTreeMap<u64, String>,
    /// The time of the save, in milliseconds since 1970, which FlowJo
    /// keeps in the id of a figure.
    pub(crate) millis: u64,
}

/// What the workspace being written holds, for naming a layer's sample
/// and population the way that file does.
struct Written<'a> {
    workspace: &'a Workspace,
    paths: HashMap<String, HashSet<String>>,
}

impl<'a> Written<'a> {
    fn of(workspace: &'a Workspace) -> Written<'a> {
        Written {
            workspace,
            paths: HashMap::new(),
        }
    }

    /// Whether the sample is written with a population of this path.
    fn has(&mut self, sample: &str, path: &str) -> bool {
        if !self.paths.contains_key(sample) {
            let paths = self
                .workspace
                .sample(sample)
                .map(|sample| paths_of(sample).into_keys().collect())
                .unwrap_or_default();
            self.paths.insert(sample.to_owned(), paths);
        }
        self.paths.get(sample).is_some_and(|paths| paths.contains(path))
    }

    /// The sample's place in a group, which is written as a new layer's
    /// `sampleGMID`.
    fn member(&self, group: &str, sample: &str) -> u32 {
        let place = |name: &str| {
            self.workspace
                .groups
                .iter()
                .find(|group| group.name == name)
                .and_then(|group| group.sample_ids.iter().position(|id| id == sample))
        };
        place(group)
            .or_else(|| place(ALL_SAMPLES))
            .and_then(|place| u32::try_from(place).ok())
            .unwrap_or(0)
    }
}

/// The highest place in the stack of a layout's figures, plus one.
fn next_z(figures: &XmlNode) -> u32 {
    figures
        .children
        .iter()
        .filter_map(|figure| figure.attr("z")?.trim().parse::<u32>().ok())
        .max()
        .map_or(0, |z| z.saturating_add(1))
}

impl LayoutsNow<'_> {
    /// The names from the top of a sample's gates down to a population,
    /// joined the way FlowJo names a layer's population.
    fn path(&self, sample: u64, population: u64) -> Option<String> {
        let tree = self.trees.get(&sample)?;
        let mut names = Vec::new();
        let mut at = Some(PopulationId(population));
        while let Some(id) = at {
            let stored = tree.population(id)?;
            names.push(stored.name.as_str());
            at = stored.parent;
            if names.len() > 1024 {
                return None;
            }
        }
        names.reverse();
        Some(names.join("/"))
    }

    /// A plot as FlowJo's, and which of its layers could be named in the
    /// file being written. `group` is the group of the plot's layout.
    fn spec(
        &self,
        plot: &PlotItem,
        group: &str,
        written: &mut Written<'_>,
    ) -> (ChartSpec, Vec<usize>, usize) {
        let mut layers = Vec::new();
        let mut kept = Vec::new();
        let mut unwritten = 0;
        for (at, layer) in plot.layers.iter().enumerate() {
            let named = self.wsp_of.get(&layer.sample).and_then(|sample| {
                let path = match layer.population {
                    None => String::new(),
                    Some(population) => self.path(layer.sample, population)?,
                };
                (path.is_empty() || written.has(sample, &path)).then_some((sample, path))
            });
            let Some((sample, path)) = named else {
                unwritten += 1;
                continue;
            };
            layers.push(LayerSpec {
                sample_id: sample.clone(),
                path,
                color: layer.color.clone(),
                text: layer.label.clone().unwrap_or_default(),
                control: layer.control,
                member: written.member(group, sample),
            });
            kept.push(at);
        }
        let spec = ChartSpec {
            frame: [plot.x, plot.y, plot.width, plot.height],
            x: plot.x_param.clone(),
            y: plot.y_param.clone().unwrap_or_default(),
            modal: plot.y_param.is_none() && plot.y_mode == YMode::Modal,
            legend: plot.legend,
            layers,
        };
        (spec, kept, unwritten)
    }

    /// Adds the plots `wanted` picks from a layout to a FlowJo layout,
    /// and says what of them cannot be written.
    fn add_items(
        &self,
        layout: &mut XmlNode,
        record: &LayoutRecord,
        wanted: impl Fn(&Item) -> bool,
        ids: &mut FigIds,
        written: &mut Written<'_>,
        notes: &mut Vec<String>,
    ) {
        let group = layout
            .child("Iteration")
            .and_then(|iteration| iteration.attr("groupName"))
            .unwrap_or(ALL_SAMPLES)
            .to_owned();
        if layout.child("FigList").is_none() {
            layout.children.push(XmlNode::new("FigList", &[]));
        }
        let (mut texts, mut layers) = (0, 0);
        let mut first_sample = None;
        if let Some(figures) = layout.child_mut("FigList") {
            for item in record.items.iter().filter(|item| wanted(item)) {
                match &item.kind {
                    ItemKind::Plot(plot) => {
                        let (spec, _, unwritten) = self.spec(plot, &group, written);
                        layers += unwritten;
                        if first_sample.is_none() {
                            first_sample = spec.layers.first().map(|layer| layer.sample_id.clone());
                        }
                        let z = next_z(figures);
                        figures.children.push(new_chart(&spec, z, ids));
                    }
                    ItemKind::Text(_) => texts += 1,
                }
            }
        }
        // FlowJo keeps the sample a layout shows; a new layout shows the
        // sample of its first layer.
        if let (Some(sample), Some(iteration)) = (first_sample, layout.child_mut("Iteration")) {
            if iteration.attr("iterationValue").is_some_and(str::is_empty) {
                iteration.set("iterationValue", &sample);
            }
        }
        self.unwritten(&record.name, texts, layers, notes);
    }

    fn unwritten(&self, name: &str, texts: usize, layers: usize, notes: &mut Vec<String>) {
        if texts > 0 {
            notes.push(format!(
                "Layout {name}: {} not written, because FlowGo does not write FlowJo's text boxes yet.",
                plural(texts, "text is", "texts are")
            ));
        }
        if layers > 0 {
            notes.push(format!(
                "Layout {name}: {} not written, because the sample or the population is not in the file.",
                plural(layers, "layer is", "layers are")
            ));
        }
    }

    /// A layout made in FlowGo as FlowJo's.
    fn fresh(
        &self,
        record: &LayoutRecord,
        ids: &mut FigIds,
        written: &mut Written<'_>,
        notes: &mut Vec<String>,
    ) -> XmlNode {
        let mut layout = new_layout(&record.name, [record.page.width, record.page.height], ALL_SAMPLES);
        self.add_items(&mut layout, record, |_| true, ids, written, notes);
        layout
    }

    /// Brings one layout of the FlowJo file up to date.
    fn update(
        &self,
        layout: &mut XmlNode,
        record: &LayoutRecord,
        link: &LayoutLink,
        ids: &mut FigIds,
        written: &mut Written<'_>,
        notes: &mut Vec<String>,
    ) {
        if record.name != link.record.name {
            layout.set("name", &record.name);
        }
        if record.page != link.record.page {
            set_page(layout, [record.page.width, record.page.height]);
        }
        let group = layout
            .child("Iteration")
            .and_then(|iteration| iteration.attr("groupName"))
            .unwrap_or(ALL_SAMPLES)
            .to_owned();
        let item_of = |record: &'_ LayoutRecord, id: u64| -> Option<Item> {
            record.items.iter().find(|item| item.id == id).cloned()
        };
        let mut kept: HashSet<u64> = HashSet::new();
        let mut gone: Vec<usize> = Vec::new();
        let mut layers_unwritten = 0;
        if let Some(figures) = layout.child_mut("FigList") {
            for plot_link in &link.plots {
                let Some(figure) = figures
                    .children
                    .get_mut(plot_link.figure)
                    .filter(|figure| figure.local_name() == "ChartData")
                else {
                    continue;
                };
                let was = item_of(&link.record, plot_link.item);
                let now = item_of(record, plot_link.item);
                let (Some(now), Some(was)) = (now, was) else {
                    gone.push(plot_link.figure);
                    continue;
                };
                let (ItemKind::Plot(plot), ItemKind::Plot(before)) = (&now.kind, &was.kind) else {
                    gone.push(plot_link.figure);
                    continue;
                };
                kept.insert(plot_link.item);
                if plot == before {
                    continue;
                }
                let (spec, which, unwritten) = self.spec(plot, &group, written);
                layers_unwritten += unwritten;
                // A layer is the layer it was imported as when it shows
                // the same sample and population.
                let mut free: Vec<bool> = vec![true; before.layers.len()];
                let origins: Vec<Option<usize>> = which
                    .iter()
                    .map(|at| {
                        let layer = &plot.layers[*at];
                        let from = before.layers.iter().enumerate().position(|(place, old)| {
                            free[place] && old.sample == layer.sample && old.population == layer.population
                        })?;
                        free[from] = false;
                        plot_link.layers.get(from).copied()
                    })
                    .collect();
                update_chart(figure, &spec, &origins, &plot_link.layers);
            }
            gone.sort_unstable();
            for figure in gone.into_iter().rev() {
                figures.children.remove(figure);
            }
        }
        self.unwritten(&record.name, 0, layers_unwritten, notes);
        self.add_items(
            layout,
            record,
            |item| !kept.contains(&item.id),
            ids,
            written,
            notes,
        );
    }

    fn layout_places(editor: &XmlNode) -> Vec<usize> {
        editor
            .children
            .iter()
            .enumerate()
            .filter(|(_, child)| child.local_name() == "Layout")
            .map(|(at, _)| at)
            .collect()
    }

    /// Carries the layouts of the open workspace into a FlowJo workspace
    /// that is being saved from the file of `origin`: `edited` is changed,
    /// and one line is added to `notes` for each thing that cannot be
    /// written. `file` is the name of the file being written.
    pub(crate) fn carry(&self, origin: u64, file: &str, edited: &mut Workspace, notes: &mut Vec<String>) {
        let linked: Vec<(u64, &LayoutLink)> = self
            .links
            .iter()
            .filter(|(_, link)| link.origin == origin)
            .map(|(id, link)| (*id, link))
            .collect();
        let untouched = |(id, link): &(u64, &LayoutLink)| self.layouts.get(id) == Some(&link.record);
        let all_linked = self
            .layouts
            .keys()
            .all(|id| linked.iter().any(|(linked, _)| linked == id));
        if all_linked && linked.iter().all(untouched) {
            return;
        }
        let section = edited
            .sections
            .iter()
            .position(|section| section.name == "LayoutEditor" && section.node.is_some());
        let mut editor = match section {
            Some(at) => edited.sections[at].node.take().unwrap_or_default(),
            None => new_editor(file),
        };
        let mut ids = FigIds::at(self.millis);
        let mut written = Written::of(edited);

        let places = Self::layout_places(&editor);
        let mut claimed: HashSet<usize> = HashSet::new();
        let mut removed: Vec<usize> = Vec::new();
        let mut fresh: Vec<u64> = Vec::new();
        let mut renamed: Vec<(String, String)> = Vec::new();
        for (id, link) in &linked {
            let named = |at: &usize| editor.children[*at].attr("name") == Some(link.name.as_str());
            let at = places
                .get(link.place)
                .copied()
                .filter(|at| named(at) && !claimed.contains(at))
                .or_else(|| {
                    places
                        .iter()
                        .copied()
                        .find(|at| named(at) && !claimed.contains(at))
                });
            let record = self.layouts.get(id);
            let Some(at) = at else {
                // The file no longer has the layout: what FlowGo holds of
                // it is written as a new one.
                fresh.extend(record.map(|_| *id));
                continue;
            };
            claimed.insert(at);
            match record {
                None => removed.push(at),
                Some(record) if *record == link.record => {}
                Some(record) => {
                    if record.name != link.record.name {
                        renamed.push((link.name.clone(), record.name.clone()));
                    }
                    self.update(
                        &mut editor.children[at],
                        record,
                        link,
                        &mut ids,
                        &mut written,
                        notes,
                    );
                }
            }
        }
        fresh.extend(
            self.layouts
                .keys()
                .filter(|id| !linked.iter().any(|(linked, _)| linked == *id)),
        );
        fresh.sort_unstable();
        let new: Vec<XmlNode> = fresh
            .iter()
            .filter_map(|id| self.layouts.get(id))
            .map(|record| self.fresh(record, &mut ids, &mut written, notes))
            .collect();
        removed.sort_unstable();
        for at in removed.into_iter().rev() {
            editor.children.remove(at);
        }
        // New layouts follow the ones the file has, before the editor's
        // window position.
        let after = Self::layout_places(&editor).last().map_or(0, |at| at + 1);
        editor.children.splice(after..after, new);

        // FlowJo opens the editor on the layout it names.
        let current = editor.attr("current").unwrap_or_default().to_owned();
        if let Some((_, new)) = renamed.iter().find(|(old, _)| *old == current) {
            editor.set("current", new);
        }
        let names: Vec<&str> = Self::layout_places(&editor)
            .into_iter()
            .filter_map(|at| editor.children[at].attr("name"))
            .collect();
        let current = editor.attr("current").unwrap_or_default();
        if !names.contains(&current) {
            let first = names.first().copied().unwrap_or_default().to_owned();
            editor.set("current", &first);
        }

        match section {
            Some(at) => edited.sections[at].node = Some(editor),
            None => {
                let named = |name: &str| edited.sections.iter().position(|section| section.name == name);
                let after = named("TableEditor")
                    .or_else(|| named("SampleList"))
                    .map_or(edited.sections.len(), |at| at + 1);
                edited.sections.insert(
                    after,
                    Section {
                        name: "LayoutEditor".to_owned(),
                        span: Span::default(),
                        node: Some(editor),
                    },
                );
            }
        }
    }

    /// Adds the layouts to a workspace that is written whole. `file` is
    /// the name of the file being written.
    pub(crate) fn all(&self, file: &str, workspace: &mut Workspace, notes: &mut Vec<String>) {
        if self.layouts.is_empty() {
            return;
        }
        let mut ids = FigIds::at(self.millis);
        let mut written = Written::of(workspace);
        let layouts: Vec<XmlNode> = self
            .layouts
            .values()
            .map(|record| self.fresh(record, &mut ids, &mut written, notes))
            .collect();
        let mut editor = new_editor(file);
        if let Some(first) = layouts.first().and_then(|layout| layout.attr("name")) {
            let first = first.to_owned();
            editor.set("current", &first);
        }
        editor.children.splice(0..0, layouts);
        workspace.sections.push(Section {
            name: "LayoutEditor".to_owned(),
            span: Span::default(),
            node: Some(editor),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowjo_colours_are_read() {
        assert_eq!(colour_of("#CCCCCC").as_deref(), Some("#cccccc"));
        assert_eq!(colour_of("#00ffffff").as_deref(), Some("#ffffff"));
        assert_eq!(colour_of("#80FF0000").as_deref(), Some("#ff0000"));
        assert_eq!(colour_of("red"), None);
        assert_eq!(colour_of("#12345"), None);
        assert_eq!(colour_of("#12345g"), None);
    }

    #[test]
    fn lengths_are_kept_within_what_a_layout_allows() {
        assert_eq!(clamped(10.0, 24.0, 100.0, 50.0), 24.0);
        assert_eq!(clamped(60.0, 24.0, 100.0, 50.0), 60.0);
        assert_eq!(clamped(f64::NAN, 24.0, 100.0, 50.0), 50.0);
        assert_eq!(shortened("héllo", 2), "hé");
    }
}
