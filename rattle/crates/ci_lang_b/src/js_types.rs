//! Разбор JavaScript и TypeScript: общее состояние и типы TypeScript.

use crate::js_lexer::{Comment, Lexed, T, Token, is_name, is_word};
use crate::js_semicolon::semicolon_end;
use crate::tree::{Kind, NONE, Role, Tree};

/// Предел вложенности разбора. Глубже скобки пропускаются целиком: рекурсия
/// без предела на чужом вводе переполнила бы стек.
const MAX_NESTING: usize = 200;

#[derive(Debug, Clone, Default)]
pub struct Parser<'a> {
    pub source: &'a str,
    pub tokens: Vec<Token>,
    pub comments: Vec<Comment>,
    pub pos: usize,
    pub depth: usize,
    /// Часть файла пропущена, потому что вложена слишком глубоко.
    pub too_deep: bool,
    pub tree: Tree,
    pub typescript: bool,
    /// JavaScript с типами Flow: типы читаются как в TypeScript, а границы объявлений —
    /// как в JavaScript.
    pub flow: bool,
    /// В JavaScript встретилась запись, которая бывает только у типов: `f(a: T): R {`.
    pub typed: bool,
    /// Flow: читается тип результата стрелки, `=>` после него начинает её тело.
    pub result: bool,
    /// Пары угловых скобок в аргументах типа: `NONE` — ещё не искали,
    /// `NOT_ANGLE` — это знак «меньше».
    pub angles: Vec<usize>,
    /// Пробный разбор: содержимое скобок пропускается, узлы потом отбрасываются.
    pub probe: bool,
    /// Номер токена, с которого начинается средняя часть `a ? b : c`.
    pub consequence: usize,
    /// Сколько токенов уже потрачено на пробы неясных стрелок.
    pub trials: usize,
    /// Невидимая точка с запятой: номер следующего токена и место, где она встала.
    pub semicolon: (usize, usize),
    /// Токен, с которого начинается объявление сразу после `export`: здесь
    /// грамматика уже не ждёт выражения.
    pub exported: usize,
    /// То же после `declare`.
    pub declared: usize,
}

const NOT_ANGLE: usize = usize::MAX - 1;

