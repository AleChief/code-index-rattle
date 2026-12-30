//! Разбор запроса: соединения, части SELECT, WITH. Выражения — в `parse_expr`.
//! Грамматика `parse.y` SQLite 3.54, ошибка указывает на ту же лексему.

use crate::ast::{
    Compound, Core, Cte, Expr, FromItem, Join, Order, ResultColumn, Select, Source, Window,
};
use crate::error::{NO_OFFSET, Res, SqlError, prepare, unsupported};
use crate::lexer::{Kind, Token, is_join_word, is_reserved, tokenize, unquote};
use crate::parse_expr::list_height;
use std::collections::{HashMap, HashSet};

/// Глубже вложенные скобки, подзапросы и вызовы не разбираются.
pub const MAX_NESTING: usize = 1000;
/// `SQLITE_MAX_EXPR_DEPTH`.
pub const MAX_HEIGHT: usize = 1000;
const MAX_COMPOUND: usize = 500;
/// Элементов в скобках `IN (…)`.
const MAX_LIST: usize = 1_000_000;

pub struct Parser<'s> {
    pub sql: &'s str,
    tokens: Vec<Token>,
    pos: usize,
    /// Имена параметров; номер параметра — место в списке плюс один.
    pub params: Vec<Option<String>>,
    /// Номер параметра по имени.
    pub named: HashMap<String, usize>,
    depth: usize,
}

/// Разобранный запрос и число его параметров.
pub struct Parsed {
    pub select: Select,
    pub params: usize,
}

pub fn parse(sql: &str) -> Res<Parsed> {
    let mut p = Parser {
        sql,
        tokens: tokenize(sql),
        pos: 0,
        params: Vec::new(),
        named: HashMap::new(),
        depth: 0,
    };
    let with = if p.is_word("WITH") {
        p.with_clause()?
    } else {
        Vec::new()
    };
    if !with.is_empty() {
        for word in ["INSERT", "REPLACE", "UPDATE", "DELETE"] {
            if p.is_word(word) {
                return Err(SqlError::Write);
            }
        }
    }
    let select = p.select_body(with)?;
    if p.is_punct(";") {
        while p.is_punct(";") {
            p.pos += 1;
        }
        if p.peek().kind != Kind::End {
            // rusqlite отказывается готовить два запроса сразу.
            return prepare("Multiple statements provided".to_string(), NO_OFFSET);
        }
    }
    if p.peek().kind != Kind::End {
        return p.syntax_error();
    }
    Ok(Parsed {
        select,
        params: p.params.len(),
    })
}

impl<'s> Parser<'s> {
    pub fn peek(&self) -> Token {
        self.token(self.pos)
    }

    pub fn token(&self, at: usize) -> Token {
        let end = self.sql.len();
        match self.tokens.get(at) {
            Some(token) => *token,
            None => Token {
                kind: Kind::End,
                start: end,
                end,
            },
        }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn advance(&mut self) -> Token {
        let token = self.peek();
        self.pos += 1;
        token
    }

    pub fn text(&self, token: Token) -> &'s str {
        self.sql.get(token.start..token.end).unwrap_or("")
    }

    pub fn is_word(&self, word: &str) -> bool {
        self.word_at(self.pos, word)
    }

    pub fn word_at(&self, at: usize, word: &str) -> bool {
        let token = self.token(at);
        token.kind == Kind::Word && self.text(token).eq_ignore_ascii_case(word)
    }

    pub fn is_punct(&self, mark: &str) -> bool {
        self.punct_at(self.pos, mark)
    }

    pub fn punct_at(&self, at: usize, mark: &str) -> bool {
        let token = self.token(at);
        token.kind == Kind::Punct && self.text(token) == mark
    }

    pub fn eat_word(&mut self, word: &str) -> bool {
        let found = self.is_word(word);
        if found {
            self.pos += 1;
        }
        found
    }

    pub fn eat_punct(&mut self, mark: &str) -> bool {
        let found = self.is_punct(mark);
        if found {
            self.pos += 1;
        }
        found
    }

