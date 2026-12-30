//! Glob с семантикой крейта `globset` 0.4 при настройках по умолчанию.
//!
//! Оригинал всюду берёт `Glob::new`, то есть `literal_separator = false`: `*` и `?`
//! совпадают и с `/`. Сопоставление идёт по байтам, как в `globset`: `?` — это один
//! байт, поэтому кириллической букве в имени соответствует `??`. Обратная косая
//! черта экранирует (`backslash_escape`), как в `globset` на Unix.

/// Вложенность `{...}` глубже этой — ошибка: рекурсия при сборке должна быть ограничена.
const NEST_LIMIT: usize = 80;

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Literal(char),
    /// `?`
    Any,
    /// `*`
    ZeroOrMore,
    /// `**/` в начале
    RecursivePrefix,
    /// `/**` в конце
    RecursiveSuffix,
    /// `/**/` в середине
    RecursiveZeroOrMore,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    /// `{a,b}`: номер перечня ветвей в `Parser::groups`
    Alternates(usize),
}

/// Способ сопоставления. `globset` выбирает его по виду шаблона, и у простых
/// шаблонов он сравнивает имя файла или расширение, а не весь путь.
#[derive(Debug, Clone)]
enum Strategy {
    Literal(String),
    BasenameLiteral(String),
    Extension(String),
    Prefix(String),
    Suffix { suffix: String, component: bool },
    RequiredExtension(String),
    General,
}

/// Команда НКА над байтами пути.
#[derive(Debug, Clone, Copy)]
enum Inst {
    Match,
    Byte(u8, usize),
    Any(usize),
    Class(usize, usize),
    Split(usize, usize),
}

/// Байты, которые подходят единице маски.
#[derive(Debug, Clone)]
enum Fit {
    Byte(u8),
    All,
    Set(Vec<bool>),
}

impl Fit {
    fn takes(&self, byte: u8) -> bool {
        match self {
            Fit::Byte(wanted) => *wanted == byte,
            Fit::All => true,
            Fit::Set(set) => set[byte as usize],
        }
    }
}

/// Единица маски для `ci_proved::units`: вид (0 — один байт, 1 — звёздочка, 2 — пропуск до подходящего байта)
/// и байты, которые ей подходят.
type Unit = (u8, Fit);

/// Вариантов после раскрытия `{...}` больше этого — маска сопоставляется прежним НКА.
const MOST_VARIANTS: usize = 64;

#[derive(Debug, Clone)]
pub struct Glob {
    pattern: String,
    strategy: Strategy,
    insts: Vec<Inst>,
    classes: Vec<Vec<bool>>,
    start: usize,
    /// Варианты маски в единицах; `None` — вариантов слишком много.
    variants: Option<Vec<Vec<Unit>>>,
}

impl Glob {
    pub fn new(pattern: &str) -> Result<Glob, String> {
        let mut parser = Parser::new(pattern);
        if let Err(message) = parser.parse() {
            return Err(format!("error parsing glob '{pattern}': {message}"));
        }
        let tokens = match parser.branches.pop() {
            Some(tokens) if parser.branches.is_empty() => tokens,
            _ => {
                return Err(format!(
                    "error parsing glob '{pattern}': {UNCLOSED_ALTERNATES}"
                ));
            }
        };
        let strategy = choose_strategy(&tokens);
        let mut builder = Builder {
            insts: vec![Inst::Match],
            classes: Vec::new(),
        };
        let start = if tokens.len() == 1 && tokens[0] == Token::RecursivePrefix {
            builder.any_run(0)
        } else {
            builder.emit(&parser.groups, &tokens, 0)
        };
        let variants = if tokens.len() == 1 && tokens[0] == Token::RecursivePrefix {
            Some(vec![vec![(1, Fit::All)]])
        } else {
            expand(&parser.groups, &tokens)
                .map(|lists| lists.iter().map(|list| to_units(list)).collect())
        };
        Ok(Glob {
            pattern: pattern.to_string(),
            strategy,
            insts: builder.insts,
            classes: builder.classes,
            start,
            variants,
        })
    }

    pub fn as_str(&self) -> &str {
        self.pattern.as_str()
    }

