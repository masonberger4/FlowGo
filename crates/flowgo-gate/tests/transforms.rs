//! The log, arcsinh, Logicle and Hyperlog scales against the reference
//! values in `data/transform_vectors.json`.
//!
//! The vectors hold, for 26 scales, the position of about 27 data values
//! each and the data value at 14 positions. They come from two references
//! that share no code with this crate: a 40-digit evaluation of the
//! Gating-ML 2.0 definitions, and the C code of the FlowUtils library.
//! Nothing in them is lab data. Regenerate with
//! `tools/reference/transforms/make_transform_vectors.py`.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use flowgo_gate::{
    AxisSettings, Columns, FLOWJO_RESOLUTION, Gate, GatingTree, HyperlogSettings, LogSettings, PopulationId,
    Scale, Scales, in_flowjo_polygon,
};
use serde_json::Value;

/// How closely a position must agree with the 40-digit reference. Positions
/// run from 0 to 1, so this is twelve decimal places of the axis.
const POSITION_TOLERANCE: f64 = 1e-12;

fn numbers(value: &Value) -> Vec<f64> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect()
}

/// Builds the case's scale the way a workspace reader would: from the name
/// of the element and its attributes as text.
fn scale_of(case: &Value) -> (String, AxisSettings, Scale) {
    let kind = case["kind"].as_str().unwrap();
    let element = if kind == "arcsinh" { "fasinh" } else { kind };
    let attributes: Vec<(String, String)> = case["settings"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(name, value)| {
            let name = if kind == "log" {
                name.clone()
            } else {
                name.to_uppercase()
            };
            (name, value.as_f64().unwrap().to_string())
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = attributes.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    let settings = AxisSettings::from_wsp(element, &borrowed).unwrap();
    let scale = settings.scale().unwrap();
    (format!("{kind} {}", case["settings"]), settings, scale)
}

#[test]
fn positions_and_values_match_the_references() {
    let vectors: Value = serde_json::from_str(include_str!("data/transform_vectors.json")).unwrap();
    let cases = vectors["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 26);
    let (mut compared, mut worst_position, mut worst_value) = (0, 0.0_f64, 0.0_f64);
    for case in cases {
        let (name, settings, scale) = scale_of(case);
        assert_eq!(scale.settings(), settings, "{name}");

        let values = numbers(&case["values"]);
        let positions = numbers(&case["positions"]);
        let flowutils = numbers(&case["flowutils"]);
        for ((value, want), other) in values.iter().zip(&positions).zip(&flowutils) {
            let got = scale.position(*value);
            let error = (got - want).abs();
            assert!(
                error <= POSITION_TOLERANCE,
                "{name} at {value}: got {got}, want {want}"
            );
            assert!(
                (got - other).abs() <= 1e-10,
                "{name} at {value}: got {got}, FlowUtils {other}"
            );
            worst_position = worst_position.max(error);
            compared += 1;
        }

        // The top of the axis in data units, to judge errors near zero by.
        let top = scale.value_at(1.0).abs();
        let at = numbers(&case["at"]);
        let wanted = numbers(&case["value_at"]);
        for (position, want) in at.iter().zip(&wanted) {
            let got = scale.value_at(*position);
            let error = (got - want).abs() / want.abs().max(top * 1e-6);
            assert!(
                error <= 1e-11,
                "{name} at position {position}: got {got}, want {want}"
            );
            worst_value = worst_value.max(error);
            compared += 1;
        }
    }
    println!(
        "{compared} reference values over {} scales: worst position error {worst_position:.1e}, \
         worst relative value error {worst_value:.1e}",
        cases.len()
    );
}

/// The bin a value gets on an axis that rounds its position.
fn rounded_bin(scale: &Scale, value: f64, clamp: bool) -> i64 {
    let n = f64::from(FLOWJO_RESOLUTION);
    let bin = (scale.position(value) * n + 0.5).floor();
    if clamp {
        bin.clamp(0.0, n - 1.0) as i64
    } else {
        bin.clamp(-1.0e12, 1.0e12) as i64
    }
}

/// A polygon gate on a log x axis and a Hyperlog y axis has the count of a
/// plain per-event test on the rounded bins. This is the rule as documented;
/// it has not been checked against FlowJo.
#[test]
fn gates_on_log_and_hyperlog_axes_follow_the_documented_rule() {
    let log = Scale::log(LogSettings {
        offset: 1.0,
        decades: 5.0,
    })
    .unwrap();
    let hyperlog = Scale::hyperlog(HyperlogSettings {
        t: 214_748.0,
        w: 0.5,
        m: 4.33,
        a: 0.0,
    })
    .unwrap();

    // A deterministic spread of events over both axes, some below the log
    // axis, some negative, some beyond the tops.
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) as f64 / (1u64 << 53) as f64
    };
    let events = 20_000;
    let x: Vec<f64> = (0..events)
        .map(|_| 10.0_f64.powf(next() * 6.5 - 1.0) - 0.2)
        .collect();
    let y: Vec<f64> = (0..events)
        .map(|_| (next() * 14.0 - 7.0).sinh() * 400.0)
        .collect();

    let outline = vec![
        [3.0, -150.0],
        [900.0, -40.0],
        [60_000.0, 900.0],
        [250_000.0, 90_000.0],
        [2_000.0, 300_000.0],
        [40.0, 5_000.0],
    ];
    let vx: Vec<i64> = outline.iter().map(|v| rounded_bin(&log, v[0], false)).collect();
    let vy: Vec<i64> = outline
        .iter()
        .map(|v| rounded_bin(&hyperlog, v[1], false))
        .collect();
    let expected = x
        .iter()
        .zip(&y)
        .filter(|(x, y)| {
            in_flowjo_polygon(
                rounded_bin(&log, **x, true),
                rounded_bin(&hyperlog, **y, true),
                &vx,
                &vy,
            )
        })
        .count() as u64;
    assert!(expected > 2_000 && expected < 18_000, "{expected}");

    let scales = Scales::new().with(0, log).with(1, hyperlog);
    let mut tree = GatingTree::new();
    let id = PopulationId(1);
    tree.add_gate(id, "Cells", None, Gate::polygon(0, 1, outline))
        .unwrap();
    let mut source = Columns::new(vec![x, y]).unwrap();
    let evaluation = tree.evaluate(&scales, &mut source).unwrap();
    assert_eq!(evaluation.count(id), Some(expected));
}
