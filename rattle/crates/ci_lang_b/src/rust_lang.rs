//! Разбор Rust: блоки, операторы и объявления.

use crate::rust_lexer::{T, is_name};
use crate::rust_types::Parser;
use crate::tree::{Kind, NONE, Role};

/// Что начинается с текущего токена.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    None,
    Function,
    Struct,
    Enum,
    Union,
    Trait,
    Impl,
    Module,
    Use,
    Const,
    Type,
    ExternCrate,
    ExternBlock,
    MacroRules,
}

impl Parser {
    /// Файл целиком: операторы верхнего уровня.
    pub fn parse_file(&mut self) -> usize {
        let root = self.tree.add(Kind::Block, 0, 0, 0);
        while self.pos < self.tokens.len() {
            let before = self.pos;
            self.parse_statement(root);
            if self.pos == before {
                self.skip_tree();
            }
        }
        root
    }

    /// `{ … }`. Без открывающей скобки — пустой блок.
    pub fn parse_block(&mut self) -> usize {
        let node = self.open(Kind::Block);
        if !self.is(T::LBrace) {
            return node;
        }
        if self.nested_too_deep() {
            self.skip_tree();
            self.close(node);
            return node;
        }
        self.depth += 1;
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            self.parse_statement(node);
            if self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.depth -= 1;
        self.close(node);
        node
    }

    fn parse_statement(&mut self, parent: usize) {
        match self.kind() {
            T::Semi => {
                self.advance();
                return;
            }
            T::Hash => {
                self.advance();
                self.eat(T::Bang);
                if self.is(T::LBracket) {
                    self.attribute(parent);
                }
                return;
            }
            T::Let => {
                let node = self.parse_let();
                self.tree.attach(parent, node, Role::Child);
                return;
            }
            _ => {}
        }
        let (item, at) = self.item_start();
        if item != Item::None {
            let node = self.parse_item(item, at);
            self.tree.attach(parent, node, Role::Child);
            return;
        }
        if self.macro_statement(parent) {
            return;
        }
        if self.starts_block() {
            let block = self.parse_block_statement(parent);
            if block {
                return;
            }
        }
        let value = self.parse_expr(false);
        if self.eat(T::Semi) {
            let statement = self.wrap(Kind::Other, value, Role::Child);
            self.tree.attach(parent, statement, Role::Child);
        } else {
            self.tree.attach(parent, value, Role::Child);
        }
    }

    /// `[путь(…)]` или `[путь = выражение]`: в выражении бывает макрос с вызовами,
    /// `#[doc = links!(accept(2))]`.
    fn attribute(&mut self, parent: usize) {
        let close = self.pair();
        if close == NONE {
            self.skip_tree();
            return;
        }
        self.advance();
        while !self.at_close(close) {
            if self.eat(T::Eq) && !self.at_close(close) {
                let value = self.parse_expr(false);
                self.tree.attach(parent, value, Role::Child);
            } else {
                self.skip_tree();
            }
        }
        self.leave(close);
    }

    /// Выражение-блок в позиции оператора. Дальше выражение тянется, только если
    /// за блоком стоит `.` или `?`: скобка или знак начинают новый оператор.
    fn parse_block_statement(&mut self, parent: usize) -> bool {
        let before = self.pos;
        let node = self.parse_arm_value();
        self.eat(T::Semi);
        let statement = self.wrap(Kind::Other, node, Role::Child);
        self.tree.attach(parent, statement, Role::Child);
        self.pos > before
    }

    /// Выражение-блок, за которым может идти только цепочка через `.` или `?`.
    fn parse_arm_value(&mut self) -> usize {
        if self.nested_too_deep() {
            // Слишком глубоко: пропускаем вместе с телом.
            let node = self.open(Kind::Other);
            while !matches!(
                self.kind(),
                T::Eof | T::Comma | T::Semi | T::RParen | T::RBracket | T::RBrace
            ) {
                let last = self.is(T::LBrace);
                self.skip_tree();
                if last {
                    break;
                }
            }
            self.close(node);
            return node;
        }
        self.depth += 1;
        let node = self.parse_block_like();
        self.depth -= 1;
        if self.is(T::Dot) || self.is(T::Question) {
            let chain = self.parse_postfix(node, false);
            return self.continue_binary(chain, false);
        }
        node
    }