    /// Совпадает ли путь. Ответ — как у `Glob::compile_matcher`; набор `GlobSet`
    /// в `globset` отвечает чуть иначе на путях, где последнее звено — `..`.
    /// Ответ даёт доказанная `ci_proved::units` по вариантам маски; если вариантов больше
    /// `MOST_VARIANTS`, отвечает прежний НКА.
    pub fn is_match(&self, path: &str) -> bool {
        self.run_units(path.as_bytes())
    }

    /// Совпадение по вариантам маски: ответ даёт доказанная `ci_proved::units`.
    fn run_units(&self, bytes: &[u8]) -> bool {
        let Some(variants) = &self.variants else {
            return self.run(bytes);
        };
        for units in variants.iter() {
            let mut kinds = Vec::with_capacity(units.len());
            let mut fits = Vec::with_capacity(units.len());
            for (kind, fit) in units.iter() {
                kinds.push(*kind);
                if *kind == 1 {
                    fits.push(Vec::new());
                } else {
                    fits.push(bytes.iter().map(|byte| fit.takes(*byte)).collect());
                }
            }
            if ci_proved::units(&kinds, &fits, bytes.len()) {
                return true;
            }
        }
        false
    }

    /// Ответ прежнего способа: приёмы `globset` для простых шаблонов и НКА. Для сверки.
    #[doc(hidden)]
    pub fn is_match_by_program(&self, path: &str) -> bool {
        let bytes = path.as_bytes();
        match &self.strategy {
            Strategy::BasenameLiteral(name) => {
                let name = name.as_bytes();
                bytes.ends_with(name)
                    && (bytes.len() == name.len() || bytes[bytes.len() - name.len() - 1] == b'/')
            }
            Strategy::Extension(wanted) => bytes.ends_with(wanted.as_bytes()),
            Strategy::RequiredExtension(wanted) => {
                bytes.ends_with(wanted.as_bytes()) && self.run(bytes)
            }
            _ => self.set_by_program(bytes),
        }
    }

    /// Ответ `GlobSet` из одного этого шаблона. Простые шаблоны `globset` сравнивает сам (имя, расширение,
    /// начало, конец пути), остальные — по маске, их ответ даёт `run_units`.
    fn is_match_in_set(&self, bytes: &[u8]) -> bool {
        match &self.strategy {
            Strategy::Literal(text) => bytes == text.as_bytes(),
            Strategy::BasenameLiteral(name) => {
                !name.is_empty() && basename(bytes) == name.as_bytes()
            }
            Strategy::Extension(wanted) => extension(basename(bytes)) == wanted.as_bytes(),
            Strategy::Prefix(prefix) => bytes.starts_with(prefix.as_bytes()),
            Strategy::Suffix { suffix, component } => {
                let suffix = suffix.as_bytes();
                bytes.ends_with(suffix) || *component && bytes == &suffix[1..]
            }
            Strategy::RequiredExtension(wanted) => {
                extension(basename(bytes)) == wanted.as_bytes() && self.run_units(bytes)
            }
            Strategy::General => self.run_units(bytes),
        }
    }

    /// Ответ `GlobSet` прежним способом, НКА. Для сверки.
    fn set_by_program(&self, bytes: &[u8]) -> bool {
        match &self.strategy {
            Strategy::Literal(text) => bytes == text.as_bytes(),
            Strategy::BasenameLiteral(name) => {
                !name.is_empty() && basename(bytes) == name.as_bytes()
            }
            Strategy::Extension(wanted) => extension(basename(bytes)) == wanted.as_bytes(),
            Strategy::Prefix(prefix) => bytes.starts_with(prefix.as_bytes()),
            Strategy::Suffix { suffix, component } => {
                let suffix = suffix.as_bytes();
                bytes.ends_with(suffix) || *component && bytes == &suffix[1..]
            }
            Strategy::RequiredExtension(wanted) => {
                extension(basename(bytes)) == wanted.as_bytes() && self.run(bytes)
            }
            Strategy::General => self.run(bytes),
        }
    }

