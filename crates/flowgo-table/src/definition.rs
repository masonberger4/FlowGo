//! What a table shows: its columns, and the names FlowJo gives them.

/// A table: one row per sample, one column per statistic or keyword.
///
/// A definition is plain data with nothing computed in it. Which samples
/// the table lists is not part of it: the caller hands the samples to a
/// [`TableRun`](crate::TableRun) in the order the rows should have.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableDefinition {
    /// The table's name, as shown in the table editor.
    pub name: String,
    /// The columns, left to right.
    pub columns: Vec<ColumnDefinition>,
}

impl TableDefinition {
    /// An empty table.
    pub fn new(name: impl Into<String>) -> TableDefinition {
        TableDefinition {
            name: name.into(),
            columns: Vec::new(),
        }
    }

    /// Adds a column on the right.
    #[must_use]
    pub fn with(mut self, column: ColumnDefinition) -> TableDefinition {
        self.columns.push(column);
        self
    }

    /// The columns that are exported: every column that is not hidden.
    pub fn visible(&self) -> impl Iterator<Item = &ColumnDefinition> {
        self.columns.iter().filter(|column| !column.hidden)
    }

    /// The header of every exported column, left to right.
    pub fn headers(&self) -> Vec<String> {
        self.visible().map(ColumnDefinition::label).collect()
    }
}

/// One column of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnDefinition {
    /// What the column shows.
    pub value: ColumnValue,
    /// A header to use in place of the one FlowJo would build.
    pub rename: Option<String>,
    /// A hidden column stays in the definition and is left out of exports.
    pub hidden: bool,
}

/// What a column shows for each sample.
#[derive(Debug, Clone, PartialEq)]
pub enum ColumnValue {
    /// A statistic of a population.
    Statistic {
        /// The population's path the way FlowJo writes it, names joined by
        /// `/` from the top of the sample's tree (`Cells/Single Cells`).
        /// Empty for all the events of the sample.
        population: String,
        /// The statistic.
        statistic: StatisticKind,
        /// The parameter's name (`$PnN`), for the statistics that have one.
        parameter: Option<String>,
    },
    /// The value of one of the sample's keywords.
    Keyword(String),
    /// A FlowJo formula over the table's other columns, such as
    /// `<Cell column="Live | Count"/>*2`: see [`crate::formula`].
    Formula(String),
}

/// A statistic a column can show. These are the gating engine's statistics,
/// with populations and parameters named instead of numbered, because a
/// table spans samples that each number them their own way.
#[derive(Debug, Clone, PartialEq)]
pub enum StatisticKind {
    /// The number of events.
    Count,
    /// Events as a percentage of the parent population's.
    FreqOfParent,
    /// Events as a percentage of the parent's parent's.
    FreqOfGrandparent,
    /// Events as a percentage of all events in the sample.
    FreqOfTotal,
    /// Events as a percentage of the named ancestor's.
    FreqOf(String),
    /// The arithmetic mean.
    Mean,
    /// FlowJo's geometric mean.
    GeometricMean,
    /// The 50th percentile.
    Median,
    /// The value below which this percentage of the events fall.
    Percentile(f64),
    /// The peak of the parameter's histogram.
    Mode,
    /// The standard deviation.
    Sd,
    /// The coefficient of variation in percent.
    Cv,
    /// FlowJo's robust standard deviation.
    RobustSd,
    /// FlowJo's robust coefficient of variation in percent.
    RobustCv,
    /// The median absolute deviation.
    MedianAbsDev,
    /// The median absolute deviation as a percentage of the median.
    MedianAbsDevPercent,
}

impl StatisticKind {
    /// The statistic's name in a FlowJo column header.
    ///
    /// `Freq. of Parent`, `Count` and `Geometric Mean` are the names in
    /// FlowJo 10.10.1's exports. The others follow FlowJo's statistic names
    /// and have not been compared with an export.
    pub fn flowjo_name(&self) -> String {
        match self {
            StatisticKind::Count => "Count".into(),
            StatisticKind::FreqOfParent => "Freq. of Parent".into(),
            StatisticKind::FreqOfGrandparent => "Freq. of Grandparent".into(),
            StatisticKind::FreqOfTotal => "Freq. of Total".into(),
            StatisticKind::FreqOf(ancestor) => format!("Freq. of {ancestor}"),
            StatisticKind::Mean => "Mean".into(),
            StatisticKind::GeometricMean => "Geometric Mean".into(),
            StatisticKind::Median => "Median".into(),
            StatisticKind::Percentile(percent) => format!("Percentile {percent}"),
            StatisticKind::Mode => "Mode".into(),
            StatisticKind::Sd => "SD".into(),
            StatisticKind::Cv => "CV".into(),
            StatisticKind::RobustSd => "Robust SD".into(),
            StatisticKind::RobustCv => "Robust CV".into(),
            StatisticKind::MedianAbsDev => "Median Abs Dev".into(),
            StatisticKind::MedianAbsDevPercent => "Median Abs Dev %".into(),
        }
    }

