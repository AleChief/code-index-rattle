//! Разбор C и C++.
//!
//! Файл режется на токены, парные скобки находятся один раз, затем два прохода:
//! `scan` идёт по операторам и находит определения функций, отличая объявления
//! от вызовов, а `emit` собирает записи в порядке текста. Вложенность держится в
//! явных списках, рекурсии по тексту нет.

pub mod declarator;
pub mod emit;
pub mod lexer;
pub mod scan;

use crate::text::{NONE, slice};
use crate::tokens::{
    ARROW, Comment, GREATER_EQUAL, Kind, OPERATOR, SCOPE, Token, match_brackets, settle_branches,
};
use ci_base::types::ParseResult;
use lexer::{Directive, DirectiveLine};

/// Имя перед скобкой — объявление, а не вызов.
pub const NOT_CALL: u8 = 1;
/// Перед записью (`struct X {…};`) может стоять документирующий комментарий.
pub const DOC: u8 = 2;
/// `struct`, который оригинал принял за обычное имя.
pub const NO_RECORD: u8 = 4;
/// Пометка: `const`, `constexpr`, `volatile`… — часть типа `unsigned const`, а
/// не `static` или `inline`.
pub const QUALIFIER: u8 = 8;
/// Пометка: слово или знак — первые в своей строке.
pub const LINE_START: u8 = 16;
/// Пометка: имя без строчных букв, `TEST_END`: скорее всего, макрос.
pub const UPPER: u8 = 32;

/// Найденное определение функции; границы — номера токенов, конец не входит.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionAt {
    pub start: usize,
    pub end: usize,
    /// Открывающая скобка тела либо NONE (`= default;`).
    pub body: usize,
    /// Токен имени, если оно известно заранее, иначе NONE.
    pub name: usize,
    pub declarator: usize,
    pub declarator_end: usize,
    pub type_start: usize,
    pub type_end: usize,
    /// Скобка списка параметров либо NONE.
    pub parameters: usize,
    /// `:` списка инициализаторов конструктора либо NONE.
    pub initializers: usize,
}

/// Разобранный на токены файл и пометки к ним.
#[derive(Debug, Clone, Default)]
pub struct Unit {
    pub tokens: Vec<Token>,
    pub pairs: Vec<usize>,
    /// Парные `<` и `>` списков аргументов шаблона.
    pub angles: Vec<usize>,
    pub comments: Vec<Comment>,
    pub directives: Vec<DirectiveLine>,
    pub marks: Vec<u8>,
    pub functions: Vec<FunctionAt>,
    pub cpp: bool,
}

/// Открытая `<`.
#[derive(Debug, Clone, Copy)]
struct Angle {
    open: usize,
    /// Внутри `template <…>`, `using X = …;` и в начале объявления сравнений не
    /// бывает.
    declared: bool,
    /// Внутри встретились знаки `==`, `||`, `.`: возможно, это сравнение.
    doubtful: bool,
}

/// Парные угловые скобки: `<` после имени и `>` на той же глубине скобок, если
/// по соседним знакам это список аргументов шаблона, а не сравнения.
fn match_angles(tokens: &[Token], pairs: &[usize]) -> Vec<usize> {
    let mut angles = vec![NONE; tokens.len()];
    let mut open: Vec<Angle> = Vec::new();
    // Границы стека для открытых скобок и сами скобки.
    let mut floors: Vec<(usize, u8)> = Vec::new();
    let mut alias = false;
    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        if t.kind == Kind::Word && t.code == lexer::USING {
            alias = true;
        }
        if t.kind != Kind::Punct {
            i += 1;
            continue;
        }
        let (floor, bracket) = match floors.last() {
            Some(value) => *value,
            None => (0, 0),
        };
        match t.code {
            b'<' => {
                let before = if i > 0 { tokens[i - 1] } else { t };
                let after_name = before.kind == Kind::Word
                    && matches!(before.code, 0 | lexer::TEMPLATE | lexer::OPERATOR_NAME);
                // `[]<class T>(T a) {…}`.
                let lambda = i > 0 && is_lambda_start(tokens, pairs, i - 1);
                if after_name || lambda {
                    let nested = open.len() > floor && open[open.len() - 1].declared;
                    let declared = lambda
                        || before.code == lexer::TEMPLATE
                        || alias
                        || nested
                        || is_declaration_start(tokens, &angles, i - 1, bracket == b'(');
                    open.push(Angle {
                        open: i,
                        declared,
                        doubtful: false,
                    });
                }
            }
            b'>' if open.len() > floor => {
                if let Some(top) = open.pop() {
                    if is_angle_close(tokens, i, top) {
                        angles[top.open] = i;
                        angles[i] = top.open;
                    }
                }
            }
            b'(' | b'[' | b'{' if pairs[i] != NONE => floors.push((open.len(), t.code)),
            b')' | b']' | b'}' if pairs[i] != NONE => {
                if let Some(value) = floors.pop() {
                    open.truncate(value.0);
                }
            }
            b';' => {
                open.truncate(floor);
                alias = false;
            }
            GREATER_EQUAL => {
                while open.len() > floor && !open[open.len() - 1].declared {
                    let _ = open.pop();
                }
            }
            OPERATOR | b'?' | b'.' if open.len() > floor => {
                let last = open.len() - 1;
                open[last].doubtful = true;
            }
            _ => {}
        }
        if (t.code == b'{' || t.code == b'}') && pairs[i] == NONE {
            open.clear();
            floors.clear();
        }
        i += 1;
    }
    angles
}

