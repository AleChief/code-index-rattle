//! Разбор Rust: выражения.

use crate::rust_lexer::{T, is_name};
use crate::rust_types::Parser;
use crate::tree::{Kind, NONE, Role};

/// Приоритет двоичной операции; чем больше, тем крепче связывает.
fn precedence(kind: T) -> usize {
    match kind {
        T::Eq | T::AssignOp => 1,
        T::Range => 2,
        T::OrOr => 3,
        T::AndAnd => 4,
        T::EqEq | T::Lt | T::Gt | T::LtEq | T::GtEq => 5,
        T::Or => 6,
        T::Caret => 7,
        T::And => 8,
        T::Plus | T::Minus => 10,
        T::Star | T::Slash => 11,
        _ => 0,
    }
}

impl Parser {
    /// Может ли с текущего токена начаться выражение. `no_struct` — мы в условии
    /// (`if`, `while`, `match`, `for`), где `{` открывает тело, а не выражение.
    pub fn starts_expr(&self, no_struct: bool) -> bool {
        match self.kind() {
            T::LBrace => !no_struct,
            T::Eof
            | T::Unknown
            | T::RParen
            | T::RBracket
            | T::RBrace
            | T::Comma
            | T::Semi
            | T::Colon
            | T::Dot
            | T::Arrow
            | T::FatArrow
            | T::Eq
            | T::AssignOp
            | T::EqEq
            | T::Gt
            | T::LtEq
            | T::GtEq
            | T::Caret
            | T::Plus
            | T::Slash
            | T::Question
            | T::At
            | T::Tilde
            | T::Else
            | T::In
            | T::As
            | T::Where => false,
            _ => true,
        }
    }

    /// Выражение целиком. Операции складываются в стеке, без рекурсии по приоритетам.
    pub fn parse_expr(&mut self, no_struct: bool) -> usize {
        let first = self.parse_operand(no_struct);
        self.continue_binary(first, no_struct)
    }

    /// Продолжает двоичное выражение, левый операнд которого уже прочитан.
    pub fn continue_binary(&mut self, first: usize, no_struct: bool) -> usize {
        let mut operands: Vec<usize> = vec![first];
        let mut levels: Vec<usize> = Vec::new();
        loop {
            while self.is(T::As) {
                self.advance();
                let target = self.parse_type(false);
                if let Some(value) = operands.pop() {
                    let cast = self.wrap(Kind::Other, value, Role::Child);
                    self.tree.attach(cast, target, Role::Child);
                    operands.push(cast);
                }
            }
            let (level, length) = self.operator();
            if level == 0 {
                break;
            }
            while let Some(&top) = levels.last() {
                if top < level || (top == level && level == 1) {
                    break;
                }
                levels.pop();
                self.reduce(&mut operands);
            }
            let open_range = level == 2;
            let mut step = 0;
            while step < length {
                self.advance();
                step += 1;
            }
            if open_range && !self.starts_expr(no_struct) {
                // `a..` без правой части.
                if let Some(value) = operands.pop() {
                    let range = self.wrap(Kind::Other, value, Role::Child);
                    operands.push(range);
                }
                continue;
            }
            levels.push(level);
            let operand = self.parse_operand(no_struct);
            operands.push(operand);
        }
        while levels.pop().is_some() {
            self.reduce(&mut operands);
        }
        match operands.pop() {
            Some(result) => result,
            None => first,
        }
    }

    /// Операция в текущей позиции: приоритет и число токенов. `>>`, `<<` и `>>=`
    /// лексер отдаёт по одному знаку.
    fn operator(&self) -> (usize, usize) {
        let kind = self.kind();
        if kind == T::Lt || kind == T::Gt {
            let equal = if kind == T::Lt { T::LtEq } else { T::GtEq };
            if self.touches_next() {
                if self.next() == kind {
                    return (9, 2);
                }
                if self.next() == equal {
                    return (1, 2);
                }
            }
        }
        (precedence(kind), 1)
    }

