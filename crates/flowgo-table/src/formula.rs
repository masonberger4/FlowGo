//! Formula columns: FlowJo's Table Editor formulas, computed over a table.
//!
//! The language follows FlowJo's documentation page "Formulas in Tables"
//! (flowjo.com/docs/flowjo10/tabular-reports/te-columninfo/te-scripting).
//! None of the sample workspaces holds a formula, so the rules below are
//! the page's, and the points the page leaves open are FlowGo's choices,
//! marked "FlowGo's choice".
//!
//! * A column is referenced as `<Cell column="Name"/>`, where the name is
//!   the column's header (its rename, or the header FlowJo builds). A row
//!   is picked with brackets: `<Cell column="Name"[1]/>` is the first row,
//!   `[-1]` the row before and `[+1]` the row after.
//! * Numbers, text in single quotes, `+ - * / %`, comparisons
//!   `< > <= >= = !=` and `&& || !`, which give 1 or 0. `+` joins text.
//! * The functions of the page: `Abs ceil floor Neg min max round pow exp
//!   Ln Log sqrt`, the trigonometric ones, the text ones `Char Cont Del End
//!   find Ins Len Lowr Max Min Num Rep Repall Strt Sub Trun Uppr Word`, and
//!   `Ifthen(a, b, c)`. Names are matched without regard to case.
//!
//! FlowGo's choices where the page says nothing: an empty cell, a division
//! by zero or a result that is not a finite number makes the formula's
//! cell empty; a row outside the table is an empty cell; positions in text
//! count characters from 1; `find` gives 0 when the text is not found;
//! `round` rounds halves away from zero and takes an optional number of
//! decimals; `Word` skips empty pieces; text compared with `<` and the
//! others compares character by character; arithmetic other than `+` reads
//! text as a number. `Max` and `Min` on text follow the page as written:
//! `Max` gives the alphabetically first text and `Min` the last.

use std::fmt;

use crate::definition::{ColumnValue, TableDefinition};
use crate::engine::Value;

/// Why a formula cannot be computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaError(pub String);

impl fmt::Display for FormulaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FormulaError {}

fn error<T>(message: impl Into<String>) -> Result<T, FormulaError> {
    Err(FormulaError(message.into()))
}

/// Which row a cell reference reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowRef {
    /// The row being computed.
    Current,
    /// A row counted from 1 at the top of the table (`[1]`).
    Absolute(usize),
    /// A row counted from the current one (`[-1]`, `[+1]`).
    Relative(i64),
}

impl RowRef {
    /// The row meant from row `row`, counted from 0. It may lie below the
    /// table.
    fn from(self, row: usize) -> Option<usize> {
        match self {
            RowRef::Current => Some(row),
            RowRef::Absolute(n) => n.checked_sub(1),
            RowRef::Relative(offset) => row.checked_add_signed(isize::try_from(offset).ok()?),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    Number(f64),
    Text(String),
    Cell { column: String, row: RowRef },
    Not(Box<Expr>),
    Negate(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    Greater,
    LessEqual,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
}

impl Op {
    fn sign(self) -> &'static str {
        match self {
            Op::Or => "||",
            Op::And => "&&",
            Op::Equal => "=",
            Op::NotEqual => "!=",
            Op::Less => "<",
            Op::Greater => ">",
            Op::LessEqual => "<=",
            Op::GreaterEqual => ">=",
            Op::Add => "+",
            Op::Subtract => "-",
            Op::Multiply => "*",
            Op::Divide => "/",
            Op::Modulo => "%",
        }
    }
}

/// A parsed formula.
#[derive(Debug, Clone, PartialEq)]
pub struct Formula {
    expr: Expr,
}

impl Formula {
    /// Parses a formula.
    pub fn parse(text: &str) -> Result<Formula, FormulaError> {
        let tokens = tokenize(text)?;
        if tokens.is_empty() {
            return error("the formula is empty");
        }
        let mut parser = Parser { tokens, at: 0 };
        let expr = parser.or()?;
        if parser.at < parser.tokens.len() {
            return error(format!("unexpected {} in the formula", parser.tokens[parser.at]));
        }
        check_functions(&expr)?;
        Ok(Formula { expr })
    }

    /// The column headers the formula reads, each once, in order.
    pub fn columns(&self) -> Vec<&str> {
        let mut names = Vec::new();
        for (column, _) in self.cells() {
            if !names.contains(&column) {
                names.push(column);
            }
        }
        names
    }

    /// The cells the formula reads, each once, in order.
    pub fn cells(&self) -> Vec<(&str, RowRef)> {
        let mut cells = Vec::new();
        collect(&self.expr, &mut cells);
        cells
    }
}

fn collect<'e>(expr: &'e Expr, names: &mut Vec<(&'e str, RowRef)>) {
    match expr {
        Expr::Number(_) | Expr::Text(_) => {}
        Expr::Cell { column, row } => {
            if !names.contains(&(column, *row)) {
                names.push((column, *row));
            }
        }
        Expr::Not(inner) | Expr::Negate(inner) => collect(inner, names),
        Expr::Binary(_, left, right) => {
            collect(left, names);
            collect(right, names);
        }
        Expr::Call(_, arguments) => arguments.iter().for_each(|argument| collect(argument, names)),
    }
}

// ---------------------------------------------------------------- tokens

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Text(String),
    Name(String),
    Cell { column: String, row: RowRef },
    Op(&'static str),
    Open,
    Close,
    Comma,
}

impl fmt::Display for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Token::Number(number) => write!(f, "{number}"),
            Token::Text(text) => write!(f, "'{text}'"),
            Token::Name(name) => write!(f, "\"{name}\""),
            Token::Cell { column, .. } => write!(f, "the cell of \"{column}\""),
            Token::Op(op) => write!(f, "\"{op}\""),
            Token::Open => f.write_str("\"(\""),
            Token::Close => f.write_str("\")\""),
            Token::Comma => f.write_str("\",\""),
        }
    }
}

