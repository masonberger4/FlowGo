//! Derived parameters: new parameters computed from a sample's others by a
//! formula, such as a ratio of two detectors.
//!
//! A formula names parameters in square brackets, `[FSC-A] / [SSC-A]`, and
//! may use numbers, `+ - * / %`, `^` for powers, parentheses, the constant
//! `pi` and the functions FlowJo's derived parameter editor lists: `abs`,
//! `ceil`, `floor`, `neg`, `round`, `max`, `min`, `pow`, `exp`, `ln`, `log`
//! (base 10), `sqrt`, `acos`, `asin`, `atan`, `cos`, `sin`, `tan`, `cosh`,
//! `sinh` and `tanh`.
//!
//! A [`Formula`] is parsed once. [`Formula::bind`] fits it to one sample's
//! parameter names, and [`CacheSource::add_derived`](crate::CacheSource::add_derived)
//! computes its column through the event cache.
//!
//! Not checked against FlowJo: where a result is not a finite number (a
//! division by zero, the logarithm of a negative number) the event's value
//! is 0, so that no plot or gate meets a value it cannot place.

use std::fmt;

use flowgo_gate::ParameterId;

use crate::error::AnalysisError;

/// The longest formula accepted, in characters.
const MAX_CHARS: usize = 2_000;

/// How deep parentheses and function calls may nest.
const MAX_DEPTH: usize = 64;

/// A parsed formula.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    root: Node,
    /// The parameter names the formula uses, each once, in the order they
    /// first appear.
    names: Vec<String>,
}

/// A formula fitted to one sample: each parameter it names is a position of
/// that sample.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundFormula {
    root: Node,
    inputs: Vec<ParameterId>,
}

#[derive(Debug, Clone, PartialEq)]
enum Node {
    Number(f64),
    /// The n-th name of the formula, or the n-th input of a bound formula.
    Input(usize),
    Negate(Box<Node>),
    Binary(Op, Box<Node>, Box<Node>),
    Call(Function, Vec<Node>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Power,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Function {
    Abs,
    Ceil,
    Floor,
    Neg,
    Round,
    Max,
    Min,
    Pow,
    Exp,
    Ln,
    Log,
    Sqrt,
    Acos,
    Asin,
    Atan,
    Cos,
    Sin,
    Tan,
    Cosh,
    Sinh,
    Tanh,
}

const FUNCTIONS: [(&str, Function); 21] = [
    ("abs", Function::Abs),
    ("ceil", Function::Ceil),
    ("floor", Function::Floor),
    ("neg", Function::Neg),
    ("round", Function::Round),
    ("max", Function::Max),
    ("min", Function::Min),
    ("pow", Function::Pow),
    ("exp", Function::Exp),
    ("ln", Function::Ln),
    ("log", Function::Log),
    ("sqrt", Function::Sqrt),
    ("acos", Function::Acos),
    ("asin", Function::Asin),
    ("atan", Function::Atan),
    ("cos", Function::Cos),
    ("sin", Function::Sin),
    ("tan", Function::Tan),
    ("cosh", Function::Cosh),
    ("sinh", Function::Sinh),
    ("tanh", Function::Tanh),
];

impl Function {
    fn name(self) -> &'static str {
        FUNCTIONS
            .iter()
            .find(|(_, f)| *f == self)
            .map_or("?", |(name, _)| name)
    }

    fn arity(self) -> usize {
        match self {
            Function::Max | Function::Min | Function::Pow => 2,
            _ => 1,
        }
    }

    fn one(self, x: f64) -> f64 {
        match self {
            Function::Abs => x.abs(),
            Function::Ceil => x.ceil(),
            Function::Floor => x.floor(),
            Function::Neg => -x,
            Function::Round => x.round(),
            Function::Exp => x.exp(),
            Function::Ln => x.ln(),
            Function::Log => x.log10(),
            Function::Sqrt => x.sqrt(),
            Function::Acos => x.acos(),
            Function::Asin => x.asin(),
            Function::Atan => x.atan(),
            Function::Cos => x.cos(),
            Function::Sin => x.sin(),
            Function::Tan => x.tan(),
            Function::Cosh => x.cosh(),
            Function::Sinh => x.sinh(),
            Function::Tanh => x.tanh(),
            Function::Max | Function::Min | Function::Pow => f64::NAN,
        }
    }

    fn two(self, x: f64, y: f64) -> f64 {
        match self {
            Function::Max => x.max(y),
            Function::Min => x.min(y),
            Function::Pow => x.powf(y),
            _ => f64::NAN,
        }
    }
}

impl Op {
    fn apply(self, x: f64, y: f64) -> f64 {
        match self {
            Op::Add => x + y,
            Op::Subtract => x - y,
            Op::Multiply => x * y,
            Op::Divide => x / y,
            Op::Remainder => x % y,
            Op::Power => x.powf(y),
        }
    }