    /// The statistic a FlowJo workspace names, or `None` for a name this
    /// crate has no statistic for.
    ///
    /// `name` is the `statistic` attribute of a table column or the `name`
    /// of a stored statistic. FlowJo writes the frequencies of a table
    /// column as `fj.stat.freqofparent` and the like, and everything else by
    /// its display name. `ancestor` and `percent` are the column's
    /// attributes of those names, used by `Freq. of` and `Percentile`.
    pub fn from_flowjo(name: &str, ancestor: Option<&str>, percent: Option<f64>) -> Option<StatisticKind> {
        Some(match name {
            "Count" => StatisticKind::Count,
            "fj.stat.freqofparent" | "Freq. of Parent" => StatisticKind::FreqOfParent,
            "fj.stat.freqofgrandparent" | "Freq. of Grandparent" => StatisticKind::FreqOfGrandparent,
            "fj.stat.freqoftotal" | "Freq. of Total" => StatisticKind::FreqOfTotal,
            "fj.stat.freqof" | "Freq. of" => {
                StatisticKind::FreqOf(ancestor.filter(|a| !a.is_empty())?.to_owned())
            }
            "Mean" => StatisticKind::Mean,
            "Geometric Mean" => StatisticKind::GeometricMean,
            "Median" => StatisticKind::Median,
            "Percentile" => StatisticKind::Percentile(percent.filter(|p| (0.0..=100.0).contains(p))?),
            "Mode" => StatisticKind::Mode,
            "SD" => StatisticKind::Sd,
            "CV" => StatisticKind::Cv,
            "Robust SD" => StatisticKind::RobustSd,
            "Robust CV" => StatisticKind::RobustCv,
            "Median Abs Dev" => StatisticKind::MedianAbsDev,
            _ => return None,
        })
    }

    /// Whether the statistic is about a parameter's values.
    pub fn needs_parameter(&self) -> bool {
        !matches!(
            self,
            StatisticKind::Count
                | StatisticKind::FreqOfParent
                | StatisticKind::FreqOfGrandparent
                | StatisticKind::FreqOfTotal
                | StatisticKind::FreqOf(_)
        )
    }

    /// Whether FlowJo writes the value with a percent sign, as it does for
    /// the frequencies.
    pub fn is_frequency(&self) -> bool {
        matches!(
            self,
            StatisticKind::FreqOfParent
                | StatisticKind::FreqOfGrandparent
                | StatisticKind::FreqOfTotal
                | StatisticKind::FreqOf(_)
        )
    }
}

impl ColumnDefinition {
    /// A count or a frequency of a population.
    pub fn statistic(population: impl Into<String>, statistic: StatisticKind) -> ColumnDefinition {
        ColumnDefinition {
            value: ColumnValue::Statistic {
                population: population.into(),
                statistic,
                parameter: None,
            },
            rename: None,
            hidden: false,
        }
    }

    /// A statistic of one parameter of a population.
    pub fn statistic_of(
        population: impl Into<String>,
        statistic: StatisticKind,
        parameter: impl Into<String>,
    ) -> ColumnDefinition {
        ColumnDefinition {
            value: ColumnValue::Statistic {
                population: population.into(),
                statistic,
                parameter: Some(parameter.into()),
            },
            rename: None,
            hidden: false,
        }
    }

    /// The value of a keyword.
    pub fn keyword(name: impl Into<String>) -> ColumnDefinition {
        ColumnDefinition {
            value: ColumnValue::Keyword(name.into()),
            rename: None,
            hidden: false,
        }
    }

