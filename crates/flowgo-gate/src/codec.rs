//! Gates, rules, populations and scales as bytes, for the workspace file.
//!
//! The workspace journal stores every object as bytes that only its owner
//! reads. This is the encoding of the gating engine's definitions:
//!
//! * It is exact. Every number is stored as the eight bytes of its `f64`,
//!   so a definition read back equals the one written and gives the same
//!   counts.
//! * It is canonical. Equal definitions give equal bytes, so the journal
//!   can tell that an edit changed nothing.
//! * It starts with a version byte, and every choice inside it is a tag
//!   byte, so new shapes and scales can be added without disturbing stored
//!   workspaces.
//! * Reading never panics. Bytes that are cut short, carry an unknown tag
//!   or hold an unusable definition are a [`GateError::InvalidEncoding`].
//!
//! Integers are little-endian. A parameter is its position in the sample.
//! A layer that stores gates for samples with different parameter orders
//! keeps parameter names next to these bytes; see `flowgo-analysis`.

use crate::axis::{AxisSettings, LinearSettings};
use crate::error::GateError;
use crate::gate::{Gate, Interval, Shape};
use crate::scale::{BiexSettings, Scale};
use crate::transform::{ArcsinhSettings, HyperlogSettings, LogSettings, LogicleSettings};
use crate::tree::{Population, PopulationId, Rule};

/// The version every encoding in this module starts with.
const VERSION: u8 = 1;

const SHAPE_POLYGON: u8 = 1;
const SHAPE_RECTANGLE: u8 = 2;
const SHAPE_RANGE: u8 = 3;
const SHAPE_ELLIPSE: u8 = 4;

const RULE_GATE: u8 = 1;
const RULE_NOT: u8 = 2;
const RULE_AND: u8 = 3;
const RULE_OR: u8 = 4;

// A new scale takes the next free tag, and its settings follow as `f64`s.
// The settings must be enough to build the scale again.
const SCALE_LINEAR: u8 = 1;
const SCALE_BIEX: u8 = 2;
const SCALE_LOG: u8 = 3;
const SCALE_ARCSINH: u8 = 4;
const SCALE_LOGICLE: u8 = 5;
const SCALE_HYPERLOG: u8 = 6;

fn bad(why: impl Into<String>) -> GateError {
    GateError::InvalidEncoding(why.into())
}

/// Appends values to a byte vector.
struct Writer(Vec<u8>);

impl Writer {
    fn versioned() -> Writer {
        Writer(vec![VERSION])
    }

    fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    fn f64(&mut self, value: f64) {
        self.u64(value.to_bits());
    }

    fn text(&mut self, text: &str) {
        self.u64(text.len() as u64);
        self.0.extend_from_slice(text.as_bytes());
    }

    fn interval(&mut self, interval: &Interval) {
        let flags = u8::from(interval.min.is_some())
            | u8::from(interval.max.is_some()) << 1
            | u8::from(interval.max_inclusive) << 2;
        self.u8(flags);
        self.f64(interval.min.unwrap_or(0.0));
        self.f64(interval.max.unwrap_or(0.0));
    }

    fn gate(&mut self, gate: &Gate) {
        match &gate.shape {
            Shape::Polygon { x, y, vertices } => {
                self.u8(SHAPE_POLYGON);
                self.u64(*x as u64);
                self.u64(*y as u64);
                self.u64(vertices.len() as u64);
                for [vx, vy] in vertices {
                    self.f64(*vx);
                    self.f64(*vy);
                }
            }
            Shape::Rectangle {
                x,
                y,
                x_range,
                y_range,
            } => {
                self.u8(SHAPE_RECTANGLE);
                self.u64(*x as u64);
                self.u64(*y as u64);
                self.interval(x_range);
                self.interval(y_range);
            }
            Shape::Range { parameter, range } => {
                self.u8(SHAPE_RANGE);
                self.u64(*parameter as u64);
                self.interval(range);
            }
            Shape::Ellipse { x, y, foci, distance } => {
                self.u8(SHAPE_ELLIPSE);
                self.u64(*x as u64);
                self.u64(*y as u64);
                for value in foci.iter().flatten() {
                    self.f64(*value);
                }
                self.f64(*distance);
            }
        }
        self.u32(gate.resolution);
        self.u8(u8::from(gate.inverted));
    }

