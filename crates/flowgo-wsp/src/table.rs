//! FlowJo's tables as FlowGo's table definitions.

use flowgo_table::{ColumnDefinition, ColumnValue, StatisticKind, TableDefinition};

use crate::bind::statistic_key;
use crate::model::{Table, TableColumn, XmlNode};

/// A table of a FlowJo workspace as a FlowGo table, from
/// [`Table::definition`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableImport {
    /// The table: FlowJo's columns in FlowJo's order, hidden ones included,
    /// without those in [`left_out`](Self::left_out).
    pub definition: TableDefinition,
    /// The columns FlowGo cannot compute. An export of
    /// [`definition`](Self::definition) lacks them, so tell the user.
    pub left_out: Vec<LeftOutColumn>,
}

/// A column of a FlowJo table that FlowGo has no column for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOutColumn {
    /// Its place among the table's columns in the workspace, from 0.
    pub index: usize,
    /// The name FlowJo shows for it: the user's name for the column, or
    /// else FlowJo's.
    pub name: String,
    /// Why it was left out.
    pub why: String,
}

impl Table<'_> {
    /// The table as a `flowgo_table::TableDefinition`.
    ///
    /// Hand the definition to a `flowgo_table::TableRun` with the samples of
    /// [`Workspace::table_samples`](crate::Workspace::table_samples), each
    /// bound with [`Binder::bind_for_table`](crate::Binder::bind_for_table),
    /// and the export has the rows and columns of FlowJo's.
    ///
    /// A column FlowGo cannot compute does not stop the rest: it is listed
    /// in [`TableImport::left_out`] with the reason. That is a statistic
    /// FlowGo has no name for.
    pub fn definition(&self) -> TableImport {
        let mut import = TableImport {
            definition: TableDefinition::new(self.name()),
            left_out: Vec::new(),
        };
        for (index, column) in self.columns().iter().enumerate() {
            match column.definition() {
                Ok(column) => import.definition.columns.push(column),
                Err(why) => {
                    let name = [column.rename(), column.name()]
                        .into_iter()
                        .find(|name| !name.is_empty())
                        .unwrap_or_default()
                        .to_owned();
                    import.left_out.push(LeftOutColumn { index, name, why });
                }
            }
        }
        import
    }
}

impl TableColumn<'_> {
    /// The column as a `flowgo_table::ColumnDefinition`, or why FlowGo has
    /// no column for it.
    ///
    /// The population is FlowJo's `analysisPath` as it stands, the
    /// parameter is the `$PnN` half of `parameterName`, and a statistic
    /// that is not about a parameter drops the one FlowJo may still list.
    ///
    /// Statistic columns are as FlowJo 10.10.1 writes them. It also writes
    /// `keyword`, `ancestor` and `percentile` attributes on some columns,
    /// but no workspace on hand has one filled in. So a keyword column is
    /// read by a guess: its `valueType` is `keyword`, and the keyword is
    /// its `keyword` attribute or else its `name`.
    pub fn definition(&self) -> Result<ColumnDefinition, String> {
        if !self.formula().is_empty() {
            // A formula column's header is its rename, or else its name
            // (FlowGo's reading: no FlowJo file on hand has a formula).
            let rename = [self.rename(), self.name()]
                .into_iter()
                .find(|name| !name.is_empty())
                .map(str::to_owned);
            return Ok(ColumnDefinition {
                value: ColumnValue::Formula(self.formula().to_owned()),
                rename,
                hidden: self.hidden(),
            });
        }
        let value = if self.value_type().eq_ignore_ascii_case("keyword") {
            let keyword = [self.keyword(), self.name()]
                .into_iter()
                .find(|keyword| !keyword.is_empty())
                .ok_or("it is a keyword column that names no keyword")?;
            ColumnValue::Keyword(keyword.to_owned())
        } else {
            let statistic = statistic(self.statistic(), self.ancestor(), self.percentile())?;
            let parameter = Some(self.parameter())
                .filter(|name| !name.is_empty() && statistic.needs_parameter())
                .map(str::to_owned);
            ColumnValue::Statistic {
                population: self.analysis_path().to_owned(),
                statistic,
                parameter,
            }
        };
        Ok(ColumnDefinition {
            value,
            rename: Some(self.rename())
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
            hidden: self.hidden(),
        })
    }
}

