//! FlowJo's tables as FlowGo's table definitions.

use flowgo_table::{ColumnDefinition, ColumnValue, StatisticKind, TableDefinition};

use crate::bind::statistic_key;
use crate::model::{Table, TableColumn};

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
    /// in [`TableImport::left_out`] with the reason. That is every formula
    /// column for now, and a statistic FlowGo has no name for.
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
        let value = if !self.formula().is_empty() {
            return Err("FlowGo does not compute formula columns yet".into());
        } else if self.value_type().eq_ignore_ascii_case("keyword") {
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
