//! Whether a stain's signature has the colour its name promises.
//!
//! A control that is too dim for its stain, or that holds none, still gives
//! a signature: that of whatever else differs between its cells and the
//! unstained ones, such as their own glow or a viability dye. Its shape is
//! that of a real stain, and its controls may well agree on it. What gives
//! it away is its colour. PE shines near 576 nm, so a "PE" that is
//! brightest at 515 nm under the violet laser is not PE.
//!
//! [`Dye::named`] finds a well-known dye in the name of a stain, and
//! [`Dye::misfit`] holds a signature against it. Both keep quiet when they
//! cannot be sure: a name that holds no known dye, or two, or a tandem dye
//! that is not in the list, is not judged, and neither is an instrument
//! whose files do not say which light its detectors collect.
//!
//! The emission maxima are those the makers publish (BD Biosciences "Lasers
//! and dyes", BioLegend "Fluorophore guide", Thermo Fisher "LIVE/DEAD
//! Fixable dead cell stains") and, for a few dyes, the peak channel in
//! Cytek's fluorochrome guide. The limits are FlowGo's own choices.

use crate::auto::Detector;

/// How far, in nanometres, the middle of a detector's band may lie from the
/// dye's emission maximum for the dye to be expected there. Wide, because
/// the detector a dye is brightest in depends on the filters and on how
/// sensitive the detectors are: the makers' own guides give peak channels
/// up to 40 nm away from the maximum.
const NEAR: u16 = 45;

/// The least light a signature must have where its dye is expected, as a
/// part of that in its strongest detector. Just under 1, so that a tie
/// passes. Lower lets a dim stain through whose signature is mostly the
/// cells' own glow: on two real plates that gave 0.74 and 0.81, and values
/// more than twice too high.
const ENOUGH: f64 = 0.9;

/// A laser, by the colour of its light.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Laser {
    Ultraviolet,
    Violet,
    Blue,
    Yellow,
    Red,
}
use Laser::{Blue, Red, Ultraviolet, Violet, Yellow};

impl Laser {
    /// The laser of this wavelength in nanometres.
    fn of(wavelength: u16) -> Option<Laser> {
        match wavelength {
            320..=385 => Some(Ultraviolet),
            395..=425 => Some(Violet),
            460..=515 => Some(Blue),
            525..=594 => Some(Yellow),
            620..=660 => Some(Red),
            _ => None,
        }
    }
}

/// A dye whose colour is known.
#[derive(Debug, PartialEq, Eq)]
pub struct Dye {
    /// Its usual name, such as "PE-Cy7".
    pub name: &'static str,
    /// Its emission maximum in nanometres.
    pub emission: u16,
    /// The lasers it is measured with, the best one first.
    lasers: &'static [Laser],
    /// Its names as [`folded`] leaves them.
    names: &'static [&'static str],
}

const fn dye(
    name: &'static str,
    emission: u16,
    lasers: &'static [Laser],
    names: &'static [&'static str],
) -> Dye {
    Dye {
        name,
        emission,
        lasers,
        names,
    }
}

const UV: &[Laser] = &[Ultraviolet, Violet];
const V: &[Laser] = &[Violet, Ultraviolet];
/// Violet dyes that the yellow or red laser excites too.
const VR: &[Laser] = &[Violet, Ultraviolet, Yellow, Red];
const B: &[Laser] = &[Blue];
const BV: &[Laser] = &[Blue, Violet, Ultraviolet];
const Y: &[Laser] = &[Yellow, Blue];
const YR: &[Laser] = &[Yellow, Blue, Red];
const R: &[Laser] = &[Red];
const RY: &[Laser] = &[Red, Yellow];