    fn rule(&mut self, rule: &Rule) {
        match rule {
            Rule::Gate(gate) => {
                self.u8(RULE_GATE);
                self.gate(gate);
            }
            Rule::Not(other) => {
                self.u8(RULE_NOT);
                self.u64(other.0);
            }
            Rule::And(others) | Rule::Or(others) => {
                self.u8(if matches!(rule, Rule::And(_)) {
                    RULE_AND
                } else {
                    RULE_OR
                });
                self.u64(others.len() as u64);
                for other in others {
                    self.u64(other.0);
                }
            }
        }
    }
}

/// Reads values back, checking every length against the bytes that are
/// left.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn versioned(bytes: &'a [u8]) -> Result<Reader<'a>, GateError> {
        let mut reader = Reader { bytes };
        match reader.u8()? {
            VERSION => Ok(reader),
            other => Err(bad(format!("version {other} is not one this FlowGo reads"))),
        }
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], GateError> {
        let (taken, rest) = self
            .bytes
            .split_at_checked(count)
            .ok_or_else(|| bad("the bytes end too soon"))?;
        self.bytes = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], GateError> {
        let mut array = [0; N];
        array.copy_from_slice(self.take(N)?);
        Ok(array)
    }

    fn u8(&mut self) -> Result<u8, GateError> {
        Ok(self.array::<1>()?[0])
    }

    fn u32(&mut self) -> Result<u32, GateError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn u64(&mut self) -> Result<u64, GateError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    fn f64(&mut self) -> Result<f64, GateError> {
        Ok(f64::from_bits(self.u64()?))
    }

    fn flag(&mut self) -> Result<bool, GateError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(bad(format!("{other} is not a yes or a no"))),
        }
    }

    fn parameter(&mut self) -> Result<usize, GateError> {
        usize::try_from(self.u64()?).map_err(|_| bad("a parameter position is out of range"))
    }

    /// A count of items of at least `item_bytes` each. It is checked against
    /// what is left, so a damaged count cannot ask for memory.
    fn count(&mut self, item_bytes: usize) -> Result<usize, GateError> {
        usize::try_from(self.u64()?)
            .ok()
            .filter(|count| {
                count
                    .checked_mul(item_bytes)
                    .is_some_and(|b| b <= self.bytes.len())
            })
            .ok_or_else(|| bad("a count is larger than the bytes that follow"))
    }

    fn text(&mut self) -> Result<String, GateError> {
        let len = self.count(1)?;
        let text = std::str::from_utf8(self.take(len)?).map_err(|_| bad("a name is not text"))?;
        Ok(text.to_owned())
    }

    fn interval(&mut self) -> Result<Interval, GateError> {
        let flags = self.u8()?;
        if flags > 0b111 {
            return Err(bad("unknown interval flags"));
        }
        let (min, max) = (self.f64()?, self.f64()?);
        Ok(Interval {
            min: (flags & 1 != 0).then_some(min),
            max: (flags & 2 != 0).then_some(max),
            max_inclusive: flags & 4 != 0,
        })
    }

    fn gate(&mut self) -> Result<Gate, GateError> {
        let shape = match self.u8()? {
            SHAPE_POLYGON => {
                let (x, y) = (self.parameter()?, self.parameter()?);
                let count = self.count(16)?;
                let mut vertices = Vec::with_capacity(count);
                for _ in 0..count {
                    vertices.push([self.f64()?, self.f64()?]);
                }
                Shape::Polygon { x, y, vertices }
            }
            SHAPE_RECTANGLE => Shape::Rectangle {
                x: self.parameter()?,
                y: self.parameter()?,
                x_range: self.interval()?,
                y_range: self.interval()?,
            },
            SHAPE_RANGE => Shape::Range {
                parameter: self.parameter()?,
                range: self.interval()?,
            },
            SHAPE_ELLIPSE => Shape::Ellipse {
                x: self.parameter()?,
                y: self.parameter()?,
                foci: [[self.f64()?, self.f64()?], [self.f64()?, self.f64()?]],
                distance: self.f64()?,
            },
            other => return Err(bad(format!("unknown gate shape {other}"))),
        };
        let gate = Gate {
            shape,
            resolution: self.u32()?,
            inverted: self.flag()?,
        };
        gate.validate().map_err(|e| bad(e.to_string()))?;
        Ok(gate)
    }

    fn rule(&mut self) -> Result<Rule, GateError> {
        let tag = self.u8()?;
        Ok(match tag {
            RULE_GATE => Rule::Gate(self.gate()?),
            RULE_NOT => Rule::Not(PopulationId(self.u64()?)),
            RULE_AND | RULE_OR => {
                let count = self.count(8)?;
                if count == 0 {
                    return Err(bad("a boolean gate names no population"));
                }
                let mut others = Vec::with_capacity(count);
                for _ in 0..count {
                    others.push(PopulationId(self.u64()?));
                }
                if tag == RULE_AND {
                    Rule::And(others)
                } else {
                    Rule::Or(others)
                }
            }
            other => return Err(bad(format!("unknown rule {other}"))),
        })
    }

    fn finish<T>(self, value: T) -> Result<T, GateError> {
        if self.bytes.is_empty() {
            Ok(value)
        } else {
            Err(bad(format!("{} bytes follow the definition", self.bytes.len())))
        }
    }
}

