//! Layouts carried by workspace templates.
//!
//! A layout's layers name samples, and a template has none. So a template
//! keeps each layout in a form that names no sample: every layer names a
//! role instead, and its population by the path of names from the top of
//! the gating tree, such as `Cells / Live / CD4+`. A role is one of the
//! samples the layout showed, and remembers the first live group that held
//! that sample, if any.
//!
//! Starting a workspace from the template copies these waiting layouts.
//! When samples are added, in the same step of undo as the samples, each
//! waiting layout is placed: every role takes a sample of its group (or any
//! sample, for a role with no group) that has every population its layers
//! show, a different sample for each role while there are enough, and the
//! layout becomes an ordinary layout. A layout whose roles cannot all be
//! filled yet keeps waiting for later samples. A batch then repeats the
//! placed layout over a group as for any other layout.
//!
//! Unverified against FlowJo: FlowJo's templates keep layouts, but how
//! FlowJo picks the samples a template layout shows has not been checked.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use flowgo_analysis::{POPULATION_KIND, StoredPopulation, parse_population_key};
use flowgo_journal::{Command, CommandError, Edit, WorkspaceFile};
use flowgo_layout::{ItemKind, Layer, LayoutRecord};
use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::groups::{GROUP_KIND, GroupRecord};
use crate::layout::LAYOUT_KIND;
use crate::sample::{SAMPLE_KIND, SampleRecord};

/// The journal kind of a layout waiting in a template for samples.
pub(crate) const TEMPLATE_LAYOUT_KIND: &str = "template_layout";

/// A layout that names no sample.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TemplateLayout {
    /// The version of this form.
    pub v: u32,
    /// The layout. Each layer's `sample` is the index of its role in
    /// [`roles`](Self::roles), and its `population` is not used.
    pub layout: LayoutRecord,
    /// The samples the layout showed, in the order they first appear.
    pub roles: Vec<Role>,
    /// For each layer, in page order: the names from the top of the tree
    /// to its population, or nothing for all events.
    pub paths: Vec<Vec<String>>,
}

/// One sample a template layout shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Role {
    /// The live group the sample was in, whose samples can take its place.
    #[serde(default)]
    pub group: Option<u64>,
}

/// The layers of a layout in page order.
fn layers_mut(layout: &mut LayoutRecord) -> impl Iterator<Item = &mut Layer> {
    layout
        .items
        .iter_mut()
        .filter_map(|item| match &mut item.kind {
            ItemKind::Plot(plot) => Some(plot),
            ItemKind::Text(_) => None,
        })
        .flat_map(|plot| plot.layers.iter_mut())
}

/// The names and parents of one sample's populations.
type Tree = HashMap<u64, (String, Option<u64>)>;

/// The names from the top of the tree down to `id`.
fn name_path(tree: &Tree, id: u64) -> Option<Vec<String>> {
    let mut path = Vec::new();
    let mut at = Some(id);
    while let Some(id) = at {
        let (name, parent) = tree.get(&id)?;
        path.push(name.clone());
        at = *parent;
        if path.len() > tree.len() {
            return None;
        }
    }
    path.reverse();
    Some(path)
}

/// Whether a group gathers samples by its rules, so that a role can name it.
fn by_rule(group: &GroupRecord) -> bool {
    group.live && !group.criteria.is_empty()
}

/// The template form of a layout of a workspace, or `None` when no layer
/// can be kept.
///
/// `groups` are the groups as the template keeps them, without the samples
/// put in by hand. A layer whose sample or population is gone is dropped.
fn to_template(
    mut layout: LayoutRecord,
    samples: &BTreeMap<u64, SampleRecord>,
    trees: &HashMap<u64, Tree>,
    groups: &BTreeMap<u64, GroupRecord>,
) -> Option<TemplateLayout> {
    let mut roles = Vec::new();
    let mut role_of: HashMap<u64, usize> = HashMap::new();
    let mut paths = Vec::new();
    let empty = Tree::new();
    for item in &mut layout.items {
        let ItemKind::Plot(plot) = &mut item.kind else {
            continue;
        };
        plot.layers.retain_mut(|layer| {
            let Some(sample) = samples.get(&layer.sample) else {
                return false;
            };
            let path = match layer.population {
                None => Vec::new(),
                Some(population) => match name_path(trees.get(&layer.sample).unwrap_or(&empty), population) {
                    Some(path) => path,
                    None => return false,
                },
            };
            let role = *role_of.entry(layer.sample).or_insert_with(|| {
                let group = groups
                    .iter()
                    .find(|(_, group)| by_rule(group) && group.holds(layer.sample, sample))
                    .map(|(id, _)| *id);
                roles.push(Role { group });
                roles.len() - 1
            });
            layer.sample = role as u64;
            layer.population = None;
            paths.push(path);
            true
        });
    }
    (!paths.is_empty()).then_some(TemplateLayout {
        v: 1,
        layout,
        roles,
        paths,
    })
}