static DYES: &[Dye] = &[
    dye("BUV395", 395, UV, &["buv395"]),
    dye("BUV496", 496, UV, &["buv496"]),
    dye("BUV563", 564, &[Ultraviolet, Violet, Yellow, Blue], &["buv563"]),
    dye("BUV615", 615, &[Ultraviolet, Violet, Yellow, Blue], &["buv615"]),
    dye("BUV661", 660, &[Ultraviolet, Violet, Red, Yellow], &["buv661"]),
    dye("BUV737", 735, &[Ultraviolet, Violet, Red, Yellow], &["buv737"]),
    dye("BUV805", 803, &[Ultraviolet, Violet, Red, Yellow], &["buv805"]),
    dye("BV421", 423, V, &["bv421"]),
    dye("V450", 450, V, &["v450", "bdv450"]),
    dye("eFluor 450", 455, V, &["ef450"]),
    dye("Pacific Blue", 455, V, &["pacificblue", "pacblue"]),
    dye("BV480", 479, V, &["bv480"]),
    dye("V500", 499, V, &["v500"]),
    dye("BV510", 512, V, &["bv510"]),
    dye("BV570", 573, VR, &["bv570"]),
    dye("BV605", 605, VR, &["bv605"]),
    dye("BV650", 649, VR, &["bv650"]),
    dye("BV711", 713, VR, &["bv711"]),
    dye("BV750", 754, VR, &["bv750"]),
    dye("BV785", 786, VR, &["bv785", "bv786"]),
    dye("BB515", 515, B, &["bb515"]),
    dye("Alexa Fluor 488", 519, B, &["af488"]),
    dye("FITC", 520, B, &["fitc"]),
    dye("RB545", 545, B, &["rb545"]),
    dye("RB613", 613, B, &["rb613"]),
    dye("RB670", 670, BV, &["rb670"]),
    dye("PerCP", 675, BV, &["percp"]),
    dye("PerCP-Cy5.5", 690, BV, &["percpcy55"]),
    dye("BB700", 695, BV, &["bb700"]),
    dye("RB705", 707, BV, &["rb705"]),
    dye("PerCP-eFluor 710", 710, BV, &["percpef710"]),
    dye("RB744", 746, BV, &["rb744"]),
    dye("RB780", 781, BV, &["rb780"]),
    dye("PE", 576, Y, &["pe", "rpe", "phycoerythrin", "rphycoerythrin"]),
    dye("RY586", 586, Y, &["ry586"]),
    dye("RY610", 610, Y, &["ry610"]),
    dye("PE-Dazzle 594", 612, Y, &["pedazzle594", "pedazzle"]),
    dye("PE-CF594", 615, Y, &["pecf594"]),
    dye("PE-Texas Red", 615, Y, &["petexasred", "petxred", "ecd"]),
    dye("PE-eFluor 610", 612, Y, &["peef610"]),
    dye("PE-Fire 640", 639, YR, &["pefire640"]),
    dye("RY655", 654, YR, &["ry655"]),
    dye("PE-Cy5", 670, YR, &["pecy5"]),
    dye("PE-Cy5.5", 695, YR, &["pecy55"]),
    dye("PE-Fire 700", 695, YR, &["pefire700"]),
    dye("RY703", 703, YR, &["ry703"]),
    dye("RY743", 743, YR, &["ry743"]),
    dye("RY775", 775, YR, &["ry775"]),
    dye("PE-Cy7", 778, YR, &["pecy7"]),
    dye("PE-Fire 810", 806, YR, &["pefire810"]),
    dye("APC", 660, RY, &["apc", "allophycocyanin"]),
    dye("Alexa Fluor 647", 668, RY, &["af647"]),
    dye("RR688", 688, R, &["rr688"]),
    dye("APC-R700", 706, RY, &["apcr700"]),
    dye("R718", 718, R, &["r718", "red718"]),
    dye("Alexa Fluor 700", 719, R, &["af700"]),
    dye("APC-Fire 750", 774, RY, &["apcfire750"]),
    dye("APC-Cy7", 778, RY, &["apccy7"]),
    dye("APC-eFluor 780", 780, RY, &["apcef780"]),
    dye("APC-H7", 782, RY, &["apch7"]),
    dye("APC-Fire 810", 807, RY, &["apcfire810"]),
    dye("Zombie UV", 459, UV, &["zombieuv"]),
    dye("Zombie Violet", 423, V, &["zombieviolet"]),
    dye("Zombie Aqua", 516, V, &["zombieaqua"]),
    dye("Zombie Yellow", 572, V, &["zombieyellow"]),
    dye("Zombie Green", 515, B, &["zombiegreen"]),
    dye("Zombie Red", 624, Y, &["zombiered"]),
    dye("Zombie NIR", 746, R, &["zombienir"]),
    dye("LIVE/DEAD Blue", 450, UV, &["fixableblue", "livedeadblue"]),
    dye("LIVE/DEAD Violet", 451, V, &["fixableviolet", "livedeadviolet"]),
    dye("LIVE/DEAD Aqua", 526, V, &["fixableaqua", "livedeadaqua"]),
    dye("LIVE/DEAD Yellow", 575, V, &["fixableyellow", "livedeadyellow"]),
    dye("LIVE/DEAD Green", 520, B, &["fixablegreen", "livedeadgreen"]),
    dye("LIVE/DEAD Red", 615, Y, &["fixablered", "livedeadred"]),
    dye("LIVE/DEAD Far Red", 665, RY, &["fixablefarred", "livedeadfarred"]),
    dye(
        "LIVE/DEAD Near-IR",
        777,
        R,
        &["fixablenearir", "fixablenir", "livedeadnearir", "livedeadnir"],
    ),
];