    pub fn expect_word(&mut self, word: &str) -> Res<()> {
        if self.eat_word(word) {
            Ok(())
        } else {
            self.syntax_error()
        }
    }

    pub fn expect_punct(&mut self, mark: &str) -> Res<()> {
        if self.eat_punct(mark) {
            Ok(())
        } else {
            self.syntax_error()
        }
    }

    /// Ошибка на текущей лексеме.
    pub fn syntax_error<T>(&self) -> Res<T> {
        let token = self.peek();
        let text = self.text(token);
        match token.kind {
            Kind::End => prepare("incomplete input".to_string(), NO_OFFSET),
            Kind::Illegal => prepare(format!("unrecognized token: \"{text}\""), token.start),
            _ => prepare(format!("near \"{text}\": syntax error"), token.start),
        }
    }

    pub fn enter(&mut self) -> Res<()> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            return unsupported("вложенность больше 1000", self.peek().start);
        }
        Ok(())
    }

    pub fn leave(&mut self) {
        self.depth -= 1;
    }

    /// Имя: слово, имя в кавычках или строка (`nm` в грамматике).
    pub fn is_name_at(&self, at: usize) -> bool {
        let token = self.token(at);
        match token.kind {
            Kind::Quoted | Kind::Str => true,
            Kind::Word => !is_reserved(self.text(token)),
            _ => false,
        }
    }

    pub fn name(&mut self) -> Res<String> {
        if !self.is_name_at(self.pos) {
            return self.syntax_error();
        }
        let token = self.advance();
        Ok(unquote(self.text(token)))
    }

    /// Имя, которым слова соединений и `INDEXED` быть не могут (`ids` в грамматике).
    pub fn is_plain_name(&self) -> bool {
        let word = self.text(self.peek());
        self.is_name_at(self.pos) && !is_join_word(word) && !word.eq_ignore_ascii_case("INDEXED")
    }

    /// Псевдоним без `AS`.
    fn is_bare_alias(&self) -> bool {
        self.is_plain_name() && !self.starts_window_clause()
    }

    /// `WINDOW имя AS` — ключевое слово, иначе обычное имя.
    fn starts_window_clause(&self) -> bool {
        self.is_word("WINDOW") && self.is_name_at(self.pos + 1) && self.word_at(self.pos + 2, "AS")
    }

    fn alias(&mut self) -> Res<Option<String>> {
        if self.eat_word("AS") || self.is_bare_alias() {
            return Ok(Some(self.name()?));
        }
        Ok(None)
    }

    fn with_clause(&mut self) -> Res<Vec<Cte>> {
        self.expect_word("WITH")?;
        if self.is_word("RECURSIVE") {
            self.pos += 1;
        }
        let mut out: Vec<Cte> = Vec::new();
        let mut names = HashSet::new();
        loop {
            let cte = self.cte()?;
            if !names.insert(cte.name.to_ascii_lowercase()) {
                return prepare(
                    format!("duplicate WITH table name: {}", cte.name),
                    NO_OFFSET,
                );
            }
            out.push(cte);
            if !self.eat_punct(",") {
                return Ok(out);
            }
        }
    }

    fn cte(&mut self) -> Res<Cte> {
        let name = self.name()?;
        let mut columns = Vec::new();
        if self.eat_punct("(") {
            loop {
                columns.push(self.name()?);
                if !self.eat_punct(",") {
                    break;
                }
            }
            self.expect_punct(")")?;
        }
        self.expect_word("AS")?;
        let mut materialized = false;
        if self.is_word("NOT") {
            self.pos += 1;
            self.expect_word("MATERIALIZED")?;
        } else if self.eat_word("MATERIALIZED") {
            materialized = true;
        }
        self.expect_punct("(")?;
        let select = self.select()?;
        self.expect_punct(")")?;
        Ok(Cte {
            name,
            columns,
            materialized,
            select,
        })
    }

    /// С этой лексемы может начинаться SELECT.
    pub fn starts_select(&self) -> bool {
        self.is_word("SELECT") || self.is_word("VALUES") || self.is_word("WITH")
    }

    pub fn select(&mut self) -> Res<Select> {
        self.enter()?;
        let with = if self.is_word("WITH") {
            self.with_clause()?
        } else {
            Vec::new()
        };
        let select = self.select_body(with);
        self.leave();
        select
    }

    fn compound_op(&mut self) -> Option<(Compound, &'static str)> {
        if self.eat_word("UNION") {
            if self.eat_word("ALL") {
                return Some((Compound::UnionAll, "UNION ALL"));
            }
            return Some((Compound::Union, "UNION"));
        }
        if self.eat_word("EXCEPT") {
            return Some((Compound::Except, "EXCEPT"));
        }
        if self.eat_word("INTERSECT") {
            return Some((Compound::Intersect, "INTERSECT"));
        }
        None
    }

    fn select_body(&mut self, with: Vec<Cte>) -> Res<Select> {
        let mut cores = vec![self.core()?];
        let mut ops: Vec<Compound> = Vec::new();
        let mut misplaced: Option<String> = None;
        while let Some((op, name)) = self.compound_op() {
            let last = &cores[cores.len() - 1];
            if !last.order.is_empty() || last.limit.is_some() {
                let what = if last.order.is_empty() {
                    "LIMIT"
                } else {
                    "ORDER BY"
                };
                misplaced = Some(format!("{what} clause should come after {name} not before"));
            }
            cores.push(as_operand(self.core()?));
            ops.push(op);
        }
        if let Some(message) = misplaced {
            return prepare(message, NO_OFFSET);
        }
        if cores.len() > MAX_COMPOUND {
            return prepare("too many terms in compound SELECT".to_string(), NO_OFFSET);
        }
        let mut first = Core::default();
        let mut rest = Vec::new();
        let mut order = Vec::new();
        let mut limit = None;
        let mut offset = None;
        let count = cores.len();
        let mut number = 0;
        for mut core in cores {
            if number + 1 == count {
                order = std::mem::take(&mut core.order);
                limit = core.limit.take();
                offset = core.offset.take();
            }
            if number == 0 {
                first = core;
            } else {
                rest.push((ops[number - 1], core));
            }
            number += 1;
        }
        Ok(Select {
            with,
            first,
            rest,
            order,
            limit,
            offset,
        })
    }

    fn values(&mut self) -> Res<Core> {
        let mut core = Core::default();
        loop {
            self.expect_punct("(")?;
            let row = self.expr_list()?;
            self.expect_punct(")")?;
            if core
                .values
                .first()
                .is_some_and(|first| first.len() != row.len())
            {
                let message = "all VALUES must have the same number of terms".to_string();
                return prepare(message, NO_OFFSET);
            }
            core.values.push(row);
            if !self.eat_punct(",") {
                return Ok(core);
            }
        }
    }

    fn core(&mut self) -> Res<Core> {
        if self.eat_word("VALUES") {
            return self.values();
        }
        self.expect_word("SELECT")?;
        let mut core = Core::default();
        if self.eat_word("DISTINCT") {
            core.distinct = true;
        } else {
            self.eat_word("ALL");
        }
        loop {
            let column = self.result_column()?;
            core.columns.push(column);
            if !self.eat_punct(",") {
                break;
            }
        }
        if self.eat_word("FROM") {
            core.from = self.from_list()?;
        }
        if self.eat_word("WHERE") {
            core.filter = Some(self.expr()?);
        }
        if self.eat_word("GROUP") {
            self.expect_word("BY")?;
            core.group = self.expr_list()?;
        }
        if self.eat_word("HAVING") {
            core.having = Some(self.expr()?);
        }
        if self.starts_window_clause() {
            self.pos += 1;
            loop {
                let name = self.name()?;
                self.expect_word("AS")?;
                self.expect_punct("(")?;
                let window: Window = self.window()?;
                self.expect_punct(")")?;
                core.windows.push((name, window));
                if !self.eat_punct(",") {
                    break;
                }
            }
        }
        if self.eat_word("ORDER") {
            self.expect_word("BY")?;
            core.order = self.order_list()?;
        }
        if self.eat_word("LIMIT") {
            let first = self.expr()?;
            if self.eat_word("OFFSET") {
                core.offset = Some(self.expr()?);
            } else if self.eat_punct(",") {
                core.limit = Some(self.expr()?);
                core.offset = Some(first);
                return Ok(core);
            }
            core.limit = Some(first);
        }
        Ok(core)
    }

    fn result_column(&mut self) -> Res<ResultColumn> {
        let token = self.peek();
        if self.eat_punct("*") {
            return Ok(ResultColumn::Star { at: token.start });
        }
        if self.is_name_at(self.pos)
            && self.punct_at(self.pos + 1, ".")
            && self.punct_at(self.pos + 2, "*")
        {
            let table = self.name()?;
            self.pos += 1;
            let at = self.advance().start;
            return Ok(ResultColumn::TableStar { table, at });
        }
        let expr = self.expr()?;
        let end = self.peek().start;
        let span = self
            .sql
            .get(token.start..end)
            .unwrap_or("")
            .trim_end()
            .to_string();
        let alias = self.alias()?;
        Ok(ResultColumn::Expr { expr, alias, span })
    }

    pub fn expr_list(&mut self) -> Res<Vec<Expr>> {
        let mut out = Vec::new();
        loop {
            let expr = self.expr()?;
            out.push(expr);
            if !self.eat_punct(",") {
                return Ok(out);
            }
            if out.len() >= MAX_LIST {
                return unsupported("слишком длинный список", self.peek().start);
            }
        }
    }

    pub fn order_list(&mut self) -> Res<Vec<Order>> {
        let mut out = Vec::new();
        loop {
            let expr = self.expr()?;
            let desc = self.eat_word("DESC");
            if !desc {
                self.eat_word("ASC");
            }
            let mut nulls_first = None;
            if self.eat_word("NULLS") {
                nulls_first = Some(self.is_word("FIRST"));
                if !self.eat_word("FIRST") {
                    self.expect_word("LAST")?;
                }
            }
            out.push(Order {
                expr,
                desc,
                nulls_first,
            });
            if !self.eat_punct(",") {
                return Ok(out);
            }
        }
    }

    /// Чем присоединён следующий элемент FROM; `None` — список кончился.
    fn join_op(&mut self) -> Res<Option<Join>> {
        if self.eat_punct(",") || self.eat_word("JOIN") {
            return Ok(Some(Join::default()));
        }
        let first = self.peek();
        if first.kind != Kind::Word || !is_join_word(self.text(first)) {
            return Ok(None);
        }
        self.pos += 1;
        let mut words = vec![self.text(first)];
        while !self.is_word("JOIN") {
            if words.len() == 3 || !self.is_name_at(self.pos) {
                return self.syntax_error();
            }
            let token = self.advance();
            words.push(self.text(token));
        }
        self.pos += 1;
        let mut join = Join::default();
        let mut inner = false;
        let mut outer = false;
        let mut known = true;
        for word in &words {
            match word.to_ascii_uppercase().as_str() {
                "NATURAL" => join.natural = true,
                "LEFT" => join.left = true,
                "RIGHT" => join.right = true,
                "FULL" => {
                    join.left = true;
                    join.right = true;
                }
                "INNER" => inner = true,
                "CROSS" => {
                    inner = true;
                    join.cross = true;
                }
                "OUTER" => outer = true,
                _ => known = false,
            }
        }
        let sided = join.left || join.right;
        if !known || (inner && (outer || sided)) || (outer && !sided) {
            return prepare(
                format!("unknown join type: {}", words.join(" ")),
                first.start,
            );
        }
        Ok(Some(join))
    }

    fn from_list(&mut self) -> Res<Vec<FromItem>> {
        let mut out: Vec<FromItem> = Vec::new();
        let mut join = Join::default();
        loop {
            let first = out.is_empty();
            self.from_item(&mut out, join, first)?;
            match self.join_op()? {
                Some(next) => join = next,
                None => return Ok(out),
            }
        }
    }

    fn from_item(&mut self, out: &mut Vec<FromItem>, join: Join, first: bool) -> Res<()> {
        let at = self.peek().start;
        let mut source;
        if self.eat_punct("(") {
            if self.starts_select() && !self.punct_at(self.pos + 1, ".") {
                source = Source::Query(Box::new(self.select()?));
            } else {
                self.enter()?;
                source = Source::Group(self.from_list()?);
                self.leave();
            }
            self.expect_punct(")")?;
        } else {
            source = self.table_source(at)?;
        }
        let alias = self.alias()?;
        let mut index = None;
        if self.is_word("INDEXED") {
            self.pos += 1;
            self.expect_word("BY")?;
            index = Some(self.name()?);
        } else if self.is_word("NOT") && self.word_at(self.pos + 1, "INDEXED") {
            self.pos += 2;
        }
        let mut on = None;
        let mut using = Vec::new();
        if self.eat_word("ON") {
            on = Some(self.expr()?);
        } else if self.eat_word("USING") {
            self.expect_punct("(")?;
            loop {
                using.push(self.name()?);
                if !self.eat_punct(",") {
                    break;
                }
            }
            self.expect_punct(")")?;
        }
        if first && (on.is_some() || !using.is_empty()) {
            let word = if on.is_some() { "ON" } else { "USING" };
            let message = format!("a JOIN clause is required before {word}");
            return prepare(message, NO_OFFSET);
        }
        if let Source::Group(items) = &mut source {
            // Скобки без псевдонима в начале FROM ничего не значат.
            if first && alias.is_none() {
                out.append(items);
                return Ok(());
            }
            if items.len() == 1 {
                if let Some(mut item) = items.pop() {
                    item.alias = alias;
                    item.join = join;
                    item.on = on;
                    item.using = using;
                    out.push(item);
                }
                return Ok(());
            }
        }
        out.push(FromItem {
            source,
            alias,
            join,
            on,
            using,
            index,
        });
        Ok(())
    }

    fn table_source(&mut self, at: usize) -> Res<Source> {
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
        Ok(Source::Table { db, name, args, at })
    }

    /// Высота SELECT внутри выражения (`heightOfSelect`).
    pub fn select_height(select: &Select) -> usize {
        let mut height = core_height(&select.first);
        for (_, core) in &select.rest {
            height = height.max(core_height(core));
        }
        for term in &select.order {
            height = height.max(term.expr.height);
        }
        for limit in [&select.limit, &select.offset].into_iter().flatten() {
            height = height.max(limit.height + 1);
        }
        height
    }
}

/// Несколько строк `VALUES` справа от операции — один операнд: SQLite читает их как
/// `SELECT * FROM (VALUES …)`. Иначе `EXCEPT` и `INTERSECT` взяли бы только первую строку.
fn as_operand(core: Core) -> Core {
    if core.values.len() < 2 {
        return core;
    }
    let values = Select {
        with: Vec::new(),
        first: core,
        rest: Vec::new(),
        order: Vec::new(),
        limit: None,
        offset: None,
    };
    Core {
        columns: vec![ResultColumn::Star { at: NO_OFFSET }],
        from: vec![FromItem {
            source: Source::Query(Box::new(values)),
            alias: None,
            join: Join::default(),
            on: None,
            using: Vec::new(),
            index: None,
        }],
        ..Core::default()
    }
}

fn core_height(core: &Core) -> usize {
    let mut height = list_height(&core.group);
    for part in [&core.filter, &core.having].into_iter().flatten() {
        height = height.max(part.height);
    }
    for column in &core.columns {
        if let ResultColumn::Expr { expr, .. } = column {
            height = height.max(expr.height);
        }
    }
    for row in &core.values {
        height = height.max(list_height(row));
    }
    height
}