    /// Макрос с фигурными скобками в позиции оператора: `path! { … }`.
    fn macro_statement(&mut self, parent: usize) -> bool {
        // Глубже предела вложенности путь читается по одному токену: просмотр от
        // каждого из них дал бы квадратичное время.
        let (from, to) = self.plain_path;
        if from <= self.pos && self.pos < to {
            return false;
        }
        let mut at = self.pos;
        let mut word = false;
        loop {
            let kind = self.kind_at(at);
            // Два имени подряд — уже не путь.
            if kind != T::PathSep
                && (word || !(is_name(kind) || matches!(kind, T::Crate | T::Super | T::SelfValue)))
            {
                break;
            }
            word = kind != T::PathSep;
            at += 1;
        }
        if at == self.pos || self.kind_at(at) != T::Bang || self.kind_at(at + 1) != T::LBrace {
            self.plain_path = (self.pos, at);
            return false;
        }
        let pair = match self.tokens.get(at + 1) {
            Some(token) => token.pair,
            None => NONE,
        };
        if pair == NONE || matches!(self.kind_at(pair + 1), T::Dot | T::Question) {
            return false;
        }
        let node = self.open(Kind::Other);
        self.pos = at + 1;
        self.macro_tokens(node, Kind::Macro);
        self.close(node);
        self.tree.attach(parent, node, Role::Child);
        true
    }

    /// Объявление ли начинается здесь; второе число — номер главного слова.
    fn item_start(&self) -> (Item, usize) {
        let mut at = self.pos;
        if self.kind_at(at) == T::Pub {
            at += 1;
            if self.kind_at(at) == T::LParen {
                if let Some(token) = self.tokens.get(at) {
                    if token.pair != NONE {
                        at = token.pair + 1;
                    }
                }
            }
        }
        let limit = at + 16;
        while at < limit {
            let next = self.kind_at(at + 1);
            match self.kind_at(at) {
                T::Fn => return (Item::Function, at),
                T::Const => match next {
                    T::Fn | T::Async | T::Unsafe | T::Extern => at += 1,
                    T::LBrace | T::Or | T::OrOr | T::Move => return (Item::None, at),
                    _ => return (Item::Const, at),
                },
                T::Static if !matches!(next, T::Or | T::OrOr | T::Move | T::Async) => {
                    return (Item::Const, at);
                }
                T::Async if matches!(next, T::Fn | T::Unsafe | T::Extern) => at += 1,
                T::Unsafe if next != T::LBrace => at += 1,
                T::Default
                    if matches!(
                        next,
                        T::Fn | T::Async | T::Unsafe | T::Const | T::Extern | T::Impl | T::Type
                    ) =>
                {
                    at += 1;
                }
                T::Extern => match next {
                    T::Crate => return (Item::ExternCrate, at),
                    T::LBrace => return (Item::ExternBlock, at),
                    T::Literal if self.kind_at(at + 2) == T::LBrace => {
                        return (Item::ExternBlock, at);
                    }
                    T::Literal => at += 2,
                    T::Fn => at += 1,
                    _ => return (Item::None, at),
                },
                T::Struct => return (Item::Struct, at),
                T::Enum => return (Item::Enum, at),
                T::Union
                    if is_name(next)
                        && matches!(self.kind_at(at + 2), T::LBrace | T::Lt | T::Where) =>
                {
                    return (Item::Union, at);
                }
                T::Trait => return (Item::Trait, at),
                T::Impl => return (Item::Impl, at),
                T::Mod => return (Item::Module, at),
                T::Use => return (Item::Use, at),
                T::Type => return (Item::Type, at),
                T::Ident if next == T::Bang && is_name(self.kind_at(at + 2)) => {
                    return (Item::MacroRules, at);
                }
                _ => return (Item::None, at),
            }
        }
        (Item::None, at)
    }

