//! The one door between the interface and the engine.
//!
//! The interface sends a command name and JSON arguments and gets JSON or a
//! [`Frame`] back. The Tauri shell and the test host both call
//! [`dispatch`], so a command added here is reachable from the app and from
//! the browser tests without any other change.
//!
//! | Command | Arguments | Reply |
//! |---|---|---|
//! | `app.info` | | [`AppInfo`](crate::AppInfo) |
//! | `memory.stats` | | [`MemoryReport`](crate::MemoryReport) |
//! | `workspace.state` | | [`WorkspaceState`](crate::WorkspaceState) |
//! | `workspace.create` | `path` | `WorkspaceState` |
//! | `workspace.open` | `path` | `WorkspaceState` |
//! | `workspace.close` | | `WorkspaceState` |
//! | `workspace.copy` | `path` | [`CopySaved`](crate::versions::CopySaved) |
//! | `versions.list` | | list of [`VersionRow`](crate::versions::VersionRow), newest first |
//! | `versions.save` | `name` | list of `VersionRow` |
//! | `versions.restore` | `id` | [`WentBackReport`](crate::versions::WentBackReport) |
//! | `versions.remove` | `id` | list of `VersionRow` |
//! | `templates.save` | [`SaveTemplate`](crate::templates::SaveTemplate) | [`TemplateSaved`](crate::templates::TemplateSaved) |
//! | `templates.create` | [`CreateFromTemplate`](crate::templates::CreateFromTemplate) | [`TemplateApplied`](crate::templates::TemplateApplied) |
//! | `recent.forget` | `path` | list of [`Recent`](crate::Recent) |
//! | `samples.list` | | list of [`SampleRow`](crate::SampleRow) |
//! | `samples.add` | `paths` | [`AddReport`](crate::AddReport) |
//! | `samples.remove` | `ids` | [`StepReport`](crate::StepReport) |
//! | `panel.get` | `id` | [`PanelRecord`](crate::PanelRecord) |
//! | `history.undo` | | `StepReport` |
//! | `history.redo` | | `StepReport` |
//! | `history.list` | `limit` (optional) | list of [`HistoryRow`](crate::HistoryRow) |
//! | `gates.tree` | `sample` | [`TreeReply`](crate::TreeReply) |
//! | `gates.add` | [`AddGate`](crate::analysis::AddGate) | [`GateReport`](crate::GateReport) |
//! | `gates.edit` | [`EditGates`](crate::analysis::EditGates) | `GateReport` |
//! | `gates.rename` | [`RenameGate`](crate::analysis::RenameGate) | `GateReport` |
//! | `gates.remove` | [`RemoveGates`](crate::analysis::RemoveGates) | `GateReport` |
//! | `gates.copy` | [`CopyGates`](crate::analysis::CopyGates) | `GateReport` |
//! | `gates.auto.preview` | [`AutoPreviewArgs`](crate::auto::AutoPreviewArgs) | [`AutoPreview`](crate::auto::AutoPreview) |
//! | `gates.auto.beads` | [`AutoBeadsArgs`](crate::auto_beads::AutoBeadsArgs) | [`AutoBeadsReport`](crate::auto_beads::AutoBeadsReport) |
//! | `gates.auto.plate` | [`AutoPlateArgs`](crate::auto::AutoPlateArgs) | [`AutoPlateReport`](crate::auto::AutoPlateReport) |
//! | `gates.auto.lines` | `samples` | [`LineColumns`](crate::live_lines::LineColumns): the plate-map columns that can tell cell lines apart for the live gate |
//! | `gates.auto.positive` | [`PositiveArgs`](crate::positive::PositiveArgs) | [`PositiveReport`](crate::positive::PositiveReport): the share of positive cells against a control |
//! | `gates.live.notes` | [`LiveNotesArgs`](crate::auto_record::LiveNotesArgs) | list of [`LiveNote`](crate::auto_record::LiveNote): what holds for the live gates of whole cell lines |
//! | `gates.doubtful` | [`DoubtfulArgs`](crate::doubtful::DoubtfulArgs) | list of [`DoubtfulGate`](crate::doubtful::DoubtfulGate): the automatic gates worth a look, with `effects` those that change the results most first |
//! | `groups.list` | | list of [`GroupRow`](crate::groups::GroupRow) |
//! | `keywords.list` | `sample` | [`SampleKeywords`](crate::keywords::SampleKeywords) |
//! | `keywords.set` | `samples`, `name`, `value` | [`StepReport`](crate::StepReport) |
//! | `keywords.revert` | `samples`, `name` | `StepReport` |
//! | `platemap.read` | [`PlateMapArgs`](crate::platemap::PlateMapArgs) | [`PlateMapPreview`](crate::platemap::PlateMapPreview) |
//! | `platemap.apply` | `PlateMapArgs` | [`PlateMapReport`](crate::platemap::PlateMapReport) |
//! | `platemap.write` | [`WriteList`](crate::platemap::WriteList) | [`ListWritten`](crate::platemap::ListWritten) |
//! | `groups.keywords` | | list of [`KeywordRow`](crate::groups::KeywordRow) |
//! | `groups.create` | [`CreateGroup`](crate::groups::CreateGroup) | [`GroupReport`](crate::groups::GroupReport) |
//! | `groups.update` | [`UpdateGroup`](crate::groups::UpdateGroup) | `GroupReport` |
//! | `groups.remove` | `group` | `GroupReport` |
//! | `groups.add_samples` | [`GroupSamples`](crate::groups::GroupSamples) | `GroupReport` |
//! | `groups.remove_samples` | `GroupSamples` | `GroupReport` |
//! | `groups.by_keyword` | `keyword` | `GroupReport` |
//! | `groups.apply` | [`ApplyGroup`](crate::groups::ApplyGroup) | `GateReport` |
//! | `tables.list` | | list of [`TableRow`](crate::tables::TableRow) |
//! | `tables.create` | [`CreateTable`](crate::tables::CreateTable) | [`TableReport`](crate::tables::TableReport) |
//! | `tables.update` | [`UpdateTable`](crate::tables::UpdateTable) | `TableReport` |
//! | `tables.remove` | `id` | `TableReport` |
//! | `tables.preview` | [`RunTable`](crate::tables::RunTable) | [`TablePreview`](crate::tables::TablePreview) |
//! | `tables.export` | `RunTable` with `path`, `layout` `flowjo` or `tableau` | [`TableExported`](crate::tables::TableExported) |
//! | `layouts.list` | | list of [`LayoutRow`](crate::layout::LayoutRow) |
//! | `layouts.create` | [`CreateLayout`](crate::layout::CreateLayout) | [`LayoutReport`](crate::layout::LayoutReport) |
//! | `layouts.overlays` | [`OverlayArgs`](crate::overlays::OverlayArgs) | [`OverlayReport`](crate::overlays::OverlayReport) |
//! | `layouts.update` | [`UpdateLayout`](crate::layout::UpdateLayout) | `LayoutReport` |
//! | `layouts.remove` | `id` | `LayoutReport` |
//! | `layouts.render` | [`RenderArgs`](crate::layout::RenderArgs) | [`Frame`] holding a PNG |
//! | `layouts.export` | [`ExportArgs`](crate::layout::ExportArgs) | [`ExportReport`](crate::layout::ExportReport) |
//! | `layouts.batch` | [`BatchArgs`](crate::layout::BatchArgs) | [`BatchReport`](crate::layout::BatchReport) |
//! | `scales.list` | `sample` | list of [`ScaleRow`](crate::ScaleRow) |
//! | `scales.set` | [`SetAxisScale`](crate::analysis::SetAxisScale) | `GateReport` |
//! | `scales.fit` | [`FitArgs`](crate::fit::FitArgs) | [`ScaleSpec`](crate::ScaleSpec) |
//! | `plot.frame` | [`PlotArgs`](crate::analysis::PlotArgs) | [`Frame`] |
//! | `plot.picture` | [`PictureArgs`](crate::picture::PictureArgs) | [`Frame`] holding a PNG |
//! | `stats.compute` | [`StatArgs`](crate::analysis::StatArgs) | [`StatReply`](crate::analysis::StatReply) |
//! | `math.stat` | [`StatMathArgs`](crate::math::StatMathArgs) | [`Math`](crate::math::Math): the math behind one statistic |
//! | `math.heatmap` | [`HeatmapMathArgs`](crate::plate::HeatmapMathArgs) | [`Math`](crate::math::Math): the math behind one sample's number in a `plate.heatmap` reply |
//! | `math.table` | [`TableMathArgs`](crate::math::TableMathArgs) | [`Math`](crate::math::Math): the math behind one cell of a table |
//! | `math.condition` | [`ConditionMathArgs`](crate::conditions::ConditionMathArgs) | `Math`: the math behind one number of a table by condition |
//! | `math.event` | [`EventMathArgs`](crate::math::EventMathArgs) | [`Math`](crate::math::Math): the math behind one event's compensated, unmixed or derived value |
//! | `math.gate` | [`GateMathArgs`](crate::auto_record::GateMathArgs) | [`Math`](crate::math::Math): why an automatic or copied gate is where it is |
//! | `math.far` | [`FarMathArgs`](crate::plate_far::FarMathArgs) | [`Math`](crate::math::Math): why a sample is, or is not, marked as far from its plate |
//! | `math.qfacs` | [`QfacsMathArgs`](crate::math_qfacs::QfacsMathArgs) | [`Math`](crate::math::Math): the math behind one number of the last qFACS run |
//! | `math.cellcycle` | [`CellCycleMathArgs`](crate::math_cellcycle::CellCycleMathArgs) | [`Math`](crate::math::Math): the math behind one number of a cell cycle |
//! | `math.proliferation` | [`ProliferationMathArgs`](crate::math_proliferation::ProliferationMathArgs) | [`Math`](crate::math::Math): the math behind one number of a proliferation model |
//! | `math.kinetics` | [`KineticsMathArgs`](crate::math_kinetics::KineticsMathArgs) | [`Math`](crate::math::Math): the math behind one number of a kinetics curve |
//! | `math.legendplex` | [`LegendplexMathArgs`](crate::math_legendplex::LegendplexMathArgs) | [`Math`](crate::math::Math): the math behind one number of the last LEGENDplex run |
//! | `embed.run` | [`RunArgs`](crate::embed::RunArgs) | [`RunReport`](crate::embed::RunReport) |
//! | `embed.list` | [`ListArgs`](crate::embed::ListArgs) | list of [`EmbedRow`](crate::embed::EmbedRow) |
//! | `embed.remove` | [`EmbedArgs`](crate::embed::EmbedArgs) | [`GateReport`](crate::GateReport) |
//! | `embed.status`, `embed.cancel` | none | [`EmbedStatus`](crate::embed::EmbedStatus) |
//! | `plugins.list` | none | [`PluginList`](crate::embed::PluginList) |
//! | `platforms.cellcycle` | [`CellCycleArgs`](crate::cellcycle::CellCycleArgs) | [`CellCycleResult`](crate::cellcycle::CellCycleResult) |
//! | `platforms.proliferation` | [`ProliferationArgs`](crate::proliferation::ProliferationArgs) | [`ProliferationResult`](crate::proliferation::ProliferationResult) |
//! | `platforms.kinetics` | [`KineticsArgs`](crate::kinetics::KineticsArgs) | [`KineticsResult`](crate::kinetics::KineticsResult) |
//! | `plate.heatmap` | [`HeatmapArgs`](crate::plate::HeatmapArgs) | [`HeatmapReply`](crate::plate::HeatmapReply) |
//! | `plate.far` | [`FarArgs`](crate::plate_far::FarArgs) | list of [`FarSample`](crate::plate_far::FarSample): the samples whose share is far from the rest of their plate |
//! | `plate.export` | [`PlateExportArgs`](crate::plate_picture::PlateExportArgs) | [`ExportReport`](crate::layout::ExportReport) |
//! | `images.list` | [`ImageListArgs`](crate::images::ImageListArgs) | [`ImageList`](crate::images::ImageList) |
//! | `images.read` | [`ImageReadArgs`](crate::images::ImageReadArgs) | [`Frame`] of one cell's channels |
//! | `images.check` | [`ImageCheckArgs`](crate::image_measure::ImageCheckArgs) | [`ImageCheck`](crate::image_measure::ImageCheck) |
//! | `images.outline` | [`ImageOutlineArgs`](crate::image_measure::ImageOutlineArgs) | [`Frame`] of one cell's outline |
//! | `images.measure` | [`ImageMeasureArgs`](crate::image_measure::ImageMeasureArgs) | [`RunReport`](crate::embed::RunReport) |
//! | `flowjo.inspect` | [`InspectArgs`](crate::flowjo::InspectArgs) | [`WspPreview`](crate::flowjo::WspPreview) |
//! | `flowjo.import` | [`ImportArgs`](crate::flowjo::ImportArgs) | [`ImportReport`](crate::flowjo::ImportReport) |
//! | `flowjo.save` | [`SaveArgs`](crate::flowjo::SaveArgs) | [`FlowJoSaveReport`](crate::flowjo::FlowJoSaveReport) |
//! | `gatingml.export` | [`GatingMlExportArgs`](crate::flowjo::GatingMlExportArgs) | [`GatingMlExported`](crate::flowjo::GatingMlExported) |
//! | `gatingml.import` | [`GatingMlImportArgs`](crate::flowjo::GatingMlImportArgs) | [`GatingMlImported`](crate::flowjo::GatingMlImported) |
//! | `comp.channels` | [`ChannelArgs`](crate::comp::ChannelArgs) | [`ChannelReply`](crate::comp::ChannelReply) |
//! | `comp.run` | [`RunArgs`](crate::comp::RunArgs) | [`Preview`](crate::comp::Preview) |
//! | `comp.apply` | [`ApplyArgs`](crate::comp::ApplyArgs) | [`CompReport`](crate::comp::CompReport) |
//! | `comp.assign` | [`AssignArgs`](crate::comp::AssignArgs) | `CompReport` |
//! | `comp.remove` | [`RemoveArgs`](crate::comp::RemoveArgs) | `CompReport` |
//! | `comp.list` | | list of [`MatrixRow`](crate::comp::MatrixRow) |
//! | `comp.get` | `id` | [`StoredMatrix`](crate::comp::StoredMatrix) |
//! | `comp.propose` | [`ProposeArgs`](crate::controlmap::ProposeArgs) | [`Proposal`](crate::controlmap::Proposal) |
//! | `comp.unmix` | [`UnmixArgs`](crate::controlmap::UnmixArgs) | [`UnmixReply`](crate::controlmap::UnmixReply) |
//! | `comp.maps` | | list of [`ControlMap`](crate::controlmap::ControlMap) |
//! | `comp.map_save` | `ControlMap` | list of `ControlMap` |
//! | `comp.map_remove` | `name` | list of `ControlMap` |
//! | `assistant.get` | | [`AssistantView`](crate::assistant::AssistantView) |
//! | `assistant.set` | [`SettingsChange`](crate::assistant::SettingsChange) | `AssistantView` |
//! | `assistant.activity` | `after` | tool calls since `after`, and the tool server's state |
//! | `assistant.chat` | [`ChatArgs`](crate::assistant::ChatArgs) | [`ChatReply`](crate::assistant::ChatReply) |
//! | `assistant.skills` | | the skills that come with FlowGo: [`SkillRow`](crate::assistant::skills::SkillRow) |
//! | `assistant.skills_save` | `folder` | [`Saved`](crate::assistant::skills::Saved): the skills as SKILL.md files |
//! | `assistant.tools` | | the assistant's tools, as MCP lists them |
//!
//! Any command may carry `$workspace`, the path of the workspace it is meant
//! for, as [`WorkspaceState`](crate::WorkspaceState) gives it. When another
//! one is open by then, an edit, an export or a look at a sample is refused
//! with the code `other_workspace`. The interface sends it always, since an
//! assistant can open a workspace while the screen still shows the one
//! before.
//!
//! Gates, scales and statistics name a parameter by its position in the
//! sample, counted from 0, as `panel.get` lists them.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::error::AppError;
use crate::plot::Frame;
use crate::session::{GONE, Session, has_workspace, in_workspace};

