//! gettext's plural rule: `Plural-Forms: nplurals=N; plural=EXPR;`, a
//! C expression in `n` that gives the form to use (design section 3).
//!
//! Parsed once, at load, into a small tree; evaluated for each lookup.
//! Bounded everywhere, since a catalogue is untrusted: the expression
//! at most `EXPR_MAX` bytes and `NODES_MAX` nodes, nesting at most
//! `DEPTH_MAX` deep, numbers at most 2^32. Evaluation is in `u64` with
//! wrapping arithmetic, and a division or a remainder by zero gives 0
//! (GNU gettext raises SIGFPE there, which ends the program).
//!
//! The grammar, C's precedence from the loosest:
//!
//! ```text
//!   expr    = or [ '?' expr ':' expr ]
//!   or      = and { '||' and }
//!   and     = eq { '&&' eq }
//!   eq      = rel { ('==' | '!=') rel }
//!   rel     = add { ('<' | '<=' | '>' | '>=') add }
//!   add     = mul { ('+' | '-') mul }
//!   mul     = unary { ('*' | '/' | '%') unary }
//!   unary   = '!' unary | primary
//!   primary = 'n' | NUMBER | '(' expr ')'
//! ```

use alloc::vec::Vec;

/// The most bytes an expression may have.
pub const EXPR_MAX: usize = 256;
/// The most nodes its tree may have.
pub const NODES_MAX: usize = 64;
/// The deepest nesting of parentheses, `?:` and `!`.
pub const DEPTH_MAX: usize = 16;
/// The most forms a catalogue may have (Arabic has six).
pub const FORMS_MAX: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    N,
    Number(u64),
    Not(u8),
    Binary(Op, u8, u8),
    Choose(u8, u8, u8),
}

/// A plural rule: how many forms, and which one `n` takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plural {
    forms: usize,
    nodes: Vec<Node>,
    root: u8,
}

impl Default for Plural {
    /// English's, gettext's default when a catalogue says none: two
    /// forms, the second for every n but 1.
    fn default() -> Plural {
        Plural { forms: 2, nodes: alloc::vec![Node::N, Node::Number(1), Node::Binary(Op::Ne, 0, 1)], root: 2 }
    }
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    nodes: Vec<Node>,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn skip(&mut self) {
        while self.at < self.text.len() && matches!(self.text[self.at], b' ' | b'\t' | b'\n' | b'\r') {
            self.at += 1;
        }
    }

    /// Whether the next token is `word`; taken if so.
    fn eat(&mut self, word: &[u8]) -> bool {
        self.skip();
        if self.text[self.at..].starts_with(word) {
            self.at += word.len();
            true
        } else {
            false
        }
    }

    /// The next token is `word` but not `longer` (`<` but not `<=`).
    fn eat_alone(&mut self, word: &[u8], longer: &[u8]) -> bool {
        self.skip();
        if self.text[self.at..].starts_with(longer) {
            return false;
        }
        self.eat(word)
    }

    fn push(&mut self, node: Node) -> Option<u8> {
        if self.nodes.len() >= NODES_MAX {
            return None;
        }
        self.nodes.push(node);
        Some((self.nodes.len() - 1) as u8)
    }

