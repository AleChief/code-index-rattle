//! Разбор JavaScript и TypeScript: выражения и JSX.

use crate::js_lexer::{T, is_name, is_word};
use crate::js_types::Parser;
use crate::tree::{Kind, NONE, Role};

/// Приоритет двоичной операции; чем больше, тем крепче связывает.
fn precedence(kind: T) -> usize {
    match kind {
        T::Coalesce => 1,
        T::OrOr => 2,
        T::AndAnd => 3,
        T::Or => 4,
        T::Caret => 5,
        T::And => 6,
        T::EqEq => 7,
        T::Lt | T::LtEq | T::Instanceof | T::In => 8,
        T::Shl => 9,
        T::Plus | T::Minus => 10,
        T::Star | T::Slash => 11,
        T::StarStar => POWER,
        _ => 0,
    }
}

const RELATION: usize = 8;
const POWER: usize = 12;
/// Общий запас токенов на пробы в `parse_consequence`.
const MAX_TRIALS: usize = 100_000;

/// Прочитанная, но ещё не свёрнутая часть выражения.
#[derive(Debug, Clone, Copy)]
enum Pending {
    Binary(usize),
    Unary(usize),
    Await(usize),
    /// `<Тип>` перед операндом.
    Assertion(usize),
}

/// Что стоит дальше и потому требует свернуть стек.
#[derive(Debug, Clone, Copy)]
enum Reduce {
    Operator(usize),
    NonNull,
    TypeArguments,
}