impl<'a> Parser<'a> {
    pub fn new(source: &'a str, lexed: Lexed, typescript: bool, flow: bool) -> Parser<'a> {
        let mut angles = Vec::new();
        if typescript {
            angles.resize(lexed.tokens.len(), NONE);
        }
        Parser {
            source,
            tokens: lexed.tokens,
            comments: lexed.comments,
            pos: 0,
            depth: 0,
            too_deep: false,
            tree: Tree::default(),
            typescript,
            flow,
            typed: false,
            result: false,
            angles,
            probe: false,
            consequence: NONE,
            trials: 0,
            semicolon: (NONE, 0),
            exported: NONE,
            declared: NONE,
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

    /// Начинается ли токен `at` с новой строки. Конец файла — тоже.
    pub fn newline_at(&self, at: usize) -> bool {
        match self.tokens.get(at) {
            Some(token) => token.newline,
            None => true,
        }
    }

    pub fn newline(&self) -> bool {
        self.newline_at(self.pos)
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
        if self.semicolon.0 == self.pos {
            return self.semicolon.1;
        }
        match self.tokens.get(self.pos - 1) {
            Some(token) => token.end,
            None => 0,
        }
    }

    /// Ставит невидимую точку с запятой после объявления, если ей здесь место.
    pub fn end_declaration(&mut self, operator: bool) {
        if !self.probe {
            let strict = self.typescript && !self.flow;
            let end = semicolon_end(self.source, self.last_offset(), strict, operator);
            self.semicolon = (self.pos, end);
            self.take_comment(end);
        }
    }

    /// Комментарий, который начался до `end`, ушёл в хвост прочитанного оператора
    /// и к следующему уже не относится.
    fn take_comment(&mut self, end: usize) {
        let comment = match self.tokens.get(self.pos) {
            Some(token) => token.comment,
            None => return,
        };
        if matches!(self.comments.get(comment), Some(found) if found.start < end) {
            self.tokens[self.pos].comment = NONE;
        }
    }

    /// Точка с запятой после обычного оператора: своя или невидимая.
    pub fn end_statement(&mut self) {
        let commented = matches!(self.tokens.get(self.pos), Some(token) if token.comment != NONE);
        let strict = self.typescript && !self.flow;
        if !self.eat(T::Semi) && strict && commented && !self.probe {
            let end = semicolon_end(self.source, self.last_offset(), true, true);
            self.take_comment(end);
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

    /// Читает ребёнка-лист и приписывает его к `parent`.
    pub fn leaf_to(&mut self, parent: usize, kind: Kind, role: Role) {
        let node = self.leaf(kind);
        self.tree.attach(parent, node, role);
    }

    pub fn set_kind(&mut self, node: usize, kind: Kind) {
        if let Some(found) = self.tree.nodes.get_mut(node) {
            found.kind = kind;
        }
    }

    pub fn pair_at(&self, at: usize) -> usize {
        match self.tokens.get(at) {
            Some(token) => token.pair,
            None => NONE,
        }
    }

    pub fn pair(&self) -> usize {
        self.pair_at(self.pos)
    }

    pub fn is_closer(kind: T) -> bool {
        matches!(
            kind,
            T::RParen
                | T::RBracket
                | T::RBrace
                | T::TemplateEnd
                | T::JsxEnd
                | T::JsxSelfEnd
                | T::JsxCloseOpen
        )
    }

    /// Кончилась ли группа, закрытая токеном `close`. У незакрытой группы конец —
    /// скобка объемлющей группы или конец файла; непарные закрывающие не в счёт.
    pub fn at_close(&mut self, close: usize) -> bool {
        if close != NONE {
            return self.pos >= close;
        }
        while let Some(token) = self.tokens.get(self.pos) {
            if !Parser::is_closer(token.kind) {
                return false;
            }
            if token.pair != NONE {
                return true;
            }
            self.pos += 1;
        }
        true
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
            Some(token) => token.pair,
            None => return,
        };
        self.pos = if pair != NONE && pair > self.pos {
            pair + 1
        } else {
            self.pos + 1
        };
    }

    /// Парная `>` к `<` в `at`, если между ними аргументы типа. Каждая `<`
    /// просматривается один раз: неудача относится и ко всем ещё не закрытым.
    pub fn angle_pair(&mut self, at: usize) -> Option<usize> {
        match self.angles.get(at) {
            Some(&NOT_ANGLE) | None => return None,
            Some(&NONE) => {}
            Some(&found) => return Some(found),
        }
        let mut open: Vec<usize> = Vec::new();
        let mut i = at;
        loop {
            let kind = self.kind_at(i);
            match kind {
                T::Lt => open.push(i),
                T::Gt => {
                    if let Some(first) = open.pop() {
                        self.angles[first] = i;
                    }
                    if open.is_empty() {
                        return Some(i);
                    }
                }
                T::LParen | T::LBracket | T::LBrace | T::TemplateStart => {
                    let pair = self.pair_at(i);
                    if pair == NONE {
                        break;
                    }
                    i = pair;
                }
                T::Dot
                | T::Comma
                | T::Or
                | T::And
                | T::String
                | T::Number
                | T::Arrow
                | T::Question
                | T::Colon
                | T::Spread
                | T::Minus
                | T::Eq
                | T::Extends
                | T::Typeof
                | T::Void
                | T::This
                | T::New
                | T::Constant
                | T::Const
                | T::Import
                | T::In
                | T::Star
                | T::Private => {}
                // Flow: `<+T, -K>`.
                T::Plus if self.flow => {}
                other if is_name(other) => {}
                // `typeof import('m').default`: за точкой именем бывает и слово языка.
                other if is_word(other) && i > 0 && self.kind_at(i - 1) == T::Dot => {}
                _ => break,
            }
            i += 1;
        }
        for &first in &open {
            self.angles[first] = NOT_ANGLE;
        }
        None
    }

    /// Пропускает `<…>` параметров типа, если они здесь есть.
    pub fn skip_type_parameters(&mut self) {
        if self.typescript && self.is(T::Lt) {
            match self.angle_pair(self.pos) {
                Some(end) => self.pos = end + 1,
                None => self.advance(),
            }
        }
    }

    /// `<A, B>` в позиции типа: разбирается, потому что внутри бывают вызовы.
    fn type_arguments(&mut self, node: usize) {
        let end = match self.angle_pair(self.pos) {
            Some(end) => end,
            None => {
                self.advance();
                return;
            }
        };
        self.advance();
        let result = self.result;
        self.result = false;
        while self.pos < end {
            let before = self.pos;
            let item = self.parse_type();
            self.tree.attach(node, item, Role::Child);
            if !self.eat(T::Comma) && self.pos == before {
                self.skip_tree();
            }
        }
        self.result = result;
        if self.pos <= end {
            self.pos = end + 1;
        }
    }

    /// Аннотация `: Тип`, если она есть.
    pub fn parse_annotation(&mut self, node: usize) {
        self.notice_type();
        if self.typescript && self.eat(T::Colon) {
            let target = self.parse_type();
            self.tree.attach(node, target, Role::Child);
        }
    }

    /// Двоеточие там, где в JavaScript его не бывает, а с типами стоит аннотация.
    pub fn notice_type(&mut self) {
        self.typed = self.typed || (!self.typescript && self.is(T::Colon));
    }

    /// Тип результата после `)`: обычный тип, `x is T` или `asserts x is T`.
    /// Узел начинается с двоеточия, обход потом его обрежет.
    pub fn parse_return_type(&mut self, node: usize) {
        self.notice_type();
        if !self.typescript || !self.is(T::Colon) {
            return;
        }
        let result = self.open(Kind::Other);
        self.advance();
        let inner = self.parse_predicate();
        if self.flow && self.is(T::Slash) && self.next() == T::Ident {
            // `f(x: mixed): boolean %checks {`.
            self.advance();
            self.advance();
            if self.is(T::LParen) {
                self.skip_tree();
            }
        }
        self.tree.attach(result, inner, Role::Child);
        self.close(result);
        self.tree.attach(node, result, Role::ReturnType);
    }

    fn parse_predicate(&mut self) -> usize {
        let node = self.open(Kind::Other);
        let next = self.next();
        if self.is(T::Asserts)
            && (is_name(next) || next == T::This)
            && !self.newline_at(self.pos + 1)
        {
            self.advance();
        }
        if (is_name(self.kind()) || self.is(T::This)) && self.next() == T::Is {
            self.advance();
            self.advance();
        }
        let target = self.parse_type();
        self.tree.attach(node, target, Role::Child);
        self.close(node);
        node
    }

    /// Тип целиком. Ветки условного типа читаются циклом.
    pub fn parse_type(&mut self) -> usize {
        let node = self.open(Kind::Other);
        if self.nested_too_deep() {
            if !self.at_type_end() {
                self.skip_tree();
            }
            self.close(node);
            return node;
        }
        self.depth += 1;
        loop {
            self.union_type(node);
            if !self.is(T::Extends) {
                break;
            }
            // `A extends B ? C : D`
            self.advance();
            self.union_type(node);
            if !self.eat(T::Question) {
                break;
            }
            let yes = self.parse_type();
            self.tree.attach(node, yes, Role::Child);
            if !self.eat(T::Colon) {
                break;
            }
        }
        self.depth -= 1;
        self.close(node);
        node
    }

    fn at_type_end(&self) -> bool {
        matches!(
            self.kind(),
            T::Eof
                | T::Comma
                | T::Semi
                | T::Eq
                | T::Gt
                | T::Arrow
                | T::RParen
                | T::RBracket
                | T::RBrace
                | T::Colon
                | T::Question
        )
    }

    fn union_type(&mut self, node: usize) {
        if self.is(T::Or) || self.is(T::And) {
            self.advance();
        }
        loop {
            let member = self.unary_type();
            self.tree.attach(node, member, Role::Child);
            if self.is(T::Or) || self.is(T::And) {
                self.advance();
                continue;
            }
            return;
        }
    }

    /// Приставки, основа и суффиксы `[]`, `[K]`.
    fn unary_type(&mut self) -> usize {
        let node = self.open(Kind::Other);
        loop {
            let next = self.next();
            let prefix = match self.kind() {
                T::Keyof | T::Unique | T::Readonly | T::Infer => {
                    !matches!(
                        next,
                        T::Eof
                            | T::Comma
                            | T::Semi
                            | T::Eq
                            | T::Gt
                            | T::Arrow
                            | T::RParen
                            | T::RBracket
                            | T::RBrace
                            | T::Colon
                            | T::Question
                            | T::Dot
                            | T::Lt
                            | T::Or
                            | T::And
                            | T::Extends
                    ) && !(next == T::LBracket && self.is(T::Infer))
                }
                T::Abstract => next == T::New,
                T::Question | T::Star => true,
                T::Coalesce => self.flow,
                _ => false,
            };
            if !prefix {
                break;
            }
            let infer = self.is(T::Infer);
            self.advance();
            if infer {
                self.advance();
                // `infer U extends X`: граница, а не новое условие.
                if !self.nested_too_deep() && self.eat(T::Extends) {
                    self.depth += 1;
                    self.union_type(node);
                    self.depth -= 1;
                }
                self.close(node);
                return node;
            }
        }
        self.primary_type(node);
        while self.is(T::LBracket) && !self.newline() {
            let close = self.pair();
            self.advance();
            if !self.at_close(close) {
                let index = self.parse_type();
                self.tree.attach(node, index, Role::Child);
            }
            self.leave(close);
        }
        if self.flow && !self.result && !self.nested_too_deep() && self.eat(T::Arrow) {
            // Flow: `string => void`.
            self.depth += 1;
            let result = self.parse_type();
            self.depth -= 1;
            self.tree.attach(node, result, Role::Child);
        }
        self.close(node);
        node
    }

    fn primary_type(&mut self, node: usize) {
        match self.kind() {
            T::LParen | T::Lt => self.paren_type(node),
            T::New => {
                self.advance();
                self.paren_type(node);
            }
            T::LBrace => {
                if self.probe {
                    self.skip_tree();
                } else {
                    let object = self.parse_object_type();
                    self.tree.attach(node, object, Role::Child);
                }
            }
            T::LBracket => self.tuple_type(node),
            T::Minus | T::Plus => {
                self.advance();
                self.eat(T::Number);
            }
            T::String | T::Number | T::Constant | T::Void | T::TemplateStart | T::Const => {
                self.skip_tree()
            }
            T::Typeof => {
                self.advance();
                self.type_query(node);
            }
            T::Import => self.type_query(node),
            T::This => self.advance(),
            other if is_name(other) => {
                self.advance();
                while self.is(T::Dot) && is_word(self.next()) {
                    self.advance();
                    self.advance();
                }
                if self.is(T::Lt) {
                    self.type_arguments(node);
                }
                if self.flow && self.is(T::LParen) && !self.newline() {
                    // Flow: `component(...props: A) renders B`.
                    self.skip_tree();
                    if self.is(T::Ident) && !self.newline() && !self.nested_too_deep() {
                        self.advance();
                        // `renders? B`, `renders* B`.
                        if matches!(self.kind(), T::Question | T::Star) {
                            self.advance();
                        }
                        self.depth += 1;
                        self.primary_type(node);
                        self.depth -= 1;
                    }
                }
            }
            _ => {}
        }
    }

    /// Похоже ли содержимое скобки `open` на параметры. `(() => void) => {}` после
    /// двоеточия — это тип в скобках и тело стрелки, а не тип-функция.
    fn starts_parameters(&self, open: usize) -> bool {
        let first = self.kind_at(open + 1);
        let after = match first {
            T::RParen | T::Spread | T::This | T::At => return true,
            T::LBrace | T::LBracket => {
                let pair = self.pair_at(open + 1);
                if pair == NONE {
                    return true;
                }
                pair + 1
            }
            other if is_name(other) => open + 2,
            _ => return false,
        };
        matches!(
            self.kind_at(after),
            T::Colon | T::Comma | T::RParen | T::Question | T::Eq
        )
    }

    /// `(A)`, `(a: A) => B`, `<T>(a: T) => B`.
    fn paren_type(&mut self, node: usize) {
        self.skip_type_parameters();
        if !self.is(T::LParen) {
            return;
        }
        let close = self.pair();
        // В Flow имена параметров не обязательны, `(?A, B) => C`, зато тип-функция без скобок
        // не бывает типом результата стрелки.
        let listed = if self.flow {
            !self.result
        } else {
            self.starts_parameters(self.pos)
        };
        let function = close != NONE && self.kind_at(close + 1) == T::Arrow && listed;
        if self.probe || (function && self.flow) {
            self.skip_tree();
        } else if function {
            let parameters = self.parse_parameters();
            self.tree.attach(node, parameters, Role::Child);
        } else {
            self.advance();
            let result = self.result;
            self.result = false;
            if !self.at_close(close) {
                let inner = self.parse_type();
                self.tree.attach(node, inner, Role::Child);
            }
            self.result = result;
            self.leave(close);
        }
        if function && self.eat(T::Arrow) {
            let result = self.parse_predicate();
            self.tree.attach(node, result, Role::Child);
        }
    }

    fn tuple_type(&mut self, node: usize) {
        if self.probe {
            self.skip_tree();
            return;
        }
        let close = self.pair();
        self.advance();
        let result = self.result;
        self.result = false;
        while !self.at_close(close) {
            let before = self.pos;
            self.eat(T::Spread);
            // Метка: `[start: number, end?: number]`.
            if is_word(self.kind()) {
                if self.next() == T::Colon {
                    self.advance();
                    self.advance();
                } else if self.next() == T::Question && self.kind_at(self.pos + 2) == T::Colon {
                    self.advance();
                    self.advance();
                    self.advance();
                }
            }
            let item = self.parse_type();
            self.tree.attach(node, item, Role::Child);
            self.eat(T::Question);
            if !self.eat(T::Comma) && self.pos == before {
                self.skip_tree();
            }
        }
        self.result = result;
        self.leave(close);
    }

    /// `typeof a.b[0]<T>`, `import('x').Y<T>`. Вызов `import('x')` в типе
    /// tree-sitter считает обычным вызовом, и оригинал кладёт его в граф.
    fn type_query(&mut self, node: usize) {
        let mut value = self.leaf(Kind::Name);
        loop {
            match self.kind() {
                T::Dot | T::OptionalDot if is_word(self.next()) || self.next() == T::Private => {
                    self.advance();
                    let property = self.leaf(Kind::Name);
                    value = self.wrap(Kind::Member, value, Role::Child);
                    self.tree.attach(value, property, Role::Name);
                }
                T::LParen => {
                    let arguments = self.parse_arguments();
                    value = self.wrap(Kind::Call, value, Role::Callee);
                    self.tree.attach(value, arguments, Role::Child);
                }
                T::LBracket if !self.newline() && self.pair() != self.pos + 1 => {
                    self.skip_tree();
                    value = self.wrap(Kind::Other, value, Role::Child);
                }
                T::Lt => {
                    self.tree.attach(node, value, Role::Child);
                    self.type_arguments(node);
                    return;
                }
                _ => break,
            }
        }
        self.tree.attach(node, value, Role::Child);
    }

    /// `{ … }` типа-объекта, он же тело интерфейса.
    pub fn parse_object_type(&mut self) -> usize {
        let node = self.open(Kind::Block);
        if self.nested_too_deep() {
            self.skip_tree();
            self.close(node);
            return node;
        }
        self.depth += 1;
        let close = self.pair();
        self.advance();
        let result = self.result;
        self.result = false;
        while !self.at_close(close) {
            let before = self.pos;
            if !self.eat(T::Comma) && !self.eat(T::Semi) {
                self.type_member(node);
            }
            if self.pos == before {
                self.skip_tree();
            }
        }
        self.result = result;
        self.leave(close);
        self.depth -= 1;
        self.close(node);
        node
    }

    /// Модификатор ли текущее слово: за ним должно идти имя члена.
    pub fn is_modifier(&self) -> bool {
        !matches!(
            self.next(),
            T::LParen
                | T::Lt
                | T::Eq
                | T::Semi
                | T::Colon
                | T::Question
                | T::Bang
                | T::Comma
                | T::RBrace
                | T::Eof
        )
    }

    /// То же для члена класса или интерфейса: слово в конце строки — уже поле,
    /// если дальше не `*` (в JavaScript — и не `[`). Исключения — `abstract` и
    /// `static get` в JavaScript: их грамматика именем поля здесь не считает.
    pub fn is_member_modifier(&self) -> bool {
        if !self.is_modifier() || !self.newline_at(self.pos + 1) {
            return self.is_modifier();
        }
        let next = self.next();
        if self.typescript && !self.flow {
            return next == T::Star || self.is(T::Abstract);
        }
        let commented =
            matches!(self.tokens.get(self.pos + 1), Some(token) if token.comment != NONE);
        let after_static = self.pos > 0 && self.kind_at(self.pos - 1) == T::Static;
        next == T::LBracket
            || (!commented && (next == T::Star || (self.is(T::Get) && after_static)))
    }

    /// Перевод строки после первого слова оператора (`let`, `type`, `async`)
    /// делает его выражением. После `export` и `declare` выбора уже нет.
    pub fn word_ends_statement(&self) -> bool {
        self.newline_at(self.pos + 1) && self.pos != self.exported && self.pos != self.declared
    }

    fn type_member(&mut self, parent: usize) {
        let node = self.open(Kind::Other);
        let mut marked = false;
        while matches!(
            self.kind(),
            T::Public
                | T::Private_
                | T::Protected
                | T::Static
                | T::Override
                | T::Readonly
                | T::Async
                | T::Get
                | T::Set
                | T::Star
                | T::Abstract
                | T::Plus
                | T::Minus
        ) && self.is_member_modifier()
        {
            marked = marked || self.is(T::Async);
            self.advance();
        }
        match self.kind() {
            // Сигнатура вызова или конструктора: имени нет.
            T::LParen | T::Lt => {
                self.parse_signature(node);
                self.close(node);
                self.tree.attach(parent, node, Role::Child);
                return;
            }
            T::New if matches!(self.next(), T::LParen | T::Lt) => {
                self.advance();
                self.parse_signature(node);
                self.close(node);
                self.tree.attach(parent, node, Role::Child);
                return;
            }
            T::LBracket if self.is_index_signature() => {
                self.index_signature(node);
                self.close(node);
                self.tree.attach(parent, node, Role::Child);
                return;
            }
            _ => {}
        }
        if !self.parse_member_name(node) {
            return;
        }
        self.eat(T::Question);
        if self.is(T::LParen) || self.is(T::Lt) {
            // Метод в описании типа Flow — не функция: в JavaScript у неё есть тело.
            if !self.flow {
                self.set_kind(node, Kind::Method);
            }
            self.tree.nodes[node].is_async = marked;
            self.parse_signature(node);
        } else {
            self.parse_annotation(node);
        }
        self.close(node);
        self.tree.attach(parent, node, Role::Child);
    }

    /// `[key: string]: T`, `[K in keyof T as X]?: Y`.
    pub fn is_index_signature(&self) -> bool {
        self.typescript
            && self.is(T::LBracket)
            && is_name(self.next())
            && matches!(self.kind_at(self.pos + 2), T::Colon | T::In)
    }

    pub fn index_signature(&mut self, node: usize) {
        let close = self.pair();
        self.advance();
        self.advance();
        self.advance();
        let target = self.parse_type();
        self.tree.attach(node, target, Role::Child);
        if self.eat(T::As) {
            let renamed = self.parse_type();
            self.tree.attach(node, renamed, Role::Child);
        }
        self.leave(close);
        while matches!(self.kind(), T::Question | T::Plus | T::Minus) {
            self.advance();
        }
        self.parse_annotation(node);
    }

    /// Параметры и тип результата; параметры типа пропускаются.
    pub fn parse_signature(&mut self, node: usize) {
        self.skip_type_parameters();
        if self.is(T::LParen) {
            let parameters = self.parse_parameters();
            self.tree.attach(node, parameters, Role::Parameters);
        }
        self.parse_return_type(node);
    }
}
