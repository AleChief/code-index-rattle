//! Разбор выражений по приоритетам `parse.y`.

use crate::ast::{
    BinaryOp, Bound, Call, Exclude, Expr, Frame, FrameUnit, InSet, Node, Select, Source, UnaryOp,
    Window,
};
use crate::error::{NO_OFFSET, Res, prepare};
use crate::lexer::{Kind, Token, is_reserved, unquote};
use crate::number::{IntParse, parse_hex, parse_int, parse_real};
use crate::parser::{MAX_HEIGHT, Parser};

// Уровни приоритета: чем больше, тем крепче связь.
const LEVEL_OR: u8 = 1;
const LEVEL_AND: u8 = 2;
const LEVEL_NOT: u8 = 3;
const LEVEL_IS: u8 = 4;
const LEVEL_LESS: u8 = 5;
const LEVEL_BITS: u8 = 7;
const LEVEL_ADD: u8 = 8;
const LEVEL_MUL: u8 = 9;
const LEVEL_CONCAT: u8 = 10;
const LEVEL_COLLATE: u8 = 11;

const MAX_ARGS: usize = 1000;
const MAX_PARAM: usize = 32766;

pub fn list_height(list: &[Expr]) -> usize {
    let mut height = 0;
    for expr in list {
        height = height.max(expr.height);
    }
    height
}

/// Операторы, у которых есть только правый операнд.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Infix {
    Binary(BinaryOp),
    Arrow,
    Collate,
    IsNull,
    NotNull,
    Is,
    Like,
    Between,
    In,
    /// `NOT NULL`, `NOT LIKE`, `NOT IN`, `NOT BETWEEN`.
    Not,
}

fn punct_infix(mark: &str) -> Option<(Infix, u8)> {
    let (op, level) = match mark {
        "=" | "==" => (BinaryOp::Eq, LEVEL_IS),
        "<>" | "!=" => (BinaryOp::Ne, LEVEL_IS),
        "<" => (BinaryOp::Lt, LEVEL_LESS),
        "<=" => (BinaryOp::Le, LEVEL_LESS),
        ">" => (BinaryOp::Gt, LEVEL_LESS),
        ">=" => (BinaryOp::Ge, LEVEL_LESS),
        "&" => (BinaryOp::BitAnd, LEVEL_BITS),
        "|" => (BinaryOp::BitOr, LEVEL_BITS),
        "<<" => (BinaryOp::ShiftLeft, LEVEL_BITS),
        ">>" => (BinaryOp::ShiftRight, LEVEL_BITS),
        "+" => (BinaryOp::Add, LEVEL_ADD),
        "-" => (BinaryOp::Sub, LEVEL_ADD),
        "*" => (BinaryOp::Mul, LEVEL_MUL),
        "/" => (BinaryOp::Div, LEVEL_MUL),
        "%" => (BinaryOp::Rem, LEVEL_MUL),
        "||" => (BinaryOp::Concat, LEVEL_CONCAT),
        "->" | "->>" => return Some((Infix::Arrow, LEVEL_CONCAT)),
        _ => return None,
    };
    Some((Infix::Binary(op), level))
}

impl<'s> Parser<'s> {
    fn make(&self, at: usize, height: usize, has_func: bool, node: Node) -> Res<Expr> {
        let height = height + 1;
        if height > MAX_HEIGHT {
            let message = format!("Expression tree is too large (maximum depth {MAX_HEIGHT})");
            return prepare(message, NO_OFFSET);
        }
        Ok(Expr {
            at,
            height,
            has_func,
            node,
        })
    }

    fn unary(&self, op: UnaryOp, value: Expr, at: usize) -> Res<Expr> {
        let (height, has_func) = (value.height, value.has_func);
        self.make(at, height, has_func, Node::Unary(op, Box::new(value)))
    }

    fn negate(&self, value: Expr, not: bool) -> Res<Expr> {
        let at = value.at;
        if not {
            self.unary(UnaryOp::Not, value, at)
        } else {
            Ok(value)
        }
    }

