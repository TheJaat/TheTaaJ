//! The calculator's arithmetic (K121's `calc`): an expression as typed -
//! numbers with a decimal point, + - * / %, brackets, a minus in front -
//! worked out with the usual precedence (* / % before + -, left to
//! right), in 64-bit floating point.
//!
//! `evaluate` gives the number or why not; `format` writes a number as a
//! calculator shows it: at most 12 significant digits, no trailing
//! zeros, an exponent only when the number is too big or small for that.

use alloc::string::String;
use core::fmt::Write;

/// Why an expression has no value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CalcError {
    /// Not an expression: a stray character, an operator with nothing
    /// after it, a bracket not closed.
    Syntax,
    DivisionByZero,
    /// Too deep in brackets (a guard against a stack used up).
    TooDeep,
}

impl CalcError {
    pub fn describe(self) -> &'static str {
        match self {
            CalcError::Syntax => "not a sum",
            CalcError::DivisionByZero => "division by zero",
            CalcError::TooDeep => "too many brackets",
        }
    }
}

const DEPTH_MAX: u32 = 32;

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    depth: u32,
}

impl Parser<'_> {
    fn skip_spaces(&mut self) {
        while self.text.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_spaces();
        self.text.get(self.at).copied()
    }

    /// sum := term (('+' | '-') term)*
    fn sum(&mut self) -> Result<f64, CalcError> {
        let mut value = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.at += 1;
            let right = self.term()?;
            value = if op == b'+' { value + right } else { value - right };
        }
        Ok(value)
    }

    /// term := factor (('*' | '/' | '%') factor)*
    fn term(&mut self) -> Result<f64, CalcError> {
        let mut value = self.factor()?;
        while let Some(op @ (b'*' | b'/' | b'%' | b'x')) = self.peek() {
            self.at += 1;
            let right = self.factor()?;
            value = match op {
                b'/' | b'%' if right == 0.0 => return Err(CalcError::DivisionByZero),
                b'/' => value / right,
                b'%' => value - right * trunc(value / right),
                _ => value * right,
            };
        }
        Ok(value)
    }

    /// factor := '-' factor | '(' sum ')' | number
    fn factor(&mut self) -> Result<f64, CalcError> {
        match self.peek() {
            Some(b'-') => {
                self.at += 1;
                self.enter()?;
                let value = self.factor();
                self.depth -= 1;
                Ok(-value?)
            }
            Some(b'(') => {
                self.at += 1;
                self.enter()?;
                let value = self.sum()?;
                self.depth -= 1;
                if self.peek() != Some(b')') {
                    return Err(CalcError::Syntax);
                }
                self.at += 1;
                Ok(value)
            }
            Some(b'0'..=b'9' | b'.') => self.number(),
            _ => Err(CalcError::Syntax),
        }
    }

    fn enter(&mut self) -> Result<(), CalcError> {
        self.depth += 1;
        if self.depth > DEPTH_MAX { Err(CalcError::TooDeep) } else { Ok(()) }
    }

    /// Digits, a point, digits - worked out exactly as far as f64 goes:
    /// the digits as an integer, then scaled.
    fn number(&mut self) -> Result<f64, CalcError> {
        let (mut mantissa, mut scale, mut seen_point, mut digits) = (0f64, 0i32, false, 0);
        while let Some(&byte) = self.text.get(self.at) {
            match byte {
                b'0'..=b'9' => {
                    mantissa = mantissa * 10.0 + f64::from(byte - b'0');
                    if seen_point {
                        scale -= 1;
                    }
                    digits += 1;
                }
                b'.' if !seen_point => seen_point = true,
                _ => break,
            }
            self.at += 1;
        }
        if digits == 0 {
            return Err(CalcError::Syntax);
        }
        Ok(mantissa * power_of_ten(scale))
    }
}

fn power_of_ten(exponent: i32) -> f64 {
    let mut value = 1.0;
    for _ in 0..exponent.unsigned_abs() {
        value *= 10.0;
    }
    if exponent < 0 { 1.0 / value } else { value }
}

/// Towards zero (core has no `trunc` without std).
fn trunc(x: f64) -> f64 {
    if x.abs() >= 4_503_599_627_370_496.0 {
        x // already whole: 2^52 and past
    } else {
        (x as i64) as f64
    }
}

/// The value of `text`; an empty one is 0.
pub fn evaluate(text: &str) -> Result<f64, CalcError> {
    let mut parser = Parser { text: text.as_bytes(), at: 0, depth: 0 };
    if parser.peek().is_none() {
        return Ok(0.0);
    }
    let value = parser.sum()?;
    if parser.peek().is_some() {
        return Err(CalcError::Syntax);
    }
    Ok(value)
}