impl Parser<'_> {
    /// Конец выражения: дальше оператор не продолжается.
    fn ends_expression(kind: T) -> bool {
        Parser::is_closer(kind)
            || matches!(
                kind,
                T::Eof | T::Comma | T::Semi | T::Colon | T::Eq | T::Arrow
            )
    }

    /// Выражение, возможно со знаком «запятая».
    pub fn parse_expression(&mut self, no_in: bool) -> usize {
        let first = self.parse_assign(no_in);
        if !self.is(T::Comma) {
            return first;
        }
        let node = self.wrap(Kind::Other, first, Role::Child);
        while self.eat(T::Comma) {
            let item = self.parse_assign(no_in);
            self.tree.attach(node, item, Role::Child);
        }
        self.close(node);
        node
    }

    /// Выражение без запятой: стрелка, `yield`, условие или присваивание.
    /// Цепочка `a = b = c` читается циклом.
    pub fn parse_assign(&mut self, no_in: bool) -> usize {
        if self.nested_too_deep() {
            return self.skip_deep();
        }
        self.depth += 1;
        let mut lefts: Vec<usize> = Vec::new();
        let mut result;
        loop {
            let arrow = self.parse_arrow(no_in);
            if arrow.is_none() && self.is(T::Yield) {
                result = self.parse_yield(no_in);
                break;
            }
            result = self.parse_conditional(arrow, no_in);
            let length = self.assign_length();
            if length == 0 {
                break;
            }
            self.pos += length;
            lefts.push(result);
        }
        while let Some(left) = lefts.pop() {
            let node = self.wrap(Kind::Other, left, Role::Child);
            self.tree.attach(node, result, Role::Child);
            result = node;
        }
        self.depth -= 1;
        result
    }

    /// Слишком глубоко: группа скобок становится одним пустым узлом.
    fn skip_deep(&mut self) -> usize {
        let node = self.open(Kind::Other);
        if !Parser::ends_expression(self.kind()) {
            self.skip_tree();
        }
        self.close(node);
        node
    }

    /// Число токенов присваивания: `=`, `+=`, `>>=`; 0 — это не оно.
    fn assign_length(&self) -> usize {
        match self.kind() {
            T::Eq | T::AssignOp => 1,
            T::Gt => {
                let count = self.glued_gt();
                if count > 1 && self.equals_after(count) {
                    count + 1
                } else {
                    0
                }
            }
            _ => 0,
        }
    }

    /// Стоит ли токен `at` вплотную к предыдущему.
    fn glued(&self, at: usize) -> bool {
        if at == 0 {
            return false;
        }
        match (self.tokens.get(at - 1), self.tokens.get(at)) {
            (Some(before), Some(this)) => before.end == this.start,
            _ => false,
        }
    }

    /// Сколько знаков `>` стоит подряд вплотную (не больше трёх).
    fn glued_gt(&self) -> usize {
        let mut count = 1;
        while count < 3 && self.kind_at(self.pos + count) == T::Gt && self.glued(self.pos + count) {
            count += 1;
        }
        count
    }

    /// Стоит ли `=` вплотную за `count` знаками `>`.
    fn equals_after(&self, count: usize) -> bool {
        self.kind_at(self.pos + count) == T::Eq && self.glued(self.pos + count)
    }

    fn parse_yield(&mut self, no_in: bool) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        let star = self.eat(T::Star);
        if star
            || (!self.newline() && !Parser::ends_expression(self.kind()) && !self.is(T::Question))
        {
            let value = self.parse_assign(no_in);
            self.tree.attach(node, value, Role::Child);
        }
        self.close(node);
        node
    }

    /// Стрелочная функция, если она начинается здесь.
    fn parse_arrow(&mut self, no_in: bool) -> Option<usize> {
        let start = self.pos;
        let mut at = start;
        let next = self.kind_at(at + 1);
        // Перед скобкой невидимая точка с запятой не встаёт, перед именем — встаёт.
        let marked = self.is(T::Async)
            && next != T::Arrow
            && (!self.newline_at(at + 1) || matches!(next, T::LParen | T::Lt));
        if marked {
            at += 1;
        }
        let kind = self.kind_at(at);
        let single = is_name(kind) && self.kind_at(at + 1) == T::Arrow;
        if !single {
            let mut paren = at;
            if kind == T::Lt && self.typescript {
                match self.angle_pair(at) {
                    Some(end) => paren = end + 1,
                    None => return None,
                }
            }
            if self.kind_at(paren) != T::LParen || !self.is_arrow_head(paren) {
                return None;
            }
        }
        Some(self.arrow_rest(marked, single, no_in))
    }

    /// Стрелка, про которую уже известно, что она здесь есть.
    fn arrow_rest(&mut self, marked: bool, single: bool, no_in: bool) -> usize {
        let node = self.open(Kind::Arrow);
        if marked {
            self.advance();
            self.tree.nodes[node].is_async = true;
        }
        if single {
            self.leaf_to(node, Kind::Name, Role::Parameters);
        } else {
            self.skip_type_parameters();
            if self.is(T::LParen) {
                let parameters = self.parse_parameters();
                self.tree.attach(node, parameters, Role::Parameters);
            }
            self.parse_arrow_result(node);
        }
        self.eat(T::Arrow);
        let body = if self.is(T::LBrace) {
            self.parse_function_body(true)
        } else {
            self.parse_assign(no_in)
        };
        self.tree.attach(node, body, Role::Body);
        self.close(node);
        node
    }

    /// Тип результата стрелки: в Flow `=>` за ним начинает тело.
    fn parse_arrow_result(&mut self, node: usize) {
        self.result = self.flow;
        self.parse_return_type(node);
        self.result = false;
    }

    /// За скобкой `paren` идут параметры стрелки, а не выражение?
    fn is_arrow_head(&mut self, paren: usize) -> bool {
        let close = self.pair_at(paren);
        if close == NONE {
            return false;
        }
        let after = self.kind_at(close + 1);
        if after == T::Arrow {
            return true;
        }
        if after != T::Colon || !self.typescript {
            return false;
        }
        if paren == self.consequence {
            // `a ? (b) : c => d`: стрелка здесь, только если это явно параметры.
            let typed = matches!(self.kind_at(paren + 2), T::Colon | T::Question);
            if close != paren + 1 && !typed {
                return false;
            }
        }
        // `(…): Тип =>` — тип читается на пробу, узлы пробы отбрасываются.
        let pos = self.pos;
        let count = self.tree.nodes.len();
        let probe = self.probe;
        self.pos = close + 1;
        self.probe = true;
        let root = self.open(Kind::Other);
        self.parse_arrow_result(root);
        let found = self.is(T::Arrow);
        self.probe = probe;
        self.pos = pos;
        self.tree.nodes.truncate(count);
        found
    }

    /// Середина `a ? b : c`. В TypeScript `b ? (c) : d => e` читается двояко:
    /// стрелка с типом результата `d` или скобки и стрелка `d => e` после
    /// двоеточия. Подходит то чтение, после которого стоит двоеточие, поэтому
    /// стрелка сначала пробуется. Проба одна на уровень и с общим запасом
    /// токенов, иначе вложенные условия разбирались бы очень долго.
    fn parse_consequence(&mut self) -> usize {
        let start = self.pos;
        let close = self.pair();
        let unclear = self.typescript
            && self.is(T::LParen)
            && close == start + 2
            && self.kind_at(close + 1) == T::Colon
            && self.trials < MAX_TRIALS;
        if unclear && self.is_arrow_head(start) {
            let count = self.tree.nodes.len();
            let semicolon = self.semicolon;
            let trials = self.trials;
            self.trials = MAX_TRIALS;
            let arrow = self.arrow_rest(false, false, false);
            self.trials = trials + self.pos.saturating_sub(start);
            if self.is(T::Colon) {
                return arrow;
            }
            self.tree.nodes.truncate(count);
            self.semicolon = semicolon;
            self.pos = start;
        }
        let outer = self.consequence;
        self.consequence = start;
        let yes = self.parse_assign(false);
        self.consequence = outer;
        yes
    }

    /// `a ? b : c ? d : e`: цепочка читается циклом и сворачивается справа.
    /// `arrow` — уже прочитанная стрелка.
    fn parse_conditional(&mut self, arrow: Option<usize>, no_in: bool) -> usize {
        let mut parts: Vec<(usize, usize)> = Vec::new();
        let mut last = self.parse_binary(arrow, no_in);
        while self.is(T::Question) {
            self.advance();
            let yes = self.parse_consequence();
            parts.push((last, yes));
            if !self.eat(T::Colon) {
                last = NONE;
                break;
            }
            if self.is(T::Yield) {
                last = self.parse_yield(no_in);
                break;
            }
            let arrow = self.parse_arrow(no_in);
            last = self.parse_binary(arrow, no_in);
            let length = self.assign_length();
            if length > 0 {
                self.pos += length;
                let right = self.parse_assign(no_in);
                last = self.wrap(Kind::Other, last, Role::Child);
                self.tree.attach(last, right, Role::Child);
                break;
            }
        }
        while let Some((condition, yes)) = parts.pop() {
            let node = self.wrap(Kind::Other, condition, Role::Child);
            self.tree.attach(node, yes, Role::Child);
            self.tree.attach(node, last, Role::Child);
            last = node;
        }
        last
    }

    /// Операция в текущей позиции: приоритет и число токенов.
    fn operator(&self, no_in: bool) -> (usize, usize) {
        let kind = self.kind();
        if kind == T::Gt {
            let count = self.glued_gt();
            if self.equals_after(count) {
                // `>=` — сравнение, `>>=` — уже присваивание.
                return if count == 1 { (RELATION, 2) } else { (0, 0) };
            }
            return (if count == 1 { RELATION } else { RELATION + 1 }, count);
        }
        if kind == T::In && no_in {
            return (0, 0);
        }
        (precedence(kind), 1)
    }

    /// Приставки и двоичные операции. Все они лежат в одном стеке, без рекурсии:
    /// в грамматике TypeScript знак `!` после операнда и аргументы типа сперва
    /// сворачивают часть уже прочитанного, и это видно в индексе.
    fn parse_binary(&mut self, arrow: Option<usize>, no_in: bool) -> usize {
        let mut pending: Vec<Pending> = Vec::new();
        let mut operands: Vec<usize> = Vec::new();
        // Тело стрелки уже забрало всё, что могло; `(` или `[` с новой строки — другая
        // инструкция, а грамматика оригинала прочла бы вызов стрелки.
        if let Some(arrow) = arrow
            && self.newline()
        {
            return arrow;
        }
        let mut first = arrow;
        loop {
            let primary = match first.take() {
                Some(arrow) => arrow,
                None => {
                    self.parse_prefixes(&mut pending);
                    self.parse_primary()
                }
            };
            let node = self.parse_postfix(primary, true);
            operands.push(node);
            if self.typescript {
                self.parse_suffixes(&mut operands, &mut pending);
            }
            if (self.is(T::PlusPlus) || self.is(T::MinusMinus)) && !self.newline() {
                self.advance();
                self.wrap_last(&mut operands, Kind::Other);
            }
            let (level, length) = self.operator(no_in);
            if level == 0 {
                break;
            }
            self.reduce(&mut operands, &mut pending, Reduce::Operator(level));
            self.pos += length;
            pending.push(Pending::Binary(level));
        }
        self.reduce(&mut operands, &mut pending, Reduce::Operator(0));
        match operands.pop() {
            Some(result) => result,
            None => self.open(Kind::Other),
        }
    }

    /// `!`, `-`, `typeof`, `await`, `<Тип>` перед операндом.
    fn parse_prefixes(&mut self, pending: &mut Vec<Pending>) {
        loop {
            match self.kind() {
                T::Bang
                | T::Tilde
                | T::Plus
                | T::Minus
                | T::Typeof
                | T::Void
                | T::Delete
                | T::PlusPlus
                | T::MinusMinus => {
                    let node = self.leaf(Kind::Other);
                    pending.push(Pending::Unary(node));
                }
                T::Await
                    if !Parser::ends_expression(self.next())
                        && !matches!(self.next(), T::Dot | T::OptionalDot) =>
                {
                    let node = self.leaf(Kind::Await);
                    pending.push(Pending::Await(node));
                }
                T::Lt if self.typescript => {
                    let node = self.open(Kind::Other);
                    match self.angle_pair(self.pos) {
                        Some(end) => self.parse_type_list(node, end),
                        None => self.advance(),
                    }
                    pending.push(Pending::Assertion(node));
                }
                _ => return,
            }
        }
    }

    /// Оборачивает последний операнд в узел `kind`.
    fn wrap_last(&mut self, operands: &mut [usize], kind: Kind) {
        if let Some(last) = operands.last_mut() {
            *last = self.wrap(kind, *last, Role::Child);
        }
    }

    /// Суффиксы TypeScript, которые связывают слабее приставок: `x!`, `x<T>(…)`,
    /// `x as T`, `x satisfies T`.
    fn parse_suffixes(&mut self, operands: &mut Vec<usize>, pending: &mut Vec<Pending>) {
        loop {
            match self.kind() {
                T::Bang if !self.newline() => {
                    self.reduce(operands, pending, Reduce::NonNull);
                    self.advance();
                    self.wrap_last(operands, Kind::NonNull);
                }
                T::As | T::Satisfies if !self.newline() || !self.tokens[self.pos].mark => {
                    self.reduce(operands, pending, Reduce::NonNull);
                    self.advance();
                    let target = self.parse_type();
                    self.wrap_last(operands, Kind::Other);
                    if let Some(&last) = operands.last() {
                        self.tree.attach(last, target, Role::Child);
                    }
                    continue;
                }
                T::Lt => {
                    let end = match self.type_argument_end() {
                        Some(end) => end,
                        None => return,
                    };
                    self.reduce(operands, pending, Reduce::TypeArguments);
                    if let Some(last) = operands.last_mut() {
                        *last = self.parse_instantiation(*last, end);
                    }
                }
                _ => return,
            }
            if let Some(last) = operands.last_mut() {
                *last = self.parse_postfix(*last, true);
            }
        }
    }

    /// Сворачивает верх стека, пока это позволяет `rule`.
    fn reduce(&mut self, operands: &mut Vec<usize>, pending: &mut Vec<Pending>, rule: Reduce) {
        while let Some(&top) = pending.last() {
            let ready = match (rule, top) {
                // `**` связывает справа налево.
                (Reduce::Operator(level), Pending::Binary(found)) => {
                    found > level || (found == level && level != POWER)
                }
                (Reduce::Operator(_), _) => true,
                (Reduce::NonNull, Pending::Binary(found)) => found != POWER,
                (Reduce::NonNull, Pending::Await(_)) => false,
                (Reduce::NonNull, _) => true,
                (Reduce::TypeArguments, Pending::Binary(found)) => found >= RELATION,
                (Reduce::TypeArguments, Pending::Assertion(_)) => false,
                (Reduce::TypeArguments, _) => true,
            };
            if !ready {
                return;
            }
            pending.pop();
            let right = match operands.pop() {
                Some(right) => right,
                None => return,
            };
            let node = match top {
                Pending::Unary(node) | Pending::Await(node) | Pending::Assertion(node) => {
                    self.close(node);
                    node
                }
                Pending::Binary(_) => match operands.pop() {
                    Some(left) => self.wrap(Kind::Other, left, Role::Child),
                    None => right,
                },
            };
            if node != right {
                self.tree.attach(node, right, Role::Child);
            }
            operands.push(node);
        }
    }

    /// `.a`, `?.a`, `[…]`, `(…)`, `` `…` ``. В `new X.Y(…)` скобки относятся к
    /// `new`, поэтому там `calls` ложно.
    pub fn parse_postfix(&mut self, base: usize, calls: bool) -> usize {
        let mut node = base;
        loop {
            match self.kind() {
                T::Dot | T::OptionalDot => {
                    let next = self.next();
                    if is_word(next) || next == T::Private {
                        self.advance();
                        let property = self.leaf(Kind::Name);
                        node = self.wrap(Kind::Member, node, Role::Child);
                        self.tree.attach(node, property, Role::Name);
                    } else if self.is(T::OptionalDot)
                        && matches!(next, T::LParen | T::LBracket | T::TemplateStart | T::Lt)
                    {
                        self.advance();
                        if self.is(T::Lt) {
                            self.skip_type_parameters();
                        }
                        if !matches!(self.kind(), T::LParen | T::LBracket | T::TemplateStart) {
                            return node;
                        }
                    } else {
                        self.advance();
                        node = self.wrap(Kind::Other, node, Role::Child);
                    }
                }
                T::LBracket => {
                    let close = self.pair();
                    self.advance();
                    let index = if self.at_close(close) {
                        NONE
                    } else {
                        self.parse_expression(false)
                    };
                    self.leave(close);
                    node = self.wrap(Kind::Other, node, Role::Child);
                    self.tree.attach(node, index, Role::Child);
                }
                T::LParen if calls => {
                    let arguments = self.parse_arguments();
                    node = self.wrap(Kind::Call, node, Role::Callee);
                    self.tree.attach(node, arguments, Role::Child);
                }
                T::TemplateStart if calls => {
                    let template = self.parse_template();
                    node = self.wrap(Kind::Call, node, Role::Callee);
                    self.tree.attach(node, template, Role::Child);
                }
                _ => return node,
            }
        }
    }

    /// Знак `>`, закрывающий аргументы типа с текущего `<`; `None` — это сравнение.
    pub fn type_argument_end(&mut self) -> Option<usize> {
        let end = self.angle_pair(self.pos)?;
        let after = self.kind_at(end + 1);
        if !matches!(after, T::LParen | T::TemplateStart) && !self.ends_instantiation(end + 1) {
            return None;
        }
        // `a < b >= c` — два сравнения.
        if after == T::Eq && self.glued(end + 1) {
            return None;
        }
        // `f<typeof import('m')>(…)` tree-sitter разбирает как два сравнения.
        if self.next() == T::Typeof
            && self.kind_at(self.pos + 2) == T::Import
            && self.pair_at(self.pos + 3) == end.wrapping_sub(1)
        {
            return None;
        }
        Some(end)
    }

    /// `x<T>(…)`, ``x<T>`…` `` или просто `x<T>`; `end` — закрывающий `>`.
    pub fn parse_instantiation(&mut self, base: usize, end: usize) -> usize {
        let types = self.open(Kind::Other);
        self.parse_type_list(types, end);
        let arguments = match self.kind() {
            T::LParen => self.parse_arguments(),
            T::TemplateStart => self.parse_template(),
            _ => {
                let node = self.wrap(Kind::Other, base, Role::Child);
                self.tree.attach(node, types, Role::Child);
                return node;
            }
        };
        let node = self.wrap(Kind::Call, base, Role::Callee);
        self.tree.attach(node, types, Role::Child);
        self.tree.attach(node, arguments, Role::Child);
        node
    }

    /// Может ли `имя<T>` кончиться перед токеном `at`, а не быть сравнением.
    fn ends_instantiation(&self, at: usize) -> bool {
        let kind = self.kind_at(at);
        Parser::ends_expression(kind)
            || self.newline_at(at)
            || matches!(
                kind,
                T::LBrace
                    | T::Implements
                    | T::Question
                    | T::Dot
                    | T::OptionalDot
                    | T::EqEq
                    | T::AndAnd
                    | T::OrOr
                    | T::Coalesce
                    | T::As
                    | T::Satisfies
            )
    }

    /// Типы через запятую до токена `end` (это `>`), с выходом за него.
    pub fn parse_type_list(&mut self, node: usize, end: usize) {
        self.advance();
        while self.pos < end {
            let before = self.pos;
            let item = self.parse_type();
            self.tree.attach(node, item, Role::Child);
            if !self.eat(T::Comma) && self.pos == before {
                self.skip_tree();
            }
        }
        if self.pos <= end {
            self.pos = end + 1;
        }
        self.close(node);
    }

    pub fn parse_arguments(&mut self) -> usize {
        self.parse_list()
    }

    /// Выражения через запятую внутри `(…)` или `[…]`; пропуски и `...` допустимы.
    fn parse_list(&mut self) -> usize {
        let node = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            let before = self.pos;
            if self.is(T::Spread) {
                let spread = self.parse_spread();
                self.tree.attach(node, spread, Role::Child);
            } else if !self.is(T::Comma) {
                let item = self.parse_assign(false);
                self.tree.attach(node, item, Role::Child);
                // `async (a: T) => a` начинается как вызов.
                self.notice_type();
            }
            if !self.eat(T::Comma) && self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.close(node);
        node
    }

    fn parse_spread(&mut self) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        let value = self.parse_assign(false);
        self.tree.attach(node, value, Role::Child);
        self.close(node);
        node
    }

    fn parse_primary(&mut self) -> usize {
        match self.kind() {
            T::This | T::Super | T::Await | T::Private => self.leaf(Kind::Name),
            T::Import => self.leaf(Kind::Name),
            T::Async if self.next() == T::Function && !self.newline_at(self.pos + 1) => {
                self.parse_function(false)
            }
            T::Function => self.parse_function(false),
            T::Class | T::At => {
                let node = self.open(Kind::ClassExpression);
                let decorators = self.parse_decorators();
                self.parse_class(node, decorators, false);
                node
            }
            T::Abstract if self.next() == T::Class => {
                let node = self.open(Kind::ClassExpression);
                self.parse_class(node, Vec::new(), false);
                node
            }
            T::LParen => self.parse_parenthesized(),
            T::LBracket => self.parse_list(),
            T::LBrace => self.parse_object(),
            T::TemplateStart => self.parse_template(),
            T::New => self.parse_new(),
            T::JsxOpen => self.parse_jsx(),
            T::String => self.leaf(Kind::Text),
            T::Number | T::Regex | T::Constant => self.leaf(Kind::Other),
            other if is_name(other) => self.leaf(Kind::Name),
            other => {
                let node = self.open(Kind::Other);
                if !Parser::ends_expression(other) {
                    self.skip_tree();
                }
                self.close(node);
                node
            }
        }
    }

    pub fn parse_parenthesized(&mut self) -> usize {
        let node = self.open(Kind::Paren);
        let close = self.pair();
        self.advance();
        if !self.at_close(close) {
            let inner = self.parse_expression(false);
            self.tree.attach(node, inner, Role::Child);
            self.parse_annotation(node);
        }
        self.leave(close);
        self.close(node);
        node
    }

    fn parse_new(&mut self) -> usize {
        let node = self.open(Kind::Other);
        self.advance();
        if self.eat(T::Dot) {
            // `new.target`
            self.advance();
            self.close(node);
            return node;
        }
        if self.nested_too_deep() {
            self.close(node);
            return node;
        }
        self.depth += 1;
        let primary = self.parse_primary();
        let target = self.parse_postfix(primary, false);
        self.depth -= 1;
        self.tree.attach(node, target, Role::Child);
        if self.is(T::Lt) && self.typescript {
            if let Some(end) = self.angle_pair(self.pos) {
                if self.kind_at(end + 1) == T::LParen {
                    let types = self.open(Kind::Other);
                    self.parse_type_list(types, end);
                    self.tree.attach(node, types, Role::Child);
                }
            }
        }
        if self.is(T::LParen) {
            let arguments = self.parse_arguments();
            self.tree.attach(node, arguments, Role::Child);
        }
        self.close(node);
        node
    }

    fn parse_template(&mut self) -> usize {
        let node = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        while !self.at_close(close) {
            if self.is(T::TemplateOpen) {
                let part = self.open(Kind::Other);
                let end = self.pair();
                self.advance();
                if !self.at_close(end) {
                    let value = self.parse_expression(false);
                    self.tree.attach(part, value, Role::Child);
                }
                self.leave(end);
                self.close(part);
                self.tree.attach(node, part, Role::Child);
            } else {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.close(node);
        node
    }

    /// Литерал объекта; он же — образец `{a, b: c, d = 1}`.
    pub fn parse_object(&mut self) -> usize {
        let node = self.open(Kind::Other);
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
            if self.is(T::Spread) {
                let spread = self.parse_spread();
                self.tree.attach(node, spread, Role::Child);
            } else if !self.is(T::Comma) {
                self.object_member(node);
            }
            if !self.eat(T::Comma) && self.pos == before {
                self.skip_tree();
            }
        }
        self.leave(close);
        self.depth -= 1;
        self.close(node);
        node
    }

    fn object_member(&mut self, parent: usize) {
        let node = self.open(Kind::Other);
        while matches!(self.kind(), T::Async | T::Get | T::Set | T::Star) && self.is_modifier() {
            if self.is(T::Async) {
                self.tree.nodes[node].is_async = true;
            }
            self.advance();
        }
        if !self.parse_member_name(node) {
            return;
        }
        if self.is(T::LParen) || (self.is(T::Lt) && self.typescript) {
            self.set_kind(node, Kind::Method);
            self.parse_signature(node);
            if self.is(T::LBrace) {
                let body = self.parse_function_body(false);
                self.tree.attach(node, body, Role::Body);
            }
        } else if self.eat(T::Colon) || self.eat(T::Eq) {
            let value = self.parse_assign(false);
            self.tree.attach(node, value, Role::Child);
            if self.eat(T::Eq) {
                let other = self.parse_assign(false);
                self.tree.attach(node, other, Role::Child);
            }
        }
        self.close(node);
        self.tree.attach(parent, node, Role::Child);
    }

    /// Имя свойства: слово, строка, число, `#имя` или `[выражение]`.
    pub fn parse_member_name(&mut self, node: usize) -> bool {
        match self.kind() {
            T::String | T::Number | T::Private => self.leaf_to(node, Kind::Name, Role::Name),
            T::LBracket => {
                let name = self.open(Kind::Other);
                let close = self.pair();
                self.advance();
                if !self.at_close(close) {
                    let value = self.parse_expression(false);
                    self.tree.attach(name, value, Role::Child);
                }
                self.leave(close);
                self.close(name);
                self.tree.attach(node, name, Role::Name);
            }
            other if is_word(other) => self.leaf_to(node, Kind::Name, Role::Name),
            _ => return false,
        }
        true
    }

    /// `{выражение}` внутри JSX.
    fn parse_jsx_expression(&mut self) -> usize {
        let node = self.open(Kind::Other);
        let close = self.pair();
        self.advance();
        if !self.at_close(close) {
            let value = if self.is(T::Spread) {
                self.parse_spread()
            } else {
                self.parse_expression(false)
            };
            self.tree.attach(node, value, Role::Child);
        }
        self.leave(close);
        self.close(node);
        node
    }

    fn parse_jsx(&mut self) -> usize {
        let opening = self.open(Kind::Other);
        let close = self.pair();
        if self.nested_too_deep() {
            self.skip_tree();
            self.close(opening);
            return opening;
        }
        self.depth += 1;
        self.advance();
        // Атрибуты до `>` или `/>`.
        while !matches!(self.kind(), T::JsxEnd | T::JsxSelfEnd | T::Eof)
            && (close == NONE || self.pos < close)
        {
            match self.kind() {
                T::LBrace => {
                    let value = self.parse_jsx_expression();
                    self.tree.attach(opening, value, Role::Child);
                }
                T::Eq if self.next() == T::LBrace || self.next() == T::JsxOpen => {
                    let attribute = self.open(Kind::Other);
                    self.advance();
                    let value = if self.is(T::LBrace) {
                        self.parse_jsx_expression()
                    } else {
                        self.parse_jsx()
                    };
                    self.tree.attach(attribute, value, Role::Child);
                    self.tree.attach(opening, attribute, Role::Child);
                }
                _ => self.advance(),
            }
        }
        let closed = self.is(T::JsxSelfEnd);
        self.advance();
        self.close(opening);
        if closed {
            self.depth -= 1;
            return opening;
        }
        let node = self.wrap(Kind::Other, opening, Role::Child);
        while !matches!(self.kind(), T::JsxCloseOpen | T::Eof)
            && (close == NONE || self.pos < close)
        {
            match self.kind() {
                T::LBrace => {
                    let value = self.parse_jsx_expression();
                    self.tree.attach(node, value, Role::Child);
                }
                T::JsxOpen => {
                    let child = self.parse_jsx();
                    self.tree.attach(node, child, Role::Child);
                }
                _ => self.advance(),
            }
        }
        self.leave(close);
        self.depth -= 1;
        self.close(node);
        node
    }
}