    fn binary(&self, op: BinaryOp, left: Expr, right: Expr) -> Res<Expr> {
        let height = left.height.max(right.height);
        let has_func = left.has_func || right.has_func;
        self.make(
            left.at,
            height,
            has_func,
            Node::Binary(op, Box::new(left), Box::new(right)),
        )
    }

    pub fn expr(&mut self) -> Res<Expr> {
        self.enter()?;
        let value = self.expr_at(LEVEL_OR)?;
        self.leave();
        Ok(value)
    }

    fn infix(&self) -> Option<(Infix, u8)> {
        let token = self.peek();
        let text = self.text(token);
        if token.kind == Kind::Punct {
            return punct_infix(text);
        }
        if token.kind != Kind::Word {
            return None;
        }
        let found = match text.to_ascii_uppercase().as_str() {
            "OR" => (Infix::Binary(BinaryOp::Or), LEVEL_OR),
            "AND" => (Infix::Binary(BinaryOp::And), LEVEL_AND),
            "NOT" => (Infix::Not, LEVEL_NOT),
            "IS" => (Infix::Is, LEVEL_IS),
            "ISNULL" => (Infix::IsNull, LEVEL_IS),
            "NOTNULL" => (Infix::NotNull, LEVEL_IS),
            "LIKE" | "GLOB" | "REGEXP" | "MATCH" => (Infix::Like, LEVEL_IS),
            "BETWEEN" => (Infix::Between, LEVEL_IS),
            "IN" => (Infix::In, LEVEL_IS),
            "COLLATE" => (Infix::Collate, LEVEL_COLLATE),
            _ => return None,
        };
        Some(found)
    }

    /// Выражение из операторов уровня не ниже `min`.
    fn expr_at(&mut self, min: u8) -> Res<Expr> {
        let mut left = self.prefix()?;
        while let Some((op, level)) = self.infix() {
            if level < min {
                break;
            }
            // `x NOT INDEXED` — это уже хвост таблицы, а не оператор.
            if op == Infix::Not && self.word_at(self.position() + 1, "INDEXED") {
                break;
            }
            left = self.infix_tail(left, op, level)?;
        }
        Ok(left)
    }

    fn infix_tail(&mut self, left: Expr, op: Infix, level: u8) -> Res<Expr> {
        let token = self.advance();
        let at = left.at;
        match op {
            Infix::Binary(op) => {
                let right = self.expr_at(level + 1)?;
                // `sqlite3ExprAnd`: рядом с нулём вторая часть без функций как будто и не написана.
                let zero = left.node == Node::Int(0) || right.node == Node::Int(0);
                if op == BinaryOp::And && zero && !left.has_func && !right.has_func {
                    return self.make(NO_OFFSET, 0, false, Node::Int(0));
                }
                self.binary(op, left, right)
            }
            Infix::Arrow => {
                let right = self.expr_at(level + 1)?;
                self.call(token, vec![left, right])
            }
            Infix::Collate => {
                if !self.is_plain_name() {
                    return self.syntax_error();
                }
                let name = self.name()?;
                let (height, has_func) = (left.height, left.has_func);
                self.make(at, height, has_func, Node::Collate(Box::new(left), name))
            }
            Infix::IsNull => self.is_null(left, false),
            Infix::NotNull => self.is_null(left, true),
            Infix::Is => self.is_tail(left),
            Infix::Like => self.like_tail(left, token, false),
            Infix::Between => self.between_tail(left, false),
            Infix::In => self.in_tail(left, false),
            Infix::Not => {
                if self.eat_word("NULL") {
                    return self.is_null(left, true);
                }
                if self.eat_word("BETWEEN") {
                    return self.between_tail(left, true);
                }
                if self.eat_word("IN") {
                    return self.in_tail(left, true);
                }
                for word in ["LIKE", "GLOB", "REGEXP", "MATCH"] {
                    if self.is_word(word) {
                        let name = self.advance();
                        return self.like_tail(left, name, true);
                    }
                }
                self.syntax_error()
            }
        }
    }