fn tokenize(text: &str) -> Result<Vec<Token>, FormulaError> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c == '<' && starts_cell(&chars[i..]) {
            let (token, used) = cell(&chars[i..])?;
            tokens.push(token);
            i += used;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let mut j = i + 1;
                if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    i = j;
                    while i < chars.len() && chars[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let literal: String = chars[start..i].iter().collect();
            match literal.parse() {
                Ok(number) => tokens.push(Token::Number(number)),
                Err(_) => return error(format!("\"{literal}\" is not a number")),
            }
        } else if c == '\'' {
            let start = i + 1;
            let Some(end) = chars[start..].iter().position(|&ch| ch == '\'') else {
                return error("a text in quotes is not closed");
            };
            tokens.push(Token::Text(chars[start..start + end].iter().collect()));
            i = start + end + 1;
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            tokens.push(Token::Name(chars[start..i].iter().collect()));
        } else {
            let two: String = chars[i..chars.len().min(i + 2)].iter().collect();
            let op = match two.as_str() {
                "&&" => Some("&&"),
                "||" => Some("||"),
                "<=" => Some("<="),
                ">=" => Some(">="),
                "!=" | "<>" => Some("!="),
                "==" => Some("="),
                _ => None,
            };
            if let Some(op) = op {
                tokens.push(Token::Op(op));
                i += 2;
                continue;
            }
            let token = match c {
                '(' => Token::Open,
                ')' => Token::Close,
                ',' => Token::Comma,
                '+' => Token::Op("+"),
                '-' => Token::Op("-"),
                '*' => Token::Op("*"),
                '/' => Token::Op("/"),
                '%' => Token::Op("%"),
                '<' => Token::Op("<"),
                '>' => Token::Op(">"),
                '=' => Token::Op("="),
                '!' => Token::Op("!"),
                other => return error(format!("\"{other}\" cannot be read in a formula")),
            };
            tokens.push(token);
            i += 1;
        }
    }
    Ok(tokens)
}

fn starts_cell(chars: &[char]) -> bool {
    let word: String = chars.iter().skip(1).take(4).collect();
    word.eq_ignore_ascii_case("cell") && chars.get(5).is_some_and(|c| c.is_whitespace() || *c == '[')
}

/// Reads `<Cell column="Name"[n]/>` (the brackets may also follow `/>`).
fn cell(chars: &[char]) -> Result<(Token, usize), FormulaError> {
    let mut i = 5;
    let skip = |i: &mut usize| {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
    };
    skip(&mut i);
    let rest: String = chars[i..].iter().take(6).collect();
    if !rest.eq_ignore_ascii_case("column") {
        return error("a cell reference needs column=\"…\"");
    }
    i += 6;
    skip(&mut i);
    if chars.get(i) != Some(&'=') {
        return error("a cell reference needs column=\"…\"");
    }
    i += 1;
    skip(&mut i);
    if chars.get(i) != Some(&'"') {
        return error("a cell reference's column name must be in double quotes");
    }
    let start = i + 1;
    let Some(end) = chars[start..].iter().position(|&c| c == '"') else {
        return error("a cell reference's column name is not closed");
    };
    let column: String = chars[start..start + end].iter().collect();
    i = start + end + 1;
    skip(&mut i);
    let mut row = RowRef::Current;
    if chars.get(i) == Some(&'[') {
        let (picked, used) = row_ref(&chars[i..])?;
        row = picked;
        i += used;
        skip(&mut i);
    }
    if chars.get(i) == Some(&'/') && chars.get(i + 1) == Some(&'>') {
        i += 2;
    } else if chars.get(i) == Some(&'>') {
        i += 1;
    } else {
        return error(format!(
            "the cell reference to \"{column}\" is not closed with />"
        ));
    }
    if row == RowRef::Current {
        let mut j = i;
        skip(&mut j);
        if chars.get(j) == Some(&'[') {
            let (picked, used) = row_ref(&chars[j..])?;
            row = picked;
            i = j + used;
        }
    }
    Ok((Token::Cell { column, row }, i))
}

fn row_ref(chars: &[char]) -> Result<(RowRef, usize), FormulaError> {
    let Some(end) = chars.iter().position(|&c| c == ']') else {
        return error("a row in brackets is not closed");
    };
    let inside: String = chars[1..end].iter().filter(|c| !c.is_whitespace()).collect();
    let row = if let Some(number) = inside.strip_prefix('+') {
        number.parse::<i64>().ok().map(RowRef::Relative)
    } else if inside.starts_with('-') {
        inside.parse::<i64>().ok().map(RowRef::Relative)
    } else {
        inside
            .parse::<usize>()
            .ok()
            .filter(|&n| n >= 1)
            .map(RowRef::Absolute)
    };
    match row {
        Some(row) => Ok((row, end + 1)),
        None => error(format!(
            "\"[{inside}]\" is not a row: use [1] for the first row, [-1] or [+1]"
        )),
    }
}

