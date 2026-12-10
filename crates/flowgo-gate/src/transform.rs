//! The scales that are computed from an equation: logarithmic, inverse
//! hyperbolic sine, Logicle and Hyperlog.
//!
//! Each one maps a data value to a position on the axis, 0 at the low end
//! and 1 at the top, and back. The definitions are the published ones:
//!
//! * **Log** is FlowJo's `transforms:log` element as the open-source readers
//!   of FlowJo workspaces compute it (flowWorkspace's cytolib, FlowKit):
//!   `(log10(x) - log10(offset)) / decades`. It is Gating-ML 2.0's `flog`
//!   with `offset = T / 10^M` and `decades = M`.
//! * **Arcsinh** is Gating-ML 2.0's `fasinh`, which the same readers use for
//!   FlowJo's `transforms:fasinh` element.
//! * **Logicle** follows Moore and Parks, "Update for the logicle data scale
//!   including operational code implementations", Cytometry A 81A (2012),
//!   which is also Gating-ML 2.0's `logicle`.
//! * **Hyperlog** follows Gating-ML 2.0's `hyperlog` and the reference code
//!   published with the Logicle update (Bagwell's Hyperlog, as parametrized
//!   by Moore).
//!
//! The arithmetic is checked against two independent references: the C code
//! of the FlowUtils library and a 40-digit evaluation of the definitions.
//! See `tools/reference/transforms/`. Nothing here has been checked against
//! FlowJo itself, because no FlowJo workspace on hand gates on one of these
//! scales. The crate documentation lists what that leaves open.

use std::f64::consts::LN_10;

use crate::error::GateError;
use crate::scale::BiexSettings;

/// Terms of the series used close to the data value zero, where the formal
/// definitions lose digits. Sixteen give full precision on ordinary scales.
const TAYLOR_LENGTH: usize = 16;

/// Steps of Halley's method before the bracketing fallback takes over. The
/// method converges cubically, so a handful is the normal case.
const HALLEY_STEPS: usize = 20;

fn require(ok: bool, why: impl FnOnce() -> String) -> Result<(), GateError> {
    if ok {
        Ok(())
    } else {
        Err(GateError::InvalidScale(why()))
    }
}

/// The two numbers of a FlowJo logarithmic scale, as FlowJo writes them on a
/// `transforms:log` element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogSettings {
    /// `transforms:offset`, the data value at the low end of the axis.
    pub offset: f64,
    /// `transforms:decades`, the decades from the low end to the top.
    pub decades: f64,
}

impl LogSettings {
    /// The settings of an axis that runs from `min` to `max`.
    pub fn from_range(min: f64, max: f64) -> LogSettings {
        LogSettings {
            offset: min,
            decades: max.log10() - min.log10(),
        }
    }

    /// The settings of Gating-ML 2.0's `flog`: `decades` below the top of
    /// scale `top`.
    pub fn from_top(top: f64, decades: f64) -> LogSettings {
        LogSettings {
            offset: top / 10.0_f64.powf(decades),
            decades,
        }
    }

    /// The data value at the top of the axis.
    pub fn top(&self) -> f64 {
        self.offset * 10.0_f64.powf(self.decades)
    }
}

/// A logarithmic axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogScale {
    settings: LogSettings,
}

impl LogScale {
    /// Checks the settings. The offset and the decades must be above zero.
    pub fn new(settings: LogSettings) -> Result<LogScale, GateError> {
        let LogSettings { offset, decades } = settings;
        require(offset.is_finite() && offset > 0.0, || {
            format!("the low end of a log axis must be above zero, not {offset}")
        })?;
        require(decades.is_finite() && decades > 0.0, || {
            format!("a log axis needs more than {decades} decades")
        })?;
        require(settings.top().is_finite(), || {
            format!("{decades} decades above {offset} is beyond what a number can hold")
        })?;
        Ok(LogScale { settings })
    }

    /// The settings the scale was built from.
    pub fn settings(&self) -> LogSettings {
        self.settings
    }

    /// Where a value sits on the axis. Zero and negative values have no
    /// place on a log axis and are infinitely far below it.
    #[inline]
    pub fn position(&self, value: f64) -> f64 {
        if value > 0.0 {
            (value.log10() - self.settings.offset.log10()) / self.settings.decades
        } else if value.is_nan() {
            f64::NAN
        } else {
            f64::NEG_INFINITY
        }
    }

