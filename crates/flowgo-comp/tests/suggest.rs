//! Which samples look like controls, on made-up plates.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use flowgo_comp::autofluor::UnstainedEvents;
use flowgo_comp::suggest::{Colour, Doubt, Suggestion, suggest};

const DETECTORS: usize = 24;

/// Repeatable random numbers.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (((z ^ (z >> 31)) >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    fn normal(&mut self) -> f64 {
        (-2.0 * self.unit().ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos()
    }
}

/// Light that is brightest in one detector and trails off behind it.
fn light(peak: f64, width: f64) -> Vec<f64> {
    (0..DETECTORS)
        .map(|j| {
            let off = j as f64 - peak;
            let tail = if off > 0.0 { 0.25 * (-off / 3.0).exp() } else { 0.0 };
            (-(off / width).powi(2) / 2.0).exp() + tail
        })
        .collect()
}

/// A stain in a well: its light, how bright it is and in how many cells.
type Stain = (Vec<f64>, f64, f64);

/// The cells of one well. Their glow is a mixture of two colours that
/// differs from well to well and from cell to cell.
fn well(rng: &mut Rng, stains: &[Stain], cells: usize) -> UnstainedEvents {
    let glow = [light(5.0, 4.0), light(12.0, 5.0)];
    let kind = 0.25 + 0.1 * rng.normal();
    let mut columns = vec![Vec::new(); DETECTORS];
    for _ in 0..cells {
        let own = (300.0f64.ln() + 0.4 * rng.normal()).exp();
        let part = (kind + 0.08 * rng.normal()).clamp(0.0, 1.0);
        let mut clean: Vec<f64> = (0..DETECTORS)
            .map(|j| own * ((1.0 - part) * glow[0][j] + part * glow[1][j]))
            .collect();
        for (dye, bright, share) in stains {
            if rng.unit() < *share {
                let amount = bright * (0.5 * rng.normal()).exp();
                clean.iter_mut().zip(dye).for_each(|(c, d)| *c += amount * d);
            }
        }
        for (column, clean) in columns.iter_mut().zip(clean) {
            column.push(clean + (12.0 + clean.sqrt() + 0.01 * clean) * rng.normal());
        }
    }
    let names: Vec<String> = (1..=DETECTORS).map(|j| format!("D{j}-A")).collect();
    let mut events = UnstainedEvents::new(&names).unwrap();
    events
        .push(&columns.iter().map(Vec::as_slice).collect::<Vec<&[f64]>>())
        .unwrap();
    events
}

/// A plate of twelve wells a row.
fn plate(seed: u64, wells: &[Vec<Stain>]) -> (Vec<UnstainedEvents>, Vec<Vec<String>>) {
    let mut rng = Rng(seed);
    wells
        .iter()
        .enumerate()
        .map(|(at, stains)| {
            (
                well(&mut rng, stains, 800),
                vec![format!("row {}", at / 12), format!("column {}", at % 12)],
            )
        })
        .unzip()
}

fn look(seed: u64, wells: &[Vec<Stain>]) -> Suggestion {
    let (cells, lines) = plate(seed, wells);
    suggest(&cells, &lines).unwrap()
}

fn members(colour: &Colour) -> Vec<usize> {
    colour.samples.iter().map(|one| one.sample).collect()
}

fn green() -> Stain {
    (light(9.0, 0.8), 3_000.0, 0.6)
}

fn red() -> Stain {
    (light(19.0, 0.8), 3_000.0, 0.5)
}

#[test]
fn a_stain_and_the_wells_without_it_are_found() {
    // The second row and the last six wells have the stain.
    let wells: Vec<Vec<Stain>> = (0..36)
        .map(|at| {
            if (12..24).contains(&at) || at >= 30 {
                vec![green()]
            } else {
                vec![]
            }
        })
        .collect();
    let stained: Vec<usize> = (12..24).chain(30..36).collect();
    let plain: Vec<usize> = (0..12).chain(24..30).collect();
    let found = look(1, &wells);
    assert_eq!(found.doubt, None);
    assert_eq!(found.colours.len(), 1);
    assert_eq!(found.colours[0].detector, 9);
    assert_eq!(members(&found.colours[0]), stained);
    assert_eq!(found.colours[0].controls().len(), stained.len());
    assert!(
        found.plain.iter().all(|at| plain.contains(at)),
        "{:?}",
        found.plain
    );
    assert!(found.plain.len() >= 12, "{:?}", found.plain);

    // Without the places of the wells the light alone does it.
    let (cells, _) = plate(1, &wells);
    let found = suggest(&cells, &vec![Vec::new(); cells.len()]).unwrap();
    assert_eq!(members(&found.colours[0]), stained);
    assert!(
        found.plain.iter().all(|at| plain.contains(at)),
        "{:?}",
        found.plain
    );
}