    /// `sqlite3PExprIsNull`: про число, текст и blob ответ известен сразу.
    fn is_null(&self, value: Expr, not: bool) -> Res<Expr> {
        let mut inner = &value;
        while let Node::Unary(UnaryOp::Plus | UnaryOp::Minus, next) = &inner.node {
            inner = next;
        }
        if let Node::Int(_) | Node::Real(_) | Node::Text(_) | Node::Blob(_) = &inner.node {
            return self.make(NO_OFFSET, 0, false, Node::Int(i64::from(not)));
        }
        let (at, height, has_func) = (value.at, value.height, value.has_func);
        self.make(
            at,
            height,
            has_func,
            Node::IsNull {
                not,
                value: Box::new(value),
            },
        )
    }

    fn is_tail(&mut self, left: Expr) -> Res<Expr> {
        let mut not = self.eat_word("NOT");
        if self.eat_word("DISTINCT") {
            self.expect_word("FROM")?;
            not = !not;
        }
        let right = self.expr_at(LEVEL_IS + 1)?;
        if right.node == Node::Null {
            return self.is_null(left, not);
        }
        let height = left.height.max(right.height);
        let has_func = left.has_func || right.has_func;
        let at = left.at;
        let node = Node::Is {
            not,
            left: Box::new(left),
            right: Box::new(right),
        };
        self.make(at, height, has_func, node)
    }

    fn like_tail(&mut self, left: Expr, name: Token, not: bool) -> Res<Expr> {
        let pattern = self.expr_at(LEVEL_IS + 1)?;
        let mut args = vec![pattern, left];
        if self.eat_word("ESCAPE") {
            let escape = self.expr_at(LEVEL_IS + 1)?;
            args.push(escape);
        }
        let call = self.call(name, args)?;
        self.negate(call, not)
    }

    fn between_tail(&mut self, value: Expr, not: bool) -> Res<Expr> {
        let low = self.expr_at(LEVEL_NOT)?;
        self.expect_word("AND")?;
        let high = self.expr_at(LEVEL_IS + 1)?;
        let height = value.height.max(low.height).max(high.height);
        let has_func = value.has_func || low.has_func || high.has_func;
        let at = value.at;
        let node = Node::Between {
            value: Box::new(value),
            low: Box::new(low),
            high: Box::new(high),
        };
        let between = self.make(at, height, has_func, node)?;
        self.negate(between, not)
    }

    fn in_query(&self, value: Expr, select: Select, not: bool) -> Res<Expr> {
        let height = value.height.max(Parser::select_height(&select));
        let (at, has_func) = (value.at, value.has_func);
        let set = InSet::Query(Box::new(select));
        let node = Node::In {
            value: Box::new(value),
            set,
        };
        let found = self.make(at, height, has_func, node)?;
        self.negate(found, not)
    }