    /// The data value at a position on the axis.
    #[inline]
    pub fn value_at(&self, position: f64) -> f64 {
        self.settings.offset * 10.0_f64.powf(position * self.settings.decades)
    }
}

/// The three numbers of an inverse hyperbolic sine scale, Gating-ML 2.0's
/// `fasinh`, as FlowJo writes them on a `transforms:fasinh` element.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcsinhSettings {
    /// `transforms:T`, the data value at the top of the axis.
    pub t: f64,
    /// `transforms:M`, the decades the scale would cover if it were a log
    /// scale. It sets how wide the linear part around zero is.
    pub m: f64,
    /// `transforms:A`, extra decades of negative values. With 0 the axis
    /// starts at the data value zero.
    pub a: f64,
}

impl ArcsinhSettings {
    /// The settings for the usual `asinh(x / cofactor)` form of this scale.
    pub fn from_cofactor(cofactor: f64, t: f64, a: f64) -> ArcsinhSettings {
        ArcsinhSettings {
            t,
            m: (t / cofactor).asinh() / LN_10,
            a,
        }
    }

    /// The cofactor: the scale is `asinh(x / cofactor)`, shifted and
    /// stretched to fit the axis.
    pub fn cofactor(&self) -> f64 {
        self.t / (self.m * LN_10).sinh()
    }
}

/// An inverse hyperbolic sine axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcsinhScale {
    settings: ArcsinhSettings,
    /// `sinh(M ln 10)`.
    sinh_m: f64,
    /// `A ln 10`.
    shift: f64,
    /// `(M + A) ln 10`.
    span: f64,
}

impl ArcsinhScale {
    /// Checks the settings. `T` and `M` must be above zero and `A` must not
    /// be negative.
    pub fn new(settings: ArcsinhSettings) -> Result<ArcsinhScale, GateError> {
        let ArcsinhSettings { t, m, a } = settings;
        require(t.is_finite() && t > 0.0, || {
            format!("the top of an arcsinh axis must be above zero, not {t}")
        })?;
        require(m.is_finite() && m > 0.0, || {
            format!("an arcsinh axis needs more than {m} decades")
        })?;
        require(a.is_finite() && a >= 0.0, || {
            format!("the negative decades of an arcsinh axis cannot be {a}")
        })?;
        let sinh_m = (m * LN_10).sinh();
        require(sinh_m.is_finite(), || {
            format!("{m} decades are beyond what a number can hold")
        })?;
        Ok(ArcsinhScale {
            settings,
            sinh_m,
            shift: a * LN_10,
            span: (m + a) * LN_10,
        })
    }

    /// The settings the scale was built from.
    pub fn settings(&self) -> ArcsinhSettings {
        self.settings
    }

    /// Where a value sits on the axis.
    #[inline]
    pub fn position(&self, value: f64) -> f64 {
        ((value * self.sinh_m / self.settings.t).asinh() + self.shift) / self.span
    }

    /// The data value at a position on the axis.
    #[inline]
    pub fn value_at(&self, position: f64) -> f64 {
        (position * self.span - self.shift).sinh() * self.settings.t / self.sinh_m
    }
}

/// The four numbers of a Logicle scale, as Gating-ML 2.0 and FlowJo's
/// `transforms:logicle` element name them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicleSettings {
    /// `T`, the data value at the top of the axis.
    pub t: f64,
    /// `W`, the decades of the linear part around zero.
    pub w: f64,
    /// `M`, the decades the axis covers.
    pub m: f64,
    /// `A`, extra decades of negative values.
    pub a: f64,
}

impl LogicleSettings {
    /// FlowJo's biexponential settings for the same curve.
    ///
    /// FlowJo's biexponential scale is a Logicle with these parameters, built
    /// as a table and normalized slightly differently, so its values differ
    /// from the exact Logicle by about one part in a thousand. One open
    /// reader of FlowJo workspaces (CytoML) treats a `transforms:logicle`
    /// element as this biexponential scale; another (FlowKit) treats it as
    /// the exact Logicle. Which of the two FlowJo does is not known.
    pub fn as_flowjo_biex(&self) -> BiexSettings {
        BiexSettings {
            pos: self.m,
            neg: self.a,
            width_basis: -(10.0_f64.powf(2.0 * self.w)),
            max_range: self.t,
        }
    }
}