    fn symbol(self) -> char {
        match self {
            Op::Add => '+',
            Op::Subtract => '-',
            Op::Multiply => '*',
            Op::Divide => '/',
            Op::Remainder => '%',
            Op::Power => '^',
        }
    }
}

/// One operation of a formula, computed for one event.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkedStep {
    /// The operation as a formula writes it: `+`, or a function's name.
    pub sign: String,
    /// True for a function, which is written before its values.
    pub function: bool,
    /// The values it was given: one or two.
    pub values: Vec<f64>,
    /// What it gives, which may not be a finite number.
    pub result: f64,
}

/// A formula computed for one event, one operation at a time.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaWork {
    /// The operations in the order they are done.
    pub steps: Vec<WorkedStep>,
    /// What the last one gives, before anything that is not a finite
    /// number becomes 0.
    pub value: f64,
}

fn invalid(why: impl Into<String>) -> AnalysisError {
    AnalysisError::Invalid(why.into())
}

impl Formula {
    /// Parses a formula.
    ///
    /// # Errors
    ///
    /// [`AnalysisError::Invalid`], saying where and why, when the text is
    /// not a formula.
    pub fn parse(text: &str) -> Result<Formula, AnalysisError> {
        if text.chars().count() > MAX_CHARS {
            return Err(invalid(format!(
                "a formula can be at most {MAX_CHARS} characters long"
            )));
        }
        let mut parser = Parser {
            chars: text.chars().collect(),
            at: 0,
            depth: 0,
            names: Vec::new(),
        };
        parser.skip_space();
        if parser.at == parser.chars.len() {
            return Err(invalid("the formula is empty"));
        }
        let root = parser.expression()?;
        parser.skip_space();
        if parser.at < parser.chars.len() {
            return Err(parser.error("an operator or the end of the formula"));
        }
        if parser.names.is_empty() {
            return Err(invalid(
                "the formula names no parameter; put parameter names in square brackets, such as [FSC-A]",
            ));
        }
        Ok(Formula {
            root,
            names: parser.names,
        })
    }

