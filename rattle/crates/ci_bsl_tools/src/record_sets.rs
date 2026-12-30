//! Наборы движений в тексте процедуры: флаг `Движения.<Регистр>.Записывать = Истина`,
//! запись через переменную и наборы, переданные дальше.
//!
//! Выражения те же, что в оригинале. Групп захвата у `ci_match` нет, поэтому части
//! совпадения находит разбор самого совпадения.

use ci_match::{Regex, Searcher};
use std::collections::HashMap;

/// Члены вызова, которыми движение записывается в набор.
const WRITE_MEMBERS: [&str; 4] = ["добавить", "записать", "add", "write"];
/// Заполнение набора целиком — запись только по конкретному регистру.
const LOAD_MEMBERS: [&str; 2] = ["загрузить", "load"];
/// Флаг записи набора и вид, в котором он попадает в `member`.
const WRITE_FLAGS: [(&str, &str); 2] = [
    ("записывать", "Записывать = Истина"),
    ("write", "Write = True"),
];

const HEADS: &str = "движения|registerrecords";
const WORD: &str = r"[\p{L}_][\p{L}\p{N}_]*";

/// Коллекция движений документа на любом из двух языков.
pub fn is_movements(name: &str) -> bool {
    let name = name.to_lowercase();
    name == "движения" || name == "registerrecords"
}

pub fn is_write_member(lower: &str) -> bool {
    WRITE_MEMBERS.contains(&lower)
}

pub fn is_load_member(lower: &str) -> bool {
    LOAD_MEMBERS.contains(&lower)
}

fn flag_shown(lower: &str) -> Option<&'static str> {
    for (flag, shown) in WRITE_FLAGS.iter() {
        if *flag == lower {
            return Some(*shown);
        }
    }
    None
}

/// Находка в теле процедуры; `line` — номер строки тела с нуля.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub register: String,
    pub line: usize,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Вызов записывающего члена.
    Call(String),
    /// Флаг записи: набор платформа записывает после проведения.
    Flag(String),
    /// Набор передан дальше: параметром, в структуру, в другую переменную.
    PassedOn,
}

/// Переменная с набором движений.
struct SetVariable {
    register: String,
    line: usize,
    written: bool,
}

/// Поиск наборов движений; память выражений живёт между процедурами.
pub struct Scanner {
    heads: Searcher,
    flag: Searcher,
    bare_set: Searcher,
    movement_set: Searcher,
    member_access: Searcher,
}

fn searcher(pattern: String) -> Option<Searcher> {
    match Regex::new(pattern.as_str()) {
        Ok(regex) => Some(regex.searcher()),
        Err(_) => None,
    }
}

impl Scanner {
    /// `None` невозможен: выражения постоянные.
    pub fn new() -> Option<Scanner> {
        // После литерала оператор обязан закончиться: логическое выражение может
        // продолжиться на следующей строке, в том числе после комментария.
        let flag = format!(
            concat!(
                r"(?im)^[ \t]*(?:{heads})\.([\p{{L}}\p{{N}}_]+)",
                r"\.(записывать|write)[ \t]*=[ \t]*(?:Истина|True)\b",
                r"(?:[ \t\r\n]|//[^\r\n]*)*(?:;|(?:КонецПроцедуры|EndProcedure|КонецФункции|EndFunction",
                r"|КонецЕсли|EndIf|ИначеЕсли|ElsIf|Иначе|Else|КонецЦикла|EndDo|КонецПопытки|EndTry|Исключение|Except)\b)",
            ),
            heads = HEADS,
        );
        // Набор сам по себе: после имени регистра нет ни `.`, ни `[`.
        let bare_set = format!(
            r"(?i)(?:{HEADS})\s*\.\s*{WORD}(?:[ \t]*[^.\[ \t\p{{L}}\p{{N}}_]|[ \t]+[\p{{L}}\p{{N}}_]|[ \t]*\z)"
        );
        let movement_set = format!(r"(?i)(?:^|[^\p{{L}}\p{{N}}_])(?:{HEADS})\s*\.\s*({WORD})");
        let member_access = format!(
            r"(?i)(?:^|[^\p{{L}}\p{{N}}_.])({WORD})\s*\.\s*({WORD})\s*(\(|=\s*(?:Истина|True)\s*$)?"
        );
        Some(Scanner {
            heads: searcher(format!("(?i)(?:{HEADS})"))?,
            flag: searcher(flag)?,
            bare_set: searcher(bare_set)?,
            movement_set: searcher(movement_set)?,
            member_access: searcher(member_access)?,
        })
    }