#[test]
fn a_well_with_two_stains_is_no_control_while_others_have_one() {
    // Rows: none, green, red, both.
    let wells: Vec<Vec<Stain>> = (0..48)
        .map(|at| match at / 12 {
            0 => vec![],
            1 => vec![green()],
            2 => vec![red()],
            _ => vec![(light(9.0, 0.8), 9_000.0, 0.8), red()],
        })
        .collect();
    let found = look(2, &wells);
    assert_eq!(found.doubt, None, "{found:?}");
    assert!(found.plain.iter().all(|at| *at < 12), "{:?}", found.plain);
    assert!(!found.plain.is_empty());
    for (detector, row) in [(9, 12..24), (19, 24..36)] {
        let colour = found.colours.iter().find(|c| c.detector == detector).unwrap();
        let controls: Vec<usize> = colour.controls().iter().map(|one| one.sample).collect();
        assert!(!controls.is_empty());
        assert!(
            controls.iter().all(|at| row.contains(at)),
            "{detector}: {controls:?}"
        );
    }
}

#[test]
fn a_plate_without_a_difference_gives_nothing() {
    for (seed, wells) in [(3, vec![vec![]; 24]), (4, vec![vec![green()]; 24])] {
        let found = look(seed, &wells);
        assert_eq!(found.doubt, Some(Doubt::NoColour), "{found:?}");
        assert!(found.plain.is_empty() && found.colours.is_empty());
    }
}

#[test]
fn samples_with_a_whole_panel_are_refused() {
    let panel: Vec<Stain> = (0..6)
        .map(|s| (light(2.0 + 3.5 * f64::from(s), 0.8), 4_000.0, 0.6))
        .collect();
    // Six unstained wells, one control for each stain, then the samples.
    let wells: Vec<Vec<Stain>> = (0..72)
        .map(|at| match at {
            0..6 => vec![],
            6..12 => vec![panel[at - 6].clone()],
            _ => panel
                .iter()
                .map(|(dye, bright, _)| (dye.clone(), *bright, 0.4))
                .collect(),
        })
        .collect();
    let found = look(5, &wells);
    assert_eq!(found.doubt, Some(Doubt::SeveralStains));
    assert!(found.plain.is_empty() && found.colours.is_empty());
    // The controls are among those that need few colours.
    assert_eq!(found.simple, (0..12).collect::<Vec<usize>>());
}

#[test]
fn empty_wells_and_too_little_to_compare_are_said() {
    let mut rng = Rng(6);
    let wells: Vec<UnstainedEvents> = (0..24)
        .map(|at| match at {
            0 => well(&mut rng, &[green()], 40),
            1..12 => well(&mut rng, &[], 800),
            _ => well(&mut rng, &[green()], 800),
        })
        .collect();
    let found = suggest(&wells, &vec![Vec::new(); 24]).unwrap();
    assert_eq!(found.empty, [0]);
    assert_eq!(members(&found.colours[0]), (12..24).collect::<Vec<usize>>());

    let few = suggest(&wells[..5], &vec![Vec::new(); 5]).unwrap();
    assert_eq!(few.doubt, Some(Doubt::FewSamples));
    assert_eq!(suggest(&[], &[]).unwrap().doubt, Some(Doubt::FewSamples));
    assert!(suggest(&wells, &[]).is_err());

    let two: Vec<UnstainedEvents> = (0..8)
        .map(|at| {
            let mut events = UnstainedEvents::new(&["FL1-A".to_owned(), "FL2-A".to_owned()]).unwrap();
            let column: Vec<f64> = (0..500).map(|e| f64::from(e + at)).collect();
            events.push(&[&column, &column]).unwrap();
            events
        })
        .collect();
    assert_eq!(
        suggest(&two, &vec![Vec::new(); 8]).unwrap().doubt,
        Some(Doubt::FewDetectors)
    );
}
