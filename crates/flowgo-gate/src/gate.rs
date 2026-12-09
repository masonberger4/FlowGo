//! Gate definitions, and gates made ready to test events.

use std::collections::BTreeMap;

use crate::error::GateError;
use crate::grid::{BinRange, GridMask};
use crate::scale::{Binner, FLOWJO_RESOLUTION, NO_BIN, Scale};

/// A parameter of the sample, by its position in the FCS file, from 0.
pub type ParameterId = usize;

/// The axis scale of each parameter of one sample.
///
/// Gate membership depends on these as much as on the gates, so they travel
/// with the sample: FlowJo keeps them in the sample's `Transformations`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scales {
    by_parameter: BTreeMap<ParameterId, Scale>,
}

impl Scales {
    /// No scales yet.
    pub fn new() -> Scales {
        Scales::default()
    }

    /// Sets the scale of a parameter and returns the one it had.
    pub fn set(&mut self, parameter: ParameterId, scale: Scale) -> Option<Scale> {
        self.by_parameter.insert(parameter, scale)
    }

    /// The same, for building a set of scales in one expression.
    pub fn with(mut self, parameter: ParameterId, scale: Scale) -> Scales {
        self.set(parameter, scale);
        self
    }

    /// The scale of a parameter, if it has one.
    pub fn get(&self, parameter: ParameterId) -> Option<&Scale> {
        self.by_parameter.get(&parameter)
    }

    pub(crate) fn binner(&self, parameter: ParameterId, resolution: u32) -> Result<Binner, GateError> {
        let scale = self.get(parameter).ok_or(GateError::MissingScale(parameter))?;
        Binner::new(scale, resolution)
    }
}

/// The part of one axis a rectangle or range gate covers, in data units.
///
/// A missing end is open, which is how FlowJo stores the four quadrants.
/// Both ends go through the axis's bin function, like polygon vertices, and
/// an event is inside when its bin is from the lower bin to the upper bin.
///
/// **Not yet checked against FlowJo.** The sample workspaces hold no
/// rectangle or range gate. Whether the upper bin itself is inside is the
/// open point, so it is a field: `max_inclusive` is true by default, which
/// makes a rectangle count exactly like the same rectangle drawn as a
/// polygon, and [`Gate::quadrants`] turns it off on the low side of each
/// split so that the four quadrants never share an event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    /// The lower end, or `None` for no lower limit.
    pub min: Option<f64>,
    /// The upper end, or `None` for no upper limit.
    pub max: Option<f64>,
    /// Whether events in the upper end's own bin are inside.
    pub max_inclusive: bool,
}

impl Interval {
    /// From `a` to `b`, both ends inside. The two may come in either order.
    pub fn closed(a: f64, b: f64) -> Interval {
        Interval {
            min: Some(a.min(b)),
            max: Some(a.max(b)),
            max_inclusive: true,
        }
    }

    /// Everything from `min` up.
    pub fn at_least(min: f64) -> Interval {
        Interval {
            min: Some(min),
            max: None,
            max_inclusive: true,
        }
    }

    /// Everything below the bin of `max`.
    pub fn below(max: f64) -> Interval {
        Interval {
            min: None,
            max: Some(max),
            max_inclusive: false,
        }
    }

    /// The whole axis.
    pub fn unbounded() -> Interval {
        Interval {
            min: None,
            max: None,
            max_inclusive: true,
        }
    }

    fn bins(&self, binner: &Binner) -> Result<BinRange, GateError> {
        let lo = match self.min {
            Some(min) => binner.vertex_bin(min)?,
            None => i64::MIN,
        };
        let hi = match self.max {
            Some(max) => binner.vertex_bin(max)? - i64::from(!self.max_inclusive),
            None => i64::MAX,
        };
        Ok(BinRange { lo, hi })
    }
}