/// The table statistic FlowJo's name stands for.
///
/// FlowJo writes some names two ways (`fj.stat.freqofparent` in a table,
/// `Freq. of Parent` on screen), so a name `StatisticKind::from_flowjo` does
/// not know is tried again by its [`statistic_key`]. That makes a table
/// accept every spelling the [`Binder`](crate::Binder) accepts for the
/// statistics of a sample.
fn statistic(name: &str, ancestor: &str, percent: Option<f64>) -> Result<StatisticKind, String> {
    if name.is_empty() {
        return Err("it names no statistic".into());
    }
    if let Some(statistic) = StatisticKind::from_flowjo(name, Some(ancestor), percent) {
        return Ok(statistic);
    }
    let spelled = match statistic_key(name).as_str() {
        "count" => "Count",
        "freqofparent" => "Freq. of Parent",
        "freqofgrandparent" => "Freq. of Grandparent",
        "freqoftotal" => "Freq. of Total",
        "freqof" if ancestor.is_empty() => {
            return Err("it is a frequency of an ancestor it does not name".into());
        }
        "freqof" => "Freq. of",
        "mean" => "Mean",
        "geometricmean" => "Geometric Mean",
        "median" => "Median",
        "percentile" if percent.is_none() => return Err("it gives no percentile".into()),
        "percentile" => "Percentile",
        "mode" => "Mode",
        "sd" => "SD",
        "cv" => "CV",
        "robustsd" => "Robust SD",
        "robustcv" => "Robust CV",
        "medianabsdev" => "Median Abs Dev",
        "medianabsdevpercent" => return Ok(StatisticKind::MedianAbsDevPercent),
        _ => "",
    };
    StatisticKind::from_flowjo(spelled, Some(ancestor), percent)
        .ok_or_else(|| format!("FlowGo has no statistic \"{name}\""))
}

/// A new `TableEditor` element without tables, for a workspace that has
/// none. `file` is the workspace's file name, which FlowJo shows in the
/// editor's title, as it does for layouts.
pub fn new_table_editor(file: &str) -> XmlNode {
    XmlNode::new(
        "TableEditor",
        &[("title", &format!("FlowJo Tables: {file}")), ("current", "")],
    )
}

/// A new `Table` element, which lists one row for each sample of `group`,
/// with these `TColumn` elements (from [`new_column`]).
///
/// `first` is the `sampleID` of the group's first sample, which FlowJo
/// keeps as the iteration's value; empty when the group has none. The
/// attributes are those of the tables FlowJo 10.10.1 wrote in the sample
/// workspaces. FlowJo's own page header and footer are left out, which
/// FlowJo has not been seen to read back.
pub fn new_table(name: &str, group: &str, first: &str, columns: Vec<XmlNode>) -> XmlNode {
    let mut children = vec![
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
                ("orientation", "1"),
                ("width", "612"),
                ("height", "792"),
                ("imageableX", "72"),
                ("imageableY", "72"),
                ("imageableWidth", "468"),
                ("imageableHeight", "648"),
            ],
        ),
        XmlNode::new(
            "Iteration",
            &[
                ("iterationType", "SAMPLE"),
                ("iterationValue", first),
                ("iterationKeyword", ""),
                ("discriminator", ""),
                ("panelSize", "1"),
                ("groupName", group),
            ],
        ),
    ];
    children.extend(columns);
    XmlNode::new(
        "Table",
        &[
            ("name", name),
            ("outputFile", ""),
            ("color", "#00ffffff"),
            ("isBatch", "0"),
            ("quickclose", "0"),
            ("destination", "toDisplay"),
            ("outputFormat", "fj.document.type.table"),
        ],
    )
    .with(children)
}

/// The name FlowJo writes in a column's `statistic` attribute: the
/// frequencies as `fj.stat.` names, as FlowJo 10.10.1 writes them, and the
/// rest by their display names. [`TableColumn::definition`] reads every
/// one of them back.
fn statistic_attribute(statistic: &StatisticKind) -> String {
    match statistic {
        StatisticKind::FreqOfParent => "fj.stat.freqofparent".into(),
        StatisticKind::FreqOfGrandparent => "fj.stat.freqofgrandparent".into(),
        StatisticKind::FreqOfTotal => "fj.stat.freqoftotal".into(),
        StatisticKind::FreqOf(_) => "fj.stat.freqof".into(),
        StatisticKind::Percentile(_) => "Percentile".into(),
        StatisticKind::MedianAbsDevPercent => "fj.stat.medianabsdevpercent".into(),
        other => other.flowjo_name(),
    }
}

