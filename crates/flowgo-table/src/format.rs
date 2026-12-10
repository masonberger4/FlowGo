//! How numbers are written in a table: FlowJo's way, or in full.

use crate::definition::ValueKind;

/// The value from which FlowJo keeps only three significant digits.
///
/// In FlowJo's exports 342,525 is written whole and 525,114 is written as
/// 525,000. Where between the two the change happens is an assumption.
pub const LARGE: f64 = 500_000.0;

/// How the numbers of a table are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NumberStyle {
    /// The way FlowJo exports them: rounded as [`flowjo_number`]
    /// describes, frequencies as text with a percent
    /// sign, and the Mean and SD rows computed from the rounded values.
    /// A table exported this way equals FlowJo's, cell for cell.
    #[default]
    FlowJo,
    /// Every number in full, as a number, with the Mean and SD rows computed
    /// from the full values. For further analysis of the export.
    Full,
}

/// One cell of an exported table.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// Nothing: the sample has no such population, parameter or keyword, or
    /// the statistic has no value.
    Empty,
    /// Text: a header, a sample's name, a keyword's value, or a frequency
    /// the way FlowJo writes it (`83.0 %`).
    Text(String),
    /// A number. Excel gets `value` as a numeric cell and CSV gets `text`,
    /// and the two always say the same thing.
    Number {
        /// The number as exported, after any rounding.
        value: f64,
        /// The number as written.
        text: String,
    },
}

impl Cell {
    /// The cell as text, empty for an empty cell.
    pub fn text(&self) -> &str {
        match self {
            Cell::Empty => "",
            Cell::Text(text) | Cell::Number { text, .. } => text,
        }
    }
}

/// A cell, and the number it adds to its column's Mean and SD.
pub(crate) struct Shown {
    pub cell: Cell,
    pub number: Option<f64>,
}

/// Writes a number of a column the way `style` asks for.
pub(crate) fn show_number(value: f64, kind: ValueKind, style: NumberStyle) -> Shown {
    if !value.is_finite() {
        return Shown {
            cell: Cell::Empty,
            number: None,
        };
    }
    let whole_count = kind == ValueKind::Count && value.fract() == 0.0;
    let text = match style {
        NumberStyle::FlowJo if !whole_count => flowjo_number(value),
        _ => format!("{value}"),
    };
    // What FlowJo's own Mean and SD rows count is the number as written.
    let value = match style {
        NumberStyle::FlowJo => text.parse().unwrap_or(value),
        NumberStyle::Full => value,
    };
    let cell = match (style, kind) {
        (NumberStyle::FlowJo, ValueKind::Percentage) => Cell::Text(format!("{text} %")),
        _ => Cell::Number { value, text },
    };
    Shown {
        cell,
        number: Some(value),
    }
}

/// A finite number the way FlowJo writes it in a table.
///
/// Measured on four tables FlowJo 10.10.1 exported (768 cells and their 32
/// Mean and SD cells), which this rule reproduces without exception:
///
/// * A value has no decimals from 100 up, one decimal from 10 up, and two
///   decimals below 10. Trailing zeros stay: `83.0`, `1.70`.
/// * A value of [`LARGE`] or more keeps three significant digits and is
///   written whole: 904,452.7 becomes `904000`.
/// * Ties round half to even, on the shortest decimal form of the value:
///   81.25 is `81.2`, 83.75 is `83.8`, 6920.5 is `6920`, and a mean of
///   exactly 78.45 is `78.4`.
///
/// In a table, a frequency is then written as text, the number, a space and
/// a percent sign (`83.0 %`), and every other statistic is a number.
///
/// Not settled, because the four tables hold no such value: anything below
/// 0.1, negative values, a value that rounds across 10 or 100 (99.96 is
/// written `100.0` here), where exactly large values start to lose digits
/// (the tables put it between 342,526 and 525,114), and whether FlowJo
/// also cuts event counts that large (in a table here, a count is never
/// rounded).
///
/// ```
/// use flowgo_table::flowjo_number;
///
/// assert_eq!(flowjo_number(176_778.898), "176779");
/// assert_eq!(flowjo_number(83.04), "83.0");
/// assert_eq!(flowjo_number(0.776), "0.78");
/// assert_eq!(flowjo_number(81.25), "81.2");
/// assert_eq!(flowjo_number(904_452.7), "904000");
/// ```
pub fn flowjo_number(value: f64) -> String {
    let magnitude = value.abs();
    let (mut digits, mut point) = decimal_digits(magnitude);
    let decimals: i32 = if magnitude >= 100.0 {
        0
    } else if magnitude >= 10.0 {
        1
    } else {
        2
    };
    let keep = if magnitude >= LARGE {
        3
    } else {
        point.saturating_add(decimals)
    };
    round_half_even(&mut digits, &mut point, keep);

    let digit_at = |position: i32| -> char {
        usize::try_from(position)
            .ok()
            .and_then(|at| digits.get(at))
            .map_or('0', |digit| char::from(b'0' + digit))
    };
    let mut text = String::new();
    if value < 0.0 && digits.iter().any(|digit| *digit != 0) {
        text.push('-');
    }
    if point <= 0 {
        text.push('0');
    }
    text.extend((0..point).map(digit_at));
    if decimals > 0 {
        text.push('.');
        text.extend((point..point.saturating_add(decimals)).map(digit_at));
    }
    text
}