/// The outline of a gate.
///
/// Polygon vertices and interval ends are in data units, the units FlowJo
/// writes in a workspace: the values of the FCS file, divided by the
/// cytometer's rescale where FlowJo has one (10000 for the Bio-Rad ZE5).
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// A polygon on two parameters, closed from the last vertex to the
    /// first. Checked against FlowJo.
    Polygon {
        /// The parameter on the x axis.
        x: ParameterId,
        /// The parameter on the y axis.
        y: ParameterId,
        /// The corners, each `[x, y]` in data units.
        vertices: Vec<[f64; 2]>,
    },
    /// A rectangle on two parameters. Not yet checked against FlowJo.
    Rectangle {
        /// The parameter on the x axis.
        x: ParameterId,
        /// The parameter on the y axis.
        y: ParameterId,
        /// The part of the x axis inside the gate.
        x_range: Interval,
        /// The part of the y axis inside the gate.
        y_range: Interval,
    },
    /// A range on one parameter, as drawn on a histogram. Not yet checked
    /// against FlowJo.
    Range {
        /// The parameter.
        parameter: ParameterId,
        /// The part of the axis inside the gate.
        range: Interval,
    },
    /// An ellipse on two parameters: the points whose distances to the two
    /// foci add up to no more than `distance`.
    ///
    /// Unlike the other shapes, the foci and the distance are in grid units,
    /// 0 to the gate's resolution on each axis, because that is how FlowJo
    /// stores an ellipse: in 256 by 256 display coordinates, not data units.
    /// Not yet checked against FlowJo.
    Ellipse {
        /// The parameter on the x axis.
        x: ParameterId,
        /// The parameter on the y axis.
        y: ParameterId,
        /// The two foci, each `[x, y]` in grid units.
        foci: [[f64; 2]; 2],
        /// The sum of the distances to the foci at the outline, in grid
        /// units: twice the semi-major axis.
        distance: f64,
    },
}

/// A gate: an outline, the grid it is evaluated on, and whether it selects
/// the events inside the outline or the ones outside.
///
/// A gate is plain data. It holds nothing computed, so it can be stored,
/// compared and replaced freely.
#[derive(Debug, Clone, PartialEq)]
pub struct Gate {
    /// The outline.
    pub shape: Shape,
    /// Grid steps per axis, FlowJo's `gateResolution`. 256 unless changed.
    pub resolution: u32,
    /// When true the gate selects the events outside the outline (FlowJo's
    /// `eventsInside="0"`). Not yet checked against FlowJo.
    pub inverted: bool,
}

impl Gate {
    /// A gate with this outline on FlowJo's 256-step grid.
    pub fn new(shape: Shape) -> Gate {
        Gate {
            shape,
            resolution: FLOWJO_RESOLUTION,
            inverted: false,
        }
    }

    /// A polygon gate.
    pub fn polygon(x: ParameterId, y: ParameterId, vertices: Vec<[f64; 2]>) -> Gate {
        Gate::new(Shape::Polygon { x, y, vertices })
    }

    /// A rectangle gate.
    pub fn rectangle(x: ParameterId, y: ParameterId, x_range: Interval, y_range: Interval) -> Gate {
        Gate::new(Shape::Rectangle {
            x,
            y,
            x_range,
            y_range,
        })
    }

    /// A range gate on one parameter.
    pub fn range(parameter: ParameterId, range: Interval) -> Gate {
        Gate::new(Shape::Range { parameter, range })
    }

    /// An ellipse gate from its foci and distance sum, in grid units.
    pub fn ellipse(x: ParameterId, y: ParameterId, foci: [[f64; 2]; 2], distance: f64) -> Gate {
        Gate::new(Shape::Ellipse { x, y, foci, distance })
    }

    /// An ellipse gate from its centre, its two semi-axes and the angle of
    /// the major axis from the x axis in radians, all in grid units.
    pub fn ellipse_from_axes(
        x: ParameterId,
        y: ParameterId,
        centre: [f64; 2],
        semi_major: f64,
        semi_minor: f64,
        angle: f64,
    ) -> Gate {
        let (a, b) = (
            semi_major.abs().max(semi_minor.abs()),
            semi_major.abs().min(semi_minor.abs()),
        );
        let c = (a * a - b * b).sqrt();
        let (dx, dy) = (c * angle.cos(), c * angle.sin());
        let foci = [[centre[0] - dx, centre[1] - dy], [centre[0] + dx, centre[1] + dy]];
        Gate::ellipse(x, y, foci, 2.0 * a)
    }

    /// The four quadrants around a split point, in FlowJo's order: upper
    /// left (x-, y+), upper right (x+, y+), lower right (x+, y-) and lower
    /// left (x-, y-).
    ///
    /// Every event falls in exactly one of them: an event in the split's own
    /// bin counts as on the high side. Not yet checked against FlowJo.
    pub fn quadrants(x: ParameterId, y: ParameterId, split_x: f64, split_y: f64) -> [Gate; 4] {
        let (low_x, high_x) = (Interval::below(split_x), Interval::at_least(split_x));
        let (low_y, high_y) = (Interval::below(split_y), Interval::at_least(split_y));
        [
            Gate::rectangle(x, y, low_x, high_y),
            Gate::rectangle(x, y, high_x, high_y),
            Gate::rectangle(x, y, high_x, low_y),
            Gate::rectangle(x, y, low_x, low_y),
        ]
    }

