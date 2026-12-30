//! Разбор JavaScript и TypeScript: операторы, импорт, экспорт, объявления.

use crate::js_lexer::{T, is_name, is_word};
use crate::js_types::Parser;
use crate::text::slice;
use crate::tree::{Kind, NONE, Role};

impl Parser<'_> {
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
        let close = self.pair();
        self.advance();
        self.parse_statements(node, close);
        self.leave(close);
        self.close(node);
        node
    }

    /// Тело функции. `expression` — функция стоит внутри выражения.
    pub fn parse_function_body(&mut self, expression: bool) -> usize {
        let node = self.parse_block();
        self.end_declaration(expression);
        self.close(node);
        node
    }

    fn parse_statements(&mut self, node: usize, close: usize) {
        while !self.at_close(close) {
            let before = self.pos;
            self.parse_statement(node);
            if self.pos == before {
                self.skip_tree();
            }
        }
    }

    /// Один оператор; его узел становится ребёнком `parent`.
    pub fn parse_statement(&mut self, parent: usize) {
        if self.nested_too_deep() {
            // Слишком глубоко: пропускаем до конца оператора.
            while !self.is(T::Semi) && !self.is(T::Eof) && !Parser::is_closer(self.kind()) {
                self.skip_tree();
            }
            self.eat(T::Semi);
            return;
        }
        self.depth += 1;
        let node = self.statement_node();
        self.tree.attach(parent, node, Role::Child);
        self.depth -= 1;
    }

    fn statement_node(&mut self) -> usize {
        // `const f = (a): T => a`: выражение кончилось перед двоеточием.
        self.notice_type();
        match self.kind() {
            T::LBrace => {
                let node = self.parse_block();
                self.end_statement();
                return node;
            }
            T::Semi => return self.leaf(Kind::Other),
            T::Const if self.next() == T::Enum => return self.parse_enum(),
            T::Var | T::Const => return self.parse_declaration(),
            T::Let if is_name(self.next()) || matches!(self.next(), T::LBrace | T::LBracket) => {
                return self.parse_declaration();
            }
            T::Function => return self.parse_function(true),
            T::Async if self.next() == T::Function && !self.word_ends_statement() => {
                return self.parse_function(true);
            }
            T::Class | T::At => {
                let node = self.open(Kind::Other);
                let decorators = self.parse_decorators();
                if self.is(T::Export) {
                    return self.parse_export(node, decorators);
                }
                self.parse_class(node, decorators, true);
                return node;
            }
            T::Import if !matches!(self.next(), T::LParen | T::Dot) => return self.parse_import(),
            T::Export => {
                let node = self.open(Kind::Export);
                return self.parse_export(node, Vec::new());
            }
            T::If => return self.parse_if(),
            T::For => return self.parse_for(),
            T::While | T::With => {
                let node = self.open(Kind::Other);
                self.advance();
                self.parse_condition(node);
                self.parse_statement(node);
                self.close(node);
                return node;
            }
            T::Do => return self.parse_do(),
            T::Switch => return self.parse_switch(),
            T::Try => return self.parse_try(),
            T::Return | T::Throw => {
                let node = self.open(Kind::Other);
                self.advance();
                if !self.newline()
                    && !self.is(T::Semi)
                    && !Parser::is_closer(self.kind())
                    && !self.is(T::Eof)
                {
                    let value = self.parse_expression(false);
                    self.tree.attach(node, value, Role::Child);
                }
                self.end_statement();
                self.close(node);
                return node;
            }
            T::Break | T::Continue | T::Debugger => {
                let node = self.open(Kind::Other);
                self.advance();
                if is_name(self.kind()) && !self.newline() {
                    self.advance();
                }
                self.end_statement();
                self.close(node);
                return node;
            }
            _ => {}
        }
        if is_name(self.kind()) {
            // `type A = B`: в JavaScript два имени подряд в одной строке не стоят.
            self.typed = self.typed
                || (!self.typescript
                    && self.is(T::TypeWord)
                    && is_name(self.next())
                    && matches!(self.kind_at(self.pos + 2), T::Eq | T::Lt)
                    && !self.newline_at(self.pos + 1));
            if self.next() == T::Colon {
                // Метка.
                let node = self.open(Kind::Other);
                self.advance();
                self.advance();
                self.parse_statement(node);
                self.close(node);
                return node;
            }
            if self.flow {
                if let Some(node) = self.flow_statement() {
                    return node;
                }
            }
            if self.typescript {
                if let Some(node) = self.typescript_statement() {
                    return node;
                }
            }
        }
        if self.typescript && self.is(T::Enum) {
            return self.parse_enum();
        }
        let value = self.parse_expression(false);
        self.end_statement();
        let node = self.wrap(Kind::Other, value, Role::Child);
        self.close(node);
        node
    }

    /// Объявления, которые бывают только в Flow: `opaque type A = B;`, `declare export …`,
    /// `component A(b: C) {…}`, `hook useA(b: C) {…}`.
    fn flow_statement(&mut self) -> Option<usize> {
        let next = self.next();
        if self.word_ends_statement() {
            return None;
        }
        let word = match self.tokens.get(self.pos) {
            Some(token) => slice(self.source, token.start, token.end),
            None => return None,
        };
        match word {
            "opaque" if next == T::TypeWord => {
                self.advance();
                Some(self.parse_type_alias())
            }
            "declare" if next == T::Module && self.kind_at(self.pos + 2) == T::Dot => {
                // `declare module.exports: A;`.
                let node = self.open(Kind::Other);
                self.pos = (self.pos + 4).min(self.tokens.len());
                self.parse_annotation(node);
                self.eat(T::Semi);
                self.close(node);
                Some(node)
            }
            "declare" if next == T::Export || next == T::Ident => {
                let node = self.open(Kind::Other);
                self.advance();
                self.declared = self.pos;
                self.parse_statement(node);
                self.close(node);
                Some(node)
            }
            _ if self.is_component() => Some(self.parse_function(true)),
            _ => None,
        }
    }

    /// `component A(…)`, `hook useA(…)`: функция, которую так называет Flow.
    fn is_component(&self) -> bool {
        let word = match self.tokens.get(self.pos) {
            Some(token) => slice(self.source, token.start, token.end),
            None => return false,
        };
        matches!(word, "component" | "hook")
            && is_name(self.next())
            && matches!(self.kind_at(self.pos + 2), T::LParen | T::Lt)
            && !self.newline_at(self.pos + 1)
    }

    /// Объявления TypeScript, которые начинаются с контекстного слова.
    fn typescript_statement(&mut self) -> Option<usize> {
        let next = self.next();
        if self.word_ends_statement() && !matches!(self.kind(), T::Abstract | T::Interface) {
            return None;
        }
        match self.kind() {
            T::Interface if is_name(next) => Some(self.parse_interface()),
            T::TypeWord if is_name(next) && matches!(self.kind_at(self.pos + 2), T::Eq | T::Lt) => {
                Some(self.parse_type_alias())
            }
            T::Abstract if next == T::Class => {
                let node = self.open(Kind::Other);
                self.parse_class(node, Vec::new(), true);
                Some(node)
            }
            T::Namespace | T::Module
                if (is_name(next) || next == T::String)
                    && matches!(
                        self.kind_at(self.pos + 2),
                        T::LBrace | T::Dot | T::Semi | T::Eof
                    ) =>
            {
                Some(self.parse_module())
            }
            T::Global if next == T::LBrace => {
                let node = self.open(Kind::Other);
                self.advance();
                let body = self.parse_block();
                self.tree.attach(node, body, Role::Child);
                self.close(node);
                Some(node)
            }
            T::Declare
                if matches!(
                    next,
                    T::Function
                        | T::Class
                        | T::Const
                        | T::Let
                        | T::Var
                        | T::Enum
                        | T::Namespace
                        | T::Module
                        | T::Global
                        | T::TypeWord
                        | T::Interface
                        | T::Abstract
                        | T::Async
                        | T::Import
                ) =>
            {
                let node = self.open(Kind::Other);
                self.advance();
                self.declared = self.pos;
                self.parse_statement(node);
                self.close(node);
                Some(node)
            }
            _ => None,
        }
    }

    /// `var`, `let`, `const` со всеми объявлениями через запятую.
    fn parse_declaration(&mut self) -> usize {
        let node = self.open(Kind::Declaration);
        self.advance();
        self.parse_declarators(node, false);
        self.end_statement();
        self.close(node);
        node
    }

    fn parse_declarators(&mut self, node: usize, no_in: bool) {
        loop {
            let item = self.open(Kind::Declarator);
            let name = self.parse_pattern();
            self.tree.attach(item, name, Role::Name);
            self.declarator_tail(item, no_in);
            self.tree.attach(node, item, Role::Child);
            if !self.eat(T::Comma) {
                return;
            }
        }
    }

    /// Тип и начальное значение после имени переменной.
    fn declarator_tail(&mut self, item: usize, no_in: bool) {
        if self.typescript {
            self.eat(T::Bang);
        }
        self.parse_annotation(item);
        if self.eat(T::Eq) {
            let value = self.parse_assign(no_in);
            self.tree.attach(item, value, Role::Value);
        }
        self.close(item);
    }

    /// `(условие)`
    fn parse_condition(&mut self, node: usize) {
        if self.is(T::LParen) {
            let condition = self.parse_parenthesized();
            self.tree.attach(node, condition, Role::Child);
        }
    }

    /// `if … else if … else …`: цепочка читается циклом, а не рекурсией.
    fn parse_if(&mut self) -> usize {
        let node = self.open(Kind::Other);
        let mut current = node;
        loop {
            self.advance();
            self.parse_condition(current);
            self.parse_statement(current);
            if !self.is(T::Else) {
                break;
            }
            let other = self.open(Kind::Other);
            self.advance();
            self.tree.attach(current, other, Role::Child);
            if !self.is(T::If) {
                self.parse_statement(other);
                break;
            }
            current = self.open(Kind::Other);
            self.tree.attach(other, current, Role::Child);
        }
        self.close(node);
        node
    }

    fn parse_for(&mut self) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        self.eat(T::Await);
        if self.is(T::LParen) {
            let close = self.pair();
            self.advance();
            self.for_header(node, close);
            self.leave(close);
        }
        self.parse_statement(node);
        self.close(node);
        node
    }

    fn for_header(&mut self, node: usize, close: usize) {
        let declares = matches!(self.kind(), T::Var | T::Const)
            || (self.is(T::Let)
                && (is_name(self.next()) || matches!(self.next(), T::LBrace | T::LBracket)));
        if declares {
            let declaration = self.open(Kind::Declaration);
            self.advance();
            let item = self.open(Kind::Declarator);
            let name = self.parse_pattern();
            if self.is(T::Of) || self.is(T::In) {
                // У `for…of` узла объявления нет: образец лежит прямо в операторе.
                self.tree.attach(node, name, Role::Child);
                self.advance();
                let right = self.parse_expression(false);
                self.tree.attach(node, right, Role::Child);
                return;
            }
            self.tree.attach(item, name, Role::Name);
            self.declarator_tail(item, true);
            if self.is(T::In) {
                // `for (var i = 0 in x)` — редкость из старых движков.
                self.advance();
                let right = self.parse_expression(false);
                self.tree.attach(node, right, Role::Child);
                return;
            }
            self.tree.attach(declaration, item, Role::Child);
            if self.eat(T::Comma) {
                self.parse_declarators(declaration, true);
            }
            self.close(declaration);
            self.tree.attach(node, declaration, Role::Child);
        } else if !self.is(T::Semi) && !self.at_close(close) {
            let first = self.parse_expression(true);
            self.tree.attach(node, first, Role::Child);
            if self.is(T::Of) || self.is(T::In) {
                self.advance();
                let right = self.parse_expression(false);
                self.tree.attach(node, right, Role::Child);
                return;
            }
        }
        while !self.at_close(close) {
            let before = self.pos;
            self.eat(T::Semi);
            if !self.is(T::Semi) && !self.at_close(close) {
                let part = self.parse_expression(false);
                self.tree.attach(node, part, Role::Child);
            }
            if self.pos == before {
                self.skip_tree();
            }
        }
    }

    fn parse_do(&mut self) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        self.parse_statement(node);
        if self.eat(T::While) {
            self.parse_condition(node);
            self.end_statement();
        }
        self.close(node);
        node
    }

    fn parse_switch(&mut self) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        self.parse_condition(node);
        if !self.is(T::LBrace) {
            self.close(node);
            return node;
        }
        let list = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            let branch = self.open(Kind::Other);
            if self.eat(T::Case) {
                let value = self.parse_expression(false);
                self.tree.attach(branch, value, Role::Child);
            } else {
                self.eat(T::DefaultWord);
            }
            self.eat(T::Colon);
            while !self.at_close(close) && !self.is(T::Case) && !self.is_default_branch() {
                let start = self.pos;
                self.parse_statement(branch);
                if self.pos == start {
                    self.skip_tree();
                }
            }
            self.tree.attach(list, branch, Role::Child);
            if self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.tree.attach(node, list, Role::Child);
        self.close(node);
        node
    }

    fn is_default_branch(&self) -> bool {
        self.is(T::DefaultWord) && self.next() == T::Colon
    }

    fn parse_try(&mut self) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        let body = self.parse_block();
        self.tree.attach(node, body, Role::Child);
        if self.is(T::Catch) {
            let handler = self.open(Kind::Other);
            self.advance();
            if self.is(T::LParen) {
                let parameter = self.parse_parameters();
                self.tree.attach(handler, parameter, Role::Child);
            }
            let block = self.parse_block();
            self.tree.attach(handler, block, Role::Child);
            self.tree.attach(node, handler, Role::Child);
        }
        if self.is(T::Finally) {
            let last = self.open(Kind::Other);
            self.advance();
            let block = self.parse_block();
            self.tree.attach(last, block, Role::Child);
            self.tree.attach(node, last, Role::Child);
        }
        self.end_statement();
        self.close(node);
        node
    }

    fn parse_interface(&mut self) -> usize {
        let node = self.open(Kind::Interface);
        self.advance();
        self.leaf_to(node, Kind::Name, Role::Name);
        self.skip_type_parameters();
        if self.is(T::Extends) {
            let heritage = self.open(Kind::Other);
            self.advance();
            self.parse_type_sequence(heritage);
            self.close(heritage);
            self.tree.attach(node, heritage, Role::Heritage);
        }
        if self.is(T::LBrace) {
            let body = self.parse_object_type();
            self.tree.attach(node, body, Role::Body);
        }
        self.close(node);
        node
    }

    fn parse_type_alias(&mut self) -> usize {
        let node = self.open(Kind::TypeAlias);
        self.advance();
        self.leaf_to(node, Kind::Name, Role::Name);
        self.skip_type_parameters();
        if self.flow {
            // `opaque type A: B = C;`.
            self.parse_annotation(node);
        }
        if self.eat(T::Eq) {
            let value = self.parse_type();
            self.tree.attach(node, value, Role::Value);
        }
        if !self.eat(T::Semi) {
            self.end_declaration(false);
        }
        self.close(node);
        node
    }

    /// `namespace A.B {…}`, `module 'x' {…}`
    fn parse_module(&mut self) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        self.advance();
        while self.eat(T::Dot) {
            self.advance();
        }
        if self.is(T::LBrace) {
            let body = self.parse_block();
            self.tree.attach(node, body, Role::Child);
        }
        self.end_statement();
        self.close(node);
        node
    }

    fn parse_enum(&mut self) -> usize {
        let node = self.open(Kind::EnumClass);
        self.eat(T::Const);
        self.advance();
        if is_name(self.kind()) {
            self.leaf_to(node, Kind::Name, Role::Name);
        }
        if self.is(T::LBrace) {
            let body = self.parse_object();
            self.tree.attach(node, body, Role::Body);
        }
        self.close(node);
        node
    }

    /// `export …` в узел `node`, который открыт перед декораторами.
    fn parse_export(&mut self, node: usize, decorators: Vec<usize>) -> usize {
        self.set_kind(node, Kind::Export);
        for decorator in decorators {
            self.tree.attach(node, decorator, Role::Child);
        }
        self.advance();
        let next = self.next();
        self.typed = self.typed || (!self.typescript && self.is(T::TypeWord));
        match self.kind() {
            T::DefaultWord => {
                self.advance();
                self.export_default(node);
            }
            T::Star | T::LBrace => self.export_list(node),
            T::TypeWord if self.typescript && matches!(next, T::LBrace | T::Star) => {
                self.advance();
                self.export_list(node);
            }
            T::Eq if self.typescript => {
                self.advance();
                let value = self.parse_expression(false);
                self.tree.attach(node, value, Role::Child);
                self.end_statement();
            }
            T::As if self.typescript && next == T::Namespace => {
                self.advance();
                self.advance();
                self.advance();
                self.end_statement();
            }
            _ => {
                self.exported = self.pos;
                self.parse_statement(node);
            }
        }
        self.close(node);
        node
    }

    fn export_default(&mut self, node: usize) {
        let next = self.next();
        let child = match self.kind() {
            T::Function => self.parse_function(true),
            T::Ident if self.flow && self.is_component() => self.parse_function(true),
            T::Async if next == T::Function && !self.newline_at(self.pos + 1) => {
                self.parse_function(true)
            }
            T::Class | T::At => {
                let class = self.open(Kind::Other);
                let decorators = self.parse_decorators();
                self.parse_class(class, decorators, true);
                class
            }
            T::Abstract if next == T::Class => {
                let class = self.open(Kind::Other);
                self.parse_class(class, Vec::new(), true);
                class
            }
            T::Interface if self.typescript && is_name(next) => self.parse_interface(),
            _ => {
                let value = self.parse_expression(false);
                self.end_statement();
                value
            }
        };
        self.tree.attach(node, child, Role::Child);
    }

    /// `* as x from 'm'`, `{a, b as c} from 'm'`: повторный экспорт подключает модуль, как
    /// импорт. Без `from` в индекс ничего не идёт.
    fn export_list(&mut self, node: usize) {
        let clause = self.open(Kind::ImportClause);
        if self.is(T::Star) {
            let item = self.open(Kind::ImportNamespace);
            self.advance();
            if self.eat(T::As) && (is_word(self.kind()) || self.is(T::String)) {
                self.leaf_to(item, Kind::Name, Role::Alias);
            }
            self.close(item);
            self.tree.attach(clause, item, Role::Child);
        } else {
            self.import_list(clause);
        }
        self.close(clause);
        self.tree.attach(node, clause, Role::Value);
        if self.is(T::From) && self.next() == T::String {
            self.advance();
            self.leaf_to(node, Kind::Other, Role::Source);
            self.import_attributes();
        }
        self.end_statement();
    }

    /// `with {type: 'json'}`
    fn import_attributes(&mut self) {
        let word = self.is(T::With) || (self.is(T::Ident) && !self.newline());
        if word && self.next() == T::LBrace {
            self.advance();
            self.skip_tree();
        }
    }

    fn parse_import(&mut self) -> usize {
        let node = self.open(Kind::Import);
        self.advance();
        let next = self.next();
        self.typed = self.typed
            || (!self.typescript
                && (self.is(T::TypeWord) || self.is(T::Typeof))
                && (matches!(next, T::LBrace | T::Star)
                    || (is_name(next) && self.kind_at(self.pos + 2) == T::From)));
        if self.typescript && (self.is(T::TypeWord) || self.is(T::Typeof)) {
            // `import type X from` — но не `import type from 'm'`.
            let default_name = next == T::From && self.kind_at(self.pos + 2) == T::String;
            if matches!(next, T::LBrace | T::Star) || (is_name(next) && !default_name) {
                self.advance();
            }
        }
        if self.import_phase() {
            self.advance();
        }
        if self.is(T::String) {
            self.leaf_to(node, Kind::Other, Role::Source);
        } else if self.typescript && is_name(self.kind()) && self.next() == T::Eq {
            self.import_equals(node);
        } else {
            let clause = self.open(Kind::ImportClause);
            self.import_clause(clause);
            self.close(clause);
            self.tree.attach(node, clause, Role::Child);
            if self.eat(T::From) && self.is(T::String) {
                self.leaf_to(node, Kind::Other, Role::Source);
            }
        }
        self.import_attributes();
        self.end_statement();
        self.close(node);
        node
    }

    /// `import defer * as x from 'm'` и `import source x from 'm'` — но не `import defer from 'm'`.
    fn import_phase(&self) -> bool {
        let next = self.next();
        let word = match self.tokens.get(self.pos) {
            Some(token) if token.kind == T::Ident => slice(self.source, token.start, token.end),
            _ => return false,
        };
        match word {
            "defer" => next == T::Star,
            "source" => {
                is_name(next) && (next != T::From || self.kind_at(self.pos + 2) != T::String)
            }
            _ => false,
        }
    }

    /// `import x = require('m')` — импорт с именем, `import x = A.B` — псевдоним.
    fn import_equals(&mut self, node: usize) {
        let required = self.kind_at(self.pos + 3) == T::LParen;
        let role = if required { Role::Name } else { Role::Alias };
        self.leaf_to(node, Kind::Name, role);
        self.advance();
        if required {
            self.advance();
            let close = self.pair();
            self.advance();
            if self.is(T::String) {
                self.leaf_to(node, Kind::Other, Role::Source);
            }
            self.leave(close);
            return;
        }
        self.set_kind(node, Kind::ImportAlias);
        let target = self.open(Kind::Name);
        if is_name(self.kind()) {
            self.advance();
            while self.is(T::Dot) && is_word(self.next()) {
                self.advance();
                self.advance();
            }
        }
        self.close(target);
        self.tree.attach(node, target, Role::Value);
    }

    fn import_clause(&mut self, clause: usize) {
        loop {
            match self.kind() {
                T::Star => {
                    let item = self.open(Kind::ImportNamespace);
                    self.advance();
                    self.eat(T::As);
                    if is_name(self.kind()) {
                        self.leaf_to(item, Kind::Name, Role::Alias);
                    }
                    self.close(item);
                    self.tree.attach(clause, item, Role::Child);
                }
                T::LBrace => self.import_list(clause),
                other if is_name(other) => self.leaf_to(clause, Kind::ImportDefault, Role::Child),
                _ => return,
            }
            if !self.eat(T::Comma) {
                return;
            }
        }
    }

    /// `{a, b as c, type D}` в импорте и в повторном экспорте.
    fn import_list(&mut self, clause: usize) {
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            if self.typescript && (self.is(T::TypeWord) || self.is(T::Typeof)) {
                let next = self.next();
                // `type as x` — это имя `type`, а не тип `as`.
                if (is_word(next) && next != T::As) || next == T::String {
                    self.advance();
                }
            }
            if is_word(self.kind()) || self.is(T::String) {
                let item = self.open(Kind::ImportSpecifier);
                self.leaf_to(item, Kind::Name, Role::Name);
                if self.eat(T::As) && (is_word(self.kind()) || self.is(T::String)) {
                    self.leaf_to(item, Kind::Name, Role::Alias);
                }
                self.close(item);
                self.tree.attach(clause, item, Role::Child);
            }
            if !self.eat(T::Comma) && self.pos == before {
                self.skip_tree();
            }
        }
        if close != NONE {
            self.leave(close);
        }
    }
}
