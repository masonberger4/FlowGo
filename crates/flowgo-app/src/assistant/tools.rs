//! The tools an assistant may use, and how each runs.
//!
//! Each tool is one engine command (or two, for `sample_parameters`) sent
//! through [`dispatch`], so an assistant's edits are ordinary edits: they
//! show on screen, land in the undo history and are saved like the
//! person's own. No tool hands out events: replies are counts, statistics,
//! names and ids, cut short when they run long. The tools for whole plates
//! are in [`super::plates`].

use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::{Map, Value, json};

use super::{change_layout, layouts, platemap, plates, positive, qfacs, skills, steps, workspaces};
use crate::plate_picture::SCHEME_KEYS;
use crate::{AppError, Reply, Session, dispatch};

/// The longest tool reply sent to a model, in characters.
const MAX_REPLY: usize = 24_000;

/// When a tool needs the person's OK before it runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    /// Never: it reads, or it is an edit that undo takes back.
    Never,
    /// Always: it removes or replaces work.
    Always,
    /// When the file in `path` exists, since writing it replaces it.
    IfFileExists,
    /// For `copy_gates`: unless `keep` is true, since copies replace the
    /// gates a sample has.
    UnlessKeep,
    /// When another workspace is open, since it would be closed.
    IfWorkspaceOpen,
    /// When the samples' gates would lose a parameter to the new matrix.
    /// The tool finds that out itself, once it has the matrix, and answers
    /// with an error of code `held`.
    IfGatesLost,
    /// When a file one of the pages is written to exists. The tool works out
    /// the names itself and answers with an error of code `held`.
    IfPagesExist,
}

/// The code of the error by which a tool holds a step back while it runs.
pub(super) const HELD: &str = "held";

