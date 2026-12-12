//! Preloaded LEGENDplex kit panels: each analyte's name and bead ID, from BioLegend's kit
//! manuals (named per panel). Top standard concentrations vary by kit lot (each kit's
//! certificate of analysis), so a panel loads with 10,000 pg/mL for every analyte for the user
//! to replace; mix-and-match subpanels use the same bead IDs as their full panel.

use serde::Serialize;

use crate::analysis::{Analyte, BeadSet};

/// One preloaded panel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Kit {
    /// Panel name, as BioLegend names it.
    pub name: &'static str,
    /// Catalog numbers of the full kit, where the manual read gave them.
    pub catalog: &'static str,
    /// The manual the bead IDs were read from.
    pub source: &'static str,
    /// Analyte name and bead ID, such as ("IL-6", "A10").
    pub analytes: &'static [(&'static str, &'static str)],
}

/// Top standard loaded for every analyte until the user enters the lot's value.
pub const DEFAULT_TOP: f64 = 10_000.0;

impl Kit {
    /// The panel's analytes, with [`DEFAULT_TOP`] pg/mL as the top standard.
    pub fn analytes(&self) -> Vec<Analyte> {
        self.analytes
            .iter()
            .filter_map(|(name, id)| {
                let (set, n) = id.split_at(1);
                Some(Analyte {
                    name: (*name).to_string(),
                    set: match set {
                        "A" => BeadSet::A,
                        "B" => BeadSet::B,
                        _ => return None,
                    },
                    bead_id: n.parse().ok()?,
                    top_concentration: DEFAULT_TOP,
                    ..Analyte::default()
                })
            })
            .collect()
    }
}