    /// The parameter names the formula uses, each once.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Fits the formula to a sample whose parameters are `names`, by
    /// position. A name the sample has twice means its first position.
    ///
    /// # Errors
    ///
    /// [`AnalysisError::Invalid`] naming a parameter the sample does not
    /// have.
    pub fn bind(&self, names: &[String]) -> Result<BoundFormula, AnalysisError> {
        let inputs = self
            .names
            .iter()
            .map(|wanted| {
                names
                    .iter()
                    .position(|name| name == wanted)
                    .ok_or_else(|| invalid(format!("the sample has no parameter {wanted}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(BoundFormula {
            root: self.root.clone(),
            inputs,
        })
    }
}

impl fmt::Display for Formula {
    /// The formula written the one way FlowGo writes it, with every
    /// operation in parentheses.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write_node(&self.root, f, &|i, f| write!(f, "[{}]", self.names[i]))
    }
}

impl BoundFormula {
    /// The sample positions the formula reads, in the order of
    /// [`BoundFormula::evaluate`]'s inputs.
    pub fn inputs(&self) -> &[ParameterId] {
        &self.inputs
    }

    /// The arithmetic with each input written by its place in
    /// [`BoundFormula::inputs`], not by name or position: two samples
    /// whose inputs hold the same values compute the same thing.
    pub fn canonical(&self) -> String {
        struct Canon<'a>(&'a Node);
        impl fmt::Display for Canon<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write_node(self.0, f, &|i, f| write!(f, "${i}"))
            }
        }
        Canon(&self.root).to_string()
    }

    /// Computes the formula for a block of events. `inputs[i]` holds the
    /// values of `self.inputs()[i]`, each as long as `out`. A result that
    /// is not a finite number is 0.
    ///
    /// # Panics
    ///
    /// When `inputs` has fewer columns than the formula reads.
    pub fn evaluate(&self, inputs: &[&[f64]], out: &mut [f64]) {
        let values = eval(&self.root, inputs, out.len());
        for (out, value) in out.iter_mut().zip(values) {
            *out = kept(value);
        }
    }

    /// Computes the formula for one event and keeps every operation.
    /// `values[i]` is the event's value of `self.inputs()[i]`.
    ///
    /// # Panics
    ///
    /// When there are fewer values than the formula reads.
    pub fn work(&self, values: &[f64]) -> FormulaWork {
        let mut steps = Vec::new();
        let value = walk(&self.root, values, &mut steps);
        FormulaWork { steps, value }
    }
}

/// The value a derived parameter keeps of a formula's result.
fn kept(value: f64) -> f64 {
    if value.is_finite() { value } else { 0.0 }
}

/// [`eval`] for one event, with the same operations.
fn walk(node: &Node, values: &[f64], steps: &mut Vec<WorkedStep>) -> f64 {
    let (sign, function, given, result) = match node {
        Node::Number(value) => return *value,
        Node::Input(i) => return values[*i],
        // A negative number written in the formula is not a calculation.
        Node::Negate(inner) if matches!(**inner, Node::Number(_)) => return -walk(inner, values, steps),
        Node::Negate(inner) => {
            let x = walk(inner, values, steps);
            ("-".to_owned(), false, vec![x], -x)
        }
        Node::Binary(op, left, right) => {
            let x = walk(left, values, steps);
            let y = walk(right, values, steps);
            (op.symbol().to_string(), false, vec![x, y], op.apply(x, y))
        }
        Node::Call(function, arguments) => {
            let given: Vec<f64> = arguments.iter().map(|a| walk(a, values, steps)).collect();
            let result = match given[..] {
                [x, y] => function.two(x, y),
                _ => function.one(given[0]),
            };
            (function.name().to_owned(), true, given, result)
        }
    };
    steps.push(WorkedStep {
        sign,
        function,
        values: given,
        result,
    });
    result
}

fn eval(node: &Node, inputs: &[&[f64]], n: usize) -> Vec<f64> {
    match node {
        Node::Number(value) => vec![*value; n],
        Node::Input(i) => inputs[*i][..n].to_vec(),
        Node::Negate(inner) => {
            let mut values = eval(inner, inputs, n);
            values.iter_mut().for_each(|v| *v = -*v);
            values
        }
        Node::Binary(op, left, right) => {
            let mut values = eval(left, inputs, n);
            let right = eval(right, inputs, n);
            for (v, r) in values.iter_mut().zip(right) {
                *v = op.apply(*v, r);
            }
            values
        }
        Node::Call(function, arguments) => {
            let mut values = eval(&arguments[0], inputs, n);
            if let Some(second) = arguments.get(1) {
                let second = eval(second, inputs, n);
                for (v, s) in values.iter_mut().zip(second) {
                    *v = function.two(*v, s);
                }
            } else {
                values.iter_mut().for_each(|v| *v = function.one(*v));
            }
            values
        }
    }
}

type WriteInput<'a> = dyn Fn(usize, &mut fmt::Formatter<'_>) -> fmt::Result + 'a;