/// One tool.
#[derive(Debug, Clone)]
pub struct Tool {
    /// The tool's name, as models see it.
    pub name: &'static str,
    /// The engine command it runs.
    pub command: &'static str,
    /// What it does, for the model.
    pub description: &'static str,
    /// Whether it changes the workspace or writes a file.
    pub edits: bool,
    /// When it needs the person's OK.
    pub confirm: Confirm,
    /// Its arguments, as a JSON Schema.
    pub schema: Value,
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

fn id(description: &str) -> Value {
    json!({ "type": "integer", "description": description })
}

fn ids(description: &str) -> Value {
    json!({ "type": "array", "items": { "type": "integer" }, "description": description })
}

fn text(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

fn flag(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

fn plate_map_stains() -> Value {
    json!({
        "type": "object",
        "additionalProperties": { "type": "string" },
        "description": "What the person said that texts of the plate map mean, by text: \"unstained\", \"not a control\", \"Live/Dead\" or the name of the one stain. It counts for every well with that text.",
    })
}

fn confirmed() -> Value {
    json!({ "type": "boolean", "description": "True only after the person has said yes to this step." })
}

/// `properties` with the arguments that pick samples added.
fn picking(mut properties: Value, samples: &str) -> Value {
    if let Some(map) = properties.as_object_mut() {
        map.insert("samples".into(), ids(samples));
        map.insert(
            "plate".into(),
            text("Only samples of the plate with this name, as list_samples shows it."),
        );
        map.insert("group".into(), id("Only members of the group with this id."));
        map.insert(
            "name_contains".into(),
            text("Only samples whose file name holds this text, case ignored."),
        );
    }
    properties
}

/// The arguments that give a plate map.
fn plate_map() -> Value {
    json!({
        "text": text("The map as text: columns separated by tabs or commas, the headings in the first line."),
        "path": text("Or the full path of an .xlsx, .xls, .csv, .tsv or .txt file with the map."),
        "sheet": text("The workbook's sheet; the first one with a map when left out."),
        "columns": {
            "type": "array",
            "items": object(json!({ "from": text("The column's name in the map."), "name": text("The keyword to set, when it should have another name.") }), &["from"]),
            "description": "The columns to take; all when left out."
        },
        "every_plate": { "type": "boolean", "description": "True when a map without plate names counts for every plate picked. Only when the person says that the plates are the same." }
    })
}

/// `properties` with the arguments of a paged reply added.
fn paging(mut properties: Value, usual: usize) -> Value {
    if let Some(map) = properties.as_object_mut() {
        map.insert(
            "offset".into(),
            id("The row to start at: 0, or next_offset from the page before."),
        );
        map.insert(
            "limit".into(),
            id(&format!("The most rows in the reply; {usual} when left out, at most 500. Long rows can end a page sooner.")),
        );
    }
    properties
}

fn controls() -> Value {
    json!({
        "type": "array",
        "description": "The control samples and what each is for. Several controls may carry one stain (give them the same stain name): FlowGo grades each, pools the good ones whose signatures agree into one row of the matrix, and says which it left out. Any number of unstained ones. When the samples also carry a viability dye, give the wells with that dye alone too, several of them under one stain name: FlowGo finds such a dim dye by its color, and without its row its light ends up in the other stains. A well with several stains is a poor stain control.",
        "items": object(json!({
            "sample": id("The control's sample id."),
            "use": { "type": "string", "enum": ["unstained", "stain", "auto"], "description": "unstained, stain (one stain only), or auto to let FlowGo tell from the name and the events." },
            "stain": text("The stain's name, such as PE, for a stain."),
            "detector": text("The detector that measures the stain, by name; leave out and FlowGo finds it.")
        }), &["sample", "use"])
    })
}

fn building(mut properties: Value) -> Value {
    if let Some(map) = properties.as_object_mut() {
        map.insert("controls".into(), controls());
        map.insert(
            "method".into(),
            json!({ "type": "string", "enum": ["compensation", "spectral"], "description": "Leave out to use the one that suits the instrument (see compensation_channels)." }),
        );
        map.insert(
            "autofluorescence".into(),
            json!({ "type": "boolean", "description": "Find the cells' own glow in the unstained controls and take it out. Spectral only, where it is on unless this is false." }),
        );
        map.insert("name".into(), text("The matrix's name."));
    }
    properties
}

const GATE_SHAPE: &str = "The outline, tagged by type. Polygon: {\"type\":\"polygon\",\"x\":X,\"y\":Y,\"vertices\":[[x,y],...]} in data units. Rectangle: {\"type\":\"rectangle\",\"x\":X,\"y\":Y,\"x_range\":{\"min\":a,\"max\":b},\"y_range\":{\"min\":c,\"max\":d}}, a missing min or max runs to the end of the axis. X and Y are parameter positions from sample_parameters.";

/// Every tool, in the order models are shown them.
pub fn tools() -> Vec<Tool> {
    let sample = || id("The sample's id, from list_samples.");
    vec![
        Tool {
            name: "read_skill",
            command: "assistant.skills",
            description: skills::tool_description(),
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({ "name": { "type": "string", "enum": skills::names(), "description": "The skill." } }),
                &["name"],
            ),
        },
        Tool {
            name: "workspace_state",
            command: "workspace.state",
            description: "Whether a workspace is open, its name, its number of samples and events, and what undo and redo would do.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "list_workspaces",
            command: "app.info",
            description: "The workspace files opened on this computer before, newest first, with their full paths, and which one is open now.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "open_workspace",
            command: "workspace.open",
            description: "Opens a FlowGo workspace (.flowgo) in the person's window. The one that is open is closed; everything in it is already saved in its file. That needs the person's yes. Sample ids start again in every workspace.",
            edits: true,
            confirm: Confirm::IfWorkspaceOpen,
            schema: object(
                json!({ "path": text("The full path of the .flowgo file; list_workspaces shows those opened before."), "confirmed": confirmed() }),
                &["path"],
            ),
        },
        Tool {
            name: "create_workspace",
            command: "workspace.create",
            description: "Makes a new FlowGo workspace and opens it in the person's window: empty, or with the samples, gates, tables and layouts of a FlowJo .wsp file. Never replaces a file. When another workspace is open it is closed, with everything saved in its file, and that needs the person's yes. Then add FCS files with add_samples.",
            edits: true,
            confirm: Confirm::IfWorkspaceOpen,
            schema: object(
                json!({
                    "path": text("The full path of the new .flowgo file, in a folder that exists."),
                    "from_flowjo": text("The full path of a FlowJo .wsp file to bring in. The file itself is not changed."),
                    "fcs_folders": { "type": "array", "items": { "type": "string" }, "description": "With from_flowjo: more folders to look for its FCS files in." },
                    "confirmed": confirmed()
                }),
                &["path"],
            ),
        },
        Tool {
            name: "list_samples",
            command: "samples.list",
            description: "The samples in the workspace as a table: columns, then one row per sample with id, file name, well, plate and events. Narrow it with plate, group or name_contains. Long lists come in pages: pass next_offset as offset for the next one.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                paging(
                    picking(
                        json!({
                            "fields": { "type": "array", "items": { "type": "string", "enum": plates::EXTRA_FIELDS }, "description": "More columns, when needed: path, bytes, panel, cytometer, date, parameters (their number), missing (the file is gone), plate_map (a column for each thing a plate map or a set keyword says the samples hold)." }
                        }),
                        "Only these samples.",
                    ),
                    300,
                ),
                &[],
            ),
        },
        Tool {
            name: "plate_gates",
            command: "gates.tree",
            description: "The populations of many samples with their counts in one table: a column per population, named by its path such as Cells/Single cells, and a row per sample. Also lists the samples without gates and those whose gates cannot be evaluated. Pick the samples with plate, group, name_contains or samples.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                paging(
                    picking(
                        json!({
                            "percent": { "type": "boolean", "description": "True for percent of parent in place of event counts." }
                        }),
                        "Only these samples.",
                    ),
                    100,
                ),
                &[],
            ),
        },
        Tool {
            name: "check_plate",
            command: "gates.tree",
            description: "What a person should look at on a plate, in one reply: the grade of its matrix and light no row explains, samples without a matrix or gates, automatic gates marked as worth a look, those that change the results most first and all of them by gate and reason, innermost populations with too few events, medians that rest on cells too bright for the instrument (a sign ≥ means the true median is that or higher: report it as a lower limit), and files or gates with a problem. Changes nothing. Use it after unmixing and gating, and before reporting results.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(picking(json!({}), "The samples to check."), &[]),
        },
        Tool {
            name: "sample_parameters",
            command: "scales.list",
            description: "A sample's parameters with their positions. Gates, statistics and scales name a parameter by its position. Those with calculated true are compensated, unmixed or derived: use them in place of the raw detector.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({ "sample": sample() }), &["sample"]),
        },
        Tool {
            name: "sample_keywords",
            command: "keywords.list",
            description: "A sample's FCS keywords. Pass filter to keep only keywords whose name or value holds that text.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({ "sample": sample(), "filter": text("Text the keyword's name or value must hold, case ignored.") }),
                &["sample"],
            ),
        },
        Tool {
            name: "gating_tree",
            command: "gates.tree",
            description: "A sample's populations, parents before children, with ids, names, gates and event counts.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({ "sample": sample() }), &["sample"]),
        },
        Tool {
            name: "compute_stats",
            command: "stats.compute",
            description: "Statistics of a sample's populations, computed as FlowJo does. stat is one of count, freq_parent, freq_grandparent, freq_total, freq_of, mean, geometric_mean, median, percentile, mode, sd, cv, robust_sd, robust_cv, mad, mad_percent. off_scale comes with means, medians and percentiles that rest on cells too bright for the instrument: the percent of such cells, and limit at_least when the true value is that or higher.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": sample(),
                    "requests": {
                        "type": "array",
                        "description": "The statistics to compute.",
                        "items": object(json!({
                            "population": id("The population's id from gating_tree; leave out for all events."),
                            "stat": text("The statistic."),
                            "parameter": id("The parameter's position, for a statistic of a parameter."),
                            "percentile": { "type": "number", "description": "0 to 100, for percentile." },
                            "of": id("The other population, for freq_of.")
                        }), &["stat"])
                    }
                }),
                &["sample", "requests"],
            ),
        },
        Tool {
            name: "show_math",
            command: "math.stat",
            description: "The math behind one statistic: its formula, the values that went in and each step to the result, in full. Takes one statistic the way compute_stats does. Use it to explain a number; never work the steps out yourself.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": sample(),
                    "population": id("The population's id from gating_tree; leave out for all events."),
                    "stat": text("The statistic, one of those of compute_stats."),
                    "parameter": id("The parameter's position, for a statistic of a parameter."),
                    "percentile": { "type": "number", "description": "0 to 100, for percentile." },
                    "of": id("The other population, for freq_of.")
                }),
                &["sample", "stat"],
            ),
        },
        Tool {
            name: "show_event_math",
            command: "math.event",
            description: "The math behind one event's compensated, unmixed or derived value, in full. For a compensated or unmixed one: its detector values, the matrix row and coefficients, what autofluorescence removal took out, and how much light the fit leaves over. For a derived one: its formula, the values that went in and each operation. Without an event it takes the one at the population's median. Use it to explain unmixing and derived parameters; never work the steps out yourself.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": sample(),
                    "population": id("The population's id from gating_tree; leave out for all events."),
                    "parameter": id("The position of a compensated, unmixed or derived parameter, from axis_scales."),
                    "event": id("The event, counted from 1 in the order of the file; leave out for the one in the middle.")
                }),
                &["sample", "parameter"],
            ),
        },
        Tool {
            name: "explain_gate",
            command: "math.gate",
            description: "Why an automatic or copied gate is where it is: the rule and settings that placed it, what it was fitted to, why it was marked for a look, whether it was changed since, and for a copy the sample, group or template it came from. Only for populations with auto or copied true in gating_tree. Use it instead of guessing the reason.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({ "sample": sample(), "population": id("The population's id from gating_tree.") }),
                &["sample", "population"],
            ),
        },
        Tool {
            name: "axis_scales",
            command: "scales.list",
            description: "The axis scale of each of a sample's parameters.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({ "sample": sample() }), &["sample"]),
        },
        Tool {
            name: "list_groups",
            command: "groups.list",
            description: "The workspace's groups with their ids, rules and members.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "list_tables",
            command: "tables.list",
            description: "The workspace's tables with their ids and columns.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "preview_table",
            command: "tables.preview",
            description: "A table's values, page by page: one row per picked sample, or per sample of the workspace when none are picked, or per condition for a table made with by. When next_offset is a number there are more rows: call again with it as offset. The Mean and SD in summary_of_all_rows cover every row, not the page. A cell with (… off scale) rests on cells too bright for the instrument, and one with ≥, ≤ or ~ is only a lower limit, an upper limit or unsure: say so when reporting it.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                paging(
                    picking(
                        json!({ "id": id("The table's id.") }),
                        "The samples that are the rows.",
                    ),
                    steps::TABLE_PAGE,
                ),
                &["id"],
            ),
        },
        Tool {
            name: "list_layouts",
            command: "layouts.list",
            description: "The workspace's layouts: id, name, the size of the page, and how many plots of which parameters it has. show_layout shows one.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "show_layout",
            command: "layouts.render",
            description: "A picture of a layout's page as it will be exported, how many plots have gates on them (plots_with_gates), what could not be drawn, and each plot's number with what it shows. Look at it after make_layout and change_layout.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "id": id("The layout's id, from make_layout or list_layouts."),
                    "sample": id("Shows the page repeat_layout makes for this sample instead of the layout itself."),
                }),
                &["id"],
            ),
        },
        Tool {
            name: "heat_map",
            command: "plate.heatmap",
            description: "One number for every well of a plate, in the plate's own rows and columns: a statistic of one population. Changes nothing. A null is an empty well or one without a value; problems says why.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                picking(
                    json!({
                        "population": text("The population's path as plate_gates names it, such as Cells/Single Cells; leave out for all events."),
                        "stat": { "type": "string", "enum": layouts::HEAT_STATS, "description": "The statistic." },
                        "parameter": text("The parameter's name or label from sample_parameters, for a statistic of a parameter."),
                        "percentile": { "type": "number", "description": "0 to 100, for percentile." }
                    }),
                    "The samples of one plate.",
                ),
                &["stat"],
            ),
        },
        Tool {
            name: "list_compensation",
            command: "comp.list",
            description: "The stored compensation and unmixing matrices: id, name, what their rows measure, and how many samples use each.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "compensation_channels",
            command: "comp.channels",
            description: "The fluorescence detectors of the picked samples' instrument, and the method that suits it: compensation (one detector per stain) or spectral (unmixing over every detector).",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                picking(json!({}), "The samples to ask about; the first one answers."),
                &[],
            ),
        },
        Tool {
            name: "preview_compensation",
            command: "comp.run",
            description: "Builds a compensation or unmixing matrix from control samples and stores nothing. The reply has FlowGo's notes, a grade for every stain (good, weak, poor) with its quality figures, and for every control what FlowGo took it for, its stain, detector, event counts, stain index, grade, whether it was used and any problem. refused_for_wrong_color lists stains that got no result because their controls are brightest where that dye does not shine, with brighter samples. Read it before apply_compensation.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(building(json!({})), &["controls"]),
        },
        Tool {
            name: "show_plot",
            command: "plot.picture",
            description: "A picture of one plot as FlowGo draws it: a population of a sample on one parameter (a histogram) or two, with the gates drawn on it. The reply also lists those gates with their counts. Use it to check a gate or a matrix by eye.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": sample(),
                    "x": id("The x parameter's position, from sample_parameters."),
                    "y": id("The y parameter's position; leave out for a histogram."),
                    "population": id("The population whose events are shown, and whose gates are drawn; leave out for all events.")
                }),
                &["sample", "x"],
            ),
        },
        Tool {
            name: "history",
            command: "history.list",
            description: "The latest steps in the undo history.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({ "limit": id("How many steps; 20 when left out.") }), &[]),
        },
        Tool {
            name: "add_samples",
            command: "samples.add",
            description: "Adds FCS files, or every FCS file in folders, to the workspace.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({ "paths": { "type": "array", "items": { "type": "string" }, "description": "Full paths of files or folders." } }),
                &["paths"],
            ),
        },
        Tool {
            name: "add_gate",
            command: "gates.add",
            description: "Draws a gate on a sample and makes a new population.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": sample(),
                    "name": text("The population's name."),
                    "parent": id("The population it is drawn on; leave out for all events."),
                    "gate": { "type": "object", "description": GATE_SHAPE }
                }),
                &["sample", "gate"],
            ),
        },
        Tool {
            name: "edit_gates",
            command: "gates.edit",
            description: "Changes the outlines of existing gates, as one undo step.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": sample(),
                    "edits": {
                        "type": "array",
                        "items": object(json!({ "id": id("The population."), "gate": { "type": "object", "description": GATE_SHAPE } }), &["id", "gate"])
                    }
                }),
                &["sample", "edits"],
            ),
        },
        Tool {
            name: "rename_gate",
            command: "gates.rename",
            description: "Renames a population.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({ "sample": sample(), "id": id("The population."), "name": text("Its new name.") }),
                &["sample", "id", "name"],
            ),
        },
        Tool {
            name: "remove_gates",
            command: "gates.remove",
            description: "Removes populations and everything gated from them. Needs the person's OK.",
            edits: true,
            confirm: Confirm::Always,
            schema: object(
                json!({ "sample": sample(), "ids": ids("The populations."), "confirmed": confirmed() }),
                &["sample", "ids"],
            ),
        },
        Tool {
            name: "copy_gates",
            command: "gates.copy",
            description: "Copies a sample's gates to other samples. The copies replace their gates unless keep is true, which then needs the person's OK.",
            edits: true,
            confirm: Confirm::UnlessKeep,
            schema: object(
                json!({
                    "from": id("The sample whose gates are copied."),
                    "to": ids("The samples to copy to; leave out for every other sample."),
                    "keep": { "type": "boolean", "description": "True to add the copies next to existing gates." },
                    "confirmed": confirmed()
                }),
                &["from"],
            ),
        },
        Tool {
            name: "auto_gate_samples",
            command: "gates.auto.plate",
            description: "Gates many samples automatically, step by step: kind cells (scatter area against scatter area), single_cells (area against width or height) or live (a viability dye on x against a scatter area on y). Each step is placed inside the one before. to_check in the reply has the gates that do not fit the rest of the plate, grouped by gate and reason, and in open_first those that change the results most: look at those with show_plot. Pick the samples with samples, plate, group or name_contains. Leave like and steps out and FlowGo places its usual gates (Cells, Single Cells, and Live where a viability dye is found by name) on the parameters it picks itself; the reply says which. The Live gate is fitted within each cell line of the plate map; live_lines in the reply says which lines show a gap of their own. A sample with few events also takes the Single Cells gate of its cell line.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                picking(
                    json!({
                        "tightness": { "type": "string", "enum": ["loose", "usual", "tight"], "description": "How tight the usual gates' outlines are, when steps is left out; usual when this is left out too." },
                        "cell_line_column": text("The plate-map column that says which cells a well holds, for the Live gate and the Single Cells gate of samples with few events. Left out, FlowGo takes the one named Cell line or the like. Empty: one line for all samples."),
                        "like": id("The sample whose parameter positions the steps use. Only with steps."),
                        "steps": {
                            "type": "array",
                            "description": "The gates, outermost first; leave out for the usual ones.",
                            "items": object(json!({
                                "kind": { "type": "string", "enum": ["cells", "single_cells", "live"] },
                                "name": text("The population's name."),
                                "x": id("The x parameter's position in sample like."),
                                "y": id("The y parameter's position in sample like."),
                                "tightness": { "type": "string", "enum": ["loose", "usual", "tight"], "description": "How tight the outline of cells or single_cells is; usual when left out. loose keeps more of the sparse events around the cluster, tight only its dense middle. Use one setting for all the samples that are compared. Not for live." }
                            }), &["kind", "x", "y"])
                        }
                    }),
                    "The samples to gate.",
                ),
                &[],
            ),
        },
        Tool {
            name: "gate_positive",
            command: "gates.auto.positive",
            description: "Percent positive against a control, for a whole plate in one step of undo. Each sample gets a gate on each stain that begins at the 99th percentile of its control's cells, so its percent of parent is the percent positive. Cells off the instrument's scale do not decide where it begins and count as positive. A sample's control is the wells with the control's value and otherwise the same in the plate map, pooled. Needs a plate map and gates such as Live. notes says which controls are doubtful and which samples got no gate. Calling it again moves the gates it placed. Then call results_table, which shows the percentage beside the median.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                picking(
                    json!({
                        "control_column": text("The plate-map column that tells a control from the rest, such as Stain."),
                        "control": text("The value in control_column that marks the control, such as an isotype or secondary only. Ask the person; do not guess it."),
                        "controls": { "type": "object", "description": "Values with another control than the one above, {value: control}, or null for none." },
                        "within": { "type": "array", "items": { "type": "string" }, "description": "The plate-map columns a control must have in common with its samples; all the others when left out." },
                        "population": text("The population's path the positive cells are counted in, such as Cells/Single Cells/Live; the innermost one when left out."),
                        "stains": { "type": "array", "items": { "type": "string" }, "description": "The stains, by name or label; all but the viability dye when left out." },
                        "percentile": { "type": "number", "description": "The percentile of the control where the gates begin, 50 to below 100; 99 when left out. Change it only when the person asks." },
                        "leave_out_tail": { "type": "boolean", "description": "True begins the gates at the percentile of the control's main group when a bright tail of the control would decide it (notes says so). The tail then counts as positive in the control too. Another definition of positive, so ask the person first." }
                    }),
                    "The samples to gate, with their controls.",
                ),
                &["control_column", "control"],
            ),
        },
        Tool {
            name: "apply_compensation",
            command: "comp.apply",
            description: "Builds the matrix from the same controls as preview_compensation, stores it and gives it to the picked samples, as one undo step. Send the same controls, method, autofluorescence and name as in the preview. Pick who gets the matrix with samples, plate, group or name_contains; with none of them it is only stored. A sample without the matrix's detectors is left out and listed. It is held back when gates of those samples are on parameters the new matrix does not give: tell the person which gates before asking.",
            edits: true,
            confirm: Confirm::IfGatesLost,
            schema: object(
                picking(
                    building(json!({ "confirmed": confirmed() })),
                    "The samples that get the matrix.",
                ),
                &["controls"],
            ),
        },
        Tool {
            name: "propose_controls",
            command: "comp.propose",
            description: "Which of the picked samples (one plate) FlowGo would take as controls, and why: from a control map by well when map is given, else from the plate map when it has a column for the stain (see apply_plate_map; wells of other plates count too), else from what the samples' names say. Texts of the plate map that FlowGo cannot read come back in ask: ask the person, and call again with their answers in stains. When none of these helps, look_at_cells finds samples whose cells share a color that others lack, and those without one. It takes some seconds. What it finds is a guess for the person to confirm: read the notes to them, above all those that say FlowGo is unsure. Stores nothing. The reply also lists the control maps that are kept. Show the proposal to the person before unmix_plate.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                picking(
                    json!({
                        "map": text("The name of a control map to go by."),
                        "stains": plate_map_stains(),
                        "from_names": flag("Go by the samples' names although there is a plate map."),
                        "look_at_cells": flag("Look for the controls in the cells instead of the names."),
                        "look_everywhere": flag("With look_at_cells: look among all samples of the workspace, for a plate whose controls are on another plate."),
                    }),
                    "The samples of the plate.",
                ),
                &[],
            ),
        },
        Tool {
            name: "unmix_plate",
            command: "comp.unmix",
            description: "Unmixes (or compensates) a plate in one undo step: takes the controls, builds the matrix, stores it with its quality figures and gives it to the picked samples. The controls are those in controls, plus the wells of the control map in map, or those of the plate map with from_plate_map; with none of these, FlowGo's own proposal (see propose_controls). Controls may be on another plate. save_map keeps the controls that are wells of the picked samples as a control map for the next plate. The reply grades every stain (good, weak, poor) with the reasons: tell the person plainly when a control is weak or poor. refused_for_wrong_color lists stains that got no result because their controls are brightest where that dye does not shine: say so first, name the brighter samples it gives, and use them as controls only when the person confirms that they carry that stain alone. It also says when many samples carry light that no row of the matrix explains (unexplained_light), such as a dye without a control: tell the person first, because every stain's results are off in those samples. detectors_below_zero lists samples in which part of the cells read below zero in the files themselves: name the samples and the stains that come out too low there. Nothing is stored when no matrix can be built. It is held back when gates of those samples are on parameters the new matrix does not give: tell the person which gates before asking.",
            edits: true,
            confirm: Confirm::IfGatesLost,
            schema: object(
                picking(
                    building(json!({
                        "map": text("The name of a control map whose wells are looked up among the picked samples."),
                        "from_plate_map": flag("Take the controls propose_controls gave from the plate map, once the person has confirmed them."),
                        "stains": plate_map_stains(),
                        "leave_out": { "type": "array", "items": { "type": "integer" }, "description": "Ids of samples not to take as controls although the map names them." },
                        "save_map": text("Keep the controls as a control map of this name."),
                        "confirmed": confirmed(),
                    })),
                    "The samples to unmix: the plate. At least one of samples, plate, group or name_contains is needed.",
                ),
                &[],
            ),
        },
        Tool {
            name: "assign_compensation",
            command: "comp.assign",
            description: "Gives a stored matrix to the picked samples, or takes their matrix away when matrix is left out. It is held back when gates of those samples are on parameters the new matrix does not give: tell the person which gates before asking.",
            edits: true,
            confirm: Confirm::IfGatesLost,
            schema: object(
                picking(
                    json!({
                        "matrix": id("The matrix's id from list_compensation; leave out to take the samples' matrix away."),
                        "confirmed": confirmed(),
                    }),
                    "The samples.",
                ),
                &[],
            ),
        },
        Tool {
            name: "begin_job",
            command: "history.job",
            description: "Starts a job: every edit your tools make from now until end_job is one step of FlowGo's undo history, named by label, so the person can take the whole job back at once. Use it around any job of several edits.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({ "label": text("The job's name in the undo history, such as Unmix and gate plate 1.") }),
                &["label"],
            ),
        },
        Tool {
            name: "end_job",
            command: "history.job",
            description: "Ends the job begin_job started. Later edits are undo steps of their own again.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "set_axis_scale",
            command: "scales.set",
            description: "Sets a parameter's axis scale. scale is tagged by type: {\"type\":\"linear\",\"min\":..,\"max\":..}, {\"type\":\"log\",\"offset\":..,\"decades\":..}, {\"type\":\"biex\",\"pos\":..,\"neg\":..,\"width_basis\":..,\"max_range\":..}; leave it out for FlowGo's default.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": sample(),
                    "parameter": id("The parameter's position."),
                    "scale": { "type": "object" },
                    "all": { "type": "boolean", "description": "True for every sample with a parameter of this name." }
                }),
                &["sample", "parameter"],
            ),
        },
        Tool {
            name: "create_group",
            command: "groups.create",
            description: "Makes a group from samples or from keyword rules.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "name": text("The group's name."),
                    "samples": ids("Samples to put in by hand."),
                    "criteria": {
                        "type": "array",
                        "items": object(json!({
                            "keyword": text("Such as $FIL, or NAME for the file name."),
                            "test": { "type": "string", "enum": ["contains", "does_not_contain", "equals", "does_not_equal", "starts_with", "ends_with"] },
                            "value": text("The text to compare with."),
                            "connector": { "type": "string", "enum": ["and", "or"] }
                        }), &["keyword", "value"])
                    }
                }),
                &["name"],
            ),
        },
        Tool {
            name: "add_to_group",
            command: "groups.add_samples",
            description: "Puts samples into a group.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({ "group": id("The group."), "samples": ids("The samples.") }),
                &["group", "samples"],
            ),
        },
        Tool {
            name: "group_by_keyword",
            command: "groups.by_keyword",
            description: "Makes one group for each value of a keyword.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(json!({ "keyword": text("The keyword.") }), &["keyword"]),
        },
        Tool {
            name: "apply_group_gates",
            command: "groups.apply",
            description: "Gives every member of a group the gates of one sample, replacing theirs. Needs the person's OK.",
            edits: true,
            confirm: Confirm::Always,
            schema: object(
                json!({ "group": id("The group."), "from": id("The sample whose gates become the group's."), "confirmed": confirmed() }),
                &["group"],
            ),
        },
        Tool {
            name: "set_keyword",
            command: "keywords.set",
            description: "Sets a keyword's value on samples.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({ "samples": ids("The samples."), "name": text("The keyword."), "value": text("Its value.") }),
                &["samples", "name", "value"],
            ),
        },
        Tool {
            name: "read_plate_map",
            command: "platemap.read",
            description: "Reads a plate map, which says what each well holds (cell line, stain, dose), and compares it with the samples: its columns, what each sample would get, problems and notes. Changes nothing. Call it before apply_plate_map. The map is a table with a Well column, or a File name column, and one column per thing, or plate layouts with 1, 2, 3 along the top and A, B, C down the side. A Plate column tells plates apart.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                paging(
                    picking(plate_map(), "The samples the map is for; all when left out."),
                    100,
                ),
                &[],
            ),
        },
        Tool {
            name: "apply_plate_map",
            command: "platemap.apply",
            description: "Sets what a plate map says as keywords on the samples, one keyword per column, in one step of undo. It changes nothing when read_plate_map names a problem. A well that the map lists with an empty cell loses an earlier value.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                picking(plate_map(), "The samples the map is for; all when left out."),
                &[],
            ),
        },
        Tool {
            name: "write_plate_list",
            command: "platemap.write",
            description: "Writes an .xlsx list of the samples (file name, plate, well) with columns for the person to fill in: what the samples hold now, or empty Cell line, Stain and Dose. apply_plate_map reads it back.",
            edits: true,
            confirm: Confirm::IfFileExists,
            schema: object(
                picking(
                    json!({ "path": text("The .xlsx file to write."), "confirmed": confirmed() }),
                    "The samples to list; all when left out.",
                ),
                &["path"],
            ),
        },
        Tool {
            name: "create_table",
            command: "tables.create",
            description: "Makes a table. Each column is {\"kind\":\"statistic\",\"path\":[population names from the top],\"stat\":stat,\"parameter\":short name} or {\"kind\":\"keyword\",\"name\":keyword}.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({ "name": text("The table's name."), "columns": { "type": "array", "items": { "type": "object" } } }),
                &[],
            ),
        },
        Tool {
            name: "results_table",
            command: "tables.create",
            description: "Makes the usual results table for gated samples in one call: what a plate map says each sample holds, the count and percent of parent of every population, and one statistic of every unmixed or compensated stain in the innermost populations. After gate_positive the percent positive stands beside each stain's statistic. With by, one row per condition of a plate map instead of per sample: mean, SD and n of its wells, and with a control each stain's mean against the control's. Pick the samples with samples, plate, group or name_contains. Use create_table only when the person wants other columns.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                picking(
                    json!({
                        "name": text("The table's name."),
                        "stat": { "type": "string", "enum": ["median", "geometric_mean", "mean"], "description": "The statistic of the stains; median when left out." },
                        "by": { "type": "array", "items": { "type": "string" }, "description": "Plate-map columns, such as [\"Cell line\", \"Stain\"]: one row for each combination of their values." },
                        "control_column": text("With by: the column that tells a control from the rest, such as Stain."),
                        "control": text("The value in control_column that marks the control, such as an isotype. Ask the person; do not guess it."),
                        "controls": { "type": "object", "description": "Values with another control than the one above, {value: control}, or null for none." },
                        "within": { "type": "array", "items": { "type": "string" }, "description": "The columns a control must have in common with its row; all the others of by when left out." },
                        "compare_as": { "type": "string", "enum": ["ratio", "difference"], "description": "Mean divided by the control's (the default), or less the control's." },
                        "compare_counts": { "type": "boolean", "description": "True compares counts and percentages with the control too. Only when the person asks for it." }
                    }),
                    "The samples the table is for.",
                ),
                &[],
            ),
        },
        Tool {
            name: "qfacs_blank_workbook",
            command: "qfacs.template",
            description: "Writes an empty qFACS setup workbook (.xlsx) for the person to fill in: experiment, bead lot, reagents, cell lines, plates and layout. Replacing a file that exists needs the person's OK.",
            edits: true,
            confirm: Confirm::IfFileExists,
            schema: object(
                json!({ "path": text("The .xlsx file to write."), "confirmed": confirmed() }),
                &["path"],
            ),
        },
        Tool {
            name: "import_qfacs_setup",
            command: "qfacs.import",
            description: "Reads a filled-in qFACS setup workbook into the open workspace, in place of the setup it has, and checks it as check_qfacs does. Undo takes it back.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(json!({ "path": text("The .xlsx setup workbook.") }), &["path"]),
        },
        Tool {
            name: "check_qfacs",
            command: "qfacs.get",
            description: "Whether the qFACS setup in the workspace can run: ready, what to fix first, what to know, the bead sample and gates it will use, and for each plate which wells have no sample, live gate or PE parameter. It calculates nothing.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "choose_qfacs_samples",
            command: "qfacs.set",
            description: "Says which samples, gates and PE parameter the qFACS setup measures, for what check_qfacs found missing or wrong. What you leave out stays as it is. It answers as check_qfacs does.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "pe_parameter": text("The PE parameter's short name, as sample_parameters shows it. The beads and the cells are measured on the same one."),
                    "live_gate": text("The live population of the cells: its name, or its path such as Cells/Single Cells/Live when several have that name."),
                    "plates": {
                        "type": "array",
                        "description": "The samples of plates of the setup.",
                        "items": object(picking(
                            json!({ "plate_id": text("The plate's ID in the setup; leave out when it has one plate.") }),
                            "The plate's samples.",
                        ), &[])
                    },
                    "beads": {
                        "type": "array",
                        "description": "The bead sample of bead runs of the setup.",
                        "items": object(json!({
                            "bead_run": text("The bead run's ID in the setup; leave out when it has one."),
                            "sample": id("The bead sample's id."),
                            "gates": { "type": "array", "items": { "type": "string" }, "minItems": 4, "maxItems": 4, "description": "The names or paths of its four bead gates, from Low to High, when they are not Low, Med Low, Med High and High." }
                        }), &[])
                    }
                }),
                &[],
            ),
        },
        Tool {
            name: "gate_bead_peaks",
            command: "gates.auto.beads",
            description: "Finds the four peaks of the Quantibrite PE bead sample and gates them as Low, Med Low, Med High and High inside a gate around the beads, and has the qFACS setup use them. One undo takes it back. When FlowGo is not sure of the four peaks it places nothing and says what it found. to_check says what is worth a look in the gates it did place.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "sample": id("The bead sample's id. Leave out for the setup's, or for the only sample that has bead in its name or no well."),
                    "bead_run": text("The bead run's ID in the setup; leave out when it has one."),
                    "parameter": text("The PE parameter's short name; leave out for the setup's."),
                    "inside": text("The population that holds the beads, by name or path. Leave out for the one named Beads, which is placed when there is none.")
                }),
                &[],
            ),
        },
        Tool {
            name: "run_qfacs",
            command: "qfacs.run",
            description: "Runs the qFACS analysis (antigens per cell from Quantibrite PE beads) on the workspace's gates: the bead curves, one fit per cell line, antibody and model with antigens per cell and Kd, and the flagged wells. Numbers are to four figures. It stores nothing in the workspace.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "qfacs_results",
            command: "qfacs.run",
            description: "Reads the last run_qfacs in pages: its fits, or its wells with events, gMFI, PE per cell and antibodies bound per cell (abc). It does not run again.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                paging(
                    json!({
                        "show": { "type": "string", "enum": ["fits", "wells"], "description": "fits when left out." },
                        "plate": text("Only this plate ID of the setup."),
                        "cell_line": text("Only this cell line."),
                        "reagent": text("Only this antibody or isotype."),
                        "flagged": { "type": "boolean", "description": "Only rows with a flag." }
                    }),
                    100,
                ),
                &[],
            ),
        },
        Tool {
            name: "show_qfacs_math",
            command: "math.qfacs",
            description: "The math behind one number of the last run_qfacs: formula, inputs and each step. Use it to explain a number; never work the steps out yourself.",
            edits: false,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "of": { "type": "string", "enum": ["fit", "well", "bead"], "description": "What the number belongs to." },
                    "number": { "type": "string", "enum": ["antigens", "bmax", "kd", "ns", "r2", "ns_vs_iso", "pe", "net_pe", "abc", "specific", "slope", "intercept"], "description": "Of a fit: antigens, bmax, kd, ns, r2 or ns_vs_iso. Of a well: pe, net_pe, abc or specific. Of a bead run: slope, intercept or r2." },
                    "cell_line": text("The fit's cell line."),
                    "reagent": text("The fit's antibody."),
                    "model": { "type": "string", "enum": ["Isotype", "NS"], "description": "The fit's model." },
                    "plate": text("The well's plate ID."),
                    "well": text("The well, such as A01."),
                    "bead_run": text("The bead run's ID.")
                }),
                &["of", "number"],
            ),
        },
        Tool {
            name: "export_qfacs",
            command: "qfacs.export",
            description: "Runs the qFACS analysis and writes the results workbook (.xlsx): summary, plots, method, fits, wells and beads, with live formulas. Replacing a file that exists needs the person's OK.",
            edits: true,
            confirm: Confirm::IfFileExists,
            schema: object(
                json!({ "path": text("The .xlsx file to write."), "confirmed": confirmed() }),
                &["path"],
            ),
        },
        Tool {
            name: "update_table",
            command: "tables.update",
            description: "Replaces a table with a changed copy: read it with list_tables, change it, send it whole.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({ "id": id("The table."), "table": { "type": "object", "description": "The whole table." }, "label": text("The step's name in the undo history.") }),
                &["id", "table"],
            ),
        },
        Tool {
            name: "undo",
            command: "history.undo",
            description: "Takes back the last step.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "redo",
            command: "history.redo",
            description: "Does again the step undo took back.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(json!({}), &[]),
        },
        Tool {
            name: "make_layout",
            command: "layouts.create",
            description: "Makes a layout page of plots of one population, as one step of undo: overlay (histograms of up to 12 samples in one plot), grid (one plot per sample, side by side) or plate (one plot per sample, each at the place of its well). FlowGo sets sizes and places. The gates drawn out of that population on the same parameters are shown with their percent of it, as gating_tree gives it. Look at it with show_layout and write it with export_layout.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                picking(
                    json!({
                        "name": text("The layout's name."),
                        "population": text("The population's path as plate_gates names it, such as Cells/Single Cells; leave out for all events."),
                        "x": text("The x parameter's name or label, from sample_parameters."),
                        "y": text("The y parameter's name or label; leave out for histograms."),
                        "arrange": { "type": "string", "enum": ["overlay", "grid", "plate"], "description": "Left out: overlay for histograms of up to 12 samples, otherwise grid." },
                        "columns": id("The plots in a row of a grid; FlowGo picks when left out."),
                        "count_axis": { "type": "string", "enum": ["percent_of_max", "count"], "description": "The y axis of histograms: percent_of_max (default) compares samples of different sizes." },
                        "gates": { "type": "boolean", "description": "Show the gates and their percentages. True when left out." }
                    }),
                    "The samples to draw.",
                ),
                &["x"],
            ),
        },
        Tool {
            name: "overlay_conditions",
            command: "layouts.overlays",
            description: "Makes a layout page of overlays by what the wells hold, for a whole plate in one step of undo: one overlay for each value of one plate-map column, and in it a curve for each value of another. Each value has the same color in every plot, with one key at the top. Every well keeps its own curve; wells that hold the same share a color. notes says what was left out. Needs a plate map. Look at it with show_layout.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                picking(
                    json!({
                        "x": text("The x parameter's name or label, from sample_parameters."),
                        "population": text("The population's path as plate_gates names it, such as Cells/Single Cells; leave out for all events."),
                        "curves_by": text("The plate-map column whose values are the curves, such as Stain. At most 12 values."),
                        "plots_by": { "type": "array", "items": { "type": "string" }, "description": "The plate-map column whose values are the plots, such as [\"Cell line\"]. Two columns make a table of plots: a row for each value of the first, a column for each of the second. Left out: one plot." },
                        "control": text("The value of curves_by drawn in grey behind the others, such as an isotype. Ask the person; do not guess it."),
                        "count_axis": { "type": "string", "enum": ["percent_of_max", "count"], "description": "percent_of_max (default) compares samples of different sizes." },
                        "gates": { "type": "boolean", "description": "Show the gates and their percentages. True when left out." },
                        "name": text("The layout's name.")
                    }),
                    "The samples to draw.",
                ),
                &["x", "curves_by"],
            ),
        },
        Tool {
            name: "change_layout",
            command: "layouts.update",
            description: "Changes a layout, made by you or by the person, as one step of undo: what its plots show, which samples are on it, its name, or how the plots stand. Give only what should change. It holds for every plot unless plots names some. FlowGo sets the places. A page the person arranged keeps its places unless arrange or columns is given.",
            edits: true,
            confirm: Confirm::Never,
            schema: object(
                json!({
                    "id": id("The layout's id, from make_layout or list_layouts."),
                    "plots": ids("Change only these plots, by their numbers from show_layout."),
                    "name": text("A new name."),
                    "x": text("The x parameter's name or label."),
                    "y": text("The y parameter's name or label; none turns dot plots into histograms."),
                    "population": text("The population to show, as a whole path such as Cells/Single Cells, or: all events. Samples without it leave the page."),
                    "count_axis": { "type": "string", "enum": ["percent_of_max", "count"], "description": "The y axis of histograms." },
                    "gates": flag("Show the gates and their percentages, or not."),
                    "add_samples": ids("Samples to add: over the others in an overlay or in the plots named, else as plots of their own like those on the page."),
                    "remove_samples": ids("Samples to take off."),
                    "remove_plots": ids("Plots to take off, by their numbers from show_layout."),
                    "controls": ids("The samples that stay on every page when the layout is repeated, such as an unstained one. The whole list; an empty one clears it."),
                    "arrange": { "type": "string", "enum": ["grid", "plate"], "description": "Sets the whole page out again, one plot per sample." },
                    "columns": id("The plots in a row of a grid.")
                }),
                &["id"],
            ),
        },
        Tool {
            name: "export_table",
            command: "tables.export",
            description: "Writes a table to a .xlsx or .csv file, as FlowJo exports it or long for Tableau, and with the math of its numbers on a second sheet if asked. Replacing a file that exists needs the person's OK.",
            edits: true,
            confirm: Confirm::IfFileExists,
            schema: object(
                picking(
                    json!({ "id": id("The table."), "path": text("The file to write."), "layout": { "type": "string", "enum": ["flowjo", "tableau"], "description": "flowjo (default) or tableau: a long table, one row per sample and statistic, for a Tableau data connection." }, "math": { "type": "boolean", "description": "Adds a sheet with the formula, inputs and steps of every number. Only for .xlsx in the flowjo layout." }, "confirmed": confirmed() }),
                    "The samples that are the rows; with none picked, every sample of the workspace.",
                ),
                &["id", "path"],
            ),
        },
        Tool {
            name: "export_layout",
            command: "layouts.export",
            description: "Writes a layout to .png, .jpg, .svg, .pdf or .pptx. Replacing a file that exists needs the person's OK.",
            edits: true,
            confirm: Confirm::IfFileExists,
            schema: object(
                json!({ "id": id("The layout."), "path": text("The file to write."), "dpi": { "type": "number" }, "confirmed": confirmed() }),
                &["id", "path"],
            ),
        },
        Tool {
            name: "repeat_layout",
            command: "layouts.batch",
            description: "Repeats a layout over many samples and writes the result to files, FlowJo's batch: on each sample's page every plot shows that sample, in the population of the same path. Samples named as controls with change_layout stay on every page. Start from a layout of one sample. .pdf and .pptx hold all pages in one file; .png, .jpg and .svg become one file per page, numbered. The layout itself is not changed. Replacing files that exist needs the person's OK.",
            edits: true,
            confirm: Confirm::IfPagesExist,
            schema: object(
                picking(
                    json!({
                        "id": id("The layout."),
                        "path": text("The file to write."),
                        "arrange": { "type": "string", "enum": ["pages", "grid"], "description": "pages (default): a page per sample. grid: the samples as tiles side by side on as few sheets as they fit." },
                        "columns": id("The tiles in a row of a grid; FlowGo picks when left out."),
                        "dpi": { "type": "number", "description": "Dots per inch of .png, .jpg and .pptx; 300 when left out." },
                        "confirmed": confirmed()
                    }),
                    "The samples to repeat it over.",
                ),
                &["id", "path"],
            ),
        },
        Tool {
            name: "export_heat_map",
            command: "plate.export",
            description: "Writes a plate's heat map, the one heat_map gives as numbers, to .png, .jpg, .svg, .pdf or .pptx: the wells in color with their numbers, and the color scale. The reply's warnings say which samples are not shown. Replacing a file that exists needs the person's OK.",
            edits: true,
            confirm: Confirm::IfFileExists,
            schema: object(
                picking(
                    json!({
                        "path": text("The file to write."),
                        "population": text("The population's path as plate_gates names it, such as Cells/Single Cells; leave out for all events."),
                        "stat": { "type": "string", "enum": layouts::HEAT_STATS, "description": "The statistic." },
                        "parameter": text("The parameter's name or label from sample_parameters, for a statistic of a parameter."),
                        "percentile": { "type": "number", "description": "0 to 100, for percentile." },
                        "title": text("The line above the plate; the plate's name when left out."),
                        "colors": { "type": "string", "enum": SCHEME_KEYS, "description": "teal (default) and the other single colors, heat (yellow to red), viridis, magma, or blue-red (two colors around a neutral middle)." },
                        "reversed": { "type": "boolean", "description": "Swaps the colors of the smallest and largest values." },
                        "dpi": { "type": "number", "description": "Dots per inch of .png, .jpg and .pptx; 300 when left out." },
                        "confirmed": confirmed()
                    }),
                    "The samples of one plate.",
                ),
                &["stat", "path"],
            ),
        },
        Tool {
            name: "save_flowjo_workspace",
            command: "flowjo.save",
            description: "Saves the workspace as a FlowJo .wsp file. Replacing a file that exists needs the person's OK.",
            edits: true,
            confirm: Confirm::IfFileExists,
            schema: object(
                json!({ "path": text("The .wsp file to write."), "confirmed": confirmed() }),
                &["path"],
            ),
        },
    ]
}

