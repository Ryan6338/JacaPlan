use super::{Binary, Expression, Function, Reference, Unary};
use crate::{CustomFieldId, CustomValue, FieldKind, FieldScope, IndicatorField, Plan};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Value(CustomValue),
    Field(String, Range<usize>),
    Word(String),
    Binary(Binary),
    Not,
    Open,
    Close,
    Comma,
    End,
}

pub(super) fn parse(
    plan: &Plan,
    scope: FieldScope,
    source: &str,
) -> Result<(Expression, String), String> {
    let source = source.trim();
    let source = source.strip_prefix('=').unwrap_or(source).trim_start();
    if source.len() > 4096 {
        return Err("The formula must be at most 4096 bytes.".into());
    }
    let mut parser = Parser {
        plan,
        scope,
        lexer: Lexer {
            rest: source,
            len: source.len(),
            count: 0,
        },
        next: Token::End,
        fields: Vec::new(),
    };
    parser.bump()?;
    let expression = parser.expression(0, 0)?;
    if parser.next != Token::End {
        return Err("Unexpected text after the formula.".into());
    }
    let mut canonical = source.to_owned();
    for (span, name) in parser.fields.into_iter().rev() {
        canonical.replace_range(span, &name);
    }
    Ok((expression, canonical))
}

struct Lexer<'a> {
    rest: &'a str,
    len: usize,
    count: usize,
}

impl Lexer<'_> {
    fn symbol(&mut self, c: char) -> Result<Token, String> {
        let binary = match c {
            '+' => Binary::Add,
            '-' => Binary::Subtract,
            '*' => Binary::Multiply,
            '/' => Binary::Divide,
            '^' => Binary::Power,
            '&' => Binary::Concat,
            '=' => Binary::Equal,
            '<' if self.take('>') => Binary::NotEqual,
            '<' if self.take('=') => Binary::LessEqual,
            '>' if self.take('=') => Binary::GreaterEqual,
            '<' => Binary::Less,
            '>' => Binary::Greater,
            '(' => return Ok(Token::Open),
            ')' => return Ok(Token::Close),
            ',' => return Ok(Token::Comma),
            _ => return Err(format!("Unexpected character {c:?} in the formula.")),
        };
        Ok(Token::Binary(binary))
    }

    fn take(&mut self, c: char) -> bool {
        if let Some(rest) = self.rest.strip_prefix(c) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn run(&mut self, predicate: impl Fn(char) -> bool) -> &str {
        let (part, rest) = self
            .rest
            .split_at(self.rest.find(|c| !predicate(c)).unwrap_or(self.rest.len()));
        self.rest = rest;
        part
    }

    fn token(&mut self) -> Result<Token, String> {
        self.rest = self.rest.trim_start();
        let Some(c) = self.rest.chars().next() else {
            return Ok(Token::End);
        };
        self.count += 1;
        if self.count > 256 {
            return Err("The formula has too many terms.".into());
        }
        let start = self.rest;
        self.rest = &start[c.len_utf8()..];
        match c {
            '[' => {
                let from = self.len - self.rest.len();
                let (name, rest) = self
                    .rest
                    .split_once(']')
                    .ok_or("Close the field name with ].")?;
                self.rest = rest;
                Ok(Token::Field(
                    name.trim().to_owned(),
                    from..from + name.len(),
                ))
            }
            '"' => {
                let mut text = String::new();
                loop {
                    let (part, rest) = self.rest.split_once('"').ok_or("Close the quoted text.")?;
                    text.push_str(part);
                    self.rest = rest;
                    if !self.take('"') {
                        break;
                    }
                    text.push('"');
                }
                Ok(Token::Value(CustomValue::Text(text)))
            }
            '0'..='9' | '.' => {
                self.run(|c| c.is_ascii_digit());
                if c != '.' && self.take('.') {
                    self.run(|c| c.is_ascii_digit());
                }
                if self.take('e') || self.take('E') {
                    if !self.take('+') {
                        self.take('-');
                    }
                    self.run(|c| c.is_ascii_digit());
                }
                let number = start[..start.len() - self.rest.len()]
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .ok_or("Enter a finite number.")?;
                Ok(Token::Value(CustomValue::Number(number.to_string())))
            }
            'a'..='z' | 'A'..='Z' => {
                self.run(|c| c.is_ascii_alphanumeric() || c == '_');
                Ok(
                    match start[..start.len() - self.rest.len()]
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "true" => Token::Value(CustomValue::Flag(true)),
                        "false" => Token::Value(CustomValue::Flag(false)),
                        "and" => Token::Binary(Binary::And),
                        "or" => Token::Binary(Binary::Or),
                        "xor" => Token::Binary(Binary::Xor),
                        "not" => Token::Not,
                        "mod" => Token::Binary(Binary::Mod),
                        word => Token::Word(word.to_owned()),
                    },
                )
            }
            _ => self.symbol(c),
        }
    }
}