fn write_node(node: &Node, f: &mut fmt::Formatter<'_>, input: &WriteInput<'_>) -> fmt::Result {
    match node {
        // `{:?}` writes every f64 so that it reads back the same.
        Node::Number(value) => write!(f, "{value:?}"),
        Node::Input(i) => input(*i, f),
        Node::Negate(inner) => {
            f.write_str("(-")?;
            write_node(inner, f, input)?;
            f.write_str(")")
        }
        Node::Binary(op, left, right) => {
            f.write_str("(")?;
            write_node(left, f, input)?;
            write!(f, " {} ", op.symbol())?;
            write_node(right, f, input)?;
            f.write_str(")")
        }
        Node::Call(function, arguments) => {
            write!(f, "{}(", function.name())?;
            for (i, argument) in arguments.iter().enumerate() {
                if i > 0 {
                    f.write_str(", ")?;
                }
                write_node(argument, f, input)?;
            }
            f.write_str(")")
        }
    }
}

struct Parser {
    chars: Vec<char>,
    at: usize,
    depth: usize,
    names: Vec<String>,
}

impl Parser {
    fn error(&self, expected: &str) -> AnalysisError {
        let found = match self.chars.get(self.at) {
            Some(c) => format!("'{c}'"),
            None => "the end".to_owned(),
        };
        invalid(format!(
            "expected {expected} at character {}, found {found}",
            self.at + 1
        ))
    }

    fn skip_space(&mut self) {
        while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }

