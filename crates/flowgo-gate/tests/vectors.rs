//! The engine against the synthetic test vectors in `data/test_vectors.json`.
//!
//! The vectors come from the Python reference of FlowJo's rule,
//! `tools/reference/gating/flowjo_gate.py`, which reproduces the counts and
//! geometric means FlowJo stored for real plates. Nothing in them is lab
//! data. Regenerate with `tools/reference/gating/make_test_vectors.py`.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use flowgo_gate::{
    BiexSettings, BiexTable, Columns, Gate, GatingTree, PopulationId, Scale, Scales, StatRequest, Statistic,
    flowjo_stored_value, in_flowjo_polygon,
};
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("data/test_vectors.json")).unwrap()
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a Vec<Value> {
    value[key].as_array().unwrap_or_else(|| panic!("no list {key}"))
}

fn biex_settings(value: &Value, max_key: &str) -> BiexSettings {
    BiexSettings {
        pos: number(&value["pos"]),
        neg: number(&value["neg"]),
        width_basis: number(&value["width"]),
        max_range: number(&value[max_key]),
    }
}

/// The exponential function may differ in its last digit between systems,
/// so table values are compared to 12 significant digits, not bit for bit.
fn assert_close(got: f64, want: f64, what: &str) {
    assert!(
        (got - want).abs() <= 1e-12 * want.abs().max(1.0),
        "{what}: got {got}, want {want}"
    );
}

#[test]
fn biexponential_tables() {
    let vectors = vectors();
    let cases = list(&vectors, "biex_tables");
    assert_eq!(cases.len(), 5);
    for case in cases {
        let table = BiexTable::new(biex_settings(case, "maxRange")).unwrap();
        assert_eq!(
            table.zero_channel() as u64,
            case["zero_channel"].as_u64().unwrap()
        );
        for (channel, want) in case["table_at"].as_object().unwrap() {
            let channel: usize = channel.parse().unwrap();
            assert_close(
                table.values()[channel],
                number(want),
                &format!("channel {channel}"),
            );
        }
        // A gate bin on a biexponential axis starts at every 16th channel.
        let edges = list(case, "gate_bin_edges_257");
        assert_eq!(edges.len(), 257);
        for (bin, want) in edges.iter().enumerate() {
            assert_close(
                table.values()[bin * 16],
                number(want),
                &format!("edge of bin {bin}"),
            );
        }
    }
}

#[test]
fn integer_polygons() {
    let vectors = vectors();
    let cases = list(&vectors, "polygon_cases");
    assert_eq!(cases.len(), 5);
    for case in cases {
        let coordinates =
            |key: &str| -> Vec<i64> { list(case, key).iter().map(|v| v.as_i64().unwrap()).collect() };
        let (vx, vy) = (coordinates("vx"), coordinates("vy"));
        let (x0, y0) = (case["x_from"].as_i64().unwrap(), case["y_from"].as_i64().unwrap());
        for (dy, row) in list(case, "rows_y_ascending").iter().enumerate() {
            for (dx, cell) in row.as_str().unwrap().bytes().enumerate() {
                let (x, y) = (x0 + dx as i64, y0 + dy as i64);
                assert_eq!(
                    in_flowjo_polygon(x, y, &vx, &vy),
                    cell == b'1',
                    "{} at ({x}, {y})",
                    case["name"]
                );
            }
        }
    }
}