    fn parse_item(&mut self, item: Item, at: usize) -> usize {
        match item {
            Item::Function => self.parse_function(at),
            Item::Const => self.parse_const(at),
            Item::Impl => self.parse_impl(at),
            Item::Use => self.parse_use(at),
            Item::Type => self.parse_type_item(at),
            Item::Struct => self.parse_named(at, Kind::Struct, false),
            Item::Enum => self.parse_named(at, Kind::Enum, false),
            // `union` — тип, как `struct`.
            Item::Union => self.parse_named(at, Kind::Struct, false),
            Item::Trait => self.parse_named(at, Kind::Trait, true),
            Item::Module => self.parse_named(at, Kind::Module, true),
            Item::ExternBlock => {
                let node = self.open(Kind::Other);
                self.pos = at + 1;
                self.eat(T::Literal);
                let body = self.parse_block();
                self.tree.attach(node, body, Role::Child);
                self.close(node);
                node
            }
            Item::ExternCrate => self.parse_extern_crate(at),
            Item::None => {
                let node = self.open(Kind::Other);
                self.pos = at + 1;
                while !matches!(self.kind(), T::Semi | T::Eof | T::RBrace | T::LBrace) {
                    self.skip_tree();
                }
                self.eat(T::Semi);
                self.close(node);
                node
            }
            Item::MacroRules => {
                let node = self.open(Kind::Other);
                self.pos = at + 3;
                self.macro_rules(node);
                self.eat(T::Semi);
                self.close(node);
                node
            }
        }
    }

    /// `{ (образец) => { замена }; … }`: вызовы бывают только в заменах.
    fn macro_rules(&mut self, node: usize) {
        let close = self.pair();
        if close == NONE {
            self.skip_tree();
            return;
        }
        self.advance();
        while !self.at_close(close) {
            if self.eat(T::FatArrow) && !self.at_close(close) {
                let rule = self.open(Kind::Other);
                self.macro_tokens(rule, Kind::MacroRule);
                self.close(rule);
                self.tree.attach(node, rule, Role::Child);
            } else {
                self.skip_tree();
            }
        }
        self.leave(close);
    }

    /// Имя объявления. Его может не быть только в испорченном коде.
    fn parse_name(&mut self, node: usize) {
        if self.is(T::Dollar) {
            let name = self.open(Kind::Name);
            self.advance();
            self.advance();
            self.close(name);
            self.tree.attach(node, name, Role::Name);
        } else if is_name(self.kind()) || self.is(T::SelfValue) {
            let name = self.leaf(Kind::Name);
            self.tree.attach(node, name, Role::Name);
        }
    }

    fn parse_function(&mut self, at: usize) -> usize {
        let node = self.open(Kind::Function);
        // Оригинал сравнивает с `async` текст всего набора модификаторов, поэтому
        // `async unsafe fn` у него не асинхронная.
        self.tree.nodes[node].is_async = at > 0
            && at > self.pos
            && self.kind_at(at - 1) == T::Async
            && (at - 1 == self.pos || matches!(self.kind_at(at - 2), T::Pub | T::RParen));
        self.pos = at + 1;
        self.parse_name(node);
        if self.is(T::Lt) {
            self.skip_angles();
        }
        let list = self.pos;
        if self.is(T::LParen) {
            let parameters = self.open(Kind::Other);
            self.skip_tree();
            self.close(parameters);
            self.tree.attach(node, parameters, Role::Parameters);
        }
        if self.eat(T::Arrow) {
            let result = self.parse_type(true);
            self.tree.attach(node, result, Role::ReturnType);
        }
        self.skip_header();
        if self.is(T::LBrace) {
            let body = self.parse_block();
            self.tree.attach(node, body, Role::Body);
        } else {
            // Объявление без тела в индекс не идёт, но его параметры обходятся.
            self.eat(T::Semi);
            self.tree.nodes[node].kind = Kind::Other;
            self.close(node);
            let after = self.pos;
            self.pos = list;
            self.parse_fields(node, after);
            self.pos = after;
            return node;
        }
        self.close(node);
        node
    }

    /// Типы полей или параметров: в длине массива бывает вызов. `end` — где
    /// кончается незакрытый список.
    fn parse_fields(&mut self, node: usize, end: usize) {
        if !self.is(T::LParen) && !self.is(T::LBrace) {
            return;
        }
        let mut close = self.pair();
        if close == NONE {
            close = end;
        }
        self.advance();
        while !self.at_close(close) {
            if self.eat(T::Colon) {
                let field = self.parse_type(true);
                self.tree.attach(node, field, Role::Child);
            } else {
                self.skip_tree();
            }
        }
        self.leave(close);
    }