/// A new `TColumn` element for a column of a FlowGo table.
///
/// `label` is the parameter's stain label, when the column is about a
/// parameter and the samples give one; FlowJo writes the parameter as
/// `$PnN :: label`, and as `$PnN :: $PnN` when there is no label.
/// `first` is the `sampleID` FlowJo keeps as the column's
/// `originalSample`. Statistic columns follow the columns FlowJo 10.10.1
/// wrote; keyword, ancestor and percentile columns follow FlowJo's
/// attribute names, but no FlowJo file on hand has one filled in.
pub fn new_column(column: &ColumnDefinition, label: Option<&str>, first: &str) -> XmlNode {
    let rename = column.rename.as_deref().unwrap_or_default();
    let hidden = if column.hidden { "1" } else { "0" };
    match &column.value {
        // FlowGo's guess at FlowJo's attributes: no FlowJo file on hand has
        // a formula column.
        ColumnValue::Formula(formula) => {
            let name = column.label();
            XmlNode::new(
                "TColumn",
                &[
                    ("analysisPath", ""),
                    ("name", &name),
                    ("identifier", &name),
                    ("statistic", ""),
                    ("parameterName", ""),
                    ("rename", rename),
                    ("formula", formula),
                    ("iscontrolvalue", "0"),
                    ("ishiddencolumn", hidden),
                    ("shownumbers", "1"),
                    ("valueType", "formula"),
                    ("discriminator", ""),
                    ("originalSample", first),
                ],
            )
        }
        ColumnValue::Keyword(keyword) => XmlNode::new(
            "TColumn",
            &[
                ("analysisPath", ""),
                ("name", keyword),
                ("identifier", keyword),
                ("statistic", ""),
                ("parameterName", ""),
                ("rename", rename),
                ("formula", ""),
                ("iscontrolvalue", "0"),
                ("ishiddencolumn", hidden),
                ("shownumbers", "1"),
                ("valueType", "keyword"),
                ("keyword", keyword),
                ("discriminator", ""),
                ("originalSample", first),
            ],
        ),
        ColumnValue::Statistic {
            population,
            statistic,
            parameter,
        } => {
            let path = population.trim_matches('/');
            let parameter = parameter
                .as_deref()
                .filter(|p| !p.is_empty() && statistic.needs_parameter());
            let stain = parameter.map(|p| label.filter(|l| !l.is_empty()).unwrap_or(p));
            let name = match stain {
                Some(stain) => format!("{} : {stain}", statistic.flowjo_name()),
                None if path.is_empty() => statistic.flowjo_name(),
                None => path.rsplit('/').next().unwrap_or(path).to_owned(),
            };
            let parameter_name = match (parameter, stain) {
                (Some(p), Some(stain)) => format!("{p} :: {stain}"),
                _ => String::new(),
            };
            let statistic_name = statistic_attribute(statistic);
            let mut attributes: Vec<(&str, &str)> = vec![
                ("analysisPath", path),
                ("name", &name),
                ("identifier", &name),
                ("statistic", &statistic_name),
                ("parameterName", &parameter_name),
                ("rename", rename),
                ("formula", ""),
                ("iscontrolvalue", "0"),
                ("ishiddencolumn", hidden),
                ("shownumbers", "1"),
            ];
            if let Some(stain) = stain {
                attributes.push(("stain", stain));
            }
            attributes.push(("valueType", "statistic"));
            let percent;
            match statistic {
                StatisticKind::FreqOf(ancestor) => attributes.push(("ancestor", ancestor)),
                StatisticKind::Percentile(p) => {
                    percent = p.to_string();
                    attributes.push(("percentile", &percent));
                }
                _ => {}
            }
            attributes.push(("discriminator", ""));
            attributes.push(("originalSample", first));
            XmlNode::new("TColumn", &attributes)
        }
    }
}
