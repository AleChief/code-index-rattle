//! Разбор Rust: общее состояние и типы.

use crate::rust_lexer::{Comment, Lexed, T, Token, is_name};
use crate::tree::{Kind, NONE, Role, Tree};

/// Предел вложенности разбора. Глубже скобки пропускаются целиком: рекурсия
/// без предела на чужом вводе переполнила бы стек.
const MAX_NESTING: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct Parser {
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub pos: usize,
    pub depth: usize,
    /// Часть файла пропущена, потому что вложена слишком глубоко.
    pub too_deep: bool,
    /// Путь, который уже просмотрен и макросом не оказался.
    pub plain_path: (usize, usize),
    pub tree: Tree,
}

impl Parser {
    pub fn new(lexed: Lexed) -> Parser {
        Parser {
            tokens: lexed.tokens,
            comments: lexed.comments,
            pos: 0,
            depth: 0,
            too_deep: false,
            plain_path: (0, 0),
            tree: Tree::default(),
        }
    }

    /// Предел вложенности. Остановка запоминается: файл будет отмечен
    /// разобранным не полностью.
    pub fn nested_too_deep(&mut self) -> bool {
        if self.depth >= MAX_NESTING {
            self.too_deep = true;
        }
        self.depth >= MAX_NESTING
    }

    pub fn kind_at(&self, at: usize) -> T {
        match self.tokens.get(at) {
            Some(token) => token.kind,
            None => T::Eof,
        }
    }

    pub fn kind(&self) -> T {
        self.kind_at(self.pos)
    }

    pub fn is(&self, kind: T) -> bool {
        self.kind_at(self.pos) == kind
    }

    pub fn next(&self) -> T {
        self.kind_at(self.pos + 1)
    }

    pub fn advance(&mut self) {
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
    }

    pub fn eat(&mut self, kind: T) -> bool {
        if self.is(kind) {
            self.advance();
            return true;
        }
        false
    }

    pub fn start_offset(&self) -> usize {
        match self.tokens.get(self.pos) {
            Some(token) => token.start,
            None => self.last_offset(),
        }
    }

    /// Конец последнего прочитанного токена.
    pub fn last_offset(&self) -> usize {
        if self.pos == 0 {
            return 0;
        }
        match self.tokens.get(self.pos - 1) {
            Some(token) => token.end,
            None => 0,
        }
    }

    /// Узел от текущего токена; конец ставит `close`.
    pub fn open(&mut self, kind: Kind) -> usize {
        let start = self.start_offset();
        self.tree.add(kind, start, start, self.pos)
    }

    pub fn close(&mut self, node: usize) {
        let end = self.last_offset();
        self.tree.set_end(node, end);
    }

    /// Новый узел вокруг готового: начинается там же, где `inner`.
    pub fn wrap(&mut self, kind: Kind, inner: usize, role: Role) -> usize {
        let (start, token) = match self.tree.nodes.get(inner) {
            Some(node) => (node.start, node.token),
            None => (self.start_offset(), self.pos),
        };
        let end = self.last_offset();
        let node = self.tree.add(kind, start, start, token);
        self.tree.set_end(node, end);
        self.tree.attach(node, inner, role);
        node
    }

    /// Узел из одного токена.
    pub fn leaf(&mut self, kind: Kind) -> usize {
        let node = self.open(kind);
        self.advance();
        self.close(node);
        node
    }

    /// Парная скобка текущей открывающей; без пары — `NONE`.
    pub fn pair(&self) -> usize {
        match self.tokens.get(self.pos) {
            Some(token) => token.pair,
            None => NONE,
        }
    }

    /// Кончилась ли группа, закрытая токеном `close`. У незакрытой группы конец —
    /// скобка объемлющей группы или конец файла; непарные закрывающие не в счёт.
    pub fn at_close(&mut self, close: usize) -> bool {
        if close != NONE {
            return self.pos >= close;
        }
        loop {
            match self.tokens.get(self.pos) {
                Some(token) => match token.kind {
                    T::RParen | T::RBracket | T::RBrace => {
                        if token.pair != NONE {
                            return true;
                        }
                        self.pos += 1;
                    }
                    _ => return false,
                },
                None => return true,
            }
        }
    }

    /// Встаёт за закрывающую скобку группы.
    pub fn leave(&mut self, close: usize) {
        if close != NONE && self.pos <= close {
            self.pos = close + 1;
        }
    }

    /// Пропускает один токен, а открывающую скобку — вместе с содержимым.
    pub fn skip_tree(&mut self) {
        let pair = match self.tokens.get(self.pos) {
            Some(token) => match token.kind {
                T::LParen | T::LBracket | T::LBrace => token.pair,
                _ => NONE,
            },
            None => return,
        };
        self.pos = if pair != NONE && pair > self.pos {
            pair + 1
        } else {
            self.pos + 1
        };
    }

    /// Скобки макроса с содержимым — узлом `kind` в `parent`: вызовы в них соберёт обход.
    pub fn macro_tokens(&mut self, parent: usize, kind: Kind) {
        let node = self.open(kind);
        self.skip_tree();
        self.close(node);
        self.tree.attach(parent, node, Role::Child);
    }