    fn touches_next(&self) -> bool {
        match (self.tokens.get(self.pos), self.tokens.get(self.pos + 1)) {
            (Some(this), Some(next)) => this.end == next.start,
            _ => false,
        }
    }

    fn reduce(&mut self, operands: &mut Vec<usize>) {
        if let Some(right) = operands.pop() {
            if let Some(left) = operands.pop() {
                let node = self.wrap(Kind::Other, left, Role::Child);
                self.tree.attach(node, right, Role::Child);
                operands.push(node);
            } else {
                operands.push(right);
            }
        }
    }

    /// Операнд: приставки, основа и всё, что к ней приписано справа.
    pub fn parse_operand(&mut self, no_struct: bool) -> usize {
        if self.nested_too_deep() {
            let node = self.open(Kind::Other);
            if !self.is_closer() {
                self.skip_tree();
            }
            self.close(node);
            return node;
        }
        self.depth += 1;
        let node = self.operand_inner(no_struct);
        self.depth -= 1;
        node
    }

    fn is_closer(&self) -> bool {
        matches!(
            self.kind(),
            T::Eof | T::RParen | T::RBracket | T::RBrace | T::Comma | T::Semi
        )
    }

    fn operand_inner(&mut self, no_struct: bool) -> usize {
        let mut prefixes: Vec<usize> = Vec::new();
        loop {
            match self.kind() {
                T::Minus | T::Star | T::Bang => {
                    prefixes.push(self.open(Kind::Other));
                    self.advance();
                }
                T::And | T::AndAnd => {
                    prefixes.push(self.open(Kind::Other));
                    self.advance();
                    if self.is(T::Raw) && (self.next() == T::Const || self.next() == T::Mut) {
                        self.advance();
                    }
                    if self.is(T::Mut) || self.is(T::Const) && self.next() != T::LBrace {
                        self.advance();
                    }
                }
                T::Range => {
                    let node = self.open(Kind::Other);
                    self.advance();
                    if !self.starts_expr(no_struct) {
                        self.close(node);
                        return self.close_prefixes(prefixes, node);
                    }
                    // `..a + b`: правая часть — выражение приоритетом выше `..`.
                    let inner = self.parse_expr(no_struct);
                    self.tree.attach(node, inner, Role::Child);
                    self.close(node);
                    return self.close_prefixes(prefixes, node);
                }
                T::Let => {
                    // Условие `let ШАБЛОН = значение`.
                    prefixes.push(self.open(Kind::Other));
                    self.advance();
                    self.skip_pattern();
                    self.eat(T::Eq);
                }
                T::Hash => {
                    // Атрибут перед выражением.
                    self.advance();
                    self.eat(T::Bang);
                    self.skip_tree();
                }
                _ => break,
            }
        }
        let primary = self.parse_primary(no_struct);
        let whole = self.parse_postfix(primary, true);
        self.close_prefixes(prefixes, whole)
    }

    fn close_prefixes(&mut self, mut prefixes: Vec<usize>, inner: usize) -> usize {
        let mut node = inner;
        while let Some(prefix) = prefixes.pop() {
            self.tree.attach(prefix, node, Role::Child);
            self.close(prefix);
            node = prefix;
        }
        node
    }

    /// Шаблон до `=`, `=>`, `in`, `if`, `:` или `;` на этом уровне скобок.
    /// Вызовов в шаблонах не бывает: `Some(x)` там — разбор, а не вызов.
    pub fn skip_pattern(&mut self) {
        loop {
            match self.kind() {
                T::Eq
                | T::FatArrow
                | T::In
                | T::If
                | T::Colon
                | T::Semi
                | T::Comma
                | T::Eof
                | T::RParen
                | T::RBracket
                | T::RBrace => return,
                T::Lt => self.skip_angles(),
                _ => self.skip_tree(),
            }
        }
    }