    fn in_tail(&mut self, value: Expr, not: bool) -> Res<Expr> {
        let start = self.peek().start;
        if !self.is_punct("(") {
            let mut name = self.name()?;
            let mut db = None;
            if self.eat_punct(".") {
                db = Some(name);
                name = self.name()?;
            }
            let mut args = None;
            if self.eat_punct("(") {
                let mut list = Vec::new();
                if !self.is_punct(")") {
                    list = self.expr_list()?;
                }
                self.expect_punct(")")?;
                args = Some(list);
            }
            let source = Source::Table {
                db,
                name,
                args,
                at: start,
            };
            return self.in_query(value, table_select(source), not);
        }
        self.advance();
        if self.starts_select() {
            let select = self.select()?;
            self.expect_punct(")")?;
            return self.in_query(value, select, not);
        }
        if self.eat_punct(")") {
            // `x IN ()` — ложь, даже если x — NULL.
            let has_func = value.has_func;
            let at = value.at;
            let known = Expr {
                at,
                height: 1,
                has_func: false,
                node: Node::Bool(not),
            };
            if !has_func {
                return Ok(known);
            }
            return self.binary(if not { BinaryOp::Or } else { BinaryOp::And }, known, value);
        }
        let mut list = self.expr_list()?;
        self.expect_punct(")")?;
        let single = list.len() == 1;
        if single && !matches!(value.node, Node::Row(_)) && is_constant(&list[0]) {
            if let Some(right) = list.pop() {
                let right_at = right.at;
                let right = self.unary(UnaryOp::Plus, right, right_at)?;
                let equal = self.binary(BinaryOp::Eq, value, right)?;
                return self.negate(equal, not);
            }
            return self.syntax_error();
        }
        if single && matches!(list[0].node, Node::Query(_)) {
            if let Some(Expr {
                node: Node::Query(select),
                ..
            }) = list.pop()
            {
                return self.in_query(value, *select, not);
            }
            return self.syntax_error();
        }
        if let Node::Row(row) = &value.node {
            let width = row.len();
            let select = rows_select(list, width)?;
            return self.in_query(value, select, not);
        }
        let height = value.height.max(list_height(&list));
        let has_func = value.has_func || list.iter().any(|e| e.has_func);
        let at = value.at;
        let node = Node::In {
            value: Box::new(value),
            set: InSet::List(list),
        };
        let found = self.make(at, height, has_func, node)?;
        self.negate(found, not)
    }

    fn prefix(&mut self) -> Res<Expr> {
        let token = self.peek();
        if token.kind == Kind::Word && self.is_word("NOT") {
            self.advance();
            self.enter()?;
            let value = self.expr_at(LEVEL_NOT)?;
            self.leave();
            return self.unary(UnaryOp::Not, value, token.start);
        }
        if token.kind == Kind::Punct {
            let op = match self.text(token) {
                "-" => UnaryOp::Minus,
                "+" => UnaryOp::Plus,
                "~" => UnaryOp::BitNot,
                _ => return self.primary(),
            };
            self.advance();
            self.enter()?;
            let value = self.prefix()?;
            self.leave();
            // `-(+x)` хранится как `-x`: так считает высоту SQLite.
            if op != UnaryOp::BitNot {
                if let Node::Unary(UnaryOp::Plus, inner) = value.node {
                    let (height, has_func) = (inner.height, inner.has_func);
                    return self.make(token.start, height, has_func, Node::Unary(op, inner));
                }
            }
            if op == UnaryOp::Minus && self.is_border(&value) {
                return self.make(token.start, value.height, false, Node::Int(i64::MIN));
            }
            return self.unary(op, value, token.start);
        }
        self.primary()
    }

    /// Записано ли 9223372036854775808: целым оно бывает только с минусом.
    fn is_border(&self, value: &Expr) -> bool {
        if !matches!(value.node, Node::Real(_)) {
            return false;
        }
        let bytes = self.sql.as_bytes();
        let mut digits = Vec::new();
        let mut at = value.at;
        while let Some(b) = bytes.get(at) {
            match b {
                b'0'..=b'9' => digits.push(*b),
                b'_' => {}
                b'.' | b'e' | b'E' => return false,
                _ => break,
            }
            at += 1;
        }
        parse_int(&digits).1 == IntParse::Border
    }

    fn leaf(&self, token: Token, node: Node) -> Res<Expr> {
        Ok(Expr {
            at: token.start,
            height: 1,
            has_func: false,
            node,
        })
    }