    /// `<...>` целиком. Останавливается у знаков, которых в параметрах типа нет.
    pub fn skip_angles(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.kind() {
                T::Lt => {
                    depth += 1;
                    self.advance();
                }
                T::Gt | T::GtEq => {
                    depth = depth.saturating_sub(1);
                    self.advance();
                }
                T::Eof | T::Semi | T::RParen | T::RBracket | T::RBrace => return,
                _ => self.skip_tree(),
            }
            if depth == 0 {
                return;
            }
        }
    }

    /// Остаток заголовка (параметры типа, границы, `where`) до `{`, `;` или `=`.
    pub fn skip_header(&mut self) {
        loop {
            match self.kind() {
                T::Lt => self.skip_angles(),
                T::LBrace | T::Semi | T::Eof | T::RBrace | T::RParen | T::RBracket => return,
                _ => self.skip_tree(),
            }
        }
    }

    /// Тип. `plus` — можно ли читать `+ Граница` (в `x as T + 1` нельзя).
    pub fn parse_type(&mut self, plus: bool) -> usize {
        let node = self.open(Kind::Other);
        if self.nested_too_deep() {
            self.skip_tree();
            self.close(node);
            return node;
        }
        self.depth += 1;
        loop {
            self.type_term(node);
            if plus && self.is(T::Plus) {
                self.advance();
                continue;
            }
            break;
        }
        self.depth -= 1;
        self.close(node);
        node
    }

    fn type_term(&mut self, node: usize) {
        // Приставки, после которых идёт ещё один тип.
        loop {
            match self.kind() {
                T::And
                | T::AndAnd
                | T::Mut
                | T::Dyn
                | T::Impl
                | T::Question
                | T::Tilde
                | T::Unsafe
                | T::Async => {
                    let before = self.kind();
                    self.advance();
                    if (before == T::And || before == T::AndAnd) && self.is(T::Lifetime) {
                        self.advance();
                    }
                }
                T::Star if self.next() == T::Const || self.next() == T::Mut => {
                    self.advance();
                    self.advance();
                }
                T::Extern => {
                    self.advance();
                    self.eat(T::Literal);
                }
                T::For => {
                    self.advance();
                    self.skip_angles();
                }
                T::Const => self.advance(),
                _ => break,
            }
        }
        match self.kind() {
            T::LParen => self.type_list(node),
            T::LBracket => self.array_type(node),
            T::Fn => {
                self.advance();
                self.function_type_tail(node);
            }
            T::Bang | T::Lifetime | T::Literal | T::Integer | T::True | T::False | T::Dollar => {
                let dollar = self.is(T::Dollar);
                self.advance();
                if dollar {
                    self.advance();
                }
            }
            T::Minus => {
                self.advance();
                self.advance();
            }
            T::LBrace => self.skip_tree(),
            T::Use => {
                self.advance();
                self.skip_angles();
            }
            T::Lt | T::PathSep | T::Crate | T::Super | T::SelfValue => self.type_path(node),
            other if is_name(other) => self.type_path(node),
            _ => {}
        }
    }

    /// `(A, B)` или параметры типа-функции.
    fn type_list(&mut self, node: usize) {
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            // Имя параметра: `fn(name: u32)`.
            if self.next() == T::Colon {
                self.advance();
                self.advance();
            }
            let item = self.parse_type(true);
            self.tree.attach(node, item, Role::Child);
            if self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
    }

    fn array_type(&mut self, node: usize) {
        let close = self.pair();
        self.advance();
        let item = self.parse_type(true);
        self.tree.attach(node, item, Role::Child);
        if self.eat(T::Semi) {
            let length = self.parse_expr(false);
            self.tree.attach(node, length, Role::Child);
        }
        self.leave(close);
    }

    fn function_type_tail(&mut self, node: usize) {
        if self.is(T::LParen) {
            self.type_list(node);
        }
        if self.eat(T::Arrow) {
            let result = self.parse_type(false);
            self.tree.attach(node, result, Role::Child);
        }
    }

    fn type_path(&mut self, node: usize) {
        if self.is(T::Lt) {
            self.type_arguments(node);
        }
        loop {
            match self.kind() {
                T::PathSep => {
                    self.advance();
                    if self.is(T::Lt) {
                        self.type_arguments(node);
                    }
                }
                T::Lt => self.type_arguments(node),
                T::LParen => {
                    self.function_type_tail(node);
                    return;
                }
                T::Bang if matches!(self.next(), T::LParen | T::LBracket | T::LBrace) => {
                    self.advance();
                    self.macro_tokens(node, Kind::Macro);
                    return;
                }
                T::Crate | T::Super | T::SelfValue => self.name_step(),
                other if is_name(other) => self.name_step(),
                _ => return,
            }
            // Следующая часть пути обязана начинаться с `::`, `<` или `(`.
            match self.kind() {
                T::PathSep | T::Lt | T::LParen | T::Bang => {}
                _ => {
                    if self.pos == 0 || self.kind_at(self.pos - 1) != T::PathSep {
                        return;
                    }
                }
            }
        }
    }

    fn name_step(&mut self) {
        self.advance();
    }

    /// `<A, B = C, 'a, {N}, -1>`; встаёт за закрывающую `>`.
    pub fn type_arguments(&mut self, node: usize) {
        if !self.eat(T::Lt) {
            return;
        }
        loop {
            match self.kind() {
                T::Gt | T::GtEq => {
                    self.advance();
                    return;
                }
                T::Eof | T::Semi | T::RParen | T::RBracket | T::RBrace => return,
                T::Comma | T::Eq | T::Colon | T::As => self.advance(),
                T::LBrace => {
                    let block = self.parse_block();
                    self.tree.attach(node, block, Role::Child);
                }
                _ => {
                    let before = self.pos;
                    let item = self.parse_type(true);
                    self.tree.attach(node, item, Role::Child);
                    if self.pos == before {
                        self.skip_tree();
                    }
                }
            }
        }
    }
}