    /// The same gate, selecting what it left out.
    pub fn invert(mut self) -> Gate {
        self.inverted = !self.inverted;
        self
    }

    /// The same gate on a grid of `resolution` steps per axis.
    pub fn with_resolution(mut self, resolution: u32) -> Gate {
        self.resolution = resolution;
        self
    }

    /// The parameters the gate reads: x, and y unless it is a range gate.
    pub fn parameters(&self) -> (ParameterId, Option<ParameterId>) {
        match &self.shape {
            Shape::Polygon { x, y, .. } | Shape::Rectangle { x, y, .. } | Shape::Ellipse { x, y, .. } => {
                (*x, Some(*y))
            }
            Shape::Range { parameter, .. } => (*parameter, None),
        }
    }

    /// Checks what can be checked without the sample's scales.
    pub fn validate(&self) -> Result<(), GateError> {
        let finite = |v: f64| v.is_finite();
        let ok = match &self.shape {
            Shape::Polygon { vertices, .. } => {
                if vertices.len() < 3 {
                    return Err(GateError::InvalidGate(format!(
                        "a polygon needs at least 3 vertices, not {}",
                        vertices.len()
                    )));
                }
                vertices.iter().flatten().all(|v| !v.is_nan())
            }
            Shape::Rectangle { x_range, y_range, .. } => [x_range.min, x_range.max, y_range.min, y_range.max]
                .iter()
                .flatten()
                .all(|v| !v.is_nan()),
            Shape::Range { range, .. } => [range.min, range.max].iter().flatten().all(|v| !v.is_nan()),
            Shape::Ellipse { foci, distance, .. } => {
                foci.iter().flatten().copied().all(finite) && finite(*distance) && *distance >= 0.0
            }
        };
        if ok {
            Ok(())
        } else {
            Err(GateError::InvalidGate(
                "a gate coordinate is not a usable number".into(),
            ))
        }
    }

    /// Makes the gate ready to test events of a sample with these scales:
    /// snaps its outline to the grid and draws it once.
    pub fn prepare(&self, scales: &Scales) -> Result<PreparedGate, GateError> {
        self.validate()?;
        let (x, y) = self.parameters();
        let bin_x = scales.binner(x, self.resolution)?;
        let n = bin_x.resolution();
        let Some(y) = y else {
            let Shape::Range { range, .. } = &self.shape else {
                return Err(GateError::InvalidGate(
                    "only a range gate has one parameter".into(),
                ));
            };
            let inside = Inside::Line(range.bins(&bin_x)?.on_grid(n));
            return Ok(PreparedGate {
                x,
                y: None,
                bin_x,
                bin_y: None,
                inside,
                inverted: self.inverted,
                resolution: self.resolution,
            });
        };
        let bin_y = scales.binner(y, self.resolution)?;
        let mask = match &self.shape {
            Shape::Polygon { vertices, .. } => {
                let vx = vertices
                    .iter()
                    .map(|v| bin_x.vertex_bin(v[0]))
                    .collect::<Result<Vec<_>, _>>()?;
                let vy = vertices
                    .iter()
                    .map(|v| bin_y.vertex_bin(v[1]))
                    .collect::<Result<Vec<_>, _>>()?;
                GridMask::polygon(n, &vx, &vy)
            }
            Shape::Rectangle { x_range, y_range, .. } => {
                GridMask::rectangle(n, x_range.bins(&bin_x)?, y_range.bins(&bin_y)?)
            }
            Shape::Ellipse { foci, distance, .. } => GridMask::ellipse(n, *foci, *distance),
            Shape::Range { .. } => {
                return Err(GateError::InvalidGate("a range gate has one parameter".into()));
            }
        };
        Ok(PreparedGate {
            x,
            y: Some(y),
            bin_x,
            bin_y: Some(bin_y),
            inside: Inside::Plane(mask),
            inverted: self.inverted,
            resolution: self.resolution,
        })
    }
}

#[derive(Debug, Clone)]
enum Inside {
    /// The cells of a two-parameter gate.
    Plane(GridMask),
    /// The first and last bin of a range gate, or `None` when it is empty.
    Line(Option<(usize, usize)>),
}

/// A gate snapped to the grid of one sample's scales, ready to test events.
///
/// Preparing costs a few microseconds to a millisecond and 8 KB. Testing an
/// event costs two bin computations and one bit lookup.
#[derive(Debug, Clone)]
pub struct PreparedGate {
    x: ParameterId,
    y: Option<ParameterId>,
    bin_x: Binner,
    bin_y: Option<Binner>,
    inside: Inside,
    inverted: bool,
    resolution: u32,
}