struct Parser<'a> {
    plan: &'a Plan,
    scope: FieldScope,
    lexer: Lexer<'a>,
    next: Token,
    fields: Vec<(Range<usize>, String)>,
}

impl Parser<'_> {
    fn bump(&mut self) -> Result<Token, String> {
        Ok(std::mem::replace(&mut self.next, self.lexer.token()?))
    }

    fn close(&mut self) -> Result<(), String> {
        if self.bump()? == Token::Close {
            Ok(())
        } else {
            Err("Expected a closing parenthesis.".into())
        }
    }

    fn expression(&mut self, minimum: u8, depth: usize) -> Result<Expression, String> {
        if depth > 40 {
            return Err("The formula is nested too deeply.".into());
        }
        let mut left = match self.bump()? {
            Token::Value(value) => Expression::Value(value),
            Token::Field(name, span) => {
                let reference = resolve(self.plan, self.scope, &name)?;
                self.fields.push((span, reference.name()));
                Expression::Field(reference)
            }
            Token::Word(word) => {
                let function =
                    Function::named(&word).ok_or_else(|| format!("Unknown function {word}."))?;
                let mut arguments = Vec::new();
                if self.next == Token::Open {
                    self.bump()?;
                    if self.next != Token::Close {
                        loop {
                            arguments.push(self.expression(0, depth + 1)?);
                            if self.next != Token::Comma {
                                break;
                            }
                            self.bump()?;
                        }
                    }
                    self.close()?;
                }
                if !function.accepts(arguments.len()) {
                    return Err(format!("Check the number of arguments for {word}."));
                }
                Expression::Call(function, arguments)
            }
            Token::Open => {
                let inner = self.expression(0, depth + 1)?;
                self.close()?;
                inner
            }
            token @ (Token::Binary(Binary::Add | Binary::Subtract) | Token::Not) => {
                let (operator, precedence) = match token {
                    Token::Binary(Binary::Add) => (Unary::Plus, 10),
                    Token::Binary(Binary::Subtract) => (Unary::Negate, 10),
                    _ => (Unary::Not, 4),
                };
                Expression::Unary(operator, Box::new(self.expression(precedence, depth + 1)?))
            }
            _ => return Err("Expected a value, field, or function.".into()),
        };
        while let Token::Binary(operator) = self.next {
            let (first, second) = operator.precedence();
            if first < minimum {
                break;
            }
            self.bump()?;
            let right = self.expression(second, depth + 1)?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
        Ok(left)
    }
}

fn resolve(plan: &Plan, scope: FieldScope, name: &str) -> Result<Reference, String> {
    let id = name
        .strip_prefix('#')
        .and_then(|id| id.parse().ok())
        .map(CustomFieldId);
    if let Some(id) = id {
        return id
            .spec()
            .filter(|spec| spec.scope == scope)
            .map(|_| Reference::Custom(id))
            .ok_or_else(|| format!("Field {name} is unavailable in {} formulas.", scope.label()));
    }
    if let Some(field) = IndicatorField::ALL
        .into_iter()
        .find(|field| field.supports(scope) && field.label().eq_ignore_ascii_case(name))
    {
        return Ok(Reference::Schedule(field));
    }
    let first_digit = name.find(|c: char| c.is_ascii_digit());
    if let Some((kind, slot)) = first_digit.map(|index| name.split_at(index))
        && let Ok(slot) = slot.parse()
        && let Some(kind) = FieldKind::ALL
            .into_iter()
            .find(|field| field.label().eq_ignore_ascii_case(kind))
        && let Some(id) = CustomFieldId::slot(scope, kind, slot)
    {
        return Ok(Reference::Custom(id));
    }
    let mut fields = plan
        .custom_fields_for(scope)
        .filter(|(_, field)| field.definition.name.eq_ignore_ascii_case(name));
    if let Some((id, _)) = fields.next() {
        if fields.next().is_some() {
            return Err(format!(
                "More than one field is named {name}. Use its numbered field name."
            ));
        }
        return Ok(Reference::Custom(id));
    }
    Err(format!("Unknown field [{name}]."))
}