    /// `.поле`, `.метод::<T>()`, `(…)`, `[…]`, `?`. Если `calls` ложно, скобки
    /// после выражения-блока начинают новый оператор и сюда не относятся.
    pub fn parse_postfix(&mut self, base: usize, calls: bool) -> usize {
        let mut node = base;
        let mut open = calls;
        loop {
            match self.kind() {
                T::Dot => {
                    self.advance();
                    if self.is(T::Await) {
                        self.advance();
                        node = self.wrap(Kind::Other, node, Role::Child);
                    } else if self.is(T::Integer) || self.is(T::Literal) || self.is_word() {
                        let field = self.leaf(Kind::Name);
                        node = self.wrap(Kind::Member, node, Role::Child);
                        self.tree.attach(node, field, Role::Name);
                        if self.is(T::PathSep) && self.next() == T::Lt {
                            self.advance();
                            node = self.wrap(Kind::Path, node, Role::Name);
                            self.type_arguments(node);
                            self.close(node);
                        }
                    } else {
                        node = self.wrap(Kind::Other, node, Role::Child);
                    }
                }
                T::Question => {
                    self.advance();
                    node = self.wrap(Kind::Other, node, Role::Child);
                }
                T::LParen if open => {
                    let arguments = self.parse_group();
                    node = self.wrap(Kind::Call, node, Role::Callee);
                    self.tree.attach(node, arguments, Role::Child);
                }
                T::LBracket if open => {
                    let index = self.parse_group();
                    node = self.wrap(Kind::Other, node, Role::Child);
                    // Содержимое скобок — прямой ребёнок index_expression.
                    let inner = match self.tree.nodes.get(index) {
                        Some(found) => found.first,
                        None => NONE,
                    };
                    self.tree.attach(node, inner, Role::Child);
                }
                _ => return node,
            }
            open = true;
        }
    }

    fn is_word(&self) -> bool {
        match self.kind() {
            T::Lifetime => false,
            T::Crate
            | T::Super
            | T::SelfValue
            | T::Type
            | T::Match
            | T::Move
            | T::Ref
            | T::In
            | T::Loop
            | T::Use
            | T::Mod
            | T::Fn
            | T::Impl => true,
            other => is_name(other),
        }
    }

    /// Выражения через запятую (или `;` в массиве) внутри скобок любого вида.
    pub fn parse_group(&mut self) -> usize {
        let node = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            if self.starts_expr(false) {
                let item = self.parse_expr(false);
                self.tree.attach(node, item, Role::Child);
            }
            if self.is(T::Comma) || self.is(T::Semi) {
                self.advance();
            }
            if self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.close(node);
        node
    }

    fn parse_primary(&mut self, no_struct: bool) -> usize {
        match self.kind() {
            T::Literal | T::Integer | T::True | T::False => self.leaf(Kind::Other),
            T::LParen => {
                let node = self.parse_group();
                // `(выражение)` без запятой: имя вызываемого берётся изнутри.
                if self.pos >= 2
                    && self.kind_at(self.pos - 2) != T::Comma
                    && self.single_child(node)
                {
                    self.tree.nodes[node].kind = Kind::Paren;
                }
                node
            }
            T::LBracket => self.parse_group(),
            T::Or | T::OrOr | T::Move => self.parse_closure(),
            T::Static if matches!(self.next(), T::Or | T::OrOr | T::Move) => self.parse_closure(),
            T::Async if matches!(self.next(), T::Or | T::OrOr) => self.parse_closure(),
            T::Async if self.next() == T::Move && self.kind_at(self.pos + 2) != T::LBrace => {
                self.parse_closure()
            }
            T::Return | T::Yield | T::Break => {
                let node = self.open(Kind::Other);
                let is_break = self.is(T::Break);
                self.advance();
                self.eat(T::Lifetime);
                if is_break && (self.is(T::LParen) || self.is(T::LBracket)) {
                    // Причуда tree-sitter-rust: `break (a, b)` у него — вызов `break`.
                    self.close(node);
                    return node;
                }
                if self.starts_expr(no_struct) {
                    let value = self.parse_expr(no_struct);
                    self.tree.attach(node, value, Role::Child);
                }
                self.close(node);
                node
            }
            T::Continue => {
                let node = self.open(Kind::Other);
                self.advance();
                self.eat(T::Lifetime);
                self.close(node);
                node
            }
            _ if self.starts_block() => self.parse_block_like(),
            T::Lt | T::PathSep | T::Crate | T::Super | T::SelfValue => self.parse_path(no_struct),
            T::Dollar => {
                let node = self.open(Kind::Name);
                self.advance();
                self.advance();
                self.close(node);
                node
            }
            other if is_name(other) => self.parse_path(no_struct),
            _ => {
                let node = self.open(Kind::Other);
                if !self.is_closer() {
                    self.skip_tree();
                }
                self.close(node);
                node
            }
        }
    }