/// What a template keeps of a workspace's layouts: one record of
/// [`TEMPLATE_LAYOUT_KIND`] for each layout with a layer left, under the
/// layout's own id, and the waiting layouts the workspace already holds.
///
/// `groups` are the groups as the template keeps them.
pub(crate) fn template_layouts(
    file: &WorkspaceFile,
    groups: &BTreeMap<u64, GroupRecord>,
) -> Result<Vec<(String, Vec<u8>)>, AppError> {
    let mut layouts = Vec::new();
    file.for_each(LAYOUT_KIND, |id, bytes| {
        if let Ok(layout) = serde_json::from_slice::<LayoutRecord>(bytes) {
            layouts.push((id.to_owned(), layout));
        }
    })?;
    let mut records = Vec::new();
    file.for_each(TEMPLATE_LAYOUT_KIND, |id, bytes| {
        records.push((id.to_owned(), bytes.to_vec()));
    })?;
    if layouts.is_empty() {
        return Ok(records);
    }

    let shown: BTreeSet<u64> = layouts
        .iter_mut()
        .flat_map(|(_, layout)| layers_mut(layout).map(|layer| layer.sample).collect::<Vec<_>>())
        .collect();
    let mut samples = BTreeMap::new();
    file.for_each(SAMPLE_KIND, |id, bytes| {
        if let Ok(number) = id.parse::<u64>()
            && shown.contains(&number)
            && let Ok(sample) = serde_json::from_slice::<SampleRecord>(bytes)
        {
            samples.insert(number, sample);
        }
    })?;
    let mut trees: HashMap<u64, Tree> = HashMap::new();
    file.for_each(POPULATION_KIND, |id, bytes| {
        let Some((tree, population)) = parse_population_key(id) else {
            return;
        };
        let Ok(sample) = tree.parse::<u64>() else {
            return;
        };
        if !samples.contains_key(&sample) {
            return;
        }
        if let Ok(stored) = StoredPopulation::from_bytes(bytes) {
            trees
                .entry(sample)
                .or_default()
                .insert(population.0, (stored.name, stored.parent.map(|parent| parent.0)));
        }
    })?;

    for (id, layout) in layouts {
        if let Some(waiting) = to_template(layout, &samples, &trees, groups) {
            records.push((id, serde_json::to_vec(&waiting)?));
        }
    }
    Ok(records)
}

/// Places the waiting layouts of a workspace on its samples where it can:
/// see the module's notes. It goes after the commands that add samples and
/// join them to their groups, in the same step.
pub(crate) struct PlaceTemplateLayouts;

impl Command for PlaceTemplateLayouts {
    fn kind(&self) -> &str {
        "layout.place"
    }

    fn label(&self) -> String {
        "Place template layouts".to_owned()
    }