/// `]` на месте `last` закрывает захваты лямбды, а не индекс.
pub fn is_lambda_start(tokens: &[Token], pairs: &[usize], last: usize) -> bool {
    if tokens[last].kind != Kind::Punct || tokens[last].code != b']' {
        return false;
    }
    let open = pairs[last];
    if open == NONE || open > last {
        return false;
    }
    if open == 0 {
        return true;
    }
    let before = tokens[open - 1];
    match before.kind {
        Kind::Word => before.code == lexer::STATEMENT,
        Kind::Punct => !matches!(before.code, b')' | b']' | b'>' | b'}' | b'['),
        _ => false,
    }
}

/// Стоит ли путь `a::b`, который кончается на `last`, в начале объявления.
fn is_declaration_start(tokens: &[Token], angles: &[usize], last: usize, round: bool) -> bool {
    let is_punct = |k: usize, code: u8| tokens[k].kind == Kind::Punct && tokens[k].code == code;
    let mut i = last;
    let mut steps = 0;
    while i > 1 && is_punct(i - 1, SCOPE) && steps < 32 {
        i -= 2;
        steps += 1;
        if is_punct(i, b'>') && angles[i] != NONE && angles[i] > 0 {
            i = angles[i] - 1;
        }
    }
    if i > 0 && is_punct(i - 1, SCOPE) {
        i -= 1;
    }
    if i == 0 {
        return true;
    }
    let before = tokens[i - 1];
    if before.kind == Kind::Word {
        return matches!(
            before.code,
            lexer::MODIFIER | lexer::TYPENAME | lexer::FRIEND | lexer::TYPEDEF | lexer::EXTERN
        );
    }
    if before.kind != Kind::Punct {
        return false;
    }
    match before.code {
        b'{' | b'}' => true,
        b';' => !round,
        b':' => i > 1 && tokens[i - 2].kind == Kind::Word && tokens[i - 2].code == lexer::ACCESS,
        b']' => i > 1 && is_punct(i - 2, b']'),
        b'>' => {
            let open = angles[i - 1];
            open != NONE && open > 0 && tokens[open - 1].code == lexer::TEMPLATE
        }
        _ => false,
    }
}

/// `>` закрывает список аргументов: дальше не операнд сравнения.
fn is_angle_close(tokens: &[Token], close: usize, top: Angle) -> bool {
    if !top.doubtful {
        return true;
    }
    let punct = |k: usize| {
        if k < tokens.len() && tokens[k].kind == Kind::Punct {
            tokens[k].code
        } else {
            0
        }
    };
    if top.declared {
        // `{a < b || c > d}`.
        let word = close + 1 < tokens.len() && tokens[close + 1].kind == Kind::Word;
        return !(word && matches!(punct(close + 2), b'}' | b')'));
    }
    match punct(close + 1) {
        b'(' | b'{' | SCOPE | b')' | b',' | b';' | b'>' | b'=' | b'[' | b']' | b'}' => true,
        crate::tokens::ELLIPSIS => true,
        b'*' | b'&' | crate::tokens::AND_AND => {
            matches!(punct(close + 2), b'>' | b',' | b')')
        }
        _ => false,
    }
}