/// What follows a dye's name when the two together are another dye, such as
/// a tandem that is not in the list.
const PARTNERS: [&str; 14] = [
    "cy", "fire", "dazzle", "af", "cf", "vio", "texas", "ef", "atto", "dy", "spark", "tandem", "r", "h",
];

/// The words of a name run together, with the long forms of the makers'
/// names cut short: "Brilliant Violet 421" and "BV-421" are both "bv421".
fn folded(words: &[&str]) -> String {
    let mut text = words.concat();
    for (long, short) in [
        ("brilliantultraviolet", "buv"),
        ("brilliantviolet", "bv"),
        ("brilliantblue", "bb"),
        ("alexafluor", "af"),
        ("alexa", "af"),
        ("efluor", "ef"),
        ("cyanine", "cy"),
        ("nearinfrared", "nearir"),
    ] {
        text = text.replace(long, short);
    }
    text
}

impl Dye {
    /// The dye a stain's name speaks of: "CD3 PE-Cy7" speaks of PE-Cy7.
    /// `None` when it holds none that is known, or more than one, or what
    /// looks like a relative of a known one.
    pub fn named(stain: &str) -> Option<&'static Dye> {
        let (found, unknown) = Dye::all_named(stain);
        match found.as_slice() {
            [dye] if !unknown => Some(dye),
            _ => None,
        }
    }

    /// Every known dye a text speaks of, each once, and whether it also
    /// holds what looks like a relative of a known one, which is left out.
    pub fn all_named(stain: &str) -> (Vec<&'static Dye>, bool) {
        let low = stain.to_lowercase();
        let words: Vec<&str> = low
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let mut found: Vec<&'static Dye> = Vec::new();
        let mut unknown = false;
        let mut at = 0;
        while at < words.len() {
            // The longest run of words from here that is a dye's name.
            let longest = (at + 1..=words.len().min(at + 6)).rev().find_map(|end| {
                let name = folded(&words[at..end]);
                let dye = DYES.iter().find(|dye| dye.names.contains(&name.as_str()))?;
                Some((end, dye))
            });
            let Some((end, dye)) = longest else {
                at += 1;
                continue;
            };
            if let Some(next) = words.get(end) {
                let number = next.len() >= 3 && next.chars().all(|c| c.is_ascii_digit());
                let next = folded(&[next]);
                let partner = PARTNERS.iter().any(|partner| {
                    next.strip_prefix(partner).is_some_and(|rest| {
                        (partner.len() > 1 || !rest.is_empty()) && rest.chars().all(|c| c.is_ascii_digit())
                    })
                });
                if number || partner {
                    unknown = true;
                    at = end;
                    continue;
                }
            }
            if !found.contains(&dye) {
                found.push(dye);
            }
            at = end;
        }
        (found, unknown)
    }

    /// Whether it is a dye that tells dead cells from live ones.
    pub fn viability(&self) -> bool {
        self.name.starts_with("Zombie") || self.name.starts_with("LIVE/DEAD")
    }

    /// Whether the dye is expected to shine in a detector.
    fn expected_in(&self, detector: &Detector) -> bool {
        let Some(light) = detector.light else {
            return false;
        };
        light.emission.abs_diff(self.emission) <= NEAR
            && match light.laser.map(Laser::of) {
                Some(Some(laser)) => self.lasers.contains(&laser),
                // A laser this list does not know.
                Some(None) => false,
                None => true,
            }
    }

    /// The detector in which the dye should be brightest, as a position:
    /// the one nearest to its emission maximum, under the best laser there
    /// is. `None` when the detectors do not say what light they collect or
    /// none is made for this dye.
    pub fn home(&self, detectors: &[Detector]) -> Option<usize> {
        let rank = |at: usize| {
            let light = detectors[at].light?;
            let laser = light
                .laser
                .and_then(Laser::of)
                .and_then(|laser| self.lasers.iter().position(|known| *known == laser))
                .unwrap_or(0);
            Some((laser, light.emission.abs_diff(self.emission)))
        };
        (0..detectors.len())
            .filter(|at| self.expected_in(&detectors[*at]))
            .min_by_key(|at| rank(*at))
    }

    /// The detector a signature is strongest in, when the dye cannot be
    /// what shines there: there is clearly less light where the dye is
    /// expected. `None` when the colour fits or cannot be judged.
    pub fn misfit(&self, signature: &[f64], detectors: &[Detector]) -> Option<usize> {
        let peak = (0..signature.len().min(detectors.len()))
            .max_by(|a, b| signature[*a].total_cmp(&signature[*b]).then(b.cmp(a)))?;
        // Without a word on the light of the strongest detector nothing can
        // be said against it.
        detectors[peak].light?;
        let own = signature
            .iter()
            .zip(detectors)
            .filter(|(_, detector)| self.expected_in(detector))
            .map(|(light, _)| *light)
            .fold(None, |most: Option<f64>, light| {
                Some(most.map_or(light, |most| most.max(light)))
            })?;
        (own < ENOUGH * signature[peak]).then_some(peak)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto::Light;

    fn name(stain: &str) -> Option<&'static str> {
        Dye::named(stain).map(|dye| dye.name)
    }

    /// Detectors of a violet and a blue laser, each at these wavelengths.
    fn detectors() -> Vec<Detector> {
        let mut all = Vec::new();
        for laser in [405, 488] {
            for emission in [450, 515, 576, 675, 780] {
                let mut detector = Detector::new(format!("{laser}/{emission}"));
                detector.light = Some(Light {
                    laser: Some(laser),
                    emission,
                });
                all.push(detector);
            }
        }
        all
    }

    #[test]
    fn dyes_are_found_in_the_names_of_stains() {
        for (stain, dye) in [
            ("PE", "PE"),
            ("CD3 PE", "PE"),
            ("pe isotype 2", "PE"),
            ("PE (R-phycoerythrin)", "PE"),
            ("CD8-PE-Cy7", "PE-Cy7"),
            ("PE/Cyanine7", "PE-Cy7"),
            ("PE-Cy5", "PE-Cy5"),
            ("PE-Cy5.5", "PE-Cy5.5"),
            ("PerCP-Cy5.5 CD4", "PerCP-Cy5.5"),
            ("Brilliant Violet 421", "BV421"),
            ("BV421_CD19", "BV421"),
            ("Alexa Fluor 647", "Alexa Fluor 647"),
            ("LIVE/DEAD Fixable Near-IR", "LIVE/DEAD Near-IR"),
            ("Zombie Aqua", "Zombie Aqua"),
        ] {
            assert_eq!(name(stain), Some(dye), "{stain}");
        }
    }

    #[test]
    fn names_that_leave_a_doubt_are_not_judged() {
        for stain in [
            "",
            "Live/Dead",
            "Pellet",
            "Peptide",
            "FITC PE",
            "PE-Cy9",
            "PE-Vio 770",
            "PE-Alexa Fluor 750",
            "APC-Cy5.5",
            "APC-R7",
            "PE 594",
        ] {
            assert_eq!(name(stain), None, "{stain}");
        }
    }

    #[test]
    fn every_name_in_the_list_finds_its_own_dye() {
        for dye in DYES {
            for own in dye.names {
                assert_eq!(name(own), Some(dye.name), "{own}");
            }
            assert_eq!(name(dye.name), Some(dye.name));
        }
    }

    #[test]
    fn a_signature_is_held_against_the_dye() {
        let all = detectors();
        let pe = Dye::named("PE").unwrap();
        assert_eq!(pe.home(&all), Some(7));
        assert_eq!(
            pe.misfit(&[0.0, 0.0, 0.2, 0.0, 0.0, 0.0, 0.1, 1.0, 0.2, 0.0], &all),
            None
        );
        // The glow of cells, with some of the stain and without.
        let glow = [0.8, 1.0, 0.3, 0.1, 0.0, 0.1, 0.4, 0.74, 0.1, 0.0];
        assert_eq!(pe.misfit(&glow, &all), Some(1));
        // The right wavelength under a laser that does not excite it.
        assert_eq!(
            pe.misfit(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.0, 0.0], &all),
            Some(2)
        );
    }

    #[test]
    fn nothing_is_said_without_wavelengths_or_a_detector_for_the_dye() {
        let pe = Dye::named("PE").unwrap();
        let bare = vec![Detector::new("B1-A"), Detector::new("B2-A")];
        assert_eq!(pe.home(&bare), None);
        assert_eq!(pe.misfit(&[1.0, 0.0], &bare), None);
        let violet = &detectors()[..5];
        assert_eq!(pe.home(violet), None);
        assert_eq!(pe.misfit(&[1.0, 0.5, 0.0, 0.0, 0.0], violet), None);
    }
}