// ---------------------------------------------------------------- parser

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn eat_op(&mut self, ops: &[&'static str]) -> Option<&'static str> {
        if let Some(Token::Op(op)) = self.peek()
            && ops.contains(op)
        {
            let op = *op;
            self.at += 1;
            return Some(op);
        }
        None
    }

    fn level(
        &mut self,
        ops: &[&'static str],
        next: fn(&mut Parser) -> Result<Expr, FormulaError>,
    ) -> Result<Expr, FormulaError> {
        let mut left = next(self)?;
        while let Some(op) = self.eat_op(ops) {
            let right = next(self)?;
            let op = match op {
                "||" => Op::Or,
                "&&" => Op::And,
                "=" => Op::Equal,
                "!=" => Op::NotEqual,
                "<" => Op::Less,
                ">" => Op::Greater,
                "<=" => Op::LessEqual,
                ">=" => Op::GreaterEqual,
                "+" => Op::Add,
                "-" => Op::Subtract,
                "*" => Op::Multiply,
                "/" => Op::Divide,
                _ => Op::Modulo,
            };
            left = Expr::Binary(op, Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn or(&mut self) -> Result<Expr, FormulaError> {
        self.level(&["||"], Parser::and)
    }

    fn and(&mut self) -> Result<Expr, FormulaError> {
        self.level(&["&&"], Parser::equality)
    }

    fn equality(&mut self) -> Result<Expr, FormulaError> {
        self.level(&["=", "!="], Parser::comparison)
    }

    fn comparison(&mut self) -> Result<Expr, FormulaError> {
        self.level(&["<", ">", "<=", ">="], Parser::sum)
    }

    fn sum(&mut self) -> Result<Expr, FormulaError> {
        self.level(&["+", "-"], Parser::product)
    }

    fn product(&mut self) -> Result<Expr, FormulaError> {
        self.level(&["*", "/", "%"], Parser::unary)
    }

    fn unary(&mut self) -> Result<Expr, FormulaError> {
        match self.eat_op(&["-", "+", "!"]) {
            Some("-") => Ok(Expr::Negate(Box::new(self.unary()?))),
            Some("!") => Ok(Expr::Not(Box::new(self.unary()?))),
            Some(_) => self.unary(),
            None => self.atom(),
        }
    }

    fn atom(&mut self) -> Result<Expr, FormulaError> {
        let Some(token) = self.tokens.get(self.at).cloned() else {
            return error("the formula ends too early");
        };
        self.at += 1;
        match token {
            Token::Number(number) => Ok(Expr::Number(number)),
            Token::Text(text) => Ok(Expr::Text(text)),
            Token::Cell { column, row } => Ok(Expr::Cell { column, row }),
            Token::Open => {
                let inner = self.or()?;
                if self.peek() != Some(&Token::Close) {
                    return error("a \"(\" is not closed");
                }
                self.at += 1;
                Ok(inner)
            }
            Token::Name(name) => {
                if self.peek() != Some(&Token::Open) {
                    return error(format!(
                        "\"{name}\" is not a function call; put text in single quotes and columns in <Cell column=\"…\"/>"
                    ));
                }
                self.at += 1;
                let mut arguments = Vec::new();
                if self.peek() == Some(&Token::Close) {
                    self.at += 1;
                } else {
                    loop {
                        arguments.push(self.or()?);
                        match self.tokens.get(self.at) {
                            Some(Token::Comma) => self.at += 1,
                            Some(Token::Close) => {
                                self.at += 1;
                                break;
                            }
                            _ => return error(format!("the call of {name} is not closed")),
                        }
                    }
                }
                Ok(Expr::Call(name.to_ascii_lowercase(), arguments))
            }
            other => error(format!("unexpected {other} in the formula")),
        }
    }
}

/// Each function's name and the numbers of arguments it takes.
const FUNCTIONS: &[(&str, usize, usize)] = &[
    ("abs", 1, 1),
    ("ceil", 1, 1),
    ("floor", 1, 1),
    ("neg", 1, 1),
    ("min", 1, usize::MAX),
    ("max", 1, usize::MAX),
    ("round", 1, 2),
    ("pow", 1, 2),
    ("exp", 1, 1),
    ("ln", 1, 1),
    ("log", 1, 1),
    ("sqrt", 1, 1),
    ("acos", 1, 1),
    ("asin", 1, 1),
    ("atan", 1, 1),
    ("cos", 1, 1),
    ("cosh", 1, 1),
    ("sin", 1, 1),
    ("sinh", 1, 1),
    ("tan", 1, 1),
    ("tanh", 1, 1),
    ("char", 1, 1),
    ("cont", 2, 2),
    ("del", 3, 3),
    ("end", 2, 2),
    ("find", 2, 2),
    ("ins", 3, 3),
    ("len", 1, 1),
    ("lowr", 1, 1),
    ("num", 1, 1),
    ("rep", 3, 3),
    ("repall", 3, 3),
    ("strt", 2, 2),
    ("sub", 3, 3),
    ("trun", 2, 2),
    ("uppr", 1, 1),
    ("word", 3, 3),
    ("ifthen", 3, 3),
];

fn check_functions(expr: &Expr) -> Result<(), FormulaError> {
    match expr {
        Expr::Number(_) | Expr::Text(_) | Expr::Cell { .. } => Ok(()),
        Expr::Not(inner) | Expr::Negate(inner) => check_functions(inner),
        Expr::Binary(_, left, right) => {
            check_functions(left)?;
            check_functions(right)
        }
        Expr::Call(name, arguments) => {
            let Some(&(_, least, most)) = FUNCTIONS.iter().find(|(known, ..)| known == name) else {
                return error(format!("FlowJo has no function \"{name}\""));
            };
            if arguments.len() < least || arguments.len() > most {
                return error(format!("{name} takes {}", count_text(least, most)));
            }
            arguments.iter().try_for_each(check_functions)
        }
    }
}

fn count_text(least: usize, most: usize) -> String {
    match (least, most) {
        (1, 1) => "one value".to_owned(),
        (a, b) if a == b => format!("{a} values"),
        (a, usize::MAX) => format!("{a} or more values"),
        (a, b) => format!("{a} to {b} values"),
    }
}

// ---------------------------------------------------------------- evaluation

/// A value while a formula is computed. `None` stands for an empty cell.
#[derive(Debug, Clone, PartialEq)]
enum V {
    N(f64),
    T(String),
}

type Out = Option<V>;

fn number_text(number: f64) -> String {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        format!("{number:.0}")
    } else {
        format!("{number}")
    }
}

impl V {
    fn text(&self) -> String {
        match self {
            V::N(number) => number_text(*number),
            V::T(text) => text.clone(),
        }
    }

    fn number(&self) -> Option<f64> {
        match self {
            V::N(number) => Some(*number),
            V::T(text) => text.trim().parse().ok(),
        }
    }
}

impl V {
    /// The value as it stands in a formula.
    fn shown(&self) -> String {
        match self {
            V::N(number) if *number < 0.0 => format!("({})", number_text(*number)),
            V::N(number) => number_text(*number),
            V::T(text) => format!("'{text}'"),
        }
    }
}

fn value_shown(out: &Out) -> String {
    out.as_ref().map_or_else(|| "empty".to_owned(), V::shown)
}

fn truth(flag: bool) -> Out {
    Some(V::N(if flag { 1.0 } else { 0.0 }))
}

fn finite(number: f64) -> Out {
    number.is_finite().then_some(V::N(number))
}

/// Where a formula reads its cells: the table's rows, with a column's
/// values found by header.
struct Rows<'r> {
    rows: &'r [Vec<Value>],
    row: usize,
    columns: &'r dyn Fn(&str) -> Option<usize>,
}

impl Rows<'_> {
    fn cell(&self, column: &str, row: RowRef) -> Out {
        let index = (self.columns)(column)?;
        match self.rows.get(row.from(self.row)?)?.get(index)? {
            Value::Missing => None,
            Value::Number(number) => Some(V::N(*number)),
            Value::Text(text) => Some(V::T(text.clone())),
        }
    }
}

/// One calculation inside a formula, with its values filled in.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaStep {
    /// The calculation in the formula's own notation, such as `12 / 5`.
    pub math: String,
    /// What it gives. [`Value::Missing`] stands for an empty cell.
    pub result: Value,
}

/// The steps of a formula as it is computed, when someone wants them.
type Trace<'t> = Option<&'t mut Vec<FormulaStep>>;

fn note(trace: &mut Trace<'_>, math: impl FnOnce() -> String, result: &Out) {
    if let Some(steps) = trace {
        steps.push(FormulaStep {
            math: math(),
            result: value_of(result.clone()),
        });
    }
}

fn value_of(out: Out) -> Value {
    match out {
        None => Value::Missing,
        Some(V::N(number)) => Value::Number(number),
        Some(V::T(text)) => Value::Text(text),
    }
}

/// Computes an expression. Both a table and the steps shown for one of its
/// cells come from here, so the steps are what was computed.
fn eval(expr: &Expr, rows: &Rows<'_>, trace: &mut Trace<'_>) -> Out {
    match expr {
        Expr::Number(number) => Some(V::N(*number)),
        Expr::Text(text) => Some(V::T(text.clone())),
        Expr::Cell { column, row } => rows.cell(column, *row),
        Expr::Negate(inner) => {
            let value = eval(inner, rows, trace)?;
            let result = value.number().and_then(|number| finite(-number));
            // A negative number written in the formula is not a calculation.
            if !matches!(**inner, Expr::Number(_)) {
                note(trace, || format!("-({})", value.shown()), &result);
            }
            result
        }
        Expr::Not(inner) => {
            let value = eval(inner, rows, trace)?;
            let result = value.number().and_then(|number| truth(number == 0.0));
            note(trace, || format!("!{}", value.shown()), &result);
            result
        }
        Expr::Binary(op, left, right) => {
            let left = eval(left, rows, trace)?;
            let right = eval(right, rows, trace)?;
            let math = trace
                .is_some()
                .then(|| format!("{} {} {}", left.shown(), op.sign(), right.shown()));
            let result = binary(*op, left, right);
            note(trace, || math.unwrap_or_default(), &result);
            result
        }
        Expr::Call(name, arguments) => {
            if name == "ifthen" {
                let condition = eval(&arguments[0], rows, trace)?;
                let holds = condition.number()? != 0.0;
                let result = eval(&arguments[if holds { 1 } else { 2 }], rows, trace);
                let math = || {
                    let taken = value_shown(&result);
                    let (yes, no) = if holds { (&*taken, "…") } else { ("…", &*taken) };
                    format!("{name}({}, {yes}, {no})", condition.shown())
                };
                note(trace, math, &result);
                return result;
            }
            let values = arguments
                .iter()
                .map(|argument| eval(argument, rows, trace))
                .collect::<Option<Vec<V>>>()?;
            let result = call(name, &values);
            let math = || {
                let values: Vec<String> = values.iter().map(V::shown).collect();
                format!("{name}({})", values.join(", "))
            };
            note(trace, math, &result);
            result
        }
    }
}

fn binary(op: Op, left: V, right: V) -> Out {
    match op {
        Op::Add => match (&left, &right) {
            (V::N(a), V::N(b)) => finite(a + b),
            _ => Some(V::T(left.text() + &right.text())),
        },
        Op::Equal | Op::NotEqual | Op::Less | Op::Greater | Op::LessEqual | Op::GreaterEqual => {
            let order = match (&left, &right) {
                (V::N(a), V::N(b)) => a.partial_cmp(b)?,
                _ => left.text().cmp(&right.text()),
            };
            truth(match op {
                Op::Equal => order.is_eq(),
                Op::NotEqual => order.is_ne(),
                Op::Less => order.is_lt(),
                Op::Greater => order.is_gt(),
                Op::LessEqual => order.is_le(),
                _ => order.is_ge(),
            })
        }
        Op::And => truth(left.number()? != 0.0 && right.number()? != 0.0),
        Op::Or => truth(left.number()? != 0.0 || right.number()? != 0.0),
        Op::Subtract | Op::Multiply | Op::Divide | Op::Modulo => {
            let (a, b) = (left.number()?, right.number()?);
            match op {
                Op::Subtract => finite(a - b),
                Op::Multiply => finite(a * b),
                Op::Divide => finite(a / b),
                _ => finite(a % b),
            }
        }
    }
}

fn chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

/// A position counted from 1, as an index into `length` characters.
fn position(number: f64, length: usize) -> usize {
    if number < 1.0 {
        0
    } else {
        ((number as usize) - 1).min(length)
    }
}

fn call(name: &str, values: &[V]) -> Out {
    let n = |i: usize| values[i].number();
    let t = |i: usize| values[i].text();
    let math = |f: fn(f64) -> f64| finite(f(n(0)?));
    match name {
        "abs" => math(f64::abs),
        "ceil" => math(f64::ceil),
        "floor" => math(f64::floor),
        "neg" => math(|x| -x),
        "exp" => math(f64::exp),
        "ln" => math(f64::ln),
        "log" => math(f64::log10),
        "sqrt" => math(f64::sqrt),
        "acos" => math(f64::acos),
        "asin" => math(f64::asin),
        "atan" => math(f64::atan),
        "cos" => math(f64::cos),
        "cosh" => math(f64::cosh),
        "sin" => math(f64::sin),
        "sinh" => math(f64::sinh),
        "tan" => math(f64::tan),
        "tanh" => math(f64::tanh),
        "pow" if values.len() == 1 => math(f64::exp),
        "pow" => finite(n(0)?.powf(n(1)?)),
        "round" => {
            let digits = if values.len() == 2 { n(1)?.trunc() } else { 0.0 };
            let scale = 10f64.powf(digits);
            finite((n(0)? * scale).round() / scale)
        }
        "min" | "max" => {
            if values.iter().all(|value| matches!(value, V::N(_))) {
                let numbers = values.iter().filter_map(V::number);
                let pick = if name == "min" {
                    numbers.fold(f64::INFINITY, f64::min)
                } else {
                    numbers.fold(f64::NEG_INFINITY, f64::max)
                };
                finite(pick)
            } else {
                // The documentation page: Max gives the alphabetically first
                // text and Min the alphabetically last.
                let texts = values.iter().map(V::text);
                let pick = if name == "max" { texts.min() } else { texts.max() };
                pick.map(V::T)
            }
        }
        "char" => Some(V::T(t(0))),
        "num" => finite(n(0)?),
        "len" => finite(chars(&t(0)).len() as f64),
        "lowr" => Some(V::T(t(0).to_lowercase())),
        "uppr" => Some(V::T(t(0).to_uppercase())),
        "cont" => truth(t(0).contains(&t(1))),
        "strt" => truth(t(0).starts_with(&t(1))),
        "end" => truth(t(0).ends_with(&t(1))),
        "find" => {
            let (text, part) = (t(0), t(1));
            let at = text
                .find(&part)
                .map_or(0, |byte| text[..byte].chars().count() + 1);
            finite(at as f64)
        }
        "del" => {
            let mut text = chars(&t(0));
            let start = position(n(1)?, text.len());
            let end = start.saturating_add(n(2)?.max(0.0) as usize).min(text.len());
            text.drain(start..end);
            Some(V::T(text.into_iter().collect()))
        }
        "ins" => {
            let mut text = chars(&t(0));
            let at = position(n(2)?, text.len());
            text.splice(at..at, t(1).chars());
            Some(V::T(text.into_iter().collect()))
        }
        "sub" => {
            let text = chars(&t(0));
            let start = position(n(1)?, text.len());
            let end = start.saturating_add(n(2)?.max(0.0) as usize).min(text.len());
            Some(V::T(text[start..end].iter().collect()))
        }
        "trun" => {
            let text = chars(&t(0));
            let length = n(1)?;
            let keep = if length < 0.0 {
                text.len().saturating_sub((-length) as usize)
            } else {
                (length as usize).min(text.len())
            };
            Some(V::T(text[..keep].iter().collect()))
        }
        "rep" => Some(V::T(t(0).replacen(&t(1), &t(2), 1))),
        "repall" => {
            let part = t(1);
            if part.is_empty() {
                return Some(V::T(t(0)));
            }
            Some(V::T(t(0).replace(&part, &t(2))))
        }
        "word" => {
            let (text, delimiter) = (t(0), t(2));
            let wanted = n(1)?;
            if wanted < 1.0 {
                return Some(V::T(String::new()));
            }
            let pieces: Vec<&str> = if delimiter.is_empty() {
                text.split_whitespace().collect()
            } else {
                text.split(delimiter.as_str())
                    .filter(|piece| !piece.is_empty())
                    .collect()
            };
            Some(V::T(
                pieces.get(wanted as usize - 1).copied().unwrap_or("").to_owned(),
            ))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------- tables

fn labels(definition: &TableDefinition) -> Vec<String> {
    definition.columns.iter().map(|column| column.label()).collect()
}

/// The column a formula means by a header.
fn find(labels: &[String], name: &str) -> Option<usize> {
    labels
        .iter()
        .position(|label| label == name)
        .or_else(|| labels.iter().position(|label| label.trim() == name.trim()))
}

/// Fills a table's formula columns.
///
/// `rows` holds one value per column of the definition, hidden ones
/// included, for every sample row, in order; the values of formula columns
/// are overwritten. A formula may read any other column, including another
/// formula column, as long as no formula reads itself through others.
/// Gives, per column of the definition, why a formula column could not be
/// computed (its cells are then empty), or `None`.
pub fn fill(definition: &TableDefinition, rows: &mut [Vec<Value>]) -> Vec<Option<FormulaError>> {
    let count = definition.columns.len();
    let labels = labels(definition);
    let find = |name: &str| find(&labels, name);
    let mut problems: Vec<Option<FormulaError>> = vec![None; count];
    let mut formulas: Vec<Option<Formula>> = vec![None; count];
    let mut reads: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (index, column) in definition.columns.iter().enumerate() {
        let ColumnValue::Formula(text) = &column.value else {
            continue;
        };
        match Formula::parse(text) {
            Ok(formula) => {
                for name in formula.columns() {
                    match find(name) {
                        Some(read) => reads[index].push(read),
                        None => {
                            problems[index] =
                                Some(FormulaError(format!("the table has no column \"{name}\"")));
                        }
                    }
                }
                if problems[index].is_none() {
                    formulas[index] = Some(formula);
                }
            }
            Err(problem) => problems[index] = Some(problem),
        }
    }
    // Order the formulas so that each comes after the formulas it reads.
    let mut order = Vec::new();
    let mut state = vec![0u8; count];
    for index in 0..count {
        if formulas[index].is_some() {
            visit(index, &formulas, &reads, &mut state, &mut order, &mut problems);
        }
    }
    for (index, column) in definition.columns.iter().enumerate() {
        if matches!(column.value, ColumnValue::Formula(_)) {
            for row in rows.iter_mut() {
                if let Some(cell) = row.get_mut(index) {
                    *cell = Value::Missing;
                }
            }
        }
    }
    let columns = |name: &str| find(name);
    for index in order {
        let Some(formula) = &formulas[index] else {
            continue;
        };
        if problems[index].is_some() {
            continue;
        }
        let computed: Vec<Value> = (0..rows.len())
            .map(|row| {
                let source = Rows {
                    rows,
                    row,
                    columns: &columns,
                };
                value_of(eval(&formula.expr, &source, &mut None))
            })
            .collect();
        for (row, value) in rows.iter_mut().zip(computed) {
            if let Some(cell) = row.get_mut(index) {
                *cell = value;
            }
        }
    }
    problems
}

fn visit(
    index: usize,
    formulas: &[Option<Formula>],
    reads: &[Vec<usize>],
    state: &mut [u8],
    order: &mut Vec<usize>,
    problems: &mut [Option<FormulaError>],
) -> bool {
    match state[index] {
        2 => return problems[index].is_none(),
        1 => {
            problems[index] = Some(FormulaError(
                "the formula reads itself through other columns".into(),
            ));
            return false;
        }
        _ => {}
    }
    state[index] = 1;
    let mut fine = problems[index].is_none();
    for &read in &reads[index] {
        if formulas[read].is_some() && !visit(read, formulas, reads, state, order, problems) {
            fine = false;
        }
    }
    if !fine && problems[index].is_none() {
        problems[index] = Some(FormulaError("a column it reads cannot be computed".into()));
    }
    state[index] = 2;
    order.push(index);
    fine
}

/// A cell a formula read.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaInput {
    /// The column, as an index into the definition's columns.
    pub column: usize,
    /// The row, counted from 0, or `None` when it lies outside the table.
    pub row: Option<usize>,
    /// The cell's value, in full.
    pub value: Value,
}

/// The working of one formula cell.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaWork {
    /// The cells the formula reads, each once, in order.
    pub inputs: Vec<FormulaInput>,
    /// Its calculations, in the order they are done. They stop at the first
    /// one that has nothing to work with, which leaves the cell empty.
    pub steps: Vec<FormulaStep>,
    /// The cell's value.
    pub value: Value,
}

/// Whether any of a table's formulas reads a row other than its own. Then
/// every row is needed to compute one of them.
pub fn reads_other_rows(definition: &TableDefinition) -> bool {
    definition.columns.iter().any(|column| match &column.value {
        ColumnValue::Formula(text) => Formula::parse(text)
            .is_ok_and(|formula| formula.cells().iter().any(|(_, row)| *row != RowRef::Current)),
        _ => false,
    })
}

/// The working of one cell of a formula column. `rows` is the table as
/// [`fill`] takes it, and is filled on the way.
pub fn explain(
    definition: &TableDefinition,
    rows: &mut [Vec<Value>],
    row: usize,
    column: usize,
) -> Result<FormulaWork, FormulaError> {
    let problem = fill(definition, rows).into_iter().nth(column).flatten();
    problem.map_or_else(|| explain_filled(definition, rows, row, column), Err)
}

/// Like [`explain`], over rows that [`fill`] has filled and for a column it
/// gave no problem for. For the working of many cells of one table.
pub fn explain_filled(
    definition: &TableDefinition,
    rows: &[Vec<Value>],
    row: usize,
    column: usize,
) -> Result<FormulaWork, FormulaError> {
    let Some(ColumnValue::Formula(text)) = definition.columns.get(column).map(|c| &c.value) else {
        return error("the column holds no formula");
    };
    let formula = Formula::parse(text)?;
    let labels = labels(definition);
    let columns = |name: &str| find(&labels, name);
    let source = Rows {
        rows,
        row,
        columns: &columns,
    };
    let inputs = formula
        .cells()
        .into_iter()
        .filter_map(|(name, at)| {
            Some(FormulaInput {
                column: columns(name)?,
                row: at.from(row).filter(|at| *at < rows.len()),
                value: value_of(source.cell(name, at)),
            })
        })
        .collect();
    let mut steps = Vec::new();
    let value = value_of(eval(&formula.expr, &source, &mut Some(&mut steps)));
    Ok(FormulaWork { inputs, steps, value })
}

/// Checks a definition's formula columns without computing them: per
/// column, why its formula cannot be computed, or `None`.
pub fn check(definition: &TableDefinition) -> Vec<Option<FormulaError>> {
    fill(definition, &mut [])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definition::{ColumnDefinition, StatisticKind};

    fn one(text: &str) -> Value {
        let table = TableDefinition::new("T").with(ColumnDefinition::formula(text));
        let mut rows = vec![vec![Value::Missing]];
        let problems = fill(&table, &mut rows);
        assert_eq!(problems[0], None, "{text}");
        rows[0][0].clone()
    }

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn the_documentation_s_examples() {
        assert_eq!(one("char(123)"), text("123"));
        assert_eq!(one("del('abcd', 2, 2)"), text("ad"));
        assert_eq!(one("find('abce', 'c')"), Value::Number(3.0));
        assert_eq!(one("ins('abcd', 'x', 2)"), text("axbcd"));
        assert_eq!(one("num('123')"), Value::Number(123.0));
        assert_eq!(one("rep('ababab', 'a', 'c')"), text("cbabab"));
        assert_eq!(one("repall('ababab', 'a', 'c')"), text("cbcbcb"));
        assert_eq!(one("Strt('abcd', 'ab')"), Value::Number(1.0));
        assert_eq!(one("sub('abc', 2, 1)"), text("b"));
        assert_eq!(one("Trun('abc', -1)"), text("ab"));
        assert_eq!(one("word('this is fun', 2, ' ')"), text("is"));
        assert_eq!(one("Ifthen(1 > 2, 'yes', 'no')"), text("no"));
    }

    #[test]
    fn operators_and_precedence() {
        assert_eq!(one("1 + 2 * 3"), Value::Number(7.0));
        assert_eq!(one("(1 + 2) * 3"), Value::Number(9.0));
        assert_eq!(one("7 % 4"), Value::Number(3.0));
        assert_eq!(one("-2 * -3"), Value::Number(6.0));
        assert_eq!(one("1 < 2 && 2 = 2"), Value::Number(1.0));
        assert_eq!(one("!(1 || 0)"), Value::Number(0.0));
        assert_eq!(one("'a' + 'b' + 1"), text("ab1"));
        assert_eq!(one("Log(1000) + Ln(1)"), Value::Number(3.0));
        assert_eq!(one("round(2.5) + round(1.234, 2)"), Value::Number(4.23));
        assert_eq!(one("max(1, 5, 3) - MIN(4, 2)"), Value::Number(3.0));
        assert_eq!(one("1 / 0"), Value::Missing);
    }

    #[test]
    fn bad_formulas_say_why() {
        for bad in [
            "",
            "1 +",
            "foo(1)",
            "abs(1, 2)",
            "'open",
            "bar",
            "(1",
            "<Cell column=\"A\"",
        ] {
            assert!(Formula::parse(bad).is_err(), "{bad}");
        }
    }

    fn mean_table() -> TableDefinition {
        TableDefinition::new("T")
            .with(ColumnDefinition::statistic_of("Live", StatisticKind::Mean, "CD4").renamed("MeanCD4"))
            .with(ColumnDefinition::formula("<Cell column=\"MeanCD4\"/>*2"))
            .with(ColumnDefinition::formula(
                "<Cell column=\"MeanCD4\"/>/<Cell column=\"MeanCD4\"[1]/>*100",
            ))
            .with(ColumnDefinition::formula(
                "<Cell column=\"MeanCD4\"/>-<Cell column=\"MeanCD4\"[-1]/>",
            ))
            .with(ColumnDefinition::formula("<Cell column=\"Next\"[+1]/>").renamed("Twice next"))
            .with(ColumnDefinition::formula("<Cell column=\"MeanCD4\"/>*2").renamed("Next"))
    }

    #[test]
    fn rows_are_read_by_position() {
        let table = mean_table();
        let mut rows: Vec<Vec<Value>> = [10.0, 20.0, 40.0]
            .iter()
            .map(|&mean| {
                let mut row = vec![Value::Missing; table.columns.len()];
                row[0] = Value::Number(mean);
                row
            })
            .collect();
        let problems = fill(&table, &mut rows);
        assert!(problems.iter().all(Option::is_none));
        let column = |i: usize| rows.iter().map(|row| row[i].clone()).collect::<Vec<_>>();
        let numbers = |list: &[f64]| list.iter().map(|&n| Value::Number(n)).collect::<Vec<_>>();
        assert_eq!(column(1), numbers(&[20.0, 40.0, 80.0]));
        assert_eq!(column(2), numbers(&[100.0, 200.0, 400.0]));
        assert_eq!(
            column(3),
            vec![Value::Missing, Value::Number(10.0), Value::Number(20.0)]
        );
        assert_eq!(
            column(4),
            vec![Value::Number(40.0), Value::Number(80.0), Value::Missing]
        );
    }

    #[test]
    fn a_cell_s_working_is_what_was_computed() {
        let table = TableDefinition::new("T")
            .with(ColumnDefinition::keyword("$A").renamed("A"))
            .with(ColumnDefinition::formula("<Cell column=\"A\"/> * 2").renamed("Twice"))
            .with(
                ColumnDefinition::formula(
                    "Ifthen(<Cell column=\"A\"/> > 3, round((<Cell column=\"Twice\"/> - <Cell column=\"A\"[1]/>) / 3, 2), -1)",
                )
                .renamed("Rest"),
            );
        assert!(reads_other_rows(&table));
        let fresh = || -> Vec<Vec<Value>> {
            [3.0, 5.0]
                .iter()
                .map(|a| vec![Value::Number(*a), Value::Missing, Value::Missing])
                .chain([vec![Value::Missing; 3]])
                .collect()
        };
        let mut filled = fresh();
        fill(&table, &mut filled);

        let work = explain(&table, &mut fresh(), 1, 2).unwrap();
        assert_eq!(work.value, filled[1][2]);
        let steps: Vec<(&str, Value)> = work
            .steps
            .iter()
            .map(|step| (step.math.as_str(), step.result.clone()))
            .collect();
        assert_eq!(
            steps,
            [
                ("5 > 3", Value::Number(1.0)),
                ("10 - 3", Value::Number(7.0)),
                ("7 / 3", Value::Number(7.0 / 3.0)),
                ("round(2.3333333333333335, 2)", Value::Number(2.33)),
                ("ifthen(1, 2.33, …)", Value::Number(2.33)),
            ]
        );
        let inputs: Vec<(usize, Option<usize>)> = work.inputs.iter().map(|i| (i.column, i.row)).collect();
        assert_eq!(inputs, [(0, Some(1)), (1, Some(1)), (0, Some(0))]);

        // The other branch, a negative number, and an empty cell.
        let work = explain(&table, &mut fresh(), 0, 2).unwrap();
        assert_eq!(work.steps.last().unwrap().math, "ifthen(0, …, (-1))");
        let work = explain(&table, &mut fresh(), 2, 2).unwrap();
        assert_eq!((work.value, work.steps.len()), (Value::Missing, 0));

        // A formula that divides by zero says where it stopped.
        let broken = TableDefinition::new("T").with(ColumnDefinition::formula("1 + 4 / 0"));
        let work = explain(&broken, &mut [vec![Value::Missing]], 0, 0).unwrap();
        assert_eq!(
            work.steps,
            [FormulaStep {
                math: "4 / 0".into(),
                result: Value::Missing
            }]
        );
        assert!(!reads_other_rows(&broken));
        // One that cannot be computed at all says why.
        let broken = TableDefinition::new("T").with(ColumnDefinition::formula("1 +"));
        assert!(explain(&broken, &mut [vec![Value::Missing]], 0, 0).is_err());
        assert!(explain(&table, &mut fresh(), 0, 0).is_err());
    }

    #[test]
    fn formulas_read_formulas_but_not_themselves() {
        let table = TableDefinition::new("T")
            .with(ColumnDefinition::keyword("$WELLID").renamed("Well"))
            .with(ColumnDefinition::formula("<Cell column=\"Twice\"[+1]/>").renamed("Next twice"))
            .with(ColumnDefinition::formula("Num(Sub(<Cell column=\"Well\"/>, 2, 2)) * 2").renamed("Twice"))
            .with(ColumnDefinition::formula("<Cell column=\"Loop B\"/>").renamed("Loop A"))
            .with(ColumnDefinition::formula("<Cell column=\"Loop A\"/>").renamed("Loop B"));
        let mut rows: Vec<Vec<Value>> = ["A01", "A02"]
            .iter()
            .map(|well| {
                vec![
                    text(well),
                    Value::Missing,
                    Value::Missing,
                    Value::Missing,
                    Value::Missing,
                ]
            })
            .collect();
        let problems = fill(&table, &mut rows);
        assert_eq!(rows[0][2], Value::Number(2.0));
        assert_eq!(rows[0][1], Value::Number(4.0));
        assert_eq!(rows[1][1], Value::Missing);
        assert!(problems[3].is_some() && problems[4].is_some());
        assert!(problems[..3].iter().all(Option::is_none));
    }

    #[test]
    fn brackets_may_follow_the_tag() {
        let parsed = Formula::parse("<Cell column=\"A\"/>[2] + <cell  column = \"B\" [-1] />").unwrap();
        assert_eq!(parsed.columns(), vec!["A", "B"]);
    }

    #[test]
    fn a_run_computes_formulas_over_hidden_columns() {
        use crate::engine::{TableOptions, TableRun};
        use crate::format::Cell;
        use crate::sink::MemoryTable;
        let mut hidden = ColumnDefinition::statistic("Live", StatisticKind::Count);
        hidden.hidden = true;
        let table = TableDefinition::new("T")
            .with(hidden)
            .with(ColumnDefinition::formula("<Cell column=\"Live | Count\"/>/4").renamed("Quarter"));
        let mut run = TableRun::start(&table, TableOptions::default(), MemoryTable::default()).unwrap();
        run.add_full_row("A01", vec![Value::Number(100.0), Value::Missing])
            .unwrap();
        run.add_full_row("A02", vec![Value::Number(300.0), Value::Missing])
            .unwrap();
        assert_eq!(run.rows(), 2);
        let rows = run.finish().unwrap().rows;
        let text = |cell: &Cell| match cell {
            Cell::Empty => String::new(),
            Cell::Text(text) | Cell::Number { text, .. } => text.clone(),
        };
        let shown: Vec<Vec<String>> = rows.iter().map(|row| row.iter().map(text).collect()).collect();
        assert_eq!(
            shown,
            [
                ["", "Quarter"],
                ["A01", "25.0"],
                ["A02", "75.0"],
                ["Mean", "50.0"],
                ["SD", "35.4"]
            ]
        );
    }
}