/// `hash.final(x)`, `void final() {…}`: слова `final` и `override` — обычные
/// имена, если стоят не после описателя функции или имени класса.
fn is_plain_name(tokens: &[Token], i: usize) -> bool {
    let punct = |k: usize| {
        if k < tokens.len() && tokens[k].kind == Kind::Punct {
            tokens[k].code
        } else {
            0
        }
    };
    let before = punct(i.wrapping_sub(1));
    let after = punct(i + 1);
    let returned =
        i > 0 && tokens[i - 1].kind == Kind::Word && tokens[i - 1].code == lexer::STATEMENT;
    i == 0
        || returned
        || matches!(
            before,
            b'.' | ARROW | SCOPE | b'(' | b',' | b'=' | b';' | b'{' | b'}'
        )
        || matches!(after, b'.' | ARROW | b'[')
        || (after == b'(' && before != b')')
}

/// `namespace a {` под `#ifdef __cplusplus` в файле на C: пространство имён, а не
/// функция `a`.
fn is_namespace(source: &str, tokens: &[Token], i: usize) -> bool {
    if !is_name(tokens, i) || slice(source, tokens[i].start, tokens[i].end) != "namespace" {
        return false;
    }
    let brace = if is_name(tokens, i + 1) { i + 2 } else { i + 1 };
    brace < tokens.len() && tokens[brace].kind == Kind::Punct && tokens[brace].code == b'{'
}

fn is_name(tokens: &[Token], i: usize) -> bool {
    i < tokens.len() && tokens[i].kind == Kind::Word && tokens[i].code == 0
}

/// `return and(a, b);`: слово двуместной операции там, где операции быть не
/// может, — имя функции.
fn is_operator_name(source: &str, tokens: &[Token], i: usize) -> bool {
    let token = tokens[i];
    if token.kind != Kind::Word || token.code != lexer::WORD_OPERATOR || i + 1 >= tokens.len() {
        return false;
    }
    let next = tokens[i + 1];
    if i == 0 || next.kind != Kind::Punct || next.code != b'(' {
        return false;
    }
    let text = &source[token.start..token.end];
    if text == "not" || text == "compl" {
        return false;
    }
    let before = tokens[i - 1];
    match before.kind {
        Kind::Word => matches!(before.code, lexer::STATEMENT | lexer::LEAD),
        Kind::Punct => !matches!(before.code, b')' | b']' | b'>' | b'}'),
        _ => false,
    }
}

pub fn parse(source: &str, cpp: bool) -> ParseResult {
    let lexed = lexer::tokenize(source, cpp);
    let mut branches: Vec<(usize, u8)> = Vec::new();
    let mut conditions: Vec<String> = Vec::new();
    for line in &lexed.directives {
        match line.kind {
            Directive::If | Directive::Ifdef => {
                branches.push((line.before, 1));
                conditions.push(String::from(slice(source, line.start + 1, line.end)));
            }
            Directive::Elif | Directive::Else => branches.push((line.before, 2)),
            Directive::Endif => branches.push((line.before, 3)),
            _ => {}
        }
    }
    settle_branches(&lexed.tokens, &mut branches, &conditions);
    let pairs = match_brackets(&lexed.tokens, &branches);
    let mut tokens = lexed.tokens;
    for i in 0..tokens.len() {
        let special = tokens[i].kind == Kind::Word && tokens[i].code == lexer::VIRTUAL;
        if special && (!cpp || is_plain_name(&tokens, i)) {
            tokens[i].code = 0;
        }
        // `a->delete(b)` в заголовке, общем с C.
        let member = i > 0
            && tokens[i - 1].kind == Kind::Punct
            && matches!(tokens[i - 1].code, b'.' | ARROW);
        if member && tokens[i].kind == Kind::Word && tokens[i].code == lexer::DELETE {
            tokens[i].code = 0;
        }
        if cpp && is_operator_name(source, &tokens, i) {
            tokens[i].code = 0;
        }
        if !cpp && is_namespace(source, &tokens, i) {
            tokens[i].code = lexer::NAMESPACE;
        }
    }
    let angles = if cpp {
        match_angles(&tokens, &pairs)
    } else {
        vec![NONE; tokens.len()]
    };
    let mut unit = Unit {
        marks: vec![0; tokens.len()],
        tokens,
        pairs,
        angles,
        comments: lexed.comments,
        directives: lexed.directives,
        functions: Vec::new(),
        cpp,
    };
    unit.mark_lines(source);
    // Концы объемлющих `offsetof(…)`: вложенный уже размечен вместе с ними.
    let mut lists: Vec<usize> = Vec::new();
    for i in 0..unit.tokens.len() {
        if unit.word(i) == lexer::SIZEOF && unit.punct(i + 1) == b'(' {
            // `offsetof(A(b), c)`: в скобках тип, вызовов там не бывает.
            let word = slice(source, unit.tokens[i].start, unit.tokens[i].end);
            let close = unit.close_of(i + 1, unit.len());
            while lists.last().is_some_and(|end: &usize| *end < i) {
                let _ = lists.pop();
            }
            if close != NONE && !matches!(word, "sizeof" | "_Generic") && lists.len() < 16 {
                unit.mark_parameters(i + 1, close);
                lists.push(close);
            }
        }
        if unit.word(i) == lexer::MODIFIER {
            let word = slice(source, unit.tokens[i].start, unit.tokens[i].end);
            let storage = matches!(
                word,
                "static"
                    | "register"
                    | "inline"
                    | "__inline"
                    | "__inline__"
                    | "__forceinline"
                    | "thread_local"
                    | "__thread"
                    | "virtual"
            );
            if !storage {
                unit.mark(i, QUALIFIER);
            }
        }
    }
    scan::scan(&mut unit);
    emit::emit(source, &unit)
}