/// A Logicle axis: logarithmic for large values, linear around zero, with
/// room for negative values.
#[derive(Debug, Clone, PartialEq)]
pub struct Logicle {
    settings: LogicleSettings,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    f: f64,
    x1: f64,
    x_taylor: f64,
    taylor: [f64; TAYLOR_LENGTH],
}

impl Logicle {
    /// Builds the scale. `T` and `M` must be above zero, `W` must be between
    /// 0 and `M / 2`, and `A` between `-W` and `M - 2W`.
    pub fn new(settings: LogicleSettings) -> Result<Logicle, GateError> {
        let LogicleSettings { t, w, m, a } = settings;
        check_twma("Logicle", t, w, m, a)?;
        require(w >= 0.0, || format!("the Logicle width cannot be {w}"))?;

        // The names follow the published code.
        let width = w / (m + a);
        let x2 = a / (m + a);
        let x1 = x2 + width;
        let x0 = x2 + 2.0 * width;
        let b = (m + a) * LN_10;
        let d = logicle_root(b, width);
        let c_a = (x0 * (b + d)).exp();
        let mf_a = (b * x1).exp() - c_a / (d * x1).exp();
        let a_coef = t / ((b.exp() - mf_a) - c_a / d.exp());
        let c = c_a * a_coef;
        let f = -mf_a * a_coef;

        // Close to the data value zero the definition subtracts two nearly
        // equal numbers, so a series around zero is used there.
        let mut positive = a_coef * (b * x1).exp();
        let mut negative = -c / (d * x1).exp();
        let mut taylor = [0.0; TAYLOR_LENGTH];
        for (i, term) in taylor.iter_mut().enumerate() {
            positive *= b / (i + 1) as f64;
            negative *= -d / (i + 1) as f64;
            *term = positive + negative;
        }
        // The Logicle condition makes this term exactly zero.
        taylor[1] = 0.0;

        let scale = Logicle {
            settings,
            a: a_coef,
            b,
            c,
            d,
            f,
            x1,
            x_taylor: x1 + width / 4.0,
            taylor,
        };
        require(scale.is_usable(), || {
            "these Logicle settings are beyond what a number can hold".into()
        })?;
        Ok(scale)
    }

    fn is_usable(&self) -> bool {
        [self.a, self.b, self.c, self.d, self.f]
            .iter()
            .all(|v| v.is_finite())
            && self.taylor.iter().all(|v| v.is_finite())
            && self.a > 0.0
            && self.taylor[0] > 0.0
    }

    /// The settings the scale was built from.
    pub fn settings(&self) -> LogicleSettings {
        self.settings
    }

    /// The position of the data value zero.
    pub fn zero_position(&self) -> f64 {
        self.x1
    }

    fn series(&self, position: f64) -> f64 {
        let x = position - self.x1;
        let mut sum = self.taylor[TAYLOR_LENGTH - 1] * x;
        for term in self.taylor[2..TAYLOR_LENGTH - 1].iter().rev() {
            sum = (sum + term) * x;
        }
        (sum * x + self.taylor[0]) * x
    }

    /// The curve at or above the zero position.
    fn upper(&self, position: f64) -> f64 {
        if position < self.x_taylor {
            self.series(position)
        } else {
            (self.a * (self.b * position).exp() + self.f) - self.c / (self.d * position).exp()
        }
    }

    /// The data value at a position on the axis.
    pub fn value_at(&self, position: f64) -> f64 {
        if position < self.x1 {
            -self.upper(2.0 * self.x1 - position)
        } else {
            self.upper(position)
        }
    }