    /// Флаги записи; `register` — имя без вида объекта.
    pub fn flags(&mut self, body: &str) -> Vec<Found> {
        let mut out = Vec::new();
        let mut from = 0;
        while let Some((start, end)) = self.flag.find_at(body, from) {
            from = end;
            let mut parts = body[start..end].splitn(3, '.');
            parts.next();
            let register = parts.next().unwrap_or("");
            let rest = parts.next().unwrap_or("");
            let name = match rest.find([' ', '\t', '=']) {
                Some(at) => rest[..at].to_lowercase(),
                None => continue,
            };
            if let Some(shown) = flag_shown(name.as_str()) {
                out.push(Found {
                    register: register.to_string(),
                    line: body[..start].matches('\n').count(),
                    action: Action::Flag(shown.to_string()),
                });
            }
        }
        out
    }

    /// Записи через переменные и наборы, переданные дальше. `declared` — полные имена
    /// регистров по именам в нижнем регистре.
    ///
    /// Переменная прослеживается внутри одной процедуры: новое присваивание меняет её
    /// набор, как при выполнении сверху вниз.
    pub fn record_sets(&mut self, body: &str, declared: &HashMap<String, String>) -> Vec<Found> {
        let mut out = Vec::new();
        if !self.bare_set.is_match(body) {
            return out;
        }
        let mut variables: HashMap<String, SetVariable> = HashMap::new();
        let mut number = 0;
        for line in body.lines() {
            // Пока набора в переменной нет, интересна только строка с коллекцией.
            if !variables.is_empty() || self.heads.is_match(line) {
                let code = code_of_line(line);
                for statement in code.split(';') {
                    self.member_calls(statement, number, &mut variables, &mut out);
                    self.assignments(statement, number, declared, &mut variables, &mut out);
                }
            }
            number += 1;
        }
        let mut left: Vec<SetVariable> = Vec::new();
        for (_, variable) in variables {
            if !variable.written {
                left.push(variable);
            }
        }
        // Оригинал обходит оставшиеся переменные в случайном порядке.
        left.sort_by(|a, b| {
            a.line
                .cmp(&b.line)
                .then_with(|| a.register.cmp(&b.register))
        });
        for variable in left {
            out.push(passed_on(variable));
        }
        out
    }

    /// Запись членом переменной: `Набор.Записать()`, `Набор.Записывать = Истина`.
    fn member_calls(
        &mut self,
        statement: &str,
        number: usize,
        variables: &mut HashMap<String, SetVariable>,
        out: &mut Vec<Found>,
    ) {
        if variables.is_empty() {
            return;
        }
        let mut from = 0;
        while let Some((start, end)) = self.member_access.find_at(statement, from) {
            from = end;
            let (owner, member, tail) = match split_access(&statement[start..end]) {
                Some(parts) => parts,
                None => continue,
            };
            let variable = match variables.get_mut(owner.to_lowercase().as_str()) {
                Some(variable) => variable,
                None => continue,
            };
            let lower = member.to_lowercase();
            let action = if tail == "(" {
                if !is_write_member(lower.as_str()) && !is_load_member(lower.as_str()) {
                    continue;
                }
                Action::Call(member.to_string())
            } else if tail.starts_with('=') {
                match flag_shown(lower.as_str()) {
                    Some(shown) => Action::Flag(shown.to_string()),
                    None => continue,
                }
            } else {
                continue;
            };
            variable.written = true;
            out.push(Found {
                register: variable.register.clone(),
                line: number,
                action,
            });
        }
    }