impl PreparedGate {
    /// Whether an event with these values is selected by the gate. `y` is
    /// ignored by a range gate. An event with a NaN value is never selected.
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let by = match &self.bin_y {
            Some(bin_y) => bin_y.event_bin(y),
            None => 0,
        };
        self.contains_bins(self.bin_x.event_bin(x), by)
    }

    /// Grid cells inside the outline, before any inversion. For a range
    /// gate, the bins inside.
    pub fn cells_inside(&self) -> usize {
        match &self.inside {
            Inside::Plane(mask) => mask.cells(),
            Inside::Line(Some((lo, hi))) => hi - lo + 1,
            Inside::Line(None) => 0,
        }
    }

    /// The same test on bins that are already computed.
    #[inline]
    pub(crate) fn contains_bins(&self, bx: u16, by: u16) -> bool {
        if bx == NO_BIN || by == NO_BIN {
            return false;
        }
        let inside = match &self.inside {
            Inside::Plane(mask) => mask.contains(bx, by),
            Inside::Line(Some((lo, hi))) => (*lo..=*hi).contains(&usize::from(bx)),
            Inside::Line(None) => false,
        };
        inside != self.inverted
    }

    pub(crate) fn axes(&self) -> (ParameterId, Option<ParameterId>) {
        (self.x, self.y)
    }

    pub(crate) fn resolution(&self) -> u32 {
        self.resolution
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scale::BiexSettings;

    fn scales() -> Scales {
        Scales::new()
            .with(0, Scale::linear(0.0, 256.0).unwrap())
            .with(1, Scale::linear(0.0, 1024.0).unwrap())
            .with(
                2,
                Scale::biex(BiexSettings {
                    pos: 4.45,
                    neg: 0.0,
                    width_basis: -10.0,
                    max_range: 214_748.0,
                })
                .unwrap(),
            )
    }

    #[test]
    fn polygon_snaps_events_and_vertices_to_the_grid() {
        // Bins on x are the rounded values; on y they are value / 4, rounded.
        let gate = Gate::polygon(0, 1, vec![[10.2, 40.0], [20.4, 40.0], [20.4, 80.0], [10.2, 80.0]]);
        let ready = gate.prepare(&scales()).unwrap();
        assert_eq!(ready.cells_inside(), 11 * 11);
        // 9.6 is outside the drawn outline but rounds to bin 10, the edge.
        assert!(ready.contains(9.6, 60.0));
        assert!(!ready.contains(9.4, 60.0));
        // 20.6 rounds to bin 21, past the edge at bin 20.
        assert!(ready.contains(20.4, 60.0));
        assert!(!ready.contains(20.6, 60.0));
        assert!(ready.contains(15.0, 38.1) && !ready.contains(15.0, 37.9));
        assert!(!ready.contains(f64::NAN, 60.0));
    }

    #[test]
    fn rectangle_counts_like_the_same_polygon() {
        let s = scales();
        let rect = Gate::rectangle(0, 1, Interval::closed(20.4, 10.2), Interval::closed(40.0, 80.0));
        let poly = Gate::polygon(0, 1, vec![[10.2, 40.0], [20.4, 40.0], [20.4, 80.0], [10.2, 80.0]]);
        let (rect, poly) = (rect.prepare(&s).unwrap(), poly.prepare(&s).unwrap());
        for xi in 0..120 {
            for yi in 0..60 {
                let (x, y) = (f64::from(xi) * 0.25, f64::from(yi) * 2.0);
                assert_eq!(rect.contains(x, y), poly.contains(x, y), "({x}, {y})");
            }
        }
    }

    #[test]
    fn inverted_gate_selects_the_rest_but_never_nan() {
        let s = scales();
        let gate = Gate::rectangle(0, 1, Interval::closed(10.0, 20.0), Interval::closed(40.0, 80.0));
        let inside = gate.clone().prepare(&s).unwrap();
        let outside = gate.invert().prepare(&s).unwrap();
        for (x, y) in [(15.0, 60.0), (5.0, 60.0), (15.0, 500.0), (300.0, -4.0)] {
            assert_ne!(inside.contains(x, y), outside.contains(x, y));
        }
        assert!(!inside.contains(f64::NAN, 60.0) && !outside.contains(f64::NAN, 60.0));
        assert_eq!(inside.cells_inside(), outside.cells_inside());
    }

    #[test]
    fn range_gate_on_one_parameter() {
        let s = scales();
        let ready = Gate::range(0, Interval::closed(100.0, 150.0))
            .prepare(&s)
            .unwrap();
        assert_eq!(ready.cells_inside(), 51);
        assert!(ready.contains(99.5, f64::NAN) && ready.contains(150.4, 0.0));
        assert!(!ready.contains(99.4, 0.0) && !ready.contains(150.5, 0.0));
        let open = Gate::range(0, Interval::at_least(200.0)).prepare(&s).unwrap();
        assert!(open.contains(1e9, 0.0) && !open.contains(199.0, 0.0));
        let empty = Gate::range(0, Interval::below(-5.0)).prepare(&s).unwrap();
        assert_eq!(empty.cells_inside(), 0);
        assert!(!empty.contains(-100.0, 0.0));
        // On a biexponential axis the ends floor to bins like everything else.
        let biex = Gate::range(2, Interval::closed(0.0, 1000.0)).prepare(&s).unwrap();
        assert!(biex.contains(500.0, 0.0) && !biex.contains(-50.0, 0.0) && !biex.contains(5000.0, 0.0));
    }

    #[test]
    fn quadrants_split_every_event_exactly_once() {
        let s = scales();
        let quads = Gate::quadrants(0, 2, 100.3, 250.0).map(|g| g.prepare(&s).unwrap());
        for xi in 0..300 {
            for yi in -40..200 {
                let (x, y) = (f64::from(xi) * 0.9 - 5.0, f64::from(yi) * 37.0);
                let hits = quads.iter().filter(|q| q.contains(x, y)).count();
                assert_eq!(hits, 1, "({x}, {y}) is in {hits} quadrants");
            }
        }
        assert!(quads[0].contains(50.0, 5000.0)); // upper left
        assert!(quads[1].contains(150.0, 5000.0)); // upper right
        assert!(quads[2].contains(150.0, 0.0)); // lower right
        assert!(quads[3].contains(50.0, 0.0)); // lower left
    }

    #[test]
    fn ellipse_from_axes_matches_foci_form() {
        let s = scales();
        let a = Gate::ellipse(0, 1, [[92.0, 100.0], [108.0, 100.0]], 20.0);
        let b = Gate::ellipse_from_axes(0, 1, [100.0, 100.0], 10.0, 6.0, 0.0);
        let (a, b) = (a.prepare(&s).unwrap(), b.prepare(&s).unwrap());
        assert_eq!(a.cells_inside(), b.cells_inside());
        // Bin (100, 106) is the top of the ellipse: x 100, y 106 * 4.
        assert!(a.contains(100.0, 424.0) && !a.contains(100.0, 430.0));
        let tilted = Gate::ellipse_from_axes(0, 1, [100.0, 100.0], 6.0, 10.0, std::f64::consts::FRAC_PI_2);
        let tilted = tilted.prepare(&s).unwrap();
        // Major axis now along y: bin (100, 110) is inside, bin (110, 100) is not.
        assert!(tilted.contains(100.0, 440.0) && !tilted.contains(110.0, 400.0));
    }

    #[test]
    fn bad_definitions_are_errors_not_panics() {
        let s = scales();
        let two = Gate::polygon(0, 1, vec![[0.0, 0.0], [1.0, 1.0]]);
        assert!(matches!(two.prepare(&s), Err(GateError::InvalidGate(_))));
        let nan = Gate::polygon(0, 1, vec![[0.0, 0.0], [1.0, f64::NAN], [2.0, 2.0]]);
        assert!(matches!(nan.prepare(&s), Err(GateError::InvalidGate(_))));
        let no_scale = Gate::polygon(0, 7, vec![[0.0, 0.0], [1.0, 1.0], [2.0, 0.0]]);
        assert!(matches!(no_scale.prepare(&s), Err(GateError::MissingScale(7))));
        let ellipse = Gate::ellipse(0, 1, [[0.0, 0.0], [1.0, 1.0]], f64::INFINITY);
        assert!(matches!(ellipse.prepare(&s), Err(GateError::InvalidGate(_))));
        let coarse = Gate::range(2, Interval::unbounded()).with_resolution(100);
        assert!(matches!(
            coarse.prepare(&s),
            Err(GateError::UnsupportedResolution(100))
        ));
        // Infinite polygon vertices are allowed: the gate just reaches past the axis.
        let wide = Gate::polygon(
            0,
            1,
            vec![[-1e300, -1e300], [1e300, -1e300], [1e300, 1e300], [-1e300, 1e300]],
        );
        assert_eq!(wide.prepare(&s).unwrap().cells_inside(), 256 * 256);
    }
}