#[test]
fn whole_gates() {
    let vectors = vectors();
    let cases = list(&vectors, "gate_cases");
    assert_eq!(cases.len(), 4);
    for case in cases {
        let mut scales = Scales::new();
        for (parameter, axis) in list(case, "axes").iter().enumerate() {
            let scale = match axis["kind"].as_str().unwrap() {
                "linear" => Scale::linear(number(&axis["minRange"]), number(&axis["maxRange"])).unwrap(),
                "biex" => Scale::biex(biex_settings(axis, "maxRange")).unwrap(),
                other => panic!("unknown axis kind {other}"),
            };
            scales.set(parameter, scale);
        }
        let pairs = |key: &str| -> Vec<[f64; 2]> {
            list(case, key)
                .iter()
                .map(|p| [number(&p[0]), number(&p[1])])
                .collect()
        };
        let events = pairs("events");
        let gate = Gate::polygon(0, 1, pairs("vertices"));
        let want: Vec<bool> = list(case, "inside")
            .iter()
            .map(|v| v.as_u64().unwrap() == 1)
            .collect();

        // One event at a time.
        let ready = gate.prepare(&scales).unwrap();
        for (event, want) in events.iter().zip(&want) {
            assert_eq!(
                ready.contains(event[0], event[1]),
                *want,
                "{} at {event:?}",
                case["name"]
            );
        }

        // And through the tree.
        let id = PopulationId(1);
        let mut tree = GatingTree::new();
        tree.add_gate(id, "gate", None, gate).unwrap();
        let columns = vec![
            events.iter().map(|e| e[0]).collect(),
            events.iter().map(|e| e[1]).collect(),
        ];
        let mut source = Columns::new(columns).unwrap();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        assert_eq!(evaluation.count(id), case["count"].as_u64());
        let mask = evaluation.mask(id).unwrap();
        for (event, want) in want.iter().enumerate() {
            assert_eq!(mask.contains(event), *want);
        }
    }
}

#[test]
fn geometric_means() {
    let vectors = vectors();
    let cases = list(&vectors, "geometric_mean_cases");
    assert_eq!(cases.len(), 5);
    let mut saturated = 0;
    let mut beyond_single_precision = 0;
    for case in cases {
        let scale = Scale::biex(biex_settings(case, "maxRange")).unwrap();
        let Scale::Biex(table) = &scale else {
            panic!("not biexponential");
        };
        let values: Vec<f64> = list(case, "values").iter().map(number).collect();
        for (value, want) in values.iter().zip(list(case, "channels")) {
            assert_eq!(
                u64::from(table.channel(*value)),
                want.as_u64().unwrap(),
                "channel of {value}"
            );
            saturated += usize::from(*value >= table.values()[4096]);
        }

        // The last cases use their values many times over, so that the sum
        // of the channels is more than single precision holds exactly.
        let repeat = usize::try_from(case["repeat"].as_u64().unwrap()).unwrap();
        let sum = case["channel_sum"].as_u64().unwrap();
        beyond_single_precision += usize::from(sum as f32 as u64 != sum);
        let values = values.repeat(repeat);

        let scales = Scales::new().with(0, scale.clone());
        let mut source = Columns::new(vec![values]).unwrap();
        let tree = GatingTree::new();
        let evaluation = tree.evaluate(&scales, &mut source).unwrap();
        let request = [StatRequest::of_sample(Statistic::GeometricMean(0))];
        let got = evaluation
            .statistics(&tree, &scales, &mut source, &request)
            .unwrap();
        // Bit for bit: the reference follows FlowJo's single precision.
        assert_eq!(got[0], Some(number(&case["geometric_mean"])), "geometric mean");
    }
    assert!(saturated >= 10, "the vectors exercise the top channel");
    assert!(
        beyond_single_precision >= 1,
        "the vectors exercise a sum above 2^24"
    );
}

#[test]
fn stored_values() {
    let vectors = vectors();
    let case = &list(&vectors, "stored_cases")[0];
    let values = list(case, "values");
    let stored = list(case, "stored");
    assert_eq!(values.len(), stored.len());
    let mut changed = 0;
    for (value, stored) in values.iter().zip(stored) {
        let (value, stored) = (number(value), number(stored));
        // Every value in the vectors is a single-precision number.
        let single = value as f32;
        assert_eq!(f64::from(single), value);
        assert_eq!(flowjo_stored_value(single), stored, "stored form of {value}");
        changed += usize::from(stored != value);
    }
    assert!(
        changed > 150,
        "the vectors exercise values FlowJo keeps differently"
    );
}

#[test]
fn single_precision_rescale() {
    let vectors = vectors();
    for case in list(&vectors, "rescale_cases") {
        let rescale = number(&case["rescale"]);
        for (stored, want) in list(case, "stored").iter().zip(list(case, "scaled")) {
            let got = flowgo_fcs::scale::flowjo_value(number(stored), rescale);
            assert_eq!(got, number(want), "stored value {stored}");
        }
    }
}