    fn eat(&mut self, wanted: char) -> bool {
        self.skip_space();
        if self.chars.get(self.at) == Some(&wanted) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn deeper(&mut self) -> Result<(), AnalysisError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err(invalid(format!("the formula nests more than {MAX_DEPTH} deep")))
        } else {
            Ok(())
        }
    }

    fn expression(&mut self) -> Result<Node, AnalysisError> {
        let mut left = self.term()?;
        loop {
            let op = if self.eat('+') {
                Op::Add
            } else if self.eat('-') {
                Op::Subtract
            } else {
                return Ok(left);
            };
            let right = self.term()?;
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
    }

    fn term(&mut self) -> Result<Node, AnalysisError> {
        let mut left = self.unary()?;
        loop {
            let op = if self.eat('*') {
                Op::Multiply
            } else if self.eat('/') {
                Op::Divide
            } else if self.eat('%') {
                Op::Remainder
            } else {
                return Ok(left);
            };
            let right = self.unary()?;
            left = Node::Binary(op, Box::new(left), Box::new(right));
        }
    }

    fn unary(&mut self) -> Result<Node, AnalysisError> {
        if self.eat('-') {
            self.deeper()?;
            let inner = self.unary()?;
            self.depth -= 1;
            return Ok(Node::Negate(Box::new(inner)));
        }
        while self.eat('+') {}
        if self.chars.get(self.at) == Some(&'-') {
            return self.unary();
        }
        self.power()
    }

    /// `a ^ b ^ c` is `a ^ (b ^ c)`, and `-a ^ 2` is `-(a ^ 2)`.
    fn power(&mut self) -> Result<Node, AnalysisError> {
        let base = self.atom()?;
        if self.eat('^') {
            self.deeper()?;
            let exponent = self.unary()?;
            self.depth -= 1;
            return Ok(Node::Binary(Op::Power, Box::new(base), Box::new(exponent)));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<Node, AnalysisError> {
        self.skip_space();
        let Some(&c) = self.chars.get(self.at) else {
            return Err(self.error("a number, a [parameter] or a function"));
        };
        if c == '(' {
            self.at += 1;
            self.deeper()?;
            let inner = self.expression()?;
            self.depth -= 1;
            if !self.eat(')') {
                return Err(self.error("')'"));
            }
            return Ok(inner);
        }
        if c == '[' {
            return self.parameter();
        }
        if c.is_ascii_digit() || c == '.' {
            return self.number();
        }
        if c.is_ascii_alphabetic() {
            return self.word();
        }
        Err(self.error("a number, a [parameter] or a function"))
    }

    fn parameter(&mut self) -> Result<Node, AnalysisError> {
        let start = self.at;
        self.at += 1;
        let mut name = String::new();
        loop {
            match self.chars.get(self.at) {
                Some(']') => break,
                Some(c) => name.push(*c),
                None => {
                    self.at = start;
                    return Err(invalid(format!(
                        "the parameter name opened at character {} has no closing ']'",
                        start + 1
                    )));
                }
            }
            self.at += 1;
        }
        self.at += 1;
        let name = name.trim().to_owned();
        if name.is_empty() {
            return Err(invalid(format!(
                "the brackets at character {} hold no parameter name",
                start + 1
            )));
        }
        let index = match self.names.iter().position(|n| *n == name) {
            Some(index) => index,
            None => {
                self.names.push(name);
                self.names.len() - 1
            }
        };
        Ok(Node::Input(index))
    }

    fn number(&mut self) -> Result<Node, AnalysisError> {
        let start = self.at;
        let digits = |p: &mut Parser| {
            while p.chars.get(p.at).is_some_and(char::is_ascii_digit) {
                p.at += 1;
            }
        };
        digits(self);
        if self.chars.get(self.at) == Some(&'.') {
            self.at += 1;
            digits(self);
        }
        if matches!(self.chars.get(self.at), Some('e' | 'E')) {
            let mark = self.at;
            self.at += 1;
            if matches!(self.chars.get(self.at), Some('+' | '-')) {
                self.at += 1;
            }
            if self.chars.get(self.at).is_some_and(char::is_ascii_digit) {
                digits(self);
            } else {
                self.at = mark;
            }
        }
        let text: String = self.chars[start..self.at].iter().collect();
        text.parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(Node::Number)
            .ok_or_else(|| invalid(format!("'{text}' at character {} is not a number", start + 1)))
    }

    fn word(&mut self) -> Result<Node, AnalysisError> {
        let start = self.at;
        while self
            .chars
            .get(self.at)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_')
        {
            self.at += 1;
        }
        let word: String = self.chars[start..self.at].iter().collect();
        let lower = word.to_ascii_lowercase();
        if lower == "pi" {
            return Ok(Node::Number(std::f64::consts::PI));
        }
        let Some(function) = FUNCTIONS.iter().find(|(name, _)| *name == lower).map(|(_, f)| *f) else {
            return Err(invalid(format!(
                "'{word}' at character {} is not a function; put parameter names in square brackets, such as [{word}]",
                start + 1
            )));
        };
        if !self.eat('(') {
            return Err(self.error(&format!("'(' after {lower}")));
        }
        self.deeper()?;
        let mut arguments = vec![self.expression()?];
        while self.eat(',') {
            arguments.push(self.expression()?);
        }
        self.depth -= 1;
        if !self.eat(')') {
            return Err(self.error("')'"));
        }
        if arguments.len() != function.arity() {
            return Err(invalid(format!(
                "{lower} takes {} argument{}, and is given {}",
                function.arity(),
                if function.arity() == 1 { "" } else { "s" },
                arguments.len()
            )));
        }
        Ok(Node::Call(function, arguments))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, names: &[&str], columns: &[&[f64]]) -> Vec<f64> {
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        let bound = Formula::parse(text).unwrap().bind(&names).unwrap();
        let inputs: Vec<&[f64]> = bound.inputs().iter().map(|p| columns[*p]).collect();
        let mut out = vec![0.0; columns[0].len()];
        bound.evaluate(&inputs, &mut out);
        out
    }

    #[test]
    fn ratio_and_precedence() {
        let a = [10.0, 20.0, 5.0];
        let b = [2.0, 4.0, 0.0];
        assert_eq!(run("[A]/[B]", &["A", "B"], &[&a, &b]), vec![5.0, 5.0, 0.0]);
        assert_eq!(run("1 + 2 * [A] ^ 2", &["A"], &[&a]), vec![201.0, 801.0, 51.0]);
        assert_eq!(run("-[A]^2", &["A"], &[&a]), vec![-100.0, -400.0, -25.0]);
        assert_eq!(run("2^3^2 + 0*[A]", &["A"], &[&a]), vec![512.0; 3]);
        assert_eq!(run("([A] - 5) % 3", &["A"], &[&a]), vec![2.0, 0.0, 0.0]);
    }

    #[test]
    fn functions() {
        let a = [100.0, -1.0];
        let out = run("log([A]) + max([A], 0) + pow(2, 3)", &["A"], &[&a]);
        assert_eq!(out, vec![2.0 + 100.0 + 8.0, 0.0]);
        let out = run("sqrt(abs([A])) * round(pi)", &["A"], &[&a]);
        assert_eq!(out, vec![30.0, 3.0]);
        assert_eq!(run("1.5e2 + 0 * [A]", &["A"], &[&a]), vec![150.0, 150.0]);
    }

    #[test]
    fn the_steps_of_one_event_give_its_value() {
        let names = ["A".to_owned(), "B".to_owned()];
        let (a, b) = ([100.0, -1.0, 7.5], [2.0, 0.0, -3.0]);
        let mut texts: Vec<String> = FUNCTIONS
            .iter()
            .map(|(name, f)| match f.arity() {
                2 => format!("{name}([A], [B] / 3)"),
                _ => format!("1 + {name}([A] / 200) * [B]"),
            })
            .collect();
        texts.extend(["-[A]^2 % 7 - -3", "[A]", "[A] / [B]"].map(str::to_owned));
        for text in texts {
            let bound = Formula::parse(&text).unwrap().bind(&names).unwrap();
            let columns: [&[f64]; 2] = [&a, &b];
            let inputs: Vec<&[f64]> = bound.inputs().iter().map(|p| columns[*p]).collect();
            let mut out = [0.0; 3];
            bound.evaluate(&inputs, &mut out);
            for (event, out) in out.iter().enumerate() {
                let values: Vec<f64> = inputs.iter().map(|c| c[event]).collect();
                let work = bound.work(&values);
                assert_eq!(kept(work.value), *out, "{text}, event {event}");
                if let Some(last) = work.steps.last() {
                    assert_eq!(last.result.to_bits(), work.value.to_bits(), "{text}");
                }
            }
        }
        let work = Formula::parse("-2 * ([A] + 1)")
            .unwrap()
            .bind(&names)
            .unwrap()
            .work(&[4.0]);
        let signs: Vec<&str> = work.steps.iter().map(|s| s.sign.as_str()).collect();
        assert_eq!(signs, ["+", "*"]);
        assert_eq!(work.steps[1].values, [-2.0, 5.0]);
    }

    #[test]
    fn names_with_symbols_bind_by_position() {
        let names = ["FSC-A", "Comp-B5 (575)-A", "SSC-A"];
        let f = Formula::parse("[Comp-B5 (575)-A] / [ FSC-A ] + [FSC-A]").unwrap();
        assert_eq!(f.names(), ["Comp-B5 (575)-A", "FSC-A"]);
        let names: Vec<String> = names.iter().map(|n| (*n).to_owned()).collect();
        let bound = f.bind(&names).unwrap();
        assert_eq!(bound.inputs(), [1, 0]);
        assert_eq!(bound.canonical(), "(($0 / $1) + $1)");
        assert_eq!(f.to_string(), "(([Comp-B5 (575)-A] / [FSC-A]) + [FSC-A])");
        assert!(Formula::parse(&f.to_string()).unwrap().bind(&names).unwrap() == bound);
        assert!(Formula::parse("[PE-A]").unwrap().bind(&names).is_err());
    }

    #[test]
    fn refusals() {
        for bad in [
            "",
            "   ",
            "1 + 2",
            "FSC-A / 2",
            "[FSC-A",
            "[]",
            "[A] +",
            "max([A])",
            "sqrt[A]",
            "([A]",
            "[A] [B]",
            "1e999 * [A]",
        ] {
            assert!(Formula::parse(bad).is_err(), "{bad:?} should be refused");
        }
        let deep = format!("{}[A]{}", "(".repeat(100), ")".repeat(100));
        assert!(Formula::parse(&deep).is_err());
        let long = format!("[A]{}", " + 1".repeat(600));
        assert!(Formula::parse(&long).is_err());
    }
}
