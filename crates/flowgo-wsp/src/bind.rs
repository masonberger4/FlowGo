//! From the workspace's gates, by parameter name, to the gating engine's
//! types, by parameter number.

use std::collections::HashMap;

use flowgo_gate::{
    AxisSettings, Gate, GatingTree, Interval, ParameterId, Population, PopulationId, Rule, Scale, Scales,
    Shape, StatRequest, Statistic,
};

use flowgo_table::{ColumnValue, TableDefinition};

use crate::model::{
    GateDef, GateDimension, GateShape, PopulationKind, PopulationNode, Sample, StatisticDef, TransformDef,
};

/// A sample's gating tree, ready for `flowgo_gate`.
#[derive(Debug, Clone, Default)]
pub struct Binding {
    /// The scale of every parameter a gate or statistic of the sample uses.
    pub scales: Scales,
    /// The populations the engine can evaluate.
    pub tree: GatingTree,
    /// The engine id of each entry of [`Sample::populations`], or `None`
    /// when the population was left out.
    pub population_ids: Vec<Option<PopulationId>>,
    /// The statistics the engine can compute.
    pub statistics: Vec<BoundStatistic>,
    /// The parameters to load for the sample, in increasing order.
    pub parameters: Vec<ParameterId>,
    /// What was left out and why, one line each.
    pub notes: Vec<String>,
}

/// One statistic of a sample, as a request to the engine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundStatistic {
    /// The population it belongs to, as an index into
    /// [`Sample::populations`], or `None` for the whole sample.
    pub population: Option<usize>,
    /// Its index in that population's `statistics`.
    pub index: usize,
    /// The request.
    pub request: StatRequest,
}

/// Turns samples' gating trees into the gating engine's types.
///
/// Keep one binder for a whole workspace: it builds each axis scale once
/// and shares it between every parameter and sample with the same
/// settings, which is nearly all of them.
#[derive(Debug, Default)]
pub struct Binder {
    scales: HashMap<TransformDef, Result<Scale, String>>,
}

impl Binder {
    /// A binder with no scale built yet.
    pub fn new() -> Binder {
        Binder::default()
    }

    /// The engine's scale for a transform of the workspace: linear, log,
    /// biexponential, arcsinh, Logicle or Hyperlog, as
    /// `flowgo_gate::AxisSettings::from_wsp` reads them. Any other kind is
    /// an error that names it.
    pub fn scale(&mut self, transform: &TransformDef) -> Result<Scale, String> {
        if let Some(known) = self.scales.get(transform) {
            return known.clone();
        }
        let attributes: Vec<(&str, &str)> = transform
            .attributes
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let made = AxisSettings::from_wsp(&transform.element, &attributes)
            .and_then(|settings| settings.scale())
            .map_err(|e| e.to_string());
        self.scales.insert(transform.clone(), made.clone());
        made
    }

    /// Binds a sample's gates and statistics to parameter numbers.
    ///
    /// `parameters[i]` is the name of parameter `i` as the event source
    /// numbers them: for a sample of this workspace,
    /// [`Workspace::parameter_names`](crate::Workspace::parameter_names).
    /// A population the engine cannot evaluate is left out with its
    /// descendants and listed in [`Binding::notes`]; the rest of the tree is
    /// still bound.
    pub fn bind<S: AsRef<str>>(&mut self, sample: &Sample, parameters: &[S]) -> Binding {
        self.bind_with(sample, parameters, None)
    }

    /// Binds a sample for a table: as [`bind`](Self::bind), and with every
    /// parameter the table's exported columns are computed on.
    ///
    /// A table may ask for a statistic of a parameter that none of the
    /// sample's gates or statistics use. Its scale is made ready here and
    /// it joins [`Binding::parameters`], so that the events loaded for the
    /// binding are enough for the table. A column whose parameter the
    /// sample or the workspace does not have is listed in
    /// [`Binding::notes`]; the table leaves its cell empty.
    pub fn bind_for_table<S: AsRef<str>>(
        &mut self,
        sample: &Sample,
        parameters: &[S],
        table: &TableDefinition,
    ) -> Binding {
        self.bind_with(sample, parameters, Some(table))
    }

    fn bind_with<S: AsRef<str>>(
        &mut self,
        sample: &Sample,
        parameters: &[S],
        table: Option<&TableDefinition>,
    ) -> Binding {
        let mut index: HashMap<&str, ParameterId> = HashMap::new();
        for (id, name) in parameters.iter().enumerate() {
            index.entry(name.as_ref()).or_insert(id);
        }
        let mut job = Job {
            binder: self,
            sample,
            index,
            out: Binding::default(),
        };
        job.populations();
        job.statistics();
        if let Some(table) = table {
            job.table(table);
        }
        let mut out = job.out;
        out.parameters.sort_unstable();
        out.parameters.dedup();
        out
    }
}

struct Job<'a> {
    binder: &'a mut Binder,
    sample: &'a Sample,
    index: HashMap<&'a str, ParameterId>,
    out: Binding,
}