/// Every preloaded panel.
pub const KITS: &[Kit] = &[
    Kit {
        name: "Human Inflammation Panel 1 (13-plex)",
        catalog: "",
        source: "750000393 R4",
        analytes: &[
            ("IL-1β", "A4"),
            ("IFN-α2", "A5"),
            ("IFN-γ", "A6"),
            ("TNF-α", "A7"),
            ("MCP-1", "A8"),
            ("IL-6", "A10"),
            ("IL-8", "B2"),
            ("IL-10", "B3"),
            ("IL-12p70", "B4"),
            ("IL-17A", "B5"),
            ("IL-18", "B6"),
            ("IL-23", "B7"),
            ("IL-33", "B9"),
        ],
    },
    Kit {
        name: "Human Essential Immune Response Panel (13-plex)",
        catalog: "",
        source: "750000549 R2",
        analytes: &[
            ("IL-4", "A4"),
            ("IL-2", "A5"),
            ("CXCL10 (IP-10)", "A6"),
            ("IL-1β", "A7"),
            ("TNF-α", "A8"),
            ("CCL2 (MCP-1)", "A10"),
            ("IL-17A", "B2"),
            ("IL-6", "B3"),
            ("IL-10", "B4"),
            ("IFN-γ", "B5"),
            ("IL-12p70", "B6"),
            ("CXCL8 (IL-8)", "B7"),
            ("Free Active TGF-β1", "B9"),
        ],
    },
    Kit {
        name: "Human Anti-Virus Response Panel 1 V02 (13-plex)",
        catalog: "",
        source: "Hu Anti-Virus Response Panel 1 V02 full kit",
        analytes: &[
            ("IFN-λ1 (IL-29)", "A3"),
            ("IL-1β", "A4"),
            ("IL-6", "A5"),
            ("TNF-α", "A6"),
            ("IP-10", "A7"),
            ("IL-8", "A10"),
            ("IL-12p70", "B2"),
            ("IFN-α2", "B3"),
            ("IFN-λ2/3 (IL-28)", "B4"),
            ("GM-CSF", "B5"),
            ("IFN-β", "B6"),
            ("IL-10", "B7"),
            ("IFN-γ", "B9"),
        ],
    },
    Kit {
        name: "Human Th Cytokine Panel V02 (12-plex)",
        catalog: "741027, 741028",
        source: "75476 R8 (Th mix-and-match V02)",
        analytes: &[
            ("IL-5", "A4"),
            ("IL-13", "A5"),
            ("IL-2", "A6"),
            ("IL-6", "A7"),
            ("IL-9", "A8"),
            ("IL-10", "A10"),
            ("IFN-γ", "B2"),
            ("TNF-α", "B3"),
            ("IL-17A", "B4"),
            ("IL-17F", "B5"),
            ("IL-4", "B6"),
            ("IL-22", "B9"),
        ],
    },
    Kit {
        name: "Human CD8/NK Panel V02 (13-plex)",
        catalog: "741186, 741187",
        source: "Hu CD8 Panel V02 R2",
        analytes: &[
            ("IL-17A", "A3"),
            ("IL-2", "A4"),
            ("IL-4", "A5"),
            ("IL-10", "A6"),
            ("IL-6", "A7"),
            ("TNF-α", "A10"),
            ("sFas", "B2"),
            ("sFasL", "B3"),
            ("IFN-γ", "B4"),
            ("Granzyme A", "B5"),
            ("Granzyme B", "B6"),
            ("Perforin", "B7"),
            ("Granulysin", "B9"),
        ],
    },
    Kit {
        name: "Human Proinflammatory Chemokine Panel 1 (13-plex)",
        catalog: "740984, 740985",
        source: "750000818 R3",
        analytes: &[
            ("IL-8", "A4"),
            ("IP-10", "A5"),
            ("Eotaxin", "A6"),
            ("TARC", "A7"),
            ("MCP-1", "A8"),
            ("RANTES", "A10"),
            ("MIP-1α", "B2"),
            ("MIG", "B3"),
            ("ENA-78", "B4"),
            ("MIP-3α", "B5"),
            ("GROα", "B6"),
            ("I-TAC", "B7"),
            ("MIP-1β", "B9"),
        ],
    },
    Kit {
        name: "Human Cytokine Panel 2 V02 (13-plex)",
        catalog: "741377, 741378",
        source: "Hu Cytokine Panel 2 V2 R1",
        analytes: &[
            ("IFN-α2", "A3"),
            ("TSLP", "A4"),
            ("IL-1α", "A5"),
            ("IL-1β", "A6"),
            ("GM-CSF", "A7"),
            ("IL-11", "A10"),
            ("IL-12p40", "B2"),
            ("IL-12p70", "B3"),
            ("IL-15", "B4"),
            ("IL-18", "B5"),
            ("IL-23", "B6"),
            ("IL-27", "B7"),
            ("IL-33", "B9"),
        ],
    },
    Kit {
        name: "Mouse Inflammation Panel (13-plex)",
        catalog: "740150, 740446",
        source: "76100 R9",
        analytes: &[
            ("IL-23", "A4"),
            ("IL-1α", "A5"),
            ("IFN-γ", "A6"),
            ("TNF-α", "A7"),
            ("MCP-1", "A8"),
            ("IL-12p70", "A10"),
            ("IL-1β", "B2"),
            ("IL-10", "B3"),
            ("IL-6", "B4"),
            ("IL-27", "B5"),
            ("IL-17A", "B6"),
            ("IFN-β", "B7"),
            ("GM-CSF", "B9"),
        ],
    },
    Kit {
        name: "Mouse Th Cytokine Panel V03 (12-plex)",
        catalog: "",
        source: "75466 R9 (Th mix-and-match V03)",
        analytes: &[
            ("IFN-γ", "A4"),
            ("IL-5", "A5"),
            ("TNF-α", "A6"),
            ("IL-2", "A7"),
            ("IL-6", "A8"),
            ("IL-4", "A10"),
            ("IL-10", "B2"),
            ("IL-9", "B3"),
            ("IL-17A", "B4"),
            ("IL-17F", "B5"),
            ("IL-22", "B7"),
            ("IL-13", "B9"),
        ],
    },
    Kit {
        name: "Mouse Anti-Virus Response Panel (13-plex)",
        catalog: "740621, 740622",
        source: "75354 R4",
        analytes: &[
            ("IFN-γ", "A4"),
            ("CXCL1 (KC)", "A5"),
            ("TNF-α", "A6"),
            ("CCL2 (MCP-1)", "A7"),
            ("IL-12p70", "A8"),
            ("CCL5 (RANTES)", "A10"),
            ("IL-1β", "B2"),
            ("CXCL10 (IP-10)", "B3"),
            ("GM-CSF", "B4"),
            ("IL-10", "B5"),
            ("IFN-β", "B6"),
            ("IFN-α", "B7"),
            ("IL-6", "B9"),
        ],
    },
    Kit {
        name: "Mouse Proinflammatory Chemokine Panel (13-plex)",
        catalog: "740007, 740451",
        source: "77678 R6",
        analytes: &[
            ("RANTES", "A4"),
            ("MIP-3α", "A5"),
            ("Eotaxin", "A6"),
            ("TARC", "A7"),
            ("KC", "A8"),
            ("MCP-1", "A10"),
            ("MIG", "B2"),
            ("IP-10", "B3"),
            ("MIP-1α", "B4"),
            ("MIP-1β", "B5"),
            ("BLC", "B6"),
            ("LIX", "B7"),
            ("MDC", "B9"),
        ],
    },
];

/// The panel with this name.
pub fn kit(name: &str) -> Option<&'static Kit> {
    KITS.iter().find(|k| k.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_panel_loads_with_unique_bead_ids() {
        for k in KITS {
            let a = k.analytes();
            assert_eq!(a.len(), k.analytes.len(), "{}", k.name);
            let mut ids: Vec<_> = a.iter().map(|x| (x.set, x.bead_id)).collect();
            ids.sort();
            ids.dedup();
            assert_eq!(ids.len(), a.len(), "{}", k.name);
        }
        assert!(kit("Mouse Inflammation Panel (13-plex)").is_some());
    }
}