/// What a tool call gave back, as text for the model.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// The reply, or why the tool did not run.
    pub text: String,
    /// Whether it failed or was held back.
    pub error: bool,
    /// Whether it was held back for the person's OK.
    pub held: bool,
    /// A picture that goes with the reply, as a PNG file.
    pub image: Option<Vec<u8>>,
}

impl Outcome {
    fn failed(text: impl Into<String>) -> Outcome {
        Outcome {
            text: text.into(),
            error: true,
            held: false,
            image: None,
        }
    }
}

/// Runs a tool by name.
pub fn call(session: &Session, name: &str, arguments: Value) -> Outcome {
    let Some(tool) = tools().into_iter().find(|tool| tool.name == name) else {
        return Outcome::failed(format!("FlowGo has no tool named {name}."));
    };
    let mut arguments = match arguments {
        Value::Object(map) => map,
        Value::Null => Map::new(),
        _ => return Outcome::failed("The arguments must be a JSON object."),
    };
    // Ids an agent holds mean other samples once the person has opened
    // another workspace, so its next step stops here, once.
    let looks = matches!(
        tool.name,
        "read_skill"
            | "workspace_state"
            | "list_workspaces"
            | "open_workspace"
            | "create_workspace"
            | "list_samples"
    );
    let moved = session.assistant.moved_to(session.opening());
    if moved {
        session.assistant.end_job();
        if !looks {
            return Outcome::failed(
                "Another workspace was opened, or this one was closed, since your last step, so this was not done. Sample, table and matrix ids start again in every workspace. Call workspace_state, tell the person which workspace is open, and ask before you go on there.",
            );
        }
    }
    let yes = arguments
        .remove("confirmed")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    // A yes to closing one workspace is no yes to closing the next.
    let yes = yes && !(moved && tool.confirm == Confirm::IfWorkspaceOpen);
    if !yes && let Some(why) = needs_ok(session, &tool, &arguments) {
        return held_back(tool.name, &why);
    }
    // While the assistant has a job open, the edits of this call are part
    // of it. The job itself is opened and closed outside one.
    let job = match tool.name {
        // Another workspace has its own undo history.
        "begin_job" | "end_job" | "open_workspace" | "create_workspace" => None,
        _ => session.assistant.job(),
    };
    let mut image = None;
    // The tools of `plates` call the session directly, so a fault in one is
    // caught here as `dispatch` catches it for the others.
    let work = AssertUnwindSafe(|| match tool.name {
        "list_workspaces" => Ok(workspaces::list(session)),
        "open_workspace" => workspaces::open(session, &arguments),
        "create_workspace" => workspaces::create(session, &arguments),
        "list_samples" => plates::list_samples(session, arguments),
        "plate_gates" => plates::plate_gates(session, arguments),
        "list_compensation" => plates::list_compensation(session),
        "compensation_channels" => plates::channels(session, arguments),
        "preview_compensation" => plates::preview(session, arguments),
        "apply_compensation" => plates::apply(session, arguments, yes),
        "propose_controls" => plates::propose(session, arguments),
        "unmix_plate" => plates::unmix(session, arguments, yes),
        "assign_compensation" => plates::assign(session, arguments, yes),
        "show_plot" => plates::show_plot(session, arguments).map(|(header, png)| {
            image = Some(png);
            header
        }),
        "list_layouts" => layouts::list(session),
        "change_layout" => change_layout::change(session, &arguments),
        "repeat_layout" => change_layout::repeat(session, arguments, yes),
        "make_layout" => layouts::make(session, arguments),
        "overlay_conditions" => layouts::overlay(session, arguments),
        "show_layout" => layouts::show(session, &arguments).map(|(header, png)| {
            image = Some(png);
            header
        }),
        "heat_map" => layouts::heat_map(session, arguments),
        "export_heat_map" => layouts::export_heat_map(session, arguments),
        "auto_gate_samples" => steps::auto_gate(session, arguments),
        "gate_positive" => positive::gate(session, arguments),
        "results_table" => steps::results_table(session, arguments),
        "check_plate" => steps::check_plate(session, arguments),
        "qfacs_blank_workbook" => qfacs::blank(session, &arguments),
        "import_qfacs_setup" => qfacs::import(session, &arguments),
        "choose_qfacs_samples" => qfacs::choose(session, &arguments),
        "check_qfacs" => qfacs::check(session),
        "gate_bead_peaks" => qfacs::gate_beads(session, arguments),
        "run_qfacs" => qfacs::run(session),
        "qfacs_results" => qfacs::results(session, &arguments),
        "show_qfacs_math" => qfacs::math(session, arguments),
        "export_qfacs" => qfacs::export(session, &arguments),
        "read_plate_map" => platemap::read(session, arguments),
        "apply_plate_map" => platemap::apply(session, arguments),
        "write_plate_list" => platemap::write(session, arguments),
        "read_skill" => skills::read(plates::text_of(&arguments, "name").unwrap_or_default()),
        "preview_table" | "export_table" => {
            // The rows may be picked like the samples of any other step.
            if ["samples", "plate", "name_contains"]
                .iter()
                .any(|key| arguments.get(*key).is_some_and(|v| !v.is_null()))
            {
                let rows: Vec<u64> = plates::pick(session, &mut arguments)?
                    .iter()
                    .map(|row| row.id)
                    .collect();
                if rows.is_empty() {
                    return Err(AppError::invalid(
                        "No sample matches, so the table would have no rows.",
                    ));
                }
                arguments.insert("samples".into(), json!(rows));
            }
            if tool.name == "export_table" {
                run(session, tool.command, arguments)
            } else {
                let table = serde_json::from_value(Value::Object(arguments.clone()))?;
                Ok(steps::table_page(session.preview_table(&table)?, &arguments))
            }
        }
        "create_group" => plates::create_group(session, arguments),
        "begin_job" => {
            let label = session
                .assistant
                .begin_job(&plates::label_of(&arguments).unwrap_or_default());
            Ok(json!({ "job": label, "note": "Every edit until end_job is one undo step with this name." }))
        }
        "end_job" => Ok(match session.assistant.end_job() {
            Some(label) => json!({ "ended": label, "note": "One undo takes the job back." }),
            None => json!({ "ended": null, "note": "No job was open." }),
        }),
        "compute_stats" => {
            arguments.insert("off_scale".into(), json!(true));
            run(session, tool.command, arguments)
        }
        "sample_parameters" => parameters(session, &arguments),
        "sample_keywords" => {
            let filter = arguments
                .remove("filter")
                .and_then(|v| v.as_str().map(str::to_lowercase));
            run(session, tool.command, arguments).map(|value| match filter {
                Some(filter) => keep_matching(value, &filter),
                None => value,
            })
        }
        "history" => {
            arguments.entry("limit").or_insert(json!(20));
            run(session, tool.command, arguments)
        }
        _ => run(session, tool.command, arguments),
    });
    let result = crate::session::in_workspace(session.opening(), || {
        crate::session::in_job(job, || catch_unwind(work))
    });
    session.assistant.moved_to(session.opening());
    let result = result.unwrap_or_else(|_| {
        Err(AppError::internal(format!(
            "FlowGo hit a fault while running {}. The workspace is safe: every finished step is on disk.",
            tool.name
        )))
    });
    match result {
        Ok(value) => Outcome {
            text: shorten(value.to_string()),
            error: false,
            held: false,
            image,
        },
        Err(error) if error.code == HELD => held_back(tool.name, &error.message),
        Err(error) => Outcome::failed(error.message),
    }
}