impl Gate {
    /// The gate as bytes. See [`Gate::from_bytes`].
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = Writer::versioned();
        writer.gate(self);
        writer.0
    }

    /// Reads a gate written by [`Gate::to_bytes`]. The gate is equal to the
    /// one written, and it has passed [`Gate::validate`].
    ///
    /// # Errors
    ///
    /// [`GateError::InvalidEncoding`] when the bytes are not a usable gate.
    pub fn from_bytes(bytes: &[u8]) -> Result<Gate, GateError> {
        let mut reader = Reader::versioned(bytes)?;
        let gate = reader.gate()?;
        reader.finish(gate)
    }
}

impl Rule {
    /// The rule as bytes. See [`Rule::from_bytes`].
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = Writer::versioned();
        writer.rule(self);
        writer.0
    }

    /// Reads a rule written by [`Rule::to_bytes`].
    ///
    /// # Errors
    ///
    /// [`GateError::InvalidEncoding`] when the bytes are not a usable rule.
    pub fn from_bytes(bytes: &[u8]) -> Result<Rule, GateError> {
        let mut reader = Reader::versioned(bytes)?;
        let rule = reader.rule()?;
        reader.finish(rule)
    }
}

impl Population {
    /// The population as bytes: its id, name, parent and rule. See
    /// [`Population::from_bytes`].
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = Writer::versioned();
        writer.u64(self.id.0);
        writer.text(&self.name);
        writer.u8(u8::from(self.parent.is_some()));
        writer.u64(self.parent.map_or(0, |parent| parent.0));
        writer.rule(&self.rule);
        writer.0
    }

    /// Reads a population written by [`Population::to_bytes`]. Whether its
    /// parent and the populations its rule names exist is checked when it
    /// is put in a tree, by [`GatingTree::insert`](crate::GatingTree::insert).
    ///
    /// # Errors
    ///
    /// [`GateError::InvalidEncoding`] when the bytes are not a usable
    /// population.
    pub fn from_bytes(bytes: &[u8]) -> Result<Population, GateError> {
        let mut reader = Reader::versioned(bytes)?;
        let id = PopulationId(reader.u64()?);
        let name = reader.text()?;
        let has_parent = reader.flag()?;
        let parent = PopulationId(reader.u64()?);
        let population = Population {
            id,
            name,
            parent: has_parent.then_some(parent),
            rule: reader.rule()?,
        };
        reader.finish(population)
    }
}