    /// A column that computes a FlowJo formula over the table's other
    /// columns. Without a rename its header is the formula itself (FlowGo's
    /// choice).
    pub fn formula(text: impl Into<String>) -> ColumnDefinition {
        ColumnDefinition {
            value: ColumnValue::Formula(text.into()),
            rename: None,
            hidden: false,
        }
    }

    /// The same column under a header of the caller's choosing.
    #[must_use]
    pub fn renamed(mut self, header: impl Into<String>) -> ColumnDefinition {
        self.rename = Some(header.into());
        self
    }

    /// The column's header.
    ///
    /// FlowJo writes `<population path> | <statistic>`, and adds the
    /// parameter in brackets for a statistic of a parameter:
    /// `Cells/Single Cells | Freq. of Parent`,
    /// `Cells/Single Cells/Live | Geometric Mean (B5 (575)-A)`.
    /// A renamed column shows its new name. A statistic of the whole sample
    /// shows the statistic alone, and a keyword column shows the keyword's
    /// name; neither has been compared with a FlowJo export.
    pub fn label(&self) -> String {
        if let Some(rename) = self.rename.as_deref().filter(|r| !r.is_empty()) {
            return rename.to_owned();
        }
        match &self.value {
            ColumnValue::Keyword(name) | ColumnValue::Formula(name) => name.clone(),
            ColumnValue::Statistic {
                population,
                statistic,
                parameter,
            } => {
                let mut label = String::new();
                let path = population.trim_start_matches('/');
                if !path.is_empty() {
                    label.push_str(path);
                    label.push_str(" | ");
                }
                label.push_str(&statistic.flowjo_name());
                if let Some(parameter) = parameter.as_deref().filter(|p| !p.is_empty()) {
                    label.push_str(" (");
                    label.push_str(parameter);
                    label.push(')');
                }
                label
            }
        }
    }

    /// How the column's numbers are written. See [`ValueKind`].
    pub fn value_kind(&self) -> ValueKind {
        match &self.value {
            ColumnValue::Statistic { statistic, .. } if statistic.is_frequency() => ValueKind::Percentage,
            ColumnValue::Statistic {
                statistic: StatisticKind::Count,
                ..
            } => ValueKind::Count,
            _ => ValueKind::Plain,
        }
    }
}

/// How a column's numbers are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// A number.
    Plain,
    /// A whole number of events, never rounded.
    Count,
    /// A percentage. FlowJo writes it as text with a percent sign.
    Percentage,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers_follow_flowjo() {
        let table = TableDefinition::new("T")
            .with(ColumnDefinition::statistic("Cells", StatisticKind::FreqOfParent))
            .with(ColumnDefinition::statistic_of(
                "/Cells/Single Cells/Live",
                StatisticKind::GeometricMean,
                "B5 (575)-A",
            ))
            .with(ColumnDefinition::statistic("Cells", StatisticKind::Count).renamed("Events"))
            .with(ColumnDefinition {
                hidden: true,
                ..ColumnDefinition::keyword("$DATE")
            })
            .with(ColumnDefinition::statistic("", StatisticKind::Count))
            .with(ColumnDefinition::keyword("$WELLID"));
        assert_eq!(
            table.headers(),
            [
                "Cells | Freq. of Parent",
                "Cells/Single Cells/Live | Geometric Mean (B5 (575)-A)",
                "Events",
                "Count",
                "$WELLID"
            ]
        );
    }

    #[test]
    fn flowjo_statistic_names_are_read() {
        let read = |name| StatisticKind::from_flowjo(name, Some("Cells"), Some(90.0));
        assert_eq!(read("fj.stat.freqofparent"), Some(StatisticKind::FreqOfParent));
        assert_eq!(read("Geometric Mean"), Some(StatisticKind::GeometricMean));
        assert_eq!(
            read("fj.stat.freqof"),
            Some(StatisticKind::FreqOf("Cells".into()))
        );
        assert_eq!(read("Percentile"), Some(StatisticKind::Percentile(90.0)));
        assert_eq!(read("fj.stat.unknown"), None);
        assert_eq!(StatisticKind::from_flowjo("Percentile", None, None), None);
        for kind in [
            StatisticKind::Count,
            StatisticKind::Median,
            StatisticKind::RobustCv,
        ] {
            assert_eq!(
                StatisticKind::from_flowjo(&kind.flowjo_name(), None, None),
                Some(kind)
            );
        }
    }
}