    /// Where a value sits on the axis. This solves the equation of the scale
    /// for each value, so use bin edges, not this, to place a whole column.
    pub fn position(&self, value: f64) -> f64 {
        let magnitude = value.abs();
        if magnitude == 0.0 || !magnitude.is_finite() {
            // Zero, NaN and the infinities need no solving.
            return if magnitude == 0.0 { self.x1 } else { value };
        }
        let guess = if magnitude < self.f {
            self.x1 + magnitude / self.taylor[0]
        } else {
            (magnitude / self.a).ln() / self.b
        };
        let x = solve_position(
            magnitude,
            guess.max(self.x1),
            self.x1,
            |x| {
                let ae2bx = self.a * (self.b * x).exp();
                let ce2mdx = self.c / (self.d * x).exp();
                let y = if x < self.x_taylor {
                    self.series(x) - magnitude
                } else {
                    (ae2bx + self.f) - (ce2mdx + magnitude)
                };
                let abe2bx = self.b * ae2bx;
                let cde2mdx = self.d * ce2mdx;
                (y, abe2bx + cde2mdx, self.b * abe2bx - self.d * cde2mdx)
            },
            |x| self.upper(x),
        );
        if value < 0.0 { 2.0 * self.x1 - x } else { x }
    }
}

/// The four numbers of a Hyperlog scale, as Gating-ML 2.0 names them.
///
/// FlowJo offers a Hyperlog scale, but no FlowJo workspace with one has been
/// seen, so the attribute names of its `transforms:hyperlog` element are
/// taken from Gating-ML 2.0, whose namespace FlowJo's transform elements
/// use.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HyperlogSettings {
    /// `T`, the data value at the top of the axis.
    pub t: f64,
    /// `W`, the decades of the linear part around zero.
    pub w: f64,
    /// `M`, the decades the axis covers.
    pub m: f64,
    /// `A`, extra decades of negative values.
    pub a: f64,
}

/// A Hyperlog axis: like [`Logicle`], logarithmic for large values and linear
/// around zero, with a different blend between the two.
#[derive(Debug, Clone, PartialEq)]
pub struct Hyperlog {
    settings: HyperlogSettings,
    a: f64,
    b: f64,
    c: f64,
    f: f64,
    width: f64,
    x1: f64,
    x_taylor: f64,
    value_at_x0: f64,
    taylor: [f64; TAYLOR_LENGTH],
}

impl Hyperlog {
    /// Builds the scale. `T`, `M` and `W` must be above zero, `W` at most
    /// `M / 2`, and `A` between `-W` and `M - 2W`.
    pub fn new(settings: HyperlogSettings) -> Result<Hyperlog, GateError> {
        let HyperlogSettings { t, w, m, a } = settings;
        check_twma("Hyperlog", t, w, m, a)?;
        require(w > 0.0, || {
            format!("the Hyperlog width must be above zero, not {w}")
        })?;

        let width = w / (m + a);
        let x2 = a / (m + a);
        let x1 = x2 + width;
        let x0 = x2 + 2.0 * width;
        let b = (m + a) * LN_10;
        let e0 = (b * x0).exp();
        let c_a = e0 / width;
        let f_a = (b * x1).exp() + c_a * x1;
        let a_coef = t / ((b.exp() + c_a) - f_a);
        let c = c_a * a_coef;
        let f = f_a * a_coef;

        let mut coefficient = a_coef * (b * x1).exp();
        let mut taylor = [0.0; TAYLOR_LENGTH];
        for (i, term) in taylor.iter_mut().enumerate() {
            coefficient *= b / (i + 1) as f64;
            *term = coefficient;
        }
        // The linear term of the Hyperlog.
        taylor[0] += c;

        let mut scale = Hyperlog {
            settings,
            a: a_coef,
            b,
            c,
            f,
            width,
            x1,
            x_taylor: x1 + width / 4.0,
            value_at_x0: 0.0,
            taylor,
        };
        scale.value_at_x0 = scale.upper(x0);
        require(scale.is_usable(), || {
            "these Hyperlog settings are beyond what a number can hold".into()
        })?;
        Ok(scale)
    }

    fn is_usable(&self) -> bool {
        [self.a, self.b, self.c, self.f, self.value_at_x0]
            .iter()
            .all(|v| v.is_finite())
            && self.taylor.iter().all(|v| v.is_finite())
            && self.a > 0.0
            && self.value_at_x0 > 0.0
    }

    /// The settings the scale was built from.
    pub fn settings(&self) -> HyperlogSettings {
        self.settings
    }

    /// The position of the data value zero.
    pub fn zero_position(&self) -> f64 {
        self.x1
    }