    fn parse_const(&mut self, at: usize) -> usize {
        let node = self.open(Kind::Constant);
        self.pos = at + 1;
        while self.is(T::Mut) || self.is(T::Ref) {
            self.advance();
        }
        self.parse_name(node);
        if self.is(T::Lt) {
            self.skip_angles();
        }
        if self.eat(T::Colon) {
            self.parse_type(true);
        }
        if self.eat(T::Eq) {
            let value = self.parse_expr(false);
            while !matches!(
                self.kind(),
                T::Semi | T::Eof | T::RBrace | T::RParen | T::RBracket
            ) {
                self.skip_tree();
            }
            self.close(value);
            self.tree.attach(node, value, Role::Value);
        }
        self.skip_header();
        self.eat(T::Semi);
        self.close(node);
        node
    }

    /// `struct`, `enum`, `union`, `trait`, `mod`: имя, заголовок, тело или `;`.
    fn parse_named(&mut self, at: usize, kind: Kind, visit_body: bool) -> usize {
        let node = self.open(kind);
        self.pos = at + 1;
        self.parse_name(node);
        self.skip_header();
        if self.is(T::LBrace) {
            if visit_body {
                let body = self.parse_block();
                self.tree.attach(node, body, Role::Body);
            } else {
                self.skip_tree();
            }
        } else {
            self.eat(T::Semi);
        }
        self.close(node);
        node
    }

    fn parse_impl(&mut self, at: usize) -> usize {
        let node = self.open(Kind::Impl);
        self.pos = at + 1;
        if self.is(T::Lt) {
            self.skip_angles();
        }
        self.eat(T::Bang);
        let mut target = self.parse_type(true);
        if self.eat(T::For) {
            target = self.parse_type(true);
        }
        self.tree.attach(node, target, Role::Name);
        self.skip_header();
        if self.is(T::LBrace) {
            let body = self.parse_block();
            self.tree.attach(node, body, Role::Body);
        } else {
            self.eat(T::Semi);
        }
        self.close(node);
        node
    }

    fn parse_type_item(&mut self, at: usize) -> usize {
        let node = self.open(Kind::Other);
        self.pos = at + 1;
        while !matches!(self.kind(), T::Eq | T::Semi | T::Eof | T::RBrace) {
            if self.is(T::Lt) {
                self.skip_angles();
            } else {
                self.skip_tree();
            }
        }
        if self.eat(T::Eq) {
            let target = self.parse_type(true);
            self.tree.attach(node, target, Role::Child);
        }
        self.skip_header();
        self.eat(T::Semi);
        self.close(node);
        node
    }

    /// `use …;` Единственный ребёнок — то, что стоит между `use` и `;`: разбирает его
    /// `rust_use`.
    fn parse_use(&mut self, at: usize) -> usize {
        let node = self.open(Kind::Use);
        self.pos = at + 1;
        let tree = self.open(Kind::Other);
        while !matches!(self.kind(), T::Semi | T::Eof | T::RBrace) {
            self.skip_tree();
        }
        self.close(tree);
        self.tree.attach(node, tree, Role::Value);
        self.eat(T::Semi);
        self.close(node);
        node
    }

    /// `extern crate core as c2;`
    fn parse_extern_crate(&mut self, at: usize) -> usize {
        let node = self.open(Kind::ExternCrate);
        self.pos = at + 2;
        if is_name(self.kind()) || self.is(T::SelfValue) {
            let name = self.leaf(Kind::Name);
            self.tree.attach(node, name, Role::Name);
        }
        if self.eat(T::As) && is_name(self.kind()) {
            let alias = self.leaf(Kind::Name);
            self.tree.attach(node, alias, Role::Alias);
        }
        while !matches!(self.kind(), T::Semi | T::Eof | T::RBrace | T::LBrace) {
            self.skip_tree();
        }
        self.eat(T::Semi);
        self.close(node);
        node
    }