    fn deeper(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= DEPTH_MAX).then_some(())
    }

    fn expr(&mut self) -> Option<u8> {
        let condition = self.or()?;
        if !self.eat(b"?") {
            return Some(condition);
        }
        self.deeper()?;
        let yes = self.expr()?;
        if !self.eat(b":") {
            return None;
        }
        let no = self.expr()?;
        self.depth -= 1;
        self.push(Node::Choose(condition, yes, no))
    }

    fn binary(&mut self, next: fn(&mut Self) -> Option<u8>, ops: &[(&[u8], &[u8], Op)]) -> Option<u8> {
        let mut left = next(self)?;
        'more: loop {
            for &(word, longer, op) in ops {
                if self.eat_alone(word, longer) {
                    let right = next(self)?;
                    left = self.push(Node::Binary(op, left, right))?;
                    continue 'more;
                }
            }
            return Some(left);
        }
    }

    fn or(&mut self) -> Option<u8> {
        self.binary(Self::and, &[(b"||", b"|||", Op::Or)])
    }

    fn and(&mut self) -> Option<u8> {
        self.binary(Self::eq, &[(b"&&", b"&&&", Op::And)])
    }

    fn eq(&mut self) -> Option<u8> {
        self.binary(Self::rel, &[(b"==", b"===", Op::Eq), (b"!=", b"!==", Op::Ne)])
    }

    fn rel(&mut self) -> Option<u8> {
        self.binary(Self::add, &[(b"<=", b"<==", Op::Le), (b">=", b">==", Op::Ge), (b"<", b"<=", Op::Lt), (b">", b">=", Op::Gt)])
    }

    fn add(&mut self) -> Option<u8> {
        self.binary(Self::mul, &[(b"+", b"++", Op::Add), (b"-", b"--", Op::Sub)])
    }

    fn mul(&mut self) -> Option<u8> {
        self.binary(Self::unary, &[(b"*", b"**", Op::Mul), (b"/", b"//", Op::Div), (b"%", b"%%", Op::Rem)])
    }

    fn unary(&mut self) -> Option<u8> {
        if self.eat_alone(b"!", b"!=") {
            self.deeper()?;
            let inner = self.unary()?;
            self.depth -= 1;
            return self.push(Node::Not(inner));
        }
        self.primary()
    }

    fn primary(&mut self) -> Option<u8> {
        self.skip();
        match self.text.get(self.at)? {
            b'n' => {
                self.at += 1;
                // `n` alone: `nplurals` or a name is not an operand.
                if self.text.get(self.at).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_') {
                    return None;
                }
                self.push(Node::N)
            }
            b'0'..=b'9' => {
                let mut value: u64 = 0;
                while let Some(digit @ b'0'..=b'9') = self.text.get(self.at) {
                    value = value * 10 + u64::from(digit - b'0');
                    if value > 1 << 32 {
                        return None;
                    }
                    self.at += 1;
                }
                self.push(Node::Number(value))
            }
            b'(' => {
                self.at += 1;
                self.deeper()?;
                let inner = self.expr()?;
                self.depth -= 1;
                self.eat(b")").then_some(inner)
            }
            _ => None,
        }
    }
}

impl Plural {
    /// `forms` forms chosen by `expr`; None if `forms` is not 1 to
    /// FORMS_MAX or the expression does not parse within the bounds.
    pub fn new(forms: usize, expr: &str) -> Option<Plural> {
        if !(1..=FORMS_MAX).contains(&forms) || expr.len() > EXPR_MAX {
            return None;
        }
        let mut parser = Parser { text: expr.as_bytes(), at: 0, nodes: Vec::new(), depth: 0 };
        let root = parser.expr()?;
        parser.skip();
        (parser.at == parser.text.len()).then_some(Plural { forms, nodes: parser.nodes, root })
    }