impl Scale {
    /// The scale as bytes: its kind and its settings. The tables a scale
    /// computes are not stored. They are built again from the settings.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut writer = Writer::versioned();
        // No catch-all arm on purpose: a new scale does not compile until
        // it has an encoding here and in `from_bytes`.
        let (tag, settings): (u8, &[f64]) = match self.settings() {
            // The gain of a linear axis is not part of the scale.
            AxisSettings::Linear(LinearSettings { min, max, gain: _ }) => (SCALE_LINEAR, &[min, max]),
            AxisSettings::Biex(s) => (SCALE_BIEX, &[s.pos, s.neg, s.width_basis, s.max_range]),
            AxisSettings::Log(s) => (SCALE_LOG, &[s.offset, s.decades]),
            AxisSettings::Arcsinh(s) => (SCALE_ARCSINH, &[s.t, s.m, s.a]),
            AxisSettings::Logicle(s) => (SCALE_LOGICLE, &[s.t, s.w, s.m, s.a]),
            AxisSettings::Hyperlog(s) => (SCALE_HYPERLOG, &[s.t, s.w, s.m, s.a]),
        };
        writer.u8(tag);
        for value in settings {
            writer.f64(*value);
        }
        writer.0
    }

    /// Reads a scale written by [`Scale::to_bytes`], through the same
    /// checks as a scale made from its settings.
    ///
    /// # Errors
    ///
    /// [`GateError::InvalidEncoding`] when the bytes are not a usable
    /// scale.
    pub fn from_bytes(bytes: &[u8]) -> Result<Scale, GateError> {
        let mut reader = Reader::versioned(bytes)?;
        let settings = match reader.u8()? {
            SCALE_LINEAR => AxisSettings::Linear(LinearSettings {
                min: reader.f64()?,
                max: reader.f64()?,
                gain: 1.0,
            }),
            SCALE_BIEX => AxisSettings::Biex(BiexSettings {
                pos: reader.f64()?,
                neg: reader.f64()?,
                width_basis: reader.f64()?,
                max_range: reader.f64()?,
            }),
            SCALE_LOG => AxisSettings::Log(LogSettings {
                offset: reader.f64()?,
                decades: reader.f64()?,
            }),
            SCALE_ARCSINH => AxisSettings::Arcsinh(ArcsinhSettings {
                t: reader.f64()?,
                m: reader.f64()?,
                a: reader.f64()?,
            }),
            SCALE_LOGICLE => AxisSettings::Logicle(LogicleSettings {
                t: reader.f64()?,
                w: reader.f64()?,
                m: reader.f64()?,
                a: reader.f64()?,
            }),
            SCALE_HYPERLOG => AxisSettings::Hyperlog(HyperlogSettings {
                t: reader.f64()?,
                w: reader.f64()?,
                m: reader.f64()?,
                a: reader.f64()?,
            }),
            other => return Err(bad(format!("unknown scale {other}"))),
        };
        let settings = reader.finish(settings)?;
        settings.scale().map_err(|e| bad(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gates() -> Vec<Gate> {
        let [q1, q2, q3, q4] = Gate::quadrants(2, 9, 1234.5, -6.75);
        vec![
            Gate::polygon(
                0,
                1,
                vec![[1.5, -2.0], [1.0e5, 0.1], [-0.0, 262_143.9], [7.0, 7.0]],
            ),
            Gate::polygon(3, 300, vec![[0.1, 0.2], [0.3, 0.4], [0.5, 0.6]])
                .with_resolution(512)
                .invert(),
            Gate::rectangle(4, 5, Interval::closed(10.0, 20.0), Interval::at_least(-3.0)),
            Gate::range(6, Interval::below(0.1 + 0.2)),
            Gate::range(7, Interval::unbounded()),
            Gate::ellipse(1, 2, [[100.0, 120.5], [140.25, 99.0]], 80.0),
            q1,
            q2,
            q3,
            q4,
        ]
    }

    fn rules() -> Vec<Rule> {
        let mut rules: Vec<Rule> = gates().into_iter().map(Rule::Gate).collect();
        rules.push(Rule::Not(PopulationId(7)));
        rules.push(Rule::And(vec![PopulationId(1), PopulationId(u64::MAX)]));
        rules.push(Rule::Or(vec![PopulationId(3)]));
        rules
    }

    fn scales() -> Vec<Scale> {
        vec![
            Scale::linear(0.0, 262_144.0).unwrap(),
            Scale::linear(-111.0, 0.1 + 0.2).unwrap(),
            Scale::biex(BiexSettings {
                pos: 4.418_539_922,
                neg: 0.0,
                width_basis: -100.0,
                max_range: 262_144.0,
            })
            .unwrap(),
            Scale::log(LogSettings {
                offset: 1.0,
                decades: 4.0,
            })
            .unwrap(),
            Scale::arcsinh(ArcsinhSettings {
                t: 262_144.0,
                m: 4.5,
                a: 0.0,
            })
            .unwrap(),
            Scale::logicle(LogicleSettings {
                t: 262_144.0,
                w: 0.5,
                m: 4.5,
                a: 0.0,
            })
            .unwrap(),
            Scale::hyperlog(HyperlogSettings {
                t: 262_144.0,
                w: 0.5,
                m: 4.5,
                a: 0.0,
            })
            .unwrap(),
        ]
    }

    #[test]
    fn what_is_written_is_read_back_equal() {
        for gate in gates() {
            let bytes = gate.to_bytes();
            assert_eq!(Gate::from_bytes(&bytes).unwrap(), gate);
            assert_eq!(Gate::from_bytes(&bytes).unwrap().to_bytes(), bytes);
        }
        for (at, rule) in rules().into_iter().enumerate() {
            assert_eq!(Rule::from_bytes(&rule.to_bytes()).unwrap(), rule);
            for parent in [None, Some(PopulationId(at as u64))] {
                let population = Population {
                    id: PopulationId(1000 + at as u64),
                    name: format!("CD{at}+ \u{3b1}\u{3b2} T cells"),
                    parent,
                    rule: rule.clone(),
                };
                assert_eq!(
                    Population::from_bytes(&population.to_bytes()).unwrap(),
                    population
                );
            }
        }
        for scale in scales() {
            let bytes = scale.to_bytes();
            assert_eq!(Scale::from_bytes(&bytes).unwrap(), scale);
            assert!(bytes.len() <= 34);
        }
    }

    #[test]
    fn a_polygon_takes_sixteen_bytes_a_vertex() {
        let gate = Gate::polygon(0, 1, vec![[0.0, 0.0]; 12]);
        assert_eq!(gate.to_bytes().len(), 1 + 1 + 8 + 8 + 8 + 12 * 16 + 4 + 1);
    }

    /// Every way of cutting or changing one byte of a valid encoding is an
    /// error or another valid definition, never a panic or a large
    /// allocation.
    #[test]
    fn damaged_bytes_are_errors_not_panics() {
        let mut encodings: Vec<Vec<u8>> = rules()
            .iter()
            .map(|rule| {
                Population {
                    id: PopulationId(5),
                    name: "Lymphocytes".into(),
                    parent: Some(PopulationId(2)),
                    rule: rule.clone(),
                }
                .to_bytes()
            })
            .collect();
        encodings.extend(scales().iter().map(Scale::to_bytes));
        for bytes in encodings {
            for cut in 0..bytes.len() {
                assert!(Population::from_bytes(&bytes[..cut]).is_err());
                assert!(Scale::from_bytes(&bytes[..cut]).is_err());
            }
            let mut longer = bytes.clone();
            longer.push(0);
            assert!(Population::from_bytes(&longer).is_err());
            assert!(Scale::from_bytes(&longer).is_err());
            for at in 0..bytes.len() {
                for change in [1, 0x55, 0x80, 0xff] {
                    let mut damaged = bytes.clone();
                    damaged[at] ^= change;
                    let _ = Population::from_bytes(&damaged);
                    let _ = Rule::from_bytes(&damaged);
                    let _ = Gate::from_bytes(&damaged);
                    let _ = Scale::from_bytes(&damaged);
                }
            }
        }
    }

    #[test]
    fn unusable_definitions_are_refused() {
        let wrong = |result: Result<Gate, GateError>| matches!(result, Err(GateError::InvalidEncoding(_)));
        assert!(wrong(Gate::from_bytes(&[])));
        assert!(wrong(Gate::from_bytes(&[2])));
        // A polygon with two vertices, and one with a NaN, are not gates.
        let short = Gate::polygon(0, 1, vec![[0.0, 0.0], [1.0, 1.0]]).to_bytes();
        assert!(wrong(Gate::from_bytes(&short)));
        let nan = Gate::polygon(0, 1, vec![[0.0, 0.0], [1.0, f64::NAN], [2.0, 0.0]]).to_bytes();
        assert!(wrong(Gate::from_bytes(&nan)));
        // A linear scale that runs backwards.
        let mut scale = Scale::linear(0.0, 10.0).unwrap().to_bytes();
        scale[2..10].copy_from_slice(&20.0_f64.to_le_bytes());
        assert!(matches!(
            Scale::from_bytes(&scale),
            Err(GateError::InvalidEncoding(_))
        ));
        // An empty boolean rule.
        let mut writer = Writer::versioned();
        writer.u8(RULE_AND);
        writer.u64(0);
        assert!(Rule::from_bytes(&writer.0).is_err());
    }
}