/// The shortest decimal digits that read back as `magnitude`, and how many
/// of them come before the decimal point: 78.45 is `[7, 8, 4, 5]` and 2,
/// 0.0625 is `[6, 2, 5]` and -1.
fn decimal_digits(magnitude: f64) -> (Vec<u8>, i32) {
    let scientific = format!("{magnitude:e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|digit| digit - b'0')
        .collect();
    (digits, exponent.parse::<i32>().unwrap_or(0).saturating_add(1))
}

/// Cuts `digits` to its first `keep`, rounding half to even.
fn round_half_even(digits: &mut Vec<u8>, point: &mut i32, keep: i32) {
    let Ok(keep) = usize::try_from(keep) else {
        // The first digit is already too small to count.
        digits.clear();
        return;
    };
    if keep >= digits.len() {
        return;
    }
    let next = digits[keep];
    let more = digits[keep + 1..].iter().any(|digit| *digit != 0);
    let odd = keep > 0 && digits[keep - 1] % 2 == 1;
    let up = next > 5 || (next == 5 && (more || odd));
    digits.truncate(keep);
    if !up {
        return;
    }
    for digit in digits.iter_mut().rev() {
        if *digit == 9 {
            *digit = 0;
        } else {
            *digit += 1;
            return;
        }
    }
    // Every digit was a 9: 99.96 becomes 100.0.
    digits.insert(0, 1);
    *point = point.saturating_add(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_follow_the_size_of_the_value() {
        let cases = [
            (176_778.898, "176779"),
            (5956.2, "5956"),
            (100.0, "100"),
            (83.04, "83.0"),
            (10.0, "10.0"),
            (2.776, "2.78"),
            (1.7, "1.70"),
            (0.776, "0.78"),
            (0.0, "0.00"),
            (0.004, "0.00"),
            (0.006, "0.01"),
            (-12.34, "-12.3"),
            (-0.001, "0.00"),
            (99.96, "100.0"),
            (9.996, "10.00"),
            (1e-300, "0.00"),
        ];
        for (value, text) in cases {
            assert_eq!(flowjo_number(value), text, "{value}");
        }
    }

    #[test]
    fn ties_round_half_to_even() {
        let cases = [
            (81.25, "81.2"),
            (83.75, "83.8"),
            (6920.5, "6920"),
            (6921.5, "6922"),
            (0.125, "0.12"),
            (0.375, "0.38"),
            (0.005, "0.00"),
            (0.015, "0.02"),
            // The nearest double to 78.45 is a little above it. FlowJo rounds
            // the decimal form, so this is still a tie.
            (78.45, "78.4"),
            (78.55, "78.6"),
            // Not a tie, and not single precision, where it would be 232107.5.
            (232_107.496_261_596_7, "232107"),
        ];
        for (value, text) in cases {
            assert_eq!(flowjo_number(value), text, "{value}");
        }
    }

    #[test]
    fn large_values_keep_three_digits() {
        let cases = [
            (499_999.4, "499999"),
            (500_000.0, "500000"),
            (612_345.6, "612000"),
            (612_500.0, "612000"),
            (613_500.0, "614000"),
            (999_600.0, "1000000"),
            (1_234_567.0, "1230000"),
            (-750_499.0, "-750000"),
            (1.5e21, "1500000000000000000000"),
        ];
        for (value, text) in cases {
            assert_eq!(flowjo_number(value), text, "{value}");
        }
    }

    #[test]
    fn cells_carry_what_is_written() {
        let shown = show_number(83.04, ValueKind::Percentage, NumberStyle::FlowJo);
        assert_eq!(shown.cell, Cell::Text("83.0 %".into()));
        assert_eq!(shown.number, Some(83.0));

        let shown = show_number(176_778.898, ValueKind::Plain, NumberStyle::FlowJo);
        assert_eq!(
            shown.cell,
            Cell::Number {
                value: 176_779.0,
                text: "176779".into()
            }
        );

        // A count is never cut to three digits.
        let shown = show_number(1_234_567.0, ValueKind::Count, NumberStyle::FlowJo);
        assert_eq!(shown.cell.text(), "1234567");
        assert_eq!(shown.number, Some(1_234_567.0));

        let shown = show_number(83.04, ValueKind::Percentage, NumberStyle::Full);
        assert_eq!(
            shown.cell,
            Cell::Number {
                value: 83.04,
                text: "83.04".into()
            }
        );

        assert_eq!(
            show_number(f64::NAN, ValueKind::Plain, NumberStyle::FlowJo).cell,
            Cell::Empty
        );
    }
}