    fn series(&self, position: f64) -> f64 {
        let x = position - self.x1;
        let mut sum = self.taylor[TAYLOR_LENGTH - 1] * x;
        for term in self.taylor[..TAYLOR_LENGTH - 1].iter().rev() {
            sum = (sum + term) * x;
        }
        sum
    }

    /// The curve at or above the zero position.
    fn upper(&self, position: f64) -> f64 {
        if position < self.x_taylor {
            self.series(position)
        } else {
            (self.a * (self.b * position).exp() + self.c * position) - self.f
        }
    }

    /// The data value at a position on the axis.
    pub fn value_at(&self, position: f64) -> f64 {
        if position < self.x1 {
            -self.upper(2.0 * self.x1 - position)
        } else {
            self.upper(position)
        }
    }

    /// Where a value sits on the axis. This solves the equation of the scale
    /// for each value, so use bin edges, not this, to place a whole column.
    pub fn position(&self, value: f64) -> f64 {
        let magnitude = value.abs();
        if magnitude == 0.0 || !magnitude.is_finite() {
            return if magnitude == 0.0 { self.x1 } else { value };
        }
        let guess = if magnitude < self.value_at_x0 {
            self.x1 + magnitude * self.width / self.value_at_x0
        } else {
            (magnitude / self.a).ln() / self.b
        };
        let x = solve_position(
            magnitude,
            guess.max(self.x1),
            self.x1,
            |x| {
                let ae2bx = self.a * (self.b * x).exp();
                let y = if x < self.x_taylor {
                    self.series(x) - magnitude
                } else {
                    (ae2bx + self.c * x) - (self.f + magnitude)
                };
                let abe2bx = self.b * ae2bx;
                (y, abe2bx + self.c, self.b * abe2bx)
            },
            |x| self.upper(x),
        );
        if value < 0.0 { 2.0 * self.x1 - x } else { x }
    }
}

/// The limits Logicle and Hyperlog share: `T` and `M` above zero, `W` at
/// most `M / 2`, and `A` between `-W` and `M - 2W`.
fn check_twma(name: &str, t: f64, w: f64, m: f64, a: f64) -> Result<(), GateError> {
    require(
        t.is_finite() && w.is_finite() && m.is_finite() && a.is_finite(),
        || format!("a {name} setting is not a finite number"),
    )?;
    require(t > 0.0, || {
        format!("the top of a {name} axis must be above zero, not {t}")
    })?;
    require(m > 0.0, || format!("a {name} axis needs more than {m} decades"))?;
    require(2.0 * w <= m, || {
        format!("a {name} width of {w} is more than half of {m} decades")
    })?;
    require(-a <= w && a + w <= m - w, || {
        format!("{a} negative decades do not fit a {name} axis of {m} decades and width {w}")
    })
}

/// The root `d` of `2 (ln d - ln b) + w (d + b) = 0` between 0 and `b`, the
/// constant that makes the Logicle curve smooth at zero. Newton's method
/// inside a bracket that bisection keeps, as in the published code.
fn logicle_root(b: f64, w: f64) -> f64 {
    // With no linear part the curve is an inverse hyperbolic sine.
    if w == 0.0 {
        return b;
    }
    let tolerance = 2.0 * b * f64::EPSILON;
    let (mut lo, mut hi) = (0.0_f64, b);
    let mut d = (lo + hi) / 2.0;
    let mut last_delta = hi - lo;
    let f_b = -2.0 * b.ln() + w * b;
    let mut f = 2.0 * d.ln() + w * d + f_b;
    let mut last_f = f64::NAN;
    for _ in 0..200 {
        let df = 2.0 / d + w;
        let delta;
        if ((d - hi) * df - f) * ((d - lo) * df - f) >= 0.0 || (1.9 * f).abs() > (last_delta * df).abs() {
            // Newton's method would leave the bracket or is too slow.
            delta = (hi - lo) / 2.0;
            d = lo + delta;
            if d == lo {
                return d;
            }
        } else {
            delta = f / df;
            let before = d;
            d -= delta;
            if d == before {
                return d;
            }
        }
        if delta.abs() < tolerance {
            return d;
        }
        last_delta = delta;
        f = 2.0 * d.ln() + w * d + f_b;
        if f == 0.0 || f == last_f {
            return d;
        }
        last_f = f;
        if f < 0.0 {
            lo = d;
        } else {
            hi = d;
        }
    }
    d
}