    fn primary(&mut self) -> Res<Expr> {
        let token = self.peek();
        let text = self.text(token);
        match token.kind {
            Kind::Int | Kind::Float | Kind::Separated => {
                self.advance();
                let node = self.number(token)?;
                self.leaf(token, node)
            }
            Kind::Str if !self.punct_at(self.position() + 1, ".") => {
                self.advance();
                self.leaf(token, Node::Text(unquote(text)))
            }
            Kind::Blob => {
                self.advance();
                let digits = text.get(2..text.len().saturating_sub(1)).unwrap_or("");
                let mut bytes = Vec::new();
                let raw = digits.as_bytes();
                let mut i = 0;
                while i + 2 <= raw.len() {
                    bytes.push(parse_hex(&raw[i..i + 2]).unwrap_or(0) as u8);
                    i += 2;
                }
                self.leaf(token, Node::Blob(bytes))
            }
            Kind::Param => self.parameter(token),
            Kind::Punct if text == "(" => self.parenthesized(token),
            Kind::Word => self.word(token),
            Kind::Quoted | Kind::Str => self.name_or_call(token),
            _ => self.syntax_error(),
        }
    }

    fn number(&self, token: Token) -> Res<Node> {
        let mut text = self.text(token).to_string();
        if token.kind == Kind::Separated {
            text = self.join_digits(token)?;
        }
        let hex = text.starts_with("0x") || text.starts_with("0X");
        if hex {
            return match parse_hex(&text.as_bytes()[2..]) {
                Some(value) => Ok(Node::Int(value)),
                None => prepare(format!("hex literal too big: {text}"), token.start),
            };
        }
        let whole = text.bytes().all(|b| b.is_ascii_digit());
        if whole {
            let (value, state) = parse_int(text.as_bytes());
            if state == IntParse::Exact {
                return Ok(Node::Int(value));
            }
        }
        Ok(Node::Real(parse_real(text.as_bytes()).value))
    }