    /// Моделирование НКА: время O(путь × шаблон).
    fn run(&self, path: &[u8]) -> bool {
        let mut seen = vec![usize::MAX; self.insts.len()];
        let mut stack: Vec<usize> = Vec::new();
        let mut current: Vec<usize> = Vec::new();
        let mut next: Vec<usize> = Vec::new();
        self.follow(self.start, 0, &mut seen, &mut stack, &mut current);
        for at in 0..path.len() {
            if current.is_empty() {
                return false;
            }
            let byte = path[at];
            next.clear();
            for i in 0..current.len() {
                let target = match self.insts[current[i]] {
                    Inst::Byte(wanted, target) if wanted == byte => target,
                    Inst::Any(target) => target,
                    Inst::Class(class, target) if self.classes[class][byte as usize] => target,
                    _ => continue,
                };
                self.follow(target, at + 1, &mut seen, &mut stack, &mut next);
            }
            std::mem::swap(&mut current, &mut next);
        }
        for i in 0..current.len() {
            if matches!(self.insts[current[i]], Inst::Match) {
                return true;
            }
        }
        false
    }

    fn follow(
        &self,
        at: usize,
        step: usize,
        seen: &mut [usize],
        stack: &mut Vec<usize>,
        out: &mut Vec<usize>,
    ) {
        stack.push(at);
        while let Some(at) = stack.pop() {
            if seen[at] == step {
                continue;
            }
            seen[at] = step;
            if let Inst::Split(first, second) = self.insts[at] {
                stack.push(second);
                stack.push(first);
            } else {
                out.push(at);
            }
        }
    }
}

/// Набор шаблонов: путь подходит, если подошёл хотя бы один. Пустой не подходит никому.
#[derive(Debug, Clone, Default)]
pub struct GlobSet {
    globs: Vec<Glob>,
}

impl GlobSet {
    pub fn new() -> GlobSet {
        GlobSet { globs: Vec::new() }
    }

    pub fn add(&mut self, glob: Glob) {
        self.globs.push(glob);
    }

    pub fn is_empty(&self) -> bool {
        self.globs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.globs.len()
    }

    pub fn is_match(&self, path: &str) -> bool {
        for glob in self.globs.iter() {
            if glob.is_match_in_set(path.as_bytes()) {
                return true;
            }
        }
        false
    }

    /// Ответ прежним способом, НКА. Для сверки.
    #[doc(hidden)]
    pub fn is_match_by_program(&self, path: &str) -> bool {
        for glob in self.globs.iter() {
            if glob.set_by_program(path.as_bytes()) {
                return true;
            }
        }
        false
    }
}

/// Имя файла: часть после последнего `/`. У `..` имени нет.
fn basename(path: &[u8]) -> &[u8] {
    let mut start = path.len();
    while start > 0 && path[start - 1] != b'/' {
        start -= 1;
    }
    let name = &path[start..];
    if name == b".." { &[] } else { name }
}

/// Расширение вместе с точкой; нет точки — пусто.
fn extension(name: &[u8]) -> &[u8] {
    let mut at = name.len();
    while at > 0 {
        at -= 1;
        if name[at] == b'.' {
            return &name[at..];
        }
    }
    &[]
}

// ── Разбор ──────────────────────────────────────────────────────────────────

const UNCLOSED_CLASS: &str = "unclosed character class; missing ']'";
const UNOPENED_ALTERNATES: &str =
    "unopened alternate group; missing '{' (maybe escape '}' with '[}]'?)";
const UNCLOSED_ALTERNATES: &str =
    "unclosed alternate group; missing '}' (maybe escape '{' with '[{]'?)";

struct Parser {
    chars: Vec<char>,
    at: usize,
    /// Начала незакрытых `{` в `branches`.
    open: Vec<usize>,
    branches: Vec<Vec<Token>>,
    /// Ветви закрытых `{...}`.
    groups: Groups,
}