/// The answer to a step that waits for the person's yes.
fn held_back(tool: &str, why: &str) -> Outcome {
    Outcome {
        text: format!(
            "Held back: {why} Ask the person first, and call {tool} again with confirmed: true only if they say yes."
        ),
        error: true,
        held: true,
        image: None,
    }
}

fn needs_ok(session: &Session, tool: &Tool, arguments: &Map<String, Value>) -> Option<String> {
    match tool.confirm {
        Confirm::Never | Confirm::IfGatesLost | Confirm::IfPagesExist => None,
        Confirm::Always => Some(format!("{} removes or replaces work.", tool.name)),
        Confirm::UnlessKeep => (!arguments.get("keep").and_then(Value::as_bool).unwrap_or(false))
            .then(|| "copied gates replace the gates the samples have now.".to_string()),
        Confirm::IfWorkspaceOpen => workspaces::closes(session, tool.name, arguments),
        Confirm::IfFileExists => {
            let path = arguments.get("path").and_then(Value::as_str)?;
            let mut path = std::path::PathBuf::from(path);
            // The extension the command itself adds to a bare name.
            let usual = match tool.name {
                "save_flowjo_workspace" => Some("wsp"),
                "export_layout" | "export_heat_map" => Some("png"),
                "qfacs_blank_workbook" | "export_qfacs" | "write_plate_list" => Some("xlsx"),
                _ => None,
            };
            if let Some(usual) = usual.filter(|_| path.extension().is_none()) {
                path.set_extension(usual);
            }
            path.exists()
                .then(|| format!("{} exists and would be replaced.", path.display()))
        }
    }
}