/// `value` as a calculator shows it.
pub fn format(value: f64) -> String {
    let mut out = String::new();
    if value.is_nan() {
        return String::from("not a number");
    }
    if value.is_infinite() {
        return String::from(if value > 0.0 { "too big" } else { "too big (minus)" });
    }
    let magnitude = value.abs();
    if magnitude != 0.0 && !(1e-6..1e12).contains(&magnitude) {
        let _ = write!(out, "{value:.6e}");
        // 1.500000e3 -> 1.5e3
        if let Some(e) = out.find('e') {
            let (mantissa, exponent) = out.split_at(e);
            let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
            return alloc::format!("{mantissa}{exponent}");
        }
        return out;
    }
    // Twelve significant digits: as many decimals as that leaves.
    // (Below 1 the zeros after the point are not significant: 0.000123
    // has three of them, and twelve digits after.)
    let decimals = if magnitude == 0.0 {
        0
    } else if magnitude < 1.0 {
        let (mut zeros, mut m) = (0, magnitude);
        while m < 0.1 && zeros < 6 {
            m *= 10.0;
            zeros += 1;
        }
        12 + zeros
    } else {
        12usize.saturating_sub(digits_before_point(magnitude))
    };
    let _ = write!(out, "{value:.decimals$}");
    if out.contains('.') {
        let trimmed = out.trim_end_matches('0').trim_end_matches('.').len();
        out.truncate(trimmed);
    }
    if out == "-0" {
        out = String::from("0");
    }
    out
}

fn digits_before_point(magnitude: f64) -> usize {
    let mut digits = 1;
    let mut limit = 10.0;
    while magnitude >= limit && digits < 20 {
        limit *= 10.0;
        digits += 1;
    }
    digits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_precedence_left_to_right() {
        assert_eq!(evaluate("1 + 2 * 3"), Ok(7.0));
        assert_eq!(evaluate("(1 + 2) * 3"), Ok(9.0));
        assert_eq!(evaluate("10 - 4 - 3"), Ok(3.0), "left to right");
        assert_eq!(evaluate("2 * -3"), Ok(-6.0));
        assert_eq!(evaluate("--4"), Ok(4.0));
        assert_eq!(evaluate("7 % 3"), Ok(1.0));
        assert_eq!(evaluate("-7 % 3"), Ok(-1.0));
        assert_eq!(evaluate("3x4"), Ok(12.0), "x as times");
        assert_eq!(evaluate("0.1 + 0.2").map(format), Ok(String::from("0.3")));
        assert_eq!(evaluate(".5"), Ok(0.5));
        assert_eq!(evaluate(""), Ok(0.0));
    }

    #[test]
    fn what_is_not_a_sum_says_why() {
        assert_eq!(evaluate("1 +"), Err(CalcError::Syntax));
        assert_eq!(evaluate("(1 + 2"), Err(CalcError::Syntax));
        assert_eq!(evaluate("1 2"), Err(CalcError::Syntax));
        assert_eq!(evaluate("1.2.3"), Err(CalcError::Syntax));
        assert_eq!(evaluate("."), Err(CalcError::Syntax));
        assert_eq!(evaluate("a"), Err(CalcError::Syntax));
        assert_eq!(evaluate("1 / 0"), Err(CalcError::DivisionByZero));
        assert_eq!(evaluate("5 % 0"), Err(CalcError::DivisionByZero));
        assert_eq!(evaluate(&"(".repeat(100)), Err(CalcError::TooDeep));
        assert_eq!(evaluate(&"-".repeat(100)), Err(CalcError::TooDeep));
        for e in [CalcError::Syntax, CalcError::DivisionByZero, CalcError::TooDeep] {
            assert!(!e.describe().is_empty());
        }
    }

    #[test]
    fn numbers_are_shown_as_a_calculator_shows_them() {
        assert_eq!(format(7.0), "7");
        assert_eq!(format(-2.5), "-2.5");
        assert_eq!(format(1.0 / 3.0), "0.333333333333");
        assert_eq!(format(2.0 / 3.0 * 1000.0), "666.666666667");
        assert_eq!(format(123456789012.0), "123456789012");
        assert_eq!(format(1e15), "1e15");
        assert_eq!(format(1.5e-9), "1.5e-9");
        assert_eq!(format(-0.0), "0");
        assert_eq!(format(0.000123), "0.000123");
        assert_eq!(format(0.0), "0");
        assert_eq!(format(f64::INFINITY), "too big");
        assert_eq!(format(f64::NEG_INFINITY), "too big (minus)");
        assert_eq!(format(f64::NAN), "not a number");
        assert_eq!(trunc(1e20), 1e20);
        assert_eq!(trunc(-2.7), -2.0);
    }
}