impl Unit {
    /// Отметить слова и знаки, с которых начинается строка, и имена из прописных букв.
    fn mark_lines(&mut self, source: &str) {
        let bytes = source.as_bytes();
        let mut from = 0;
        for i in 0..self.tokens.len() {
            let start = self.tokens[i].start;
            let mut k = from;
            while k < start && k < bytes.len() && bytes[k] != b'\n' {
                k += 1;
            }
            if k < start || i == 0 {
                self.mark(i, LINE_START);
            }
            from = self.tokens[i].end;
            let mut upper = self.word(i) == 0 && from > start + 1;
            for b in slice(source, start, from).bytes() {
                upper = upper && !b.is_ascii_lowercase();
            }
            if upper {
                self.mark(i, UPPER);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.tokens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tokens.is_empty()
    }

    /// Код слова либо 255, если это не слово.
    pub fn word(&self, i: usize) -> u8 {
        if i < self.tokens.len() && self.tokens[i].kind == Kind::Word {
            self.tokens[i].code
        } else {
            255
        }
    }

    /// Код знака либо 0.
    pub fn punct(&self, i: usize) -> u8 {
        if i < self.tokens.len() && self.tokens[i].kind == Kind::Punct {
            self.tokens[i].code
        } else {
            0
        }
    }

    pub fn pair(&self, i: usize) -> usize {
        if i < self.pairs.len() {
            self.pairs[i]
        } else {
            NONE
        }
    }

    /// Закрывающая скобка для открывающей `i`, если она не дальше `to`.
    pub fn close_of(&self, i: usize, to: usize) -> usize {
        let close = self.pair(i);
        if close != NONE && close > i && close < to {
            close
        } else {
            NONE
        }
    }

    /// За словом `i` — группа в скобках: позиция после неё, иначе `i + 1`.
    pub fn after_group(&self, i: usize, to: usize) -> usize {
        if self.punct(i + 1) == b'(' {
            let close = self.close_of(i + 1, to);
            if close != NONE {
                return close + 1;
            }
        }
        i + 1
    }

    pub fn angle(&self, i: usize) -> usize {
        if i < self.angles.len() {
            self.angles[i]
        } else {
            NONE
        }
    }

    pub fn mark(&mut self, i: usize, flag: u8) {
        if i < self.marks.len() {
            self.marks[i] |= flag;
        }
    }

    pub fn marked(&self, i: usize, flag: u8) -> bool {
        i < self.marks.len() && self.marks[i] & flag != 0
    }

    /// Слово, за скобками которого идёт оператор.
    pub fn is_condition(&self, i: usize) -> bool {
        self.word(i) == lexer::CONDITION || self.word(i) == lexer::LOOP
    }

    /// Слово `for`, `foreach`, `catch`: в скобках сразу объявление.
    pub fn is_loop(&self, i: usize) -> bool {
        self.word(i) == lexer::LOOP
    }

    pub fn is_scope(&self, i: usize) -> bool {
        self.punct(i) == SCOPE
    }
}