/// What a command sends back.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// A small result, as JSON.
    Json(Value),
    /// Numbers in bulk, such as the counts of a plot.
    Frame(Frame),
}

#[derive(Deserialize)]
struct PathArgs {
    path: PathBuf,
}

#[derive(Deserialize)]
struct PathsArgs {
    paths: Vec<PathBuf>,
}

#[derive(Deserialize)]
struct IdsArgs {
    ids: Vec<u64>,
}

#[derive(Deserialize)]
struct IdArgs {
    id: String,
}

#[derive(Deserialize)]
struct HistoryArgs {
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct SampleArgs {
    sample: u64,
}

fn args<T: DeserializeOwned>(value: Value) -> Result<T, AppError> {
    // A command without arguments may be sent with none at all.
    let value = if value.is_null() {
        Value::Object(Default::default())
    } else {
        value
    };
    Ok(serde_json::from_value(value)?)
}

fn json<T: serde::Serialize>(value: T) -> Result<Reply, AppError> {
    Ok(Reply::Json(serde_json::to_value(value)?))
}

/// Runs one command of the interface.
///
/// A fault inside a command is caught here and comes back as an error with
/// the code `internal`, so a bug in one feature cannot stop the app. The
/// workspace file is safe in that case too: an edit that did not finish was
/// never written.
pub fn dispatch(session: &Session, command: &str, mut arguments: Value) -> Result<Reply, AppError> {
    let meant = arguments
        .as_object_mut()
        .and_then(|arguments| arguments.remove(MEANT_FOR));
    let meant = match &meant {
        Some(Value::String(path)) => Some(session.opening_of(path)),
        _ => None,
    };
    if meant == Some(GONE) && writes_file(command) {
        return Err(AppError::other_workspace());
    }
    let work = || {
        catch_unwind(AssertUnwindSafe(|| route(session, command, arguments))).unwrap_or_else(|_| {
            Err(AppError::internal(format!(
                "FlowGo hit a fault while running {command}. Your workspace is safe: every finished step is on disk."
            )))
        })
    };
    match meant {
        Some(opening) => in_workspace(opening, work),
        // Part of a longer command, which began with its own workspace.
        None if has_workspace() => work(),
        None => in_workspace(session.opening(), work),
    }
}

/// The argument with the path of the workspace a command is meant for.
const MEANT_FOR: &str = "$workspace";

/// Whether a command writes a file from the open workspace.
fn writes_file(command: &str) -> bool {
    command.ends_with(".export")
        || matches!(
            command,
            "flowjo.save" | "layouts.batch" | "templates.save" | "workspace.copy"
        )
}

fn route(session: &Session, command: &str, arguments: Value) -> Result<Reply, AppError> {
    match command {
        "app.info" => json(session.info()?),
        "memory.stats" => json(session.memory()),
        "workspace.state" => json(session.state()?),
        "workspace.create" => json(session.create_workspace(&args::<PathArgs>(arguments)?.path)?),
        "workspace.open" => json(session.open_workspace(&args::<PathArgs>(arguments)?.path)?),
        "workspace.close" => json(session.close_workspace()?),
        "workspace.copy" => json(session.copy_workspace(&args::<PathArgs>(arguments)?.path)?),
        "versions.list" => json(session.versions()?),
        "versions.save" => json(session.save_version(&args(arguments)?)?),
        "versions.restore" => json(session.go_back_to_version(&args(arguments)?)?),
        "versions.remove" => json(session.remove_version(&args(arguments)?)?),
        "templates.save" => json(session.save_template(&args(arguments)?)?),
        "templates.create" => json(session.create_from_template(&args(arguments)?)?),
        "recent.forget" => json(session.forget_recent(&args::<PathArgs>(arguments)?.path)),
        "samples.list" => json(session.samples()?),
        "samples.add" => json(session.add_samples(&args::<PathsArgs>(arguments)?.paths)?),
        "samples.remove" => json(session.remove_samples(&args::<IdsArgs>(arguments)?.ids)?),
        "panel.get" => json(&*session.panel(&args::<IdArgs>(arguments)?.id)?),
        "history.undo" => json(session.undo()?),
        "history.redo" => json(session.redo()?),
        "history.list" => json(session.history(args::<HistoryArgs>(arguments)?.limit.unwrap_or(100))?),
        "gates.tree" => json(session.gate_tree(args::<SampleArgs>(arguments)?.sample)?),
        "gates.add" => json(session.add_gate(args(arguments)?)?),
        "gates.edit" => json(session.edit_gates(args(arguments)?)?),
        "gates.rename" => json(session.rename_gate(args(arguments)?)?),
        "gates.remove" => json(session.remove_gates(args(arguments)?)?),
        "gates.copy" => json(session.copy_gates(args(arguments)?)?),
        "gates.auto.preview" => json(session.auto_preview(&args(arguments)?)?),
        "gates.auto.beads" => json(session.auto_beads(&args(arguments)?)?),
        "gates.auto.positive" => json(session.auto_positive(&args(arguments)?)?),
        "gates.auto.plate" => json(session.auto_plate(args(arguments)?)?),
        "gates.auto.lines" => json(session.live_line_columns(&args(arguments)?)?),
        "gates.live.notes" => json(session.live_notes(&args(arguments)?)?),
        "gates.doubtful" => json(session.doubtful_gates(&args(arguments)?)?),
        "groups.list" => json(session.groups()?),
        "groups.keywords" => json(session.group_keywords()?),
        "groups.create" => json(session.create_group(args(arguments)?)?),
        "groups.update" => json(session.update_group(args(arguments)?)?),
        "groups.remove" => json(session.remove_group(&args(arguments)?)?),
        "groups.add_samples" => json(session.add_to_group(&args(arguments)?)?),
        "groups.remove_samples" => json(session.remove_from_group(&args(arguments)?)?),
        "groups.by_keyword" => json(session.groups_by_keyword(&args(arguments)?)?),
        "groups.apply" => json(session.apply_group(&args(arguments)?)?),
        "keywords.list" => json(session.sample_keywords(&args(arguments)?)?),
        "keywords.set" => json(session.set_keyword(&args(arguments)?)?),
        "keywords.revert" => json(session.revert_keyword(&args(arguments)?)?),
        "platemap.read" => json(session.read_plate_map(&args(arguments)?)?),
        "platemap.apply" => json(session.apply_plate_map(&args(arguments)?)?),
        "platemap.write" => json(session.write_plate_list(&args(arguments)?)?),
        "tables.list" => json(session.tables()?),
        "tables.create" => json(session.create_table(args(arguments)?)?),
        "tables.update" => json(session.update_table(args(arguments)?)?),
        "tables.remove" => json(session.remove_table(&args(arguments)?)?),
        "tables.preview" => json(session.preview_table(&args(arguments)?)?),
        "tables.export" => json(session.export_table(&args(arguments)?)?),
        "derived.list" => json(session.derived()?),
        "derived.check" => json(session.check_formula(&args(arguments)?)?),
        "derived.put" => json(session.put_derived(args(arguments)?)?),
        "derived.remove" => json(session.remove_derived(&args(arguments)?)?),
        "layouts.list" => json(session.layouts()?),
        "layouts.create" => json(session.create_layout(args(arguments)?)?),
        "layouts.overlays" => json(session.overlay_layout(args(arguments)?)?),
        "layouts.update" => json(session.update_layout(args(arguments)?)?),
        "layouts.remove" => json(session.remove_layout(&args(arguments)?)?),
        "layouts.render" => Ok(Reply::Frame(session.render_layout(&args(arguments)?)?)),
        "layouts.export" => json(session.export_layout(&args(arguments)?)?),
        "layouts.batch" => json(session.batch_layout(&args(arguments)?)?),
        "scales.list" => json(session.scales(args::<SampleArgs>(arguments)?.sample)?),
        "scales.set" => json(session.set_scale(args(arguments)?)?),
        "scales.fit" => json(session.fit_scale(&args(arguments)?)?),
        "plot.frame" => Ok(Reply::Frame(session.plot_frame(&args(arguments)?)?)),
        "plot.picture" => Ok(Reply::Frame(session.plot_picture(&args(arguments)?)?)),
        "stats.compute" => json(session.statistics(&args(arguments)?)?),
        "math.stat" => json(session.statistic_math(&args(arguments)?)?),
        "math.heatmap" => json(session.heatmap_math(&args(arguments)?)?),
        "math.table" => json(session.table_math(&args(arguments)?)?),
        "math.condition" => json(session.condition_math(&args(arguments)?)?),
        "math.event" => json(session.event_math(&args(arguments)?)?),
        "math.gate" => json(session.gate_math(&args(arguments)?)?),
        "math.far" => json(session.far_math(&args(arguments)?)?),
        "math.qfacs" => json(session.qfacs_math(&args(arguments)?)?),
        "math.cellcycle" => json(session.cell_cycle_math(&args(arguments)?)?),
        "math.proliferation" => json(session.proliferation_math(&args(arguments)?)?),
        "math.kinetics" => json(session.kinetics_math(&args(arguments)?)?),
        "math.legendplex" => json(session.legendplex_math(&args(arguments)?)?),
        "embed.run" => json(session.run_embedding(args(arguments)?)?),
        "embed.list" => json(session.embeddings(&args(arguments)?)?),
        "embed.remove" => json(session.remove_embedding(&args(arguments)?)?),
        "embed.status" => json(session.embed_status()),
        "embed.cancel" => json(session.embed_cancel()),
        "plugins.list" => json(session.plugins()),
        "platforms.cellcycle" => json(session.cell_cycle(&args(arguments)?)?),
        "platforms.proliferation" => json(session.proliferation(&args(arguments)?)?),
        "platforms.kinetics" => json(session.kinetics(&args(arguments)?)?),
        "plate.export" => json(session.export_plate(&args(arguments)?)?),
        "plate.heatmap" => json(session.plate_heatmap(&args(arguments)?)?),
        "plate.far" => json(session.plate_far(&args(arguments)?)?),
        "events.export" => json(session.export_events(&args(arguments)?)?),
        "images.list" => json(session.image_list(&args(arguments)?)?),
        "images.check" => json(session.image_check(&args(arguments)?)?),
        "images.outline" => Ok(Reply::Frame(session.image_outline(&args(arguments)?)?)),
        "images.measure" => json(session.measure_images(args(arguments)?)?),
        "images.read" => Ok(Reply::Frame(session.image_read(&args(arguments)?)?)),
        "flowjo.inspect" => json(session.flowjo_inspect(&args(arguments)?)?),
        "flowjo.import" => json(session.flowjo_import(&args(arguments)?)?),
        "flowjo.save" => json(session.flowjo_save(&args(arguments)?)?),
        "gatingml.export" => json(session.gatingml_export(&args(arguments)?)?),
        "gatingml.import" => json(session.gatingml_import(&args(arguments)?)?),
        "comp.channels" => json(session.comp_channels(&args(arguments)?)?),
        "comp.run" => json(session.comp_run(&args(arguments)?)?),
        "comp.apply" => json(session.comp_apply(args(arguments)?)?),
        "comp.assign" => json(session.comp_assign(&args(arguments)?)?),
        "comp.remove" => json(session.comp_remove(&args(arguments)?)?),
        "comp.list" => json(session.comp_list()?),
        "comp.get" => json(session.comp_get(&args(arguments)?)?),
        "comp.propose" => json(session.comp_propose(&args(arguments)?)?),
        "comp.unmix" => json(session.comp_unmix(args(arguments)?)?),
        "comp.maps" => json(session.comp_maps()),
        "comp.map_save" => json(session.comp_map_save(args(arguments)?)?),
        "comp.map_remove" => json(session.comp_map_remove(&args(arguments)?)?),
        "legendplex.get" => json(session.legendplex_get()?),
        "legendplex.kits" => json(flowgo_legendplex::KITS),
        "legendplex.files" => json(session.legendplex_files()?),
        "legendplex.events" => json(session.legendplex_events(&args(arguments)?)?),
        "legendplex.set" => json(session.legendplex_set(args(arguments)?)?),
        "legendplex.run" => json(session.legendplex_run()?),
        "legendplex.export" => json(session.legendplex_export(&args(arguments)?)?),
        "qfacs.get" => json(session.qfacs_get()?),
        "qfacs.set" => json(session.qfacs_set(args(arguments)?)?),
        "qfacs.import" => json(session.qfacs_import(&args(arguments)?)?),
        "qfacs.template" => json(session.qfacs_template(&args(arguments)?)?),
        "qfacs.run" => json(session.qfacs_run()?),
        "qfacs.export" => json(session.qfacs_export(&args(arguments)?)?),
        "assistant.get" => json(crate::assistant::view(session)),
        "assistant.set" => json(crate::assistant::change(session, args(arguments)?)?),
        "assistant.activity" => json(crate::assistant::activity(session, &args(arguments)?)),
        "assistant.chat" => json(crate::assistant::chat(session, args(arguments)?)?),
        "assistant.skills" => json(crate::assistant::skills::rows()),
        "assistant.skills_save" => json(crate::assistant::skills::save(session, &args(arguments)?)?),
        "assistant.tools" => json(crate::assistant::tools::mcp_list()),
        other => Err(AppError::invalid(format!("FlowGo has no command named {other}."))),
    }
}