    fn parse_let(&mut self) -> usize {
        let node = self.open(Kind::Let);
        self.advance();
        self.eat(T::Mut);
        let pattern = self.open(Kind::Other);
        self.skip_pattern();
        self.close(pattern);
        self.tree.attach(node, pattern, Role::Name);
        if self.eat(T::Colon) {
            let target = self.parse_type(true);
            self.tree.attach(node, target, Role::Child);
        }
        if self.eat(T::Eq) && self.starts_expr(false) {
            let value = self.parse_expr(false);
            self.tree.attach(node, value, Role::Value);
        }
        if self.eat(T::Else) {
            let block = self.parse_block();
            self.tree.attach(node, block, Role::Child);
        }
        self.eat(T::Semi);
        self.close(node);
        node
    }

    /// Начинается ли здесь выражение, которое кончается блоком.
    pub fn starts_block(&self) -> bool {
        let next = self.next();
        match self.kind() {
            T::LBrace | T::If | T::Match | T::While | T::Loop | T::For => true,
            T::Unsafe | T::Const | T::Try => next == T::LBrace,
            T::Async => {
                next == T::LBrace || (next == T::Move && self.kind_at(self.pos + 2) == T::LBrace)
            }
            T::Lifetime => next == T::Colon,
            _ => false,
        }
    }

    pub fn parse_block_like(&mut self) -> usize {
        let node = self.open(Kind::Other);
        if self.is(T::Lifetime) {
            self.advance();
            self.eat(T::Colon);
        }
        match self.kind() {
            T::If => self.parse_if(node),
            T::Match => self.parse_match(node),
            T::While => {
                self.advance();
                let condition = self.parse_expr(true);
                self.tree.attach(node, condition, Role::Child);
                let body = self.parse_block();
                self.tree.attach(node, body, Role::Child);
            }
            T::For => {
                self.advance();
                // `{` здесь — часть образца: `for Point { x, y } in points`.
                while !matches!(self.kind(), T::In | T::Eof | T::Semi | T::RBrace) {
                    self.skip_tree();
                }
                self.eat(T::In);
                let value = self.parse_expr(true);
                self.tree.attach(node, value, Role::Child);
                let body = self.parse_block();
                self.tree.attach(node, body, Role::Child);
            }
            T::LBrace => return self.parse_block(),
            _ => {
                while matches!(
                    self.kind(),
                    T::Loop | T::Unsafe | T::Async | T::Move | T::Const | T::Try
                ) {
                    self.advance();
                }
                let body = self.parse_block();
                self.tree.attach(node, body, Role::Child);
            }
        }
        self.close(node);
        node
    }

    /// `if … else if … else …`: цепочка читается циклом, а не рекурсией.
    fn parse_if(&mut self, node: usize) {
        let mut current = node;
        loop {
            self.advance();
            let condition = self.parse_expr(true);
            self.tree.attach(current, condition, Role::Child);
            let body = self.parse_block();
            self.tree.attach(current, body, Role::Child);
            if !self.is(T::Else) {
                return;
            }
            let other = self.open(Kind::Other);
            self.advance();
            self.tree.attach(current, other, Role::Child);
            if self.is(T::If) {
                current = self.open(Kind::Other);
                self.tree.attach(other, current, Role::Child);
            } else {
                let last = self.parse_block();
                self.tree.attach(other, last, Role::Child);
                return;
            }
        }
    }

    fn parse_match(&mut self, node: usize) {
        self.advance();
        let value = self.parse_expr(true);
        self.tree.attach(node, value, Role::Child);
        if !self.is(T::LBrace) {
            return;
        }
        let list = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            let arm = self.parse_arm(close);
            self.tree.attach(list, arm, Role::Child);
            if self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.tree.attach(node, list, Role::Child);
    }

    fn parse_arm(&mut self, close: usize) -> usize {
        let arm = self.open(Kind::Other);
        while !self.at_close(close) && !matches!(self.kind(), T::FatArrow | T::If) {
            self.skip_tree();
        }
        if self.eat(T::If) {
            let pattern = self.open(Kind::Other);
            let guard = self.parse_expr(false);
            self.tree.attach(pattern, guard, Role::Child);
            self.tree.attach(arm, pattern, Role::Child);
        }
        if self.eat(T::FatArrow) && !self.at_close(close) {
            let value = if self.starts_block() {
                self.parse_arm_value()
            } else {
                self.parse_expr(false)
            };
            self.tree.attach(arm, value, Role::Child);
        }
        self.eat(T::Comma);
        arm
    }
}
