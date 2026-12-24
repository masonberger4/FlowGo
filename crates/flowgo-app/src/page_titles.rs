//! The titles `make_layout` puts above its plots: a text item with the
//! sample's name.
//!
//! A title is an ordinary text on the page, with nothing stored that ties
//! it to its plot. It is known again by its words, which are exactly what
//! [`title`] gives for the plot's sample, or by its place above the plot,
//! when the person wrote other words in it. So a batch can put each page's
//! own sample in it, and a plot that is moved or removed takes it along.

use std::collections::{BTreeMap, BTreeSet};

use flowgo_layout::{Item, ItemKind, PlotItem, TEXT_BOX_PADDING, TextItem};

/// The room above a plot for its title.
pub(crate) const ABOVE: f64 = 24.0;
/// The room right of a plot, which its title may take too.
pub(crate) const RIGHT: f64 = 10.0;
/// The height of a title's letters.
pub(crate) const TITLE: f64 = 8.0;

/// A sample's name as the title of a plot `width` points wide. One that is
/// too long is cut, with the well in front, since the well is often in the
/// part that is lost.
pub(crate) fn title(name: &str, well: Option<&str>, width: f64) -> String {
    let room = ((width + RIGHT) / (TITLE * 0.55)) as usize;
    if name.chars().count() <= room {
        return name.to_owned();
    }
    let text = match well {
        Some(well) => format!("{well}  {name}"),
        None => name.to_owned(),
    };
    text.chars().take(room.saturating_sub(1)).chain(['…']).collect()
}

/// Where the title of a plot stands. A text's words stand inside its box,
/// so the box begins left of them.
pub(crate) fn place(plot: &PlotItem) -> (f64, f64) {
    (plot.x - TEXT_BOX_PADDING, plot.y - ABOVE)
}

/// Whether the text stands where a plot's title does.
fn above(text: &TextItem, plot: &PlotItem) -> bool {
    let (x, y) = place(plot);
    (text.x - x).abs() < 0.5 && (text.y - y).abs() < 0.5
}

/// The title of each plot, by the items' ids: the text at its place, or else
/// one with the words `named` gives for the plot.
pub(crate) fn titles(items: &[Item], named: impl Fn(&PlotItem) -> Option<String>) -> BTreeMap<u64, u64> {
    let texts: Vec<(u64, &TextItem)> = items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Text(text) => Some((item.id, text)),
            ItemKind::Plot(_) => None,
        })
        .collect();
    let mut found = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for by_place in [true, false] {
        for item in items {
            let ItemKind::Plot(plot) = &item.kind else {
                continue;
            };
            if found.contains_key(&item.id) {
                continue;
            }
            let words = if by_place { None } else { named(plot) };
            if let Some((id, _)) = texts.iter().find(|(id, text)| {
                !taken.contains(id)
                    && if by_place {
                        above(text, plot)
                    } else {
                        words.as_ref() == Some(&text.text)
                    }
            }) {
                taken.insert(*id);
                found.insert(item.id, *id);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::title;

    #[test]
    fn a_long_name_is_cut_behind_its_well() {
        assert_eq!(title("A01.fcs", Some("A01"), 90.0), "A01.fcs");
        assert_eq!(title(&"é".repeat(100), None, 34.0), format!("{}…", "é".repeat(9)));
        assert_eq!(title("a long name", Some("A01"), 34.0), "A01  a lo…");
    }
}