    fn apply(&self, edit: &mut Edit<'_>) -> Result<(), CommandError> {
        let waiting = edit.ids(TEMPLATE_LAYOUT_KIND)?;
        if waiting.is_empty() {
            return Ok(());
        }
        let mut samples = BTreeMap::new();
        for id in edit.ids(SAMPLE_KIND)? {
            if let (Ok(number), Some(bytes)) = (id.parse::<u64>(), edit.get(SAMPLE_KIND, &id)?) {
                samples.insert(number, serde_json::from_slice::<SampleRecord>(&bytes)?);
            }
        }
        if samples.is_empty() {
            return Ok(());
        }
        let mut groups = BTreeMap::new();
        for id in edit.ids(GROUP_KIND)? {
            if let (Ok(number), Some(bytes)) = (id.parse::<u64>(), edit.get(GROUP_KIND, &id)?) {
                groups.insert(number, serde_json::from_slice::<GroupRecord>(&bytes)?);
            }
        }
        let mut trees: HashMap<u64, Tree> = HashMap::new();
        for id in edit.ids(POPULATION_KIND)? {
            let Some((tree, population)) = parse_population_key(&id) else {
                continue;
            };
            let Ok(sample) = tree.parse::<u64>() else {
                continue;
            };
            if !samples.contains_key(&sample) {
                continue;
            }
            if let Some(bytes) = edit.get(POPULATION_KIND, &id)? {
                let stored = StoredPopulation::from_bytes(&bytes)?;
                trees
                    .entry(sample)
                    .or_default()
                    .insert(population.0, (stored.name, stored.parent.map(|parent| parent.0)));
            }
        }
        // Each sample's populations by their path of names.
        let found: HashMap<u64, HashMap<Vec<String>, u64>> = trees
            .iter()
            .map(|(sample, tree)| {
                let by_path = tree
                    .keys()
                    .filter_map(|id| Some((name_path(tree, *id)?, *id)))
                    .collect();
                (*sample, by_path)
            })
            .collect();
        let none = HashMap::new();

        for id in waiting {
            let Some(bytes) = edit.get(TEMPLATE_LAYOUT_KIND, &id)? else {
                continue;
            };
            let waiting: TemplateLayout = serde_json::from_slice(&bytes)?;
            let Some(placed) = place(waiting, &samples, &groups, |sample| {
                found.get(&sample).unwrap_or(&none)
            }) else {
                continue;
            };
            edit.put(LAYOUT_KIND, &id, &serde_json::to_vec(&placed)?)?;
            edit.delete(TEMPLATE_LAYOUT_KIND, &id)?;
        }
        Ok(())
    }
}

/// The layout with a sample for every role, or `None` while a role has no
/// sample that can take it.
fn place<'a>(
    mut waiting: TemplateLayout,
    samples: &BTreeMap<u64, SampleRecord>,
    groups: &BTreeMap<u64, GroupRecord>,
    found: impl Fn(u64) -> &'a HashMap<Vec<String>, u64>,
) -> Option<LayoutRecord> {
    // The paths each role's layers need.
    let mut needs: Vec<Vec<&Vec<String>>> = vec![Vec::new(); waiting.roles.len()];
    let mut roles_of_layers = Vec::new();
    for layer in layers_mut(&mut waiting.layout) {
        roles_of_layers.push(usize::try_from(layer.sample).ok()?);
    }
    if roles_of_layers.len() != waiting.paths.len() {
        return None;
    }
    for (role, path) in roles_of_layers.iter().zip(&waiting.paths) {
        needs.get_mut(*role)?.push(path);
    }

    let mut chosen = Vec::with_capacity(waiting.roles.len());
    let mut used = BTreeSet::new();
    for (role, needed) in waiting.roles.iter().zip(&needs) {
        let candidates: Vec<u64> = samples
            .iter()
            .filter(|(id, sample)| match role.group {
                None => true,
                Some(group) => groups.get(&group).is_some_and(|group| group.holds(**id, sample)),
            })
            .filter(|(id, _)| {
                let paths = found(**id);
                needed
                    .iter()
                    .all(|path| path.is_empty() || paths.contains_key(*path))
            })
            .map(|(id, _)| *id)
            .collect();
        let pick = candidates
            .iter()
            .find(|id| !used.contains(*id))
            .or_else(|| candidates.first())
            .copied()?;
        used.insert(pick);
        chosen.push(pick);
    }

    let paths = std::mem::take(&mut waiting.paths);
    for ((layer, role), path) in layers_mut(&mut waiting.layout).zip(roles_of_layers).zip(paths) {
        let sample = chosen[role];
        layer.sample = sample;
        layer.population = if path.is_empty() {
            None
        } else {
            Some(*found(sample).get(&path)?)
        };
    }
    Some(waiting.layout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_path_runs_from_the_top() {
        let tree: Tree = [
            (1, ("Cells".to_owned(), None)),
            (2, ("Live".to_owned(), Some(1))),
            (3, ("CD4".to_owned(), Some(2))),
        ]
        .into_iter()
        .collect();
        assert_eq!(name_path(&tree, 3).unwrap(), ["Cells", "Live", "CD4"]);
        assert_eq!(name_path(&tree, 9), None);
        let looped: Tree = [(1, ("A".to_owned(), Some(2))), (2, ("B".to_owned(), Some(1)))]
            .into_iter()
            .collect();
        assert_eq!(name_path(&looped, 1), None);
    }
}