    fn single_child(&self, node: usize) -> bool {
        match self.tree.nodes.get(node) {
            Some(found) => found.first != NONE && found.first == found.last,
            None => false,
        }
    }

    fn parse_closure(&mut self) -> usize {
        let node = self.open(Kind::Other);
        while matches!(self.kind(), T::Static | T::Async | T::Move) {
            self.advance();
        }
        if !self.eat(T::OrOr) && self.eat(T::Or) {
            loop {
                match self.kind() {
                    T::Or => {
                        self.advance();
                        break;
                    }
                    T::Eof | T::RParen | T::RBracket | T::RBrace | T::Semi => break,
                    _ => self.skip_tree(),
                }
            }
        }
        if self.eat(T::Arrow) {
            let result = self.parse_type(false);
            self.tree.attach(node, result, Role::Child);
        }
        if self.starts_expr(false) {
            let body = self.parse_expr(false);
            self.tree.attach(node, body, Role::Child);
        }
        self.close(node);
        node
    }

    /// Путь `a::b::<T>::c`, вызов макроса `path!(…)` или `Путь { поля }`.
    fn parse_path(&mut self, no_struct: bool) -> usize {
        let node = self.open(Kind::Path);
        let mut name = NONE;
        let mut parts = 0;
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
                    parts += 1;
                }
                T::Crate | T::Super | T::SelfValue => name = self.leaf(Kind::Name),
                other if is_name(other) => name = self.leaf(Kind::Name),
                _ => break,
            }
            if !self.is(T::PathSep) && (self.pos == 0 || self.kind_at(self.pos - 1) != T::PathSep) {
                break;
            }
        }
        self.close(node);
        if self.is(T::Bang) && matches!(self.next(), T::LParen | T::LBracket | T::LBrace) {
            self.advance();
            self.macro_tokens(node, Kind::Macro);
            self.tree.nodes[node].kind = Kind::Other;
            self.close(node);
            return node;
        }
        if name != NONE {
            self.tree.attach(node, name, Role::Name);
        }
        if parts == 0 {
            self.tree.nodes[node].kind = Kind::Path;
        }
        if self.is(T::LBrace) && !no_struct {
            return self.parse_struct_literal(node);
        }
        node
    }

    fn parse_struct_literal(&mut self, path: usize) -> usize {
        let node = self.wrap(Kind::Other, path, Role::Child);
        let list = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            while self.is(T::Hash) {
                self.advance();
                self.skip_tree();
            }
            let field = self.open(Kind::Other);
            if self.eat(T::Range) {
                if self.starts_expr(false) {
                    let base = self.parse_expr(false);
                    self.tree.attach(field, base, Role::Child);
                }
            } else {
                self.advance();
                if self.eat(T::Colon) && self.starts_expr(false) {
                    let value = self.parse_expr(false);
                    self.tree.attach(field, value, Role::Child);
                }
            }
            self.close(field);
            self.tree.attach(list, field, Role::Child);
            if !self.eat(T::Comma) && !self.at_close(close) && self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.close(list);
        self.tree.attach(node, list, Role::Child);
        self.close(node);
        node
    }
}