impl Parser {
    fn new(pattern: &str) -> Parser {
        Parser {
            chars: pattern.chars().collect(),
            at: 0,
            open: Vec::new(),
            branches: vec![Vec::new()],
            groups: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn push(&mut self, token: Token) {
        if let Some(branch) = self.branches.last_mut() {
            branch.push(token);
        }
    }

    fn push_two_stars(&mut self) {
        self.push(Token::ZeroOrMore);
        self.push(Token::ZeroOrMore);
    }

    fn parse(&mut self) -> Result<(), String> {
        while let Some(c) = self.peek() {
            self.at += 1;
            match c {
                '?' => self.push(Token::Any),
                '*' => self.parse_star(),
                '[' => self.parse_class()?,
                '{' => {
                    if self.open.len() >= NEST_LIMIT {
                        return Err(format!(
                            "alternate groups are nested deeper than {NEST_LIMIT}"
                        ));
                    }
                    self.open.push(self.branches.len());
                    self.branches.push(Vec::new());
                }
                '}' => {
                    let Some(start) = self.open.pop() else {
                        return Err(UNOPENED_ALTERNATES.to_string());
                    };
                    let group = self.branches.split_off(start);
                    self.groups.push(group);
                    self.push(Token::Alternates(self.groups.len() - 1));
                }
                ',' if !self.open.is_empty() => self.branches.push(Vec::new()),
                '\\' => {
                    let Some(escaped) = self.peek() else {
                        return Err(String::from("dangling '\\'"));
                    };
                    self.at += 1;
                    self.push(Token::Literal(escaped));
                }
                _ => self.push(Token::Literal(c)),
            }
        }
        Ok(())
    }

    /// `*` и `**`; первая звёздочка уже прочитана.
    fn parse_star(&mut self) {
        let before = if self.at >= 2 {
            Some(self.chars[self.at - 2])
        } else {
            None
        };
        if self.peek() != Some('*') {
            self.push(Token::ZeroOrMore);
            return;
        }
        self.at += 1;
        let next = self.peek();
        let is_first = match self.branches.last() {
            Some(branch) => branch.is_empty(),
            None => true,
        };
        if is_first {
            if next.is_some() && next != Some('/') {
                self.push_two_stars();
            } else {
                self.push(Token::RecursivePrefix);
                if next.is_some() {
                    self.at += 1;
                }
            }
            return;
        }
        let in_group = self.branches.len() > 1;
        if before != Some('/') && !(in_group && (before == Some(',') || before == Some('{'))) {
            self.push_two_stars();
            return;
        }
        let is_suffix = match next {
            None => true,
            Some(',') | Some('}') if in_group => true,
            Some('/') => {
                self.at += 1;
                false
            }
            _ => {
                self.push_two_stars();
                return;
            }
        };
        let last = match self.branches.last_mut() {
            Some(branch) => branch.pop(),
            None => None,
        };
        self.push(match last {
            Some(Token::RecursivePrefix) => Token::RecursivePrefix,
            Some(Token::RecursiveSuffix) => Token::RecursiveSuffix,
            _ if is_suffix => Token::RecursiveSuffix,
            _ => Token::RecursiveZeroOrMore,
        });
    }

    /// `[...]`; открывающая скобка уже прочитана.
    fn parse_class(&mut self) -> Result<(), String> {
        let mut ranges: Vec<(char, char)> = Vec::new();
        let negated = matches!(self.peek(), Some('!') | Some('^'));
        if negated {
            self.at += 1;
        }
        let mut in_range = false;
        loop {
            let Some(c) = self.peek() else {
                return Err(UNCLOSED_CLASS.to_string());
            };
            self.at += 1;
            let first = ranges.is_empty();
            if c == ']' && !first {
                break;
            }
            if c == '-' && !first && !in_range {
                in_range = true;
                continue;
            }
            if in_range && let Some(last) = ranges.last_mut() {
                if c < last.0 {
                    return Err(format!("invalid range; '{}' > '{}'", last.0, c));
                }
                last.1 = c;
            } else {
                ranges.push((c, c));
            }
            in_range = false;
        }
        if in_range {
            ranges.push(('-', '-'));
        }
        self.push(Token::Class { negated, ranges });
        Ok(())
    }
}

// ── Выбор способа ───────────────────────────────────────────────────────────

/// Текст, если все токены — буквы.
fn literal(tokens: &[Token]) -> Option<String> {
    let mut out = String::new();
    for token in tokens {
        let Token::Literal(c) = token else {
            return None;
        };
        out.push(*c);
    }
    Some(out)
}

fn choose_strategy(tokens: &[Token]) -> Strategy {
    if tokens.is_empty() {
        return Strategy::General;
    }
    let recursive = tokens[0] == Token::RecursivePrefix;
    let rest = if recursive { &tokens[1..] } else { tokens };
    let rest_literal = literal(rest);
    if let Some(text) = &rest_literal {
        if recursive && !text.is_empty() && !text.contains('/') {
            return Strategy::BasenameLiteral(text.clone());
        }
        if !recursive {
            return Strategy::Literal(text.clone());
        }
    }
    if let Some(ext) = whole_extension(rest) {
        return Strategy::Extension(ext);
    }
    if let Some(prefix) = whole_prefix(tokens) {
        return Strategy::Prefix(prefix);
    }
    if let Some(text) = rest_literal
        && recursive
        && !text.is_empty()
    {
        return Strategy::Suffix {
            suffix: format!("/{text}"),
            component: true,
        };
    }
    if !rest.is_empty()
        && rest[0] == Token::ZeroOrMore
        && let Some(suffix) = literal(&rest[1..])
        && !suffix.is_empty()
        && suffix != "/"
    {
        return Strategy::Suffix {
            suffix,
            component: false,
        };
    }
    match required_extension(tokens) {
        Some(ext) => Strategy::RequiredExtension(ext),
        None => Strategy::General,
    }
}

/// `*.ext` или `**/*.ext`.
fn whole_extension(rest: &[Token]) -> Option<String> {
    if rest.len() < 2 || rest[0] != Token::ZeroOrMore || rest[1] != Token::Literal('.') {
        return None;
    }
    let tail = literal(&rest[2..])?;
    if tail.contains('.') || tail.contains('/') {
        None
    } else {
        Some(format!(".{tail}"))
    }
}

/// `текст*` или `текст/**`.
fn whole_prefix(tokens: &[Token]) -> Option<String> {
    let last = tokens.len() - 1;
    let prefix = match tokens[last] {
        Token::ZeroOrMore => literal(&tokens[..last])?,
        Token::RecursiveSuffix => format!("{}/", literal(&tokens[..last])?),
        _ => return None,
    };
    if prefix.is_empty() {
        None
    } else {
        Some(prefix)
    }
}

/// Расширение, которым обязано кончаться имя файла.
fn required_extension(tokens: &[Token]) -> Option<String> {
    let mut at = tokens.len();
    while at > 0 {
        at -= 1;
        match tokens[at] {
            Token::Literal('.') => return literal(&tokens[at..]),
            Token::Literal(c) if c != '/' => {}
            _ => return None,
        }
    }
    None
}

// ── Единицы для доказанного сопоставления ───────────────────────────────────

/// Варианты маски без `{...}`: ветвь, от которой ничего не осталось, отбрасывается, как в
/// `emit_alternates`; если отброшены все, группа даёт пустой вариант. `None` — вариантов больше
/// `MOST_VARIANTS`. Глубина рекурсии ограничена `NEST_LIMIT`.
fn expand(groups: &Groups, tokens: &[Token]) -> Option<Vec<Vec<Token>>> {
    let mut lists: Vec<Vec<Token>> = vec![Vec::new()];
    for token in tokens {
        let Token::Alternates(group) = token else {
            for list in lists.iter_mut() {
                list.push(token.clone());
            }
            continue;
        };
        let mut choices: Vec<Vec<Token>> = Vec::new();
        for branch in groups[*group].iter() {
            if is_blank(groups, branch) {
                continue;
            }
            choices.extend(expand(groups, branch)?);
            if choices.len() > MOST_VARIANTS {
                return None;
            }
        }
        if choices.is_empty() {
            continue;
        }
        let mut longer = Vec::new();
        for list in lists.iter() {
            for choice in choices.iter() {
                let mut both = list.clone();
                both.extend(choice.iter().cloned());
                longer.push(both);
                if longer.len() > MOST_VARIANTS {
                    return None;
                }
            }
        }
        lists = longer;
    }
    Some(lists)
}

/// Токены без `{...}` в единицы: так же, как их собирает `Builder::emit`.
fn to_units(tokens: &[Token]) -> Vec<Unit> {
    let mut units = Vec::new();
    for token in tokens {
        match token {
            Token::Literal(c) => {
                let mut text = String::new();
                text.push(*c);
                for byte in text.bytes() {
                    units.push((0, Fit::Byte(byte)));
                }
            }
            Token::Any => units.push((0, Fit::All)),
            Token::ZeroOrMore => units.push((1, Fit::All)),
            // пусто, `/` или `.*/`
            Token::RecursivePrefix => units.push((2, Fit::Byte(b'/'))),
            Token::RecursiveSuffix => {
                units.push((0, Fit::Byte(b'/')));
                units.push((1, Fit::All));
            }
            // `/` или `/.*/`
            Token::RecursiveZeroOrMore => {
                units.push((0, Fit::Byte(b'/')));
                units.push((2, Fit::Byte(b'/')));
            }
            Token::Class { negated, ranges } => {
                units.push((0, Fit::Set(byte_class(*negated, ranges))))
            }
            Token::Alternates(_) => {}
        }
    }
    units
}

// ── Сборка НКА ──────────────────────────────────────────────────────────────

/// Ветви закрытых `{...}`: группа, ветвь, токен.
type Groups = Vec<Vec<Vec<Token>>>;

struct Builder {
    insts: Vec<Inst>,
    classes: Vec<Vec<bool>>,
}

impl Builder {
    fn push(&mut self, inst: Inst) -> usize {
        self.insts.push(inst);
        self.insts.len() - 1
    }

    /// Любое число любых байтов, затем `next`.
    fn any_run(&mut self, next: usize) -> usize {
        let at = self.push(Inst::Match);
        let body = self.push(Inst::Any(at));
        self.insts[at] = Inst::Split(body, next);
        at
    }

    /// Собирает токены с конца; после них выполнение продолжится с `next`.
    /// Глубина рекурсии ограничена `NEST_LIMIT`.
    fn emit(&mut self, groups: &Groups, tokens: &[Token], next: usize) -> usize {
        let mut next = next;
        for i in (0..tokens.len()).rev() {
            next = match &tokens[i] {
                Token::Literal(c) => {
                    let mut text = String::new();
                    text.push(*c);
                    let bytes = text.as_bytes();
                    let mut at = next;
                    for j in (0..bytes.len()).rev() {
                        at = self.push(Inst::Byte(bytes[j], at));
                    }
                    at
                }
                Token::Any => self.push(Inst::Any(next)),
                Token::ZeroOrMore => self.any_run(next),
                Token::RecursivePrefix => {
                    // пусто, `/` или `.*/`
                    let slash = self.push(Inst::Byte(b'/', next));
                    let deep = self.any_run(slash);
                    self.push(Inst::Split(next, deep))
                }
                Token::RecursiveSuffix => {
                    let tail = self.any_run(next);
                    self.push(Inst::Byte(b'/', tail))
                }
                Token::RecursiveZeroOrMore => {
                    // `/` или `/.*/`
                    let slash = self.push(Inst::Byte(b'/', next));
                    let deep = self.any_run(slash);
                    let middle = self.push(Inst::Split(next, deep));
                    self.push(Inst::Byte(b'/', middle))
                }
                Token::Class { negated, ranges } => {
                    self.classes.push(byte_class(*negated, ranges));
                    self.push(Inst::Class(self.classes.len() - 1, next))
                }
                Token::Alternates(group) => self.emit_alternates(groups, *group, next),
            };
        }
        next
    }

    /// Ветвь, от которой ничего не осталось, `globset` отбрасывает;
    /// если отброшены все, группа совпадает с пустым.
    fn emit_alternates(&mut self, groups: &Groups, group: usize, next: usize) -> usize {
        let branches = &groups[group];
        let mut at: Option<usize> = None;
        for i in (0..branches.len()).rev() {
            if is_blank(groups, &branches[i]) {
                continue;
            }
            let start = self.emit(groups, &branches[i], next);
            at = Some(match at {
                Some(other) => self.push(Inst::Split(start, other)),
                None => start,
            });
        }
        at.unwrap_or(next)
    }
}

/// От ветви ничего не осталось: в ней только пустые группы. Глубина рекурсии ограничена `NEST_LIMIT`.
fn is_blank(groups: &Groups, tokens: &[Token]) -> bool {
    for token in tokens {
        let Token::Alternates(group) = token else {
            return false;
        };
        let branches = &groups[*group];
        for i in 0..branches.len() {
            if !is_blank(groups, &branches[i]) {
                return false;
            }
        }
    }
    true
}

/// Класс над байтами. Символ вне ASCII `globset` записывает побайтно, поэтому
/// `[ж]` — это «любой из двух байтов», а граница диапазона — крайний байт.
fn byte_class(negated: bool, ranges: &[(char, char)]) -> Vec<bool> {
    let mut class = vec![negated; 256];
    for &(low, high) in ranges {
        let mut text = String::new();
        text.push(low);
        let mut last = text.len();
        if low != high {
            text.push(high);
        } else {
            last = 0;
        }
        let bytes = text.as_bytes();
        for i in 0..bytes.len() {
            class[bytes[i] as usize] = !negated;
        }
        if last > 0 {
            // между последним байтом начала и первым байтом конца — диапазон
            for byte in bytes[last - 1]..=bytes[last] {
                class[byte as usize] = !negated;
            }
        }
    }
    class
}