/// Solves `curve(x) = value` for a `value` above zero on a curve that rises
/// from 0 at `zero`.
///
/// `derivatives` returns `curve(x) - value` and the first two derivatives of
/// the curve. Halley's method, as in the published code, finds the answer in
/// a few steps. If it ever fails to settle, a plain bisection finishes the
/// job, so the function always returns and never returns nonsense.
fn solve_position(
    value: f64,
    guess: f64,
    zero: f64,
    derivatives: impl Fn(f64) -> (f64, f64, f64),
    curve: impl Fn(f64) -> f64,
) -> f64 {
    let mut x = guess;
    for _ in 0..HALLEY_STEPS {
        let (y, dy, ddy) = derivatives(x);
        let delta = y / (dy * (1.0 - y * ddy / (2.0 * dy * dy)));
        if !delta.is_finite() {
            break;
        }
        x -= delta;
        if delta.abs() < 3.0 * f64::EPSILON * x.abs().max(1.0) {
            return x;
        }
    }

    // The curve is 0 at `zero` and grows without bound, so a bracket exists.
    let mut lo = zero;
    let mut hi = zero.max(1.0);
    while curve(hi) < value {
        lo = hi;
        hi *= 2.0;
        if !hi.is_finite() {
            return f64::INFINITY;
        }
    }
    for _ in 0..200 {
        let middle = lo + (hi - lo) / 2.0;
        if middle <= lo || middle >= hi {
            break;
        }
        if curve(middle) < value {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    hi
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(got: f64, want: f64, tolerance: f64, what: &str) {
        assert!((got - want).abs() <= tolerance, "{what}: got {got}, want {want}");
    }

    /// The parameters of the examples in the Gating-ML 2.0 specification.
    const EXAMPLE: (f64, f64, f64, f64) = (1000.0, 1.0, 4.0, 0.0);

    #[test]
    fn log_axis_runs_from_offset_to_top() {
        let scale = LogScale::new(LogSettings {
            offset: 1.0,
            decades: 5.0,
        })
        .unwrap();
        assert_eq!(scale.position(1.0), 0.0);
        close(scale.position(100_000.0), 1.0, 1e-13, "top of the axis");
        close(scale.position(1000.0), 0.6, 1e-13, "three decades of five");
        assert_eq!(scale.position(0.0), f64::NEG_INFINITY);
        assert_eq!(scale.position(-3.0), f64::NEG_INFINITY);
        assert!(scale.position(f64::NAN).is_nan());
        assert!(scale.position(0.1) < 0.0);
        assert_eq!(scale.value_at(0.0), 1.0);
        close(scale.value_at(1.0), 100_000.0, 1e-9, "top");
        close(scale.settings().top(), 100_000.0, 1e-9, "top in data units");

        // Gating-ML's flog(x; T, M) = log10(x / T) / M + 1.
        let flog = LogScale::new(LogSettings::from_top(10_000.0, 5.0)).unwrap();
        close(flog.position(10.0), 0.4, 1e-13, "flog");
        close(flog.position(10_000.0), 1.0, 1e-13, "flog top");
        let ranged = LogSettings::from_range(10.0, 100_000.0);
        assert_eq!(ranged.offset, 10.0);
        close(ranged.decades, 4.0, 1e-13, "decades of a range");
    }

    #[test]
    fn arcsinh_matches_its_definition() {
        let (t, m, a) = (1000.0, 4.0, 1.0);
        let scale = ArcsinhScale::new(ArcsinhSettings { t, m, a }).unwrap();
        // With A = 1 of M + A = 5 decades, zero sits a fifth of the way up.
        close(scale.position(0.0), 0.2, 1e-13, "zero");
        close(scale.position(t), 1.0, 1e-13, "top");
        for value in [-10.0, -1.0, 0.3, 3.0, 100.0, 5000.0] {
            let want = ((value * (m * LN_10).sinh() / t).asinh() + a * LN_10) / ((m + a) * LN_10);
            close(scale.position(value), want, 1e-13, "definition");
            close(
                scale.value_at(scale.position(value)),
                value,
                1e-11 * value.abs(),
                "round trip",
            );
        }
        // The curve is odd around the position of zero.
        close(
            scale.position(-3.0) + scale.position(3.0),
            2.0 * scale.position(0.0),
            1e-13,
            "symmetry",
        );
    }

    #[test]
    fn arcsinh_cofactor_is_the_same_scale() {
        let settings = ArcsinhSettings::from_cofactor(150.0, 262_144.0, 0.0);
        close(settings.cofactor(), 150.0, 1e-9, "cofactor");
        let scale = ArcsinhScale::new(settings).unwrap();
        // position(x) = asinh(x / cofactor) / asinh(T / cofactor)
        for value in [-500.0, 0.0, 75.0, 150.0, 9000.0, 262_144.0] {
            let want = (value / 150.0_f64).asinh() / (262_144.0 / 150.0_f64).asinh();
            close(scale.position(value), want, 1e-14, "cofactor form");
        }
    }

    #[test]
    fn logicle_landmarks() {
        let (t, w, m, a) = EXAMPLE;
        let scale = Logicle::new(LogicleSettings { t, w, m, a }).unwrap();
        // Zero sits W / (M + A) of the way up, and T at the top.
        assert_eq!(scale.zero_position(), 0.25);
        assert_eq!(scale.position(0.0), 0.25);
        close(scale.position(t), 1.0, 1e-14, "top");
        close(scale.value_at(1.0), t, 1e-10, "value at the top");
        assert_eq!(scale.value_at(0.25), 0.0);
        // The curve is odd around the position of zero.
        for value in [0.01, 0.3, 5.0, 80.0] {
            close(
                scale.position(value) + scale.position(-value),
                0.5,
                1e-13,
                "symmetry",
            );
        }
        // Far above the linear part the scale is a log scale: one decade of
        // data is 1 / M of the axis.
        close(
            scale.position(1000.0) - scale.position(100.0),
            0.25,
            0.02,
            "a decade",
        );
    }

    #[test]
    fn logicle_and_hyperlog_round_trip_and_rise() {
        let logicle = Logicle::new(LogicleSettings {
            t: 262_144.0,
            w: 0.5,
            m: 4.5,
            a: 0.0,
        })
        .unwrap();
        let hyperlog = Hyperlog::new(HyperlogSettings {
            t: 262_144.0,
            w: 0.5,
            m: 4.5,
            a: 0.0,
        })
        .unwrap();
        let mut last = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for step in -200..=1400 {
            let position = f64::from(step) / 1000.0;
            let values = (logicle.value_at(position), hyperlog.value_at(position));
            assert!(values.0 > last.0 && values.1 > last.1, "rising at {position}");
            last = values;
            close(logicle.position(values.0), position, 1e-12, "logicle round trip");
            close(
                hyperlog.position(values.1),
                position,
                1e-12,
                "hyperlog round trip",
            );
        }
    }

    #[test]
    fn hyperlog_landmarks() {
        let (t, w, m, a) = EXAMPLE;
        let scale = Hyperlog::new(HyperlogSettings { t, w, m, a }).unwrap();
        assert_eq!(scale.zero_position(), 0.25);
        assert_eq!(scale.position(0.0), 0.25);
        close(scale.position(t), 1.0, 1e-14, "top");
        close(scale.value_at(1.0), t, 1e-10, "value at the top");
        for value in [0.01, 0.3, 5.0, 80.0] {
            close(
                scale.position(value) + scale.position(-value),
                0.5,
                1e-13,
                "symmetry",
            );
        }
    }

    #[test]
    fn extreme_values_get_an_answer() {
        let logicle = Logicle::new(LogicleSettings {
            t: 262_144.0,
            w: 0.5,
            m: 4.5,
            a: 0.0,
        })
        .unwrap();
        let hyperlog = Hyperlog::new(HyperlogSettings {
            t: 262_144.0,
            w: 0.5,
            m: 4.5,
            a: 0.0,
        })
        .unwrap();
        for value in [1e-300, 1e-12, 1e12, 1e100, 1e300, f64::MAX, f64::MIN_POSITIVE] {
            for sign in [1.0, -1.0] {
                let l = logicle.position(sign * value);
                let h = hyperlog.position(sign * value);
                assert!(l.is_finite() && h.is_finite(), "{value}: {l} {h}");
                // The smallest values are too close to zero to tell apart
                // from it, but never land on the wrong side.
                let (lz, hz) = (logicle.zero_position(), hyperlog.zero_position());
                assert!(
                    if sign > 0.0 {
                        l >= lz && h >= hz
                    } else {
                        l <= lz && h <= hz
                    },
                    "{value}"
                );
            }
        }
        assert_eq!(logicle.position(f64::INFINITY), f64::INFINITY);
        assert_eq!(logicle.position(f64::NEG_INFINITY), f64::NEG_INFINITY);
        assert!(logicle.position(f64::NAN).is_nan());
        assert_eq!(hyperlog.position(f64::INFINITY), f64::INFINITY);
        assert!(hyperlog.position(f64::NAN).is_nan());
        assert!(logicle.value_at(f64::NAN).is_nan());
    }

    #[test]
    fn logicle_without_a_linear_part_is_an_arcsinh() {
        // W = 0 makes the Logicle the inverse hyperbolic sine with A = 0.
        let logicle = Logicle::new(LogicleSettings {
            t: 1000.0,
            w: 0.0,
            m: 4.0,
            a: 0.0,
        })
        .unwrap();
        let arcsinh = ArcsinhScale::new(ArcsinhSettings {
            t: 1000.0,
            m: 4.0,
            a: 0.0,
        })
        .unwrap();
        for value in [-20.0, 0.0, 0.05, 2.0, 40.0, 1000.0, 30_000.0] {
            close(logicle.position(value), arcsinh.position(value), 1e-13, "W = 0");
        }
    }

    #[test]
    fn bad_settings_are_errors() {
        let bad_log = [
            LogSettings {
                offset: 0.0,
                decades: 5.0,
            },
            LogSettings {
                offset: -1.0,
                decades: 5.0,
            },
            LogSettings {
                offset: 1.0,
                decades: 0.0,
            },
            LogSettings {
                offset: 1.0,
                decades: f64::NAN,
            },
            LogSettings {
                offset: 1.0,
                decades: 400.0,
            },
        ];
        for settings in bad_log {
            assert!(LogScale::new(settings).is_err(), "{settings:?}");
        }
        let bad_arcsinh = [
            ArcsinhSettings {
                t: 0.0,
                m: 4.0,
                a: 0.0,
            },
            ArcsinhSettings {
                t: 1000.0,
                m: 0.0,
                a: 0.0,
            },
            ArcsinhSettings {
                t: 1000.0,
                m: 4.0,
                a: -1.0,
            },
            ArcsinhSettings {
                t: 1000.0,
                m: 400.0,
                a: 0.0,
            },
        ];
        for settings in bad_arcsinh {
            assert!(ArcsinhScale::new(settings).is_err(), "{settings:?}");
        }
        // T, W, M, A.
        let bad = [
            (0.0, 0.5, 4.5, 0.0),
            (1000.0, 0.5, 0.0, 0.0),
            (1000.0, -0.1, 4.5, 0.0),
            (1000.0, 2.5, 4.5, 0.0),
            (1000.0, 0.5, 4.5, -1.0),
            (1000.0, 0.5, 4.5, 4.0),
            (f64::NAN, 0.5, 4.5, 0.0),
            (1000.0, 0.5, 4000.0, 0.0),
        ];
        for (t, w, m, a) in bad {
            assert!(
                Logicle::new(LogicleSettings { t, w, m, a }).is_err(),
                "{t} {w} {m} {a}"
            );
            assert!(
                Hyperlog::new(HyperlogSettings { t, w, m, a }).is_err(),
                "{t} {w} {m} {a}"
            );
        }
        // A Hyperlog needs a linear part; a Logicle does not.
        assert!(
            Hyperlog::new(HyperlogSettings {
                t: 1000.0,
                w: 0.0,
                m: 4.0,
                a: 0.0
            })
            .is_err()
        );
    }

    #[test]
    fn logicle_as_flowjo_biex_has_the_same_shape() {
        let settings = LogicleSettings {
            t: 262_144.0,
            w: 0.5,
            m: 4.5,
            a: 0.0,
        };
        let biex = settings.as_flowjo_biex();
        assert_eq!(biex.pos, 4.5);
        assert_eq!(biex.neg, 0.0);
        close(biex.width_basis, -10.0, 1e-12, "width basis");
        assert_eq!(biex.max_range, 262_144.0);
    }
}