    /// Убрать `_` между цифрами.
    fn join_digits(&self, token: Token) -> Res<String> {
        let text = self.text(token);
        let bytes = text.as_bytes();
        let hex = text.starts_with("0x") || text.starts_with("0X");
        let digit = |at: usize| -> bool {
            match bytes.get(at) {
                Some(b) if hex => b.is_ascii_hexdigit(),
                Some(b) => b.is_ascii_digit(),
                None => false,
            }
        };
        let mut out = String::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'_' {
                out.push(bytes[i] as char);
            } else if i == 0 || !digit(i - 1) || !digit(i + 1) {
                return prepare(format!("unrecognized token: \"{text}\""), NO_OFFSET);
            }
            i += 1;
        }
        Ok(out)
    }

    fn parameter(&mut self, token: Token) -> Res<Expr> {
        let text = self.text(token);
        if text.starts_with('#') {
            return self.syntax_error();
        }
        self.advance();
        let mut number = self.params.len() + 1;
        if text == "?" {
            self.params.push(None);
        } else if let Some(digits) = text.strip_prefix('?') {
            let (value, state) = parse_int(digits.as_bytes());
            if state != IntParse::Exact || value < 1 || value > MAX_PARAM as i64 {
                let message = format!("variable number must be between ?1 and ?{MAX_PARAM}");
                return prepare(message, token.start);
            }
            number = value as usize;
            while self.params.len() < number {
                self.params.push(None);
            }
            self.params[number - 1] = Some(text.to_string());
        } else {
            match self.named.get(text) {
                Some(at) => number = *at,
                None => {
                    self.named.insert(text.to_string(), number);
                    self.params.push(Some(text.to_string()));
                }
            }
        }
        if number > MAX_PARAM {
            return prepare("too many SQL variables".to_string(), token.start);
        }
        self.leaf(token, Node::Param(number - 1))
    }

    fn parenthesized(&mut self, token: Token) -> Res<Expr> {
        self.advance();
        if self.starts_select() {
            let select = self.select()?;
            self.expect_punct(")")?;
            let height = Parser::select_height(&select);
            return self.make(token.start, height, false, Node::Query(Box::new(select)));
        }
        let first = self.expr()?;
        if self.eat_punct(")") {
            return Ok(first);
        }
        self.expect_punct(",")?;
        let mut list = vec![first];
        list.append(&mut self.expr_list()?);
        self.expect_punct(")")?;
        let has_func = list.iter().any(|e| e.has_func);
        Ok(Expr {
            at: token.start,
            height: 1,
            has_func,
            node: Node::Row(list),
        })
    }

    fn word(&mut self, token: Token) -> Res<Expr> {
        let next_paren = self.punct_at(self.position() + 1, "(");
        match self.text(token).to_ascii_uppercase().as_str() {
            "NULL" => {
                self.advance();
                self.leaf(token, Node::Null)
            }
            "CASE" => self.case(token),
            "EXISTS" => {
                self.advance();
                self.expect_punct("(")?;
                if !self.starts_select() {
                    return self.syntax_error();
                }
                let select = self.select()?;
                self.expect_punct(")")?;
                let height = Parser::select_height(&select);
                self.make(token.start, height, false, Node::Exists(Box::new(select)))
            }
            "CAST" if next_paren => self.cast(token),
            "RAISE" if next_paren => {
                let message = "RAISE() may only be used within a trigger-program".to_string();
                prepare(message, NO_OFFSET)
            }
            "CURRENT_TIME" | "CURRENT_DATE" | "CURRENT_TIMESTAMP" => {
                self.advance();
                self.call(token, Vec::new())
            }
            _ if is_reserved(self.text(token)) => self.syntax_error(),
            _ => self.name_or_call(token),
        }
    }

    fn cast(&mut self, token: Token) -> Res<Expr> {
        self.advance();
        self.advance();
        let value = self.expr()?;
        self.expect_word("AS")?;
        let start = self.peek().start;
        let mut end = start;
        while self.is_plain_name() {
            end = self.advance().end;
        }
        if end > start && self.eat_punct("(") {
            self.signed_number()?;
            if self.eat_punct(",") {
                self.signed_number()?;
            }
            self.expect_punct(")")?;
        }
        self.expect_punct(")")?;
        let name = unquote(self.sql.get(start..end).unwrap_or(""));
        let (height, has_func) = (value.height, value.has_func);
        self.make(
            token.start,
            height,
            has_func,
            Node::Cast(Box::new(value), name),
        )
    }

    fn signed_number(&mut self) -> Res<()> {
        if !self.eat_punct("+") {
            self.eat_punct("-");
        }
        if !matches!(self.peek().kind, Kind::Int | Kind::Float) {
            return self.syntax_error();
        }
        self.advance();
        Ok(())
    }

    fn case(&mut self, token: Token) -> Res<Expr> {
        self.advance();
        let mut base = None;
        let mut height = 0;
        let mut has_func = false;
        if !self.is_word("WHEN") {
            let value = self.expr()?;
            height = value.height;
            has_func = value.has_func;
            base = Some(Box::new(value));
        }
        let mut arms = Vec::new();
        while arms.is_empty() || self.is_word("WHEN") {
            self.expect_word("WHEN")?;
            let when = self.expr()?;
            self.expect_word("THEN")?;
            let then = self.expr()?;
            height = height.max(when.height).max(then.height);
            has_func = has_func || when.has_func || then.has_func;
            arms.push((when, then));
        }
        let mut other = None;
        if self.eat_word("ELSE") {
            let value = self.expr()?;
            height = height.max(value.height);
            has_func = has_func || value.has_func;
            other = Some(Box::new(value));
        }
        self.expect_word("END")?;
        self.make(
            token.start,
            height,
            has_func,
            Node::Case { base, arms, other },
        )
    }

    fn name_or_call(&mut self, token: Token) -> Res<Expr> {
        let next = self.position() + 1;
        if self.punct_at(next, "(") && token.kind != Kind::Str {
            return self.call_tail(token);
        }
        if !self.punct_at(next, ".") {
            self.advance();
            let text = self.text(token);
            let quoted = token.kind == Kind::Quoted && text.starts_with('"');
            return self.leaf(
                token,
                Node::Name {
                    name: unquote(text),
                    quoted,
                },
            );
        }
        let mut table = self.name()?;
        self.advance();
        let mut name = self.name()?;
        let mut db = None;
        if self.eat_punct(".") {
            db = Some(table);
            table = name;
            name = self.name()?;
        }
        let node = Node::Dotted { db, table, name };
        Ok(Expr {
            at: token.start,
            height: 2,
            has_func: false,
            node,
        })
    }

    fn call(&self, name: Token, args: Vec<Expr>) -> Res<Expr> {
        let call = Call {
            name: unquote(self.text(name)),
            args,
            star: false,
            distinct: false,
            order: Vec::new(),
            filter: None,
            over: None,
        };
        self.finish_call(name, call)
    }

    fn finish_call(&self, name: Token, call: Call) -> Res<Expr> {
        if call.args.len() > MAX_ARGS {
            let message = format!("too many arguments on function {}", self.text(name));
            return prepare(message, name.start);
        }
        let height = list_height(&call.args);
        self.make(name.start, height, true, Node::Call(Box::new(call)))
    }

    fn call_tail(&mut self, token: Token) -> Res<Expr> {
        self.advance();
        self.advance();
        let mut call = Call {
            name: unquote(self.text(token)),
            args: Vec::new(),
            star: false,
            distinct: false,
            order: Vec::new(),
            filter: None,
            over: None,
        };
        if self.eat_punct("*") {
            call.star = true;
        } else {
            if self.eat_word("DISTINCT") {
                call.distinct = true;
            } else {
                self.eat_word("ALL");
            }
            if !self.is_punct(")") && !self.is_word("ORDER") {
                call.args = self.expr_list()?;
            }
            if self.eat_word("ORDER") {
                self.expect_word("BY")?;
                call.order = self.order_list()?;
            }
        }
        self.expect_punct(")")?;
        if self.is_word("FILTER") && self.punct_at(self.position() + 1, "(") {
            self.advance();
            self.advance();
            self.expect_word("WHERE")?;
            call.filter = Some(self.expr()?);
            self.expect_punct(")")?;
        }
        let next = self.position() + 1;
        if self.is_word("OVER") && (self.punct_at(next, "(") || self.is_name_at(next)) {
            self.advance();
            if self.eat_punct("(") {
                call.over = Some(self.window()?);
                self.expect_punct(")")?;
            } else {
                let base = Some(self.name()?);
                call.over = Some(Window {
                    base,
                    reference: true,
                    ..Window::default()
                });
            }
        }
        if call.args.is_empty() {
            call.order.clear();
        }
        self.finish_call(token, call)
    }

    /// Описание окна внутри скобок.
    pub fn window(&mut self) -> Res<Window> {
        let mut window = Window::default();
        let words = ["PARTITION", "ORDER", "RANGE", "ROWS", "GROUPS"];
        let keyword = words.iter().any(|w| self.is_word(w));
        if !self.is_punct(")") && !keyword {
            window.base = Some(self.name()?);
        }
        if self.eat_word("PARTITION") {
            self.expect_word("BY")?;
            window.partition = self.expr_list()?;
        }
        if self.eat_word("ORDER") {
            self.expect_word("BY")?;
            window.order = self.order_list()?;
        }
        let unit = if self.eat_word("RANGE") {
            FrameUnit::Range
        } else if self.eat_word("ROWS") {
            FrameUnit::Rows
        } else if self.eat_word("GROUPS") {
            FrameUnit::Groups
        } else {
            return Ok(window);
        };
        let between = self.eat_word("BETWEEN");
        let start = self.frame_bound(true)?;
        let mut end = Bound::CurrentRow;
        if between {
            self.expect_word("AND")?;
            end = self.frame_bound(false)?;
        }
        let exclude = self.frame_exclude()?;
        let backwards = match (&start, &end) {
            (Bound::CurrentRow, Bound::Preceding(_)) => true,
            (Bound::Following(_), Bound::Preceding(_) | Bound::CurrentRow) => true,
            _ => false,
        };
        if backwards {
            return prepare("unsupported frame specification".to_string(), NO_OFFSET);
        }
        window.frame = Some(Frame {
            unit,
            start,
            end,
            exclude,
        });
        Ok(window)
    }

    fn frame_bound(&mut self, first: bool) -> Res<Bound> {
        if self.is_word("CURRENT") && self.word_at(self.position() + 1, "ROW") {
            self.advance();
            self.advance();
            return Ok(Bound::CurrentRow);
        }
        if self.eat_word("UNBOUNDED") {
            if first {
                self.expect_word("PRECEDING")?;
                return Ok(Bound::UnboundedPreceding);
            }
            self.expect_word("FOLLOWING")?;
            return Ok(Bound::UnboundedFollowing);
        }
        let value = self.expr()?;
        if self.eat_word("PRECEDING") {
            return Ok(Bound::Preceding(Box::new(value)));
        }
        self.expect_word("FOLLOWING")?;
        Ok(Bound::Following(Box::new(value)))
    }

    fn frame_exclude(&mut self) -> Res<Exclude> {
        if !self.eat_word("EXCLUDE") {
            return Ok(Exclude::No);
        }
        if self.eat_word("NO") {
            self.expect_word("OTHERS")?;
            return Ok(Exclude::No);
        }
        if self.eat_word("CURRENT") {
            self.expect_word("ROW")?;
            return Ok(Exclude::CurrentRow);
        }
        if self.eat_word("GROUP") {
            return Ok(Exclude::Group);
        }
        self.expect_word("TIES")?;
        Ok(Exclude::Ties)
    }
}