impl Job<'_> {
    /// The number of a parameter, with its scale made ready.
    fn parameter(&mut self, name: &str) -> Result<ParameterId, String> {
        let id = *self
            .index
            .get(name)
            .ok_or_else(|| format!("the sample has no parameter \"{name}\""))?;
        if self.out.scales.get(id).is_none() {
            let transform = self
                .sample
                .transform(name)
                .ok_or_else(|| format!("the workspace gives no axis for \"{name}\""))?;
            let scale = self
                .binder
                .scale(transform)
                .map_err(|e| format!("\"{name}\": {e}"))?;
            self.out.scales.set(id, scale);
        }
        self.out.parameters.push(id);
        Ok(id)
    }

    /// Makes ready the parameters of a table's exported columns.
    fn table(&mut self, table: &TableDefinition) {
        for column in table.visible() {
            let ColumnValue::Statistic {
                parameter: Some(name),
                ..
            } = &column.value
            else {
                continue;
            };
            if let Err(why) = self.parameter(name) {
                self.out
                    .notes
                    .push(format!("table column \"{}\" has no value: {why}", column.label()));
            }
        }
    }

    fn populations(&mut self) {
        let nodes = &self.sample.populations;
        self.out.population_ids = vec![None; nodes.len()];
        for (i, node) in nodes.iter().enumerate() {
            let rule = match node.parent {
                Some(parent) if self.out.population_ids.get(parent).copied().flatten().is_none() => {
                    Err("its parent was left out".to_owned())
                }
                _ => self.rule(i, node),
            };
            let id = PopulationId(i as u64 + 1);
            let inserted = rule.and_then(|rule| {
                self.out
                    .tree
                    .insert(Population {
                        id,
                        name: node.name.clone(),
                        parent: node.parent.map(|p| PopulationId(p as u64 + 1)),
                        rule,
                    })
                    .map_err(|e| e.to_string())
            });
            match inserted {
                Ok(()) => self.out.population_ids[i] = Some(id),
                Err(why) => self.out.notes.push(format!(
                    "population \"{}\" left out: {why}",
                    self.sample.path(i).join("/")
                )),
            }
        }
    }

    fn rule(&mut self, at: usize, node: &PopulationNode) -> Result<Rule, String> {
        let named = |names: &[String]| -> Result<Vec<PopulationId>, String> {
            if names.is_empty() {
                return Err("it names no population".into());
            }
            names.iter().map(|name| self.dependent(at, name)).collect()
        };
        match &node.kind {
            PopulationKind::Gate(def) => {
                let gate = self.gate(def)?;
                gate.validate().map_err(|e| e.to_string())?;
                Ok(Rule::Gate(gate))
            }
            PopulationKind::Not(names) => match named(names)?.as_slice() {
                [one] => Ok(Rule::Not(*one)),
                more => Err(format!("a NOT gate names {} populations", more.len())),
            },
            PopulationKind::And(names) => Ok(Rule::And(named(names)?)),
            PopulationKind::Or(names) => Ok(Rule::Or(named(names)?)),
            PopulationKind::Other(why) => Err(why.clone()),
        }
    }

    /// The population a boolean gate names. FlowJo writes a path of names;
    /// it is tried as a full path, as a path beside the gate, and as the
    /// end of a path, and must fit exactly one population that comes before
    /// the gate.
    fn dependent(&self, at: usize, name: &str) -> Result<PopulationId, String> {
        let wanted: Vec<&str> = name.split('/').filter(|part| !part.is_empty()).collect();
        let nodes = &self.sample.populations;
        let parent = nodes[at].parent;
        let paths: Vec<Vec<&str>> = (0..nodes.len()).map(|i| self.sample.path(i)).collect();
        let beside: Vec<&str> = parent
            .map(|p| paths[p].clone())
            .unwrap_or_default()
            .into_iter()
            .chain(wanted.iter().copied())
            .collect();
        let tests: [&dyn Fn(usize) -> bool; 3] = [&|i| paths[i] == wanted, &|i| paths[i] == beside, &|i| {
            paths[i].ends_with(&wanted)
        }];
        for test in tests {
            let mut fits = (0..nodes.len()).filter(|&i| i != at && test(i));
            match (fits.next(), fits.next()) {
                (Some(one), None) => {
                    return self.out.population_ids[one]
                        .filter(|_| one < at)
                        .ok_or_else(|| format!("it names \"{name}\", which is not evaluated before it"));
                }
                (Some(_), Some(_)) => {
                    return Err(format!("it names \"{name}\", which fits several populations"));
                }
                _ => {}
            }
        }
        Err(format!("it names \"{name}\", which is not in the sample"))
    }

    fn gate(&mut self, def: &GateDef) -> Result<Gate, String> {
        let interval = |d: &GateDimension| match (d.min, d.max) {
            (Some(min), Some(max)) => Interval::closed(min, max),
            (Some(min), None) => Interval::at_least(min),
            (None, Some(max)) => Interval::below(max),
            (None, None) => Interval::unbounded(),
        };
        let shape = match &def.shape {
            GateShape::Polygon { x, y, vertices } => Shape::Polygon {
                x: self.parameter(x)?,
                y: self.parameter(y)?,
                vertices: vertices.clone(),
            },
            GateShape::Rectangle { dimensions } => match dimensions.as_slice() {
                [one] => Shape::Range {
                    parameter: self.parameter(&one.parameter)?,
                    range: interval(one),
                },
                [x, y] => Shape::Rectangle {
                    x: self.parameter(&x.parameter)?,
                    y: self.parameter(&y.parameter)?,
                    x_range: interval(x),
                    y_range: interval(y),
                },
                other => return Err(format!("a rectangle gate with {} dimensions", other.len())),
            },
            GateShape::Ellipse {
                x, y, foci, distance, ..
            } => Shape::Ellipse {
                x: self.parameter(x)?,
                y: self.parameter(y)?,
                foci: *foci,
                distance: *distance,
            },
            GateShape::Other { element } => return Err(format!("{element} gates are not read yet")),
        };
        let mut gate = Gate::new(shape);
        if let Some(resolution) = def.resolution {
            gate = gate.with_resolution(resolution);
        }
        if !def.events_inside {
            gate = gate.invert();
        }
        Ok(gate)
    }

    fn statistics(&mut self) {
        let sample = self.sample;
        let owners = std::iter::once((None, &sample.statistics)).chain(
            sample
                .populations
                .iter()
                .enumerate()
                .map(|(i, node)| (Some(i), &node.statistics)),
        );
        for (population, list) in owners {
            for (index, def) in list.iter().enumerate() {
                let bound = self.statistic(population, def).and_then(|statistic| {
                    let request = match population {
                        None => StatRequest::of_sample(statistic),
                        Some(p) => StatRequest::of(
                            self.out.population_ids[p].ok_or("its population was left out")?,
                            statistic,
                        ),
                    };
                    Ok(BoundStatistic {
                        population,
                        index,
                        request,
                    })
                });
                match bound {
                    Ok(bound) => self.out.statistics.push(bound),
                    Err(why) => {
                        let owner = population.map(|p| sample.path(p).join("/")).unwrap_or_default();
                        self.out.notes.push(format!(
                            "statistic \"{}\" of \"{owner}\" left out: {why}",
                            def.name
                        ));
                    }
                }
            }
        }
    }

    fn statistic(&mut self, population: Option<usize>, def: &StatisticDef) -> Result<Statistic, String> {
        let kind = statistic_key(&def.name);
        let plain = match kind.as_str() {
            "count" => Some(Statistic::Count),
            "freqofparent" => Some(Statistic::FreqOfParent),
            "freqofgrandparent" => Some(Statistic::FreqOfGrandparent),
            "freqoftotal" => Some(Statistic::FreqOfTotal),
            "freqof" => Some(Statistic::FreqOf(self.ancestor(population, &def.ancestor)?)),
            _ => None,
        };
        if let Some(statistic) = plain {
            return Ok(statistic);
        }
        let on: fn(ParameterId) -> Statistic = match kind.as_str() {
            "mean" => Statistic::Mean,
            "geometricmean" => Statistic::GeometricMean,
            "median" => Statistic::Median,
            "mode" => Statistic::Mode,
            "sd" => Statistic::Sd,
            "cv" => Statistic::Cv,
            "robustsd" => Statistic::RobustSd,
            "robustcv" => Statistic::RobustCv,
            "medianabsdev" => Statistic::MedianAbsDev,
            "medianabsdevpercent" => Statistic::MedianAbsDevPercent,
            "percentile" => {
                let percent = def.percent.ok_or("it gives no percentile")?;
                return Ok(Statistic::Percentile(self.parameter(&def.parameter)?, percent));
            }
            _ => return Err("FlowGo has no statistic of that name".into()),
        };
        Ok(on(self.parameter(&def.parameter)?))
    }

    /// The ancestor a "frequency of" names: the nearest one above the
    /// population with that name.
    fn ancestor(&self, population: Option<usize>, name: &str) -> Result<PopulationId, String> {
        let nodes = &self.sample.populations;
        let mut at = population.and_then(|p| nodes[p].parent);
        while let Some(i) = at {
            if nodes[i].name == name {
                return self.out.population_ids[i].ok_or_else(|| format!("ancestor \"{name}\" was left out"));
            }
            at = nodes[i].parent.filter(|&p| p < i);
        }
        Err(format!("it has no ancestor \"{name}\""))
    }
}

/// FlowJo's name of a statistic, reduced to lower-case letters and digits
/// and without the `fj.stat.` it puts before some: `Freq. of Parent` and
/// `fj.stat.freqofparent` both give `freqofparent`.
pub fn statistic_key(name: &str) -> String {
    let key: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    key.strip_prefix("fjstat").map(str::to_owned).unwrap_or(key)
}