    /// Наборы, взятые целиком: присвоены переменной либо переданы дальше.
    fn assignments(
        &mut self,
        statement: &str,
        number: usize,
        declared: &HashMap<String, String>,
        variables: &mut HashMap<String, SetVariable>,
        out: &mut Vec<Found>,
    ) {
        let assigned = split_assignment(statement);
        let mut taken: Option<&String> = None;
        let mut from = 0;
        while let Some((start, end)) = self.movement_set.find_at(statement, from) {
            from = end;
            let found = &statement[start..end];
            let name_at = match found.rfind(|c: char| c == '.' || c.is_whitespace()) {
                Some(at) => start + at + char_len(&found[at..]),
                None => continue,
            };
            let register = match declared.get(statement[name_at..end].to_lowercase().as_str()) {
                Some(register) => register,
                None => continue,
            };
            // `Движения.<Регистр>.Член` разбирают вызовы и поиск флагов, а обход строк
            // набора никуда его не передаёт.
            let before = statement[..start].trim_end().to_lowercase();
            let next = statement[end..].trim_start();
            if next.starts_with('.')
                || next.starts_with('[')
                || before.ends_with(" из")
                || before.ends_with(" in")
            {
                continue;
            }
            let is_whole = match assigned {
                Some((_, value, value_end)) => value_end == end && !value.contains(['(', ',', ' ']),
                None => false,
            };
            if is_whole {
                taken = Some(register);
            } else {
                let register = register.clone();
                out.push(Found {
                    register,
                    line: number,
                    action: Action::PassedOn,
                });
            }
        }
        let target = match assigned {
            Some((target, _, _)) => target.to_lowercase(),
            None => return,
        };
        let previous = match taken {
            Some(register) => {
                let register = register.clone();
                variables.insert(
                    target,
                    SetVariable {
                        register,
                        line: number,
                        written: false,
                    },
                )
            }
            None => variables.remove(target.as_str()),
        };
        if let Some(previous) = previous {
            if !previous.written {
                out.push(passed_on(previous));
            }
        }
    }
}

fn passed_on(variable: SetVariable) -> Found {
    Found {
        register: variable.register,
        line: variable.line,
        action: Action::PassedOn,
    }
}

fn char_len(text: &str) -> usize {
    match text.chars().next() {
        Some(c) => c.len_utf8(),
        None => 0,
    }
}

fn is_word_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_word_char(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

/// Имя в начале текста: `[\p{L}_][\p{L}\p{N}_]*`. Возвращает имя и остаток.
fn split_word(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with(is_word_start) {
        return None;
    }
    match text.find(|c: char| !is_word_char(c)) {
        Some(at) => Some((&text[..at], &text[at..])),
        None => Some((text, "")),
    }
}

/// Части обращения к члену: имя, член и то, что за ним, — `(`, `= Истина` или пусто.
fn split_access(found: &str) -> Option<(&str, &str, &str)> {
    // Первым символом совпадения может быть разделитель перед именем.
    let (owner, rest) = match split_word(found) {
        Some(parts) => parts,
        None => split_word(&found[char_len(found)..])?,
    };
    let rest = rest.trim_start().strip_prefix('.')?;
    let (member, rest) = split_word(rest.trim_start())?;
    Some((owner, member, rest.trim_start()))
}

/// `Имя = значение`: имя, значение без пробелов по краям и место его конца.
fn split_assignment(statement: &str) -> Option<(&str, &str, usize)> {
    let (target, rest) = split_word(statement.trim_start())?;
    let value = rest.trim_start().strip_prefix('=')?.trim_start();
    // Пробелы справа отрезаются последними, поэтому конец считается от начала.
    let end = statement.trim_end().len();
    let value = value.trim_end();
    if value.is_empty() {
        return Some((target, value, statement.len()));
    }
    Some((target, value, end))
}

/// Код строки без комментария и содержимого литералов. Продолжение многострочного
/// литерала (`|…`) — текст, а не код.
fn code_of_line(line: &str) -> String {
    if line.trim_start().starts_with('|') {
        return String::new();
    }
    let mut out = String::with_capacity(line.len());
    let mut in_literal = false;
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        if c == '"' {
            in_literal = !in_literal;
        } else if in_literal {
            continue;
        } else if c == '/' && rest.peek() == Some(&'/') {
            break;
        } else {
            out.push(c);
        }
    }
    out
}