/// `SELECT * FROM таблица` для `x IN таблица`.
fn table_select(source: Source) -> Select {
    use crate::ast::{Core, FromItem, Join, ResultColumn};
    let at = match &source {
        Source::Table { at, .. } => *at,
        _ => 0,
    };
    let item = FromItem {
        source,
        alias: None,
        join: Join::default(),
        on: None,
        using: Vec::new(),
        index: None,
    };
    let first = Core {
        columns: vec![ResultColumn::Star { at }],
        from: vec![item],
        ..Core::default()
    };
    Select {
        with: Vec::new(),
        first,
        rest: Vec::new(),
        order: Vec::new(),
        limit: None,
        offset: None,
    }
}

/// `(a, b) IN ((1, 2), (3, 4))`: список строк становится `VALUES`.
fn rows_select(list: Vec<Expr>, width: usize) -> Res<Select> {
    let mut first = crate::ast::Core::default();
    for expr in list {
        let row = match expr {
            Expr {
                node: Node::Row(row),
                ..
            } => row,
            expr => vec![expr],
        };
        let count = row.len();
        if count != width {
            let plural = if count > 1 { "s" } else { "" };
            let message = format!("IN(...) element has {count} term{plural} - expected {width}");
            return prepare(message, NO_OFFSET);
        }
        first.values.push(row);
    }
    Ok(Select {
        with: Vec::new(),
        first,
        rest: Vec::new(),
        order: Vec::new(),
        limit: None,
        offset: None,
    })
}

/// `sqlite3ExprIsConstant`: значение не зависит от строки таблицы.
pub fn is_constant(expr: &Expr) -> bool {
    match &expr.node {
        Node::Null | Node::Int(_) | Node::Real(_) | Node::Text(_) | Node::Blob(_) => true,
        Node::Param(_) | Node::Bool(_) => true,
        Node::Name { name, .. } => {
            name.eq_ignore_ascii_case("true") || name.eq_ignore_ascii_case("false")
        }
        Node::Unary(_, value) | Node::Cast(value, _) => is_constant(value),
        Node::Binary(_, left, right) => is_constant(left) && is_constant(right),
        Node::Is { left, right, .. } => is_constant(left) && is_constant(right),
        Node::IsNull { value, .. } => is_constant(value),
        Node::Between { value, low, high } => {
            is_constant(value) && is_constant(low) && is_constant(high)
        }
        _ => false,
    }
}