fn run(session: &Session, command: &str, arguments: Map<String, Value>) -> Result<Value, AppError> {
    match dispatch(session, command, Value::Object(arguments))? {
        Reply::Json(value) => Ok(value),
        Reply::Frame(_) => Err(AppError::invalid(
            "That command answers with image data, which tools do not hand out.",
        )),
    }
}

/// A sample's parameters, numbered.
fn parameters(session: &Session, arguments: &Map<String, Value>) -> Result<Value, AppError> {
    let sample = arguments
        .get("sample")
        .and_then(Value::as_u64)
        .ok_or_else(|| AppError::invalid("sample must be a sample id from list_samples."))?;
    Ok(json!({ "sample": sample, "parameters": session.parameter_rows(sample)? }))
}

/// Keeps, in each list of the reply, the entries that hold `filter`.
fn keep_matching(value: Value, filter: &str) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| match value {
                    Value::Array(items) => (
                        key,
                        Value::Array(
                            items
                                .into_iter()
                                .filter(|item| item.to_string().to_lowercase().contains(filter))
                                .collect(),
                        ),
                    ),
                    other => (key, other),
                })
                .collect(),
        ),
        other => other,
    }
}

fn shorten(mut text: String) -> String {
    if text.len() > MAX_REPLY {
        let mut end = MAX_REPLY;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(" … (cut short; ask for less, such as one sample or a filter)");
    }
    text
}

/// The tools in MCP's `tools/list` form.
pub fn mcp_list() -> Value {
    Value::Array(
        tools()
            .into_iter()
            .map(|tool| {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "inputSchema": tool.schema,
                    "annotations": { "readOnlyHint": !tool.edits, "destructiveHint": tool.confirm != Confirm::Never }
                })
            })
            .collect(),
    )
}

/// The tools in the OpenAI chat-completions `tools` form.
pub fn openai_list() -> Value {
    Value::Array(
        tools()
            .into_iter()
            .map(|tool| {
                json!({
                    "type": "function",
                    "function": { "name": tool.name, "description": tool.description, "parameters": tool.schema }
                })
            })
            .collect(),
    )
}
