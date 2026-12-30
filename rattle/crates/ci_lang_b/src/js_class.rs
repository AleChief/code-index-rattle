//! Разбор JavaScript и TypeScript: функции, параметры, классы.

use crate::js_lexer::{T, is_name, is_word};
use crate::js_types::Parser;
use crate::tree::{Kind, Role};

impl Parser<'_> {
    /// `[async] function [*] имя (…) {…}`. `declaration` — это объявление, а не
    /// выражение; сигнатуру без тела оригинал функцией не считает.
    pub fn parse_function(&mut self, declaration: bool) -> usize {
        let exported = self.exported == self.pos;
        let node = self.open(Kind::Other);
        if self.eat(T::Async) {
            self.tree.nodes[node].is_async = true;
        }
        self.advance();
        let generator = self.eat(T::Star);
        let named = is_word(self.kind());
        if named {
            self.leaf_to(node, Kind::Name, Role::Name);
        }
        self.parse_signature(node);
        if self.flow && self.is(T::Ident) && !self.newline() {
            // `component A() renders B {…}`.
            self.advance();
            let result = self.parse_type();
            self.tree.attach(node, result, Role::Child);
        }
        if self.is(T::LBrace) {
            // Объявление и выражение грамматика различает не сразу, поэтому и после
            // объявления она ждёт двоичный оператор. После `export` выражения нет.
            let body = self.parse_function_body(!exported);
            self.tree.attach(node, body, Role::Body);
            let kind = match (declaration && named, generator) {
                (true, false) => Kind::Function,
                (true, true) => Kind::Generator,
                (false, _) => Kind::FunctionExpression,
            };
            self.set_kind(node, kind);
        } else if declaration {
            self.end_statement();
        }
        self.close(node);
        node
    }

    /// Образец: имя, `{…}` или `[…]`.
    pub fn parse_pattern(&mut self) -> usize {
        match self.kind() {
            T::LBrace => self.parse_object(),
            T::LBracket => self.parse_arguments(),
            T::This | T::Yield | T::Await => self.leaf(Kind::Name),
            other if is_name(other) => self.leaf(Kind::Name),
            _ => self.open(Kind::Other),
        }
    }

    /// `(a, {b} = {}, ...c: T[])`
    pub fn parse_parameters(&mut self) -> usize {
        let node = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            let parameter = self.open(Kind::Other);
            for decorator in self.parse_decorators() {
                self.tree.attach(parameter, decorator, Role::Child);
            }
            while matches!(
                self.kind(),
                T::Public | T::Private_ | T::Protected | T::Readonly | T::Override
            ) && self.is_modifier()
                && !self.is_closer_next()
            {
                self.advance();
            }
            self.eat(T::Spread);
            let pattern = self.parse_pattern();
            self.tree.attach(parameter, pattern, Role::Child);
            self.eat(T::Question);
            self.notice_type();
            if self.typescript && self.eat(T::Colon) {
                let target = self.parse_type();
                self.tree.attach(parameter, target, Role::Type);
            }
            if self.eat(T::Eq) {
                let value = self.parse_assign(false);
                self.tree.attach(parameter, value, Role::Child);
            }
            self.close(parameter);
            self.tree.attach(node, parameter, Role::Child);
            if !self.eat(T::Comma) && self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.close(node);
        node
    }

    fn is_closer_next(&self) -> bool {
        Parser::is_closer(self.next())
    }

    pub fn parse_decorators(&mut self) -> Vec<usize> {
        let mut found = Vec::new();
        while self.is(T::At) {
            let node = self.open(Kind::Other);
            self.advance();
            let mut value = if self.is(T::LParen) {
                self.parse_parenthesized()
            } else if is_word(self.kind()) {
                self.leaf(Kind::Name)
            } else {
                self.open(Kind::Other)
            };
            while self.is(T::Dot) && is_word(self.next()) {
                self.advance();
                let property = self.leaf(Kind::Name);
                value = self.wrap(Kind::Member, value, Role::Child);
                self.tree.attach(value, property, Role::Name);
            }
            if self.is(T::Lt) {
                self.skip_type_parameters();
            }
            if self.is(T::LParen) {
                let arguments = self.parse_arguments();
                value = self.wrap(Kind::Call, value, Role::Callee);
                self.tree.attach(value, arguments, Role::Child);
            }
            self.tree.attach(node, value, Role::Child);
            self.close(node);
            found.push(node);
        }
        found
    }

    /// Класс в узел `node`, который уже открыт перед декораторами.
    pub fn parse_class(&mut self, node: usize, decorators: Vec<usize>, declaration: bool) {
        for decorator in decorators {
            self.tree.attach(node, decorator, Role::Child);
        }
        // После `abstract class` грамматика точку с запятой не ищет.
        let bare = self.eat(T::Abstract);
        self.eat(T::Class);
        let mut named = false;
        if is_name(self.kind()) && !(self.is(T::Implements) && is_name(self.next())) {
            self.leaf_to(node, Kind::Name, Role::Name);
            named = true;
        }
        self.set_kind(
            node,
            if declaration && named {
                Kind::Class
            } else {
                Kind::ClassExpression
            },
        );
        self.skip_type_parameters();
        if self.is(T::Extends) {
            let heritage = self.open(Kind::Other);
            self.advance();
            loop {
                let base = self.parse_heritage();
                self.tree.attach(heritage, base, Role::Child);
                if !self.typescript || !self.eat(T::Comma) {
                    break;
                }
            }
            if self.typescript && self.eat(T::Implements) {
                self.parse_type_sequence(heritage);
            }
            self.close(heritage);
            self.tree.attach(node, heritage, Role::Heritage);
        } else if self.typescript && self.is(T::Implements) {
            let heritage = self.open(Kind::Other);
            self.advance();
            self.parse_type_sequence(heritage);
            self.close(heritage);
            self.tree.attach(node, heritage, Role::Heritage);
        }
        if self.is(T::LBrace) {
            let body = self.parse_class_body();
            self.tree.attach(node, body, Role::Body);
            if declaration && named && !bare {
                let exported = self.tree.nodes[node].token == self.exported;
                self.end_declaration(!exported);
            }
        }
        self.close(node);
    }

    fn parse_heritage(&mut self) -> usize {
        if self.is(T::LBrace) {
            // `extends {}` — литерал, а не тело класса.
            return self.parse_object();
        }
        if self.nested_too_deep() {
            return self.open(Kind::Other);
        }
        self.depth += 1;
        let primary = self.parse_heritage_start();
        let mut base = self.parse_postfix(primary, true);
        self.depth -= 1;
        while self.typescript {
            // `extends A.B!`, `extends A!.B<C>`.
            if self.is(T::Bang) && !self.newline() {
                self.advance();
                base = self.wrap(Kind::NonNull, base, Role::Child);
            } else if self.is(T::Lt)
                && let Some(end) = self.angle_pair(self.pos)
            {
                base = self.parse_instantiation(base, end);
            } else {
                break;
            }
            base = self.parse_postfix(base, true);
        }
        base
    }

    fn parse_heritage_start(&mut self) -> usize {
        match self.kind() {
            T::LParen => self.parse_parenthesized(),
            T::Function => self.parse_function(false),
            T::Class => {
                let node = self.open(Kind::ClassExpression);
                self.parse_class(node, Vec::new(), false);
                node
            }
            T::Constant => self.leaf(Kind::Other),
            other if is_word(other) => self.leaf(Kind::Name),
            _ => self.open(Kind::Other),
        }
    }

    /// `A, B<C>` после `implements` или `extends` интерфейса.
    pub fn parse_type_sequence(&mut self, node: usize) {
        loop {
            let base = self.parse_type();
            self.tree.attach(node, base, Role::Child);
            if !self.eat(T::Comma) {
                return;
            }
        }
    }

    fn parse_class_body(&mut self) -> usize {
        let node = self.open(Kind::Block);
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
            if !self.eat(T::Semi) && !self.eat(T::Comma) {
                self.class_member(node);
            }
            if self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.depth -= 1;
        self.close(node);
        node
    }

    fn class_member(&mut self, parent: usize) {
        // В TypeScript декораторы — соседи метода, но часть поля; в JavaScript —
        // часть любого члена.
        let first = self.pos;
        let early = if self.typescript && !self.flow {
            self.parse_decorators()
        } else {
            Vec::new()
        };
        for decorator in early {
            self.tree.attach(parent, decorator, Role::Child);
        }
        let node = self.open(Kind::Other);
        for decorator in self.parse_decorators() {
            self.tree.attach(node, decorator, Role::Child);
        }
        if self.is(T::Static) && self.next() == T::LBrace {
            self.advance();
            let body = self.parse_block();
            self.tree.attach(node, body, Role::Child);
            self.close(node);
            self.tree.attach(parent, node, Role::Child);
            return;
        }
        let mut is_abstract = false;
        while matches!(
            self.kind(),
            T::Public
                | T::Private_
                | T::Protected
                | T::Static
                | T::Override
                | T::Readonly
                | T::Abstract
                | T::Declare
                | T::Async
                | T::Accessor
                | T::Get
                | T::Set
                | T::Star
        ) && self.is_member_modifier()
        {
            if self.is(T::Async) {
                self.tree.nodes[node].is_async = true;
            }
            is_abstract = is_abstract || self.is(T::Abstract);
            self.advance();
        }
        if self.is_index_signature() {
            self.index_signature(node);
        } else if self.parse_member_name(node) {
            self.class_member_tail(node, is_abstract);
        }
        self.close(node);
        if self.tree.nodes[node].kind == Kind::FunctionField
            && let Some(token) = self.tokens.get(first)
        {
            self.tree.nodes[node].start = token.start;
            self.tree.nodes[node].token = first;
        }
        self.tree.attach(parent, node, Role::Child);
    }

    /// Всё после имени члена класса: метод, его сигнатура или поле.
    fn class_member_tail(&mut self, node: usize, is_abstract: bool) {
        if self.typescript && (self.is(T::Question) || self.is(T::Bang)) {
            self.advance();
        }
        if self.is(T::LParen) || (self.is(T::Lt) && self.typescript) {
            self.parse_signature(node);
            if self.is(T::LBrace) {
                let body = self.parse_function_body(false);
                self.tree.attach(node, body, Role::Body);
                self.set_kind(node, Kind::Method);
            } else if self.typescript && !self.flow && !is_abstract {
                self.set_kind(node, Kind::Method);
            }
            return;
        }
        self.parse_annotation(node);
        if self.eat(T::Eq) {
            let value = self.parse_assign(false);
            if matches!(
                self.tree.nodes[value].kind,
                Kind::Arrow | Kind::FunctionExpression
            ) {
                self.set_kind(node, Kind::FunctionField);
            }
            self.tree.attach(node, value, Role::Value);
        }
    }
}