    /// The rule a catalogue's header states (`Plural-Forms: nplurals=N;
    /// plural=EXPR;`); gettext's default (English's) when it states
    /// none; Err when it states one that is not valid.
    pub fn from_header(header: &str) -> Result<Plural, ()> {
        let Some(line) = header.lines().find_map(|line| strip_prefix_ignore_case(line.trim_start(), "Plural-Forms:")) else {
            return Ok(Plural::default());
        };
        let mut forms = None;
        let mut expr = None;
        for part in line.split(';') {
            let part = part.trim();
            if let Some(value) = part.strip_prefix("nplurals") {
                let value = value.trim_start().strip_prefix('=').ok_or(())?.trim();
                if value.is_empty() || value.len() > 2 || !value.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(());
                }
                forms = Some(value.parse::<usize>().map_err(|_| ())?);
            } else if let Some(value) = part.strip_prefix("plural") {
                expr = Some(value.trim_start().strip_prefix('=').ok_or(())?.trim());
            } else if !part.is_empty() {
                return Err(());
            }
        }
        Plural::new(forms.ok_or(())?, expr.ok_or(())?).ok_or(())
    }

    /// How many forms a plural entry must have.
    pub fn forms(&self) -> usize {
        self.forms
    }

    /// The form for `n`, if the rule gives one below `forms`; None
    /// means the caller uses English's rule.
    pub fn form(&self, n: u64) -> Option<usize> {
        let value = self.eval(self.root, n);
        (value < self.forms as u64).then_some(value as usize)
    }

    /// Node `at`'s value. Recursion is bounded by the tree's depth, which
    /// parsing bounded (NODES_MAX nodes at most), and every child is
    /// an earlier node, so there is no cycle.
    fn eval(&self, at: u8, n: u64) -> u64 {
        match self.nodes[usize::from(at)] {
            Node::N => n,
            Node::Number(value) => value,
            Node::Not(inner) => u64::from(self.eval(inner, n) == 0),
            Node::Choose(condition, yes, no) => {
                if self.eval(condition, n) != 0 {
                    self.eval(yes, n)
                } else {
                    self.eval(no, n)
                }
            }
            Node::Binary(op, left, right) => {
                let a = self.eval(left, n);
                // && and || as C's: the right side only when it decides.
                match op {
                    Op::And => return u64::from(a != 0 && self.eval(right, n) != 0),
                    Op::Or => return u64::from(a != 0 || self.eval(right, n) != 0),
                    _ => {}
                }
                let b = self.eval(right, n);
                match op {
                    Op::Eq => u64::from(a == b),
                    Op::Ne => u64::from(a != b),
                    Op::Lt => u64::from(a < b),
                    Op::Le => u64::from(a <= b),
                    Op::Gt => u64::from(a > b),
                    Op::Ge => u64::from(a >= b),
                    Op::Add => a.wrapping_add(b),
                    Op::Sub => a.wrapping_sub(b),
                    Op::Mul => a.wrapping_mul(b),
                    Op::Div => a.checked_div(b).unwrap_or(0),
                    Op::Rem => a.checked_rem(b).unwrap_or(0),
                    Op::And | Op::Or => unreachable!(),
                }
            }
        }
    }
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix).then(|| &text[prefix.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(header: &str) -> Plural {
        Plural::from_header(header).unwrap_or_else(|_| panic!("{header} is valid"))
    }

    /// The real rules, from gettext's manual and CLDR's usual .po
    /// headers, checked against what each language says for n.
    #[test]
    fn the_languages_rules() {
        let english = rule("Plural-Forms: nplurals=2; plural=(n != 1);");
        let german = rule("Plural-Forms: nplurals=2; plural=n != 1;\n");
        let french = rule("Plural-Forms: nplurals=2; plural=(n > 1);");
        let polish = rule("Plural-Forms: nplurals=3; plural=(n==1 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);");
        let russian = rule("Plural-Forms: nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);");
        let czech = rule("Plural-Forms: nplurals=3; plural=(n==1) ? 0 : (n>=2 && n<=4) ? 1 : 2;");
        let arabic = rule("Plural-Forms: nplurals=6; plural=(n==0 ? 0 : n==1 ? 1 : n==2 ? 2 : n%100>=3 && n%100<=10 ? 3 : n%100>=11 ? 4 : 5);");
        let irish = rule("Plural-Forms: nplurals=5; plural=(n==1 ? 0 : n==2 ? 1 : n<7 ? 2 : n<11 ? 3 : 4);");
        let japanese = rule("Plural-Forms: nplurals=1; plural=0;");
        for n in 0..=200u64 {
            assert_eq!(english.form(n), Some(usize::from(n != 1)));
            assert_eq!(german.form(n), Some(usize::from(n != 1)));
            assert_eq!(french.form(n), Some(usize::from(n > 1)));
            let (ten, hundred) = (n % 10, n % 100);
            let few = (2..=4).contains(&ten) && !(12..=14).contains(&hundred);
            assert_eq!(polish.form(n), Some(if n == 1 { 0 } else if few { 1 } else { 2 }), "Polish {n}");
            assert_eq!(russian.form(n), Some(if ten == 1 && hundred != 11 { 0 } else if few { 1 } else { 2 }), "Russian {n}");
            assert_eq!(czech.form(n), Some(if n == 1 { 0 } else if (2..=4).contains(&n) { 1 } else { 2 }));
            let ar = match n {
                0 => 0,
                1 => 1,
                2 => 2,
                _ if (3..=10).contains(&hundred) => 3,
                _ if hundred >= 11 => 4,
                _ => 5,
            };
            assert_eq!(arabic.form(n), Some(ar), "Arabic {n}");
            assert_eq!(irish.form(n), Some(match n { 1 => 0, 2 => 1, 0 | 3..=6 => 2, 7..=10 => 3, _ => 4 }), "Irish {n}");
            assert_eq!(japanese.form(n), Some(0));
        }
        assert_eq!(japanese.forms(), 1);
        assert_eq!(arabic.forms(), 6);
    }

    #[test]
    fn no_header_rule_is_englishs() {
        let none = rule("Content-Type: text/plain; charset=UTF-8\n");
        assert_eq!(none, Plural::default());
        assert_eq!((none.form(1), none.form(0), none.form(2)), (Some(0), Some(1), Some(1)));
    }

    #[test]
    fn division_by_zero_is_zero_and_arithmetic_wraps() {
        let p = Plural::new(3, "n / 0 + n % 0").unwrap();
        assert_eq!(p.form(7), Some(0));
        let p = Plural::new(2, "(n - 5) > 100").unwrap();
        assert_eq!(p.form(3), Some(1), "3 - 5 wraps to a big number, as C's unsigned long");
        let p = Plural::new(2, "n * 4294967296 * 4294967296").unwrap();
        assert_eq!(p.form(3), Some(0));
    }

    #[test]
    fn a_form_past_the_count_is_none() {
        let p = Plural::new(2, "n").unwrap();
        assert_eq!((p.form(0), p.form(1), p.form(2), p.form(u64::MAX)), (Some(0), Some(1), None, None));
    }

    #[test]
    fn refused_rules() {
        let bad = [
            "",
            "n +",
            "(n",
            "n)",
            "n ? 1",
            "nn",
            "nplurals",
            "x",
            "n == 1 ;",
            "4294967297",
            "n === 1",
            "n & 1",
            "n | 1",
            "-n",
            "n ** 2",
        ];
        for text in bad {
            assert_eq!(Plural::new(2, text), None, "{text:?}");
        }
        assert_eq!(Plural::new(0, "0"), None);
        assert_eq!(Plural::new(7, "0"), None);
        assert!(Plural::new(2, "4294967296").is_some(), "2^32 itself is allowed");
        // Too long, too deep, too many nodes.
        assert_eq!(Plural::new(2, &"n+".repeat(200).chars().chain("n".chars()).collect::<alloc::string::String>()), None);
        let deep = alloc::format!("{}n{}", "(".repeat(DEPTH_MAX + 1), ")".repeat(DEPTH_MAX + 1));
        assert_eq!(Plural::new(2, &deep), None);
        let fine = alloc::format!("{}n{}", "(".repeat(DEPTH_MAX), ")".repeat(DEPTH_MAX));
        assert!(Plural::new(2, &fine).is_some());
        assert_eq!(Plural::new(2, &"!".repeat(DEPTH_MAX + 1)), None);
        let nodes = "n+".repeat(NODES_MAX / 2) + "n";
        assert!(nodes.len() <= EXPR_MAX);
        assert_eq!(Plural::new(2, &nodes), None, "{} nodes", NODES_MAX + 1);
    }

    #[test]
    fn refused_headers() {
        for header in [
            "Plural-Forms: nplurals=2;",
            "Plural-Forms: plural=n != 1;",
            "Plural-Forms: nplurals=; plural=n;",
            "Plural-Forms: nplurals=x; plural=n;",
            "Plural-Forms: nplurals=100; plural=n;",
            "Plural-Forms: nplurals=2; plural=n !;",
            "Plural-Forms: nplurals=2; plural=n; extra=1;",
        ] {
            assert!(Plural::from_header(header).is_err(), "{header}");
        }
        assert_eq!(rule("plural-forms:nplurals=1;plural=0").forms(), 1);
    }

    #[test]
    fn and_or_do_not_evaluate_the_right_side_needlessly() {
        // Nothing to observe but the value: 0 && (n/0) is 0, 1 || ... is 1.
        let p = Plural::new(2, "0 && n / 0 || 1").unwrap();
        assert_eq!(p.form(5), Some(1));
    }
}
