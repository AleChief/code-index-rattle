//! HTML: элементы с `id`, формы, поля, ссылки, встроенные скрипты и стили.
//!
//! Вложенность элементов считается по правилам внешнего сканера грамматики
//! tree-sitter-html: какие теги пустые, какие закрываются сами и что делает
//! закрывающий тег, который не подходит к верхнему открытому.

use crate::text::{byte_at, char_at, slice};
use ci_base::lines::LineIndex;
use ci_base::types::{
    MAX_VISIT_DEPTH, ParseResult, ParsedClass, ParsedFunction, ParsedImport, ParsedVariable,
    node_hash,
};

/// Известные теги; номер в таблице — тип тега. Первые `VOID` — пустые.
const TAGS: [&str; 125] = [
    "area",
    "base",
    "basefont",
    "bgsound",
    "br",
    "col",
    "command",
    "embed",
    "frame",
    "hr",
    "image",
    "img",
    "input",
    "isindex",
    "keygen",
    "link",
    "menuitem",
    "meta",
    "nextid",
    "param",
    "source",
    "track",
    "wbr",
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "audio",
    "b",
    "bdi",
    "bdo",
    "blockquote",
    "body",
    "button",
    "canvas",
    "caption",
    "cite",
    "code",
    "colgroup",
    "data",
    "datalist",
    "dd",
    "del",
    "details",
    "dfn",
    "dialog",
    "div",
    "dl",
    "dt",
    "em",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hgroup",
    "html",
    "i",
    "iframe",
    "ins",
    "kbd",
    "label",
    "legend",
    "li",
    "main",
    "map",
    "mark",
    "math",
    "menu",
    "meter",
    "nav",
    "noscript",
    "object",
    "ol",
    "optgroup",
    "option",
    "output",
    "p",
    "picture",
    "pre",
    "progress",
    "q",
    "rb",
    "rp",
    "rt",
    "rtc",
    "ruby",
    "s",
    "samp",
    "script",
    "section",
    "select",
    "slot",
    "small",
    "span",
    "strong",
    "style",
    "sub",
    "summary",
    "sup",
    "svg",
    "table",
    "tbody",
    "td",
    "template",
    "textarea",
    "tfoot",
    "th",
    "thead",
    "time",
    "title",
    "tr",
    "u",
    "ul",
    "var",
    "video",
];

const VOID: usize = 23;
/// Тип всех прочих тегов: у них сравнивается ещё и имя.
const CUSTOM: usize = TAGS.len();

/// Теги, перед которыми абзац `<p>` закрывается сам.
const CLOSES_PARAGRAPH: [&str; 26] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "details",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
];

fn tag_kind(name: &str) -> usize {
    let mut at = 0;
    while at < TAGS.len() {
        if TAGS[at].len() == name.len() && TAGS[at].eq_ignore_ascii_case(name) {
            return at;
        }
        at += 1;
    }
    CUSTOM
}

fn tag_text(kind: usize) -> &'static str {
    match TAGS.get(kind) {
        Some(name) => name,
        None => "",
    }
}

/// Может ли тег `child` лежать прямо в `parent`.
fn can_contain(parent: usize, child: usize) -> bool {
    let child = tag_text(child);
    match tag_text(parent) {
        "li" => child != "li",
        "dt" | "dd" => child != "dt" && child != "dd",
        "p" => !CLOSES_PARAGRAPH.contains(&child),
        "colgroup" => child == "col",
        "rb" | "rt" | "rp" => child != "rb" && child != "rt" && child != "rp",
        "optgroup" => child != "optgroup",
        "tr" => child != "tr",
        "td" | "th" => child != "td" && child != "th" && child != "tr",
        _ => true,
    }
}

#[derive(Debug, Clone, Copy)]
struct Attribute {
    name: (usize, usize),
    value: (usize, usize),
}

#[derive(Debug, Clone, Copy)]
struct Element {
    kind: usize,
    name: (usize, usize),
    start: usize,
    /// Пока элемент не закрыт, это конец его открывающего тега.
    end: usize,
    depth: usize,
    /// Атрибуты в `Scanner::attributes`: с какого и сколько.
    attributes: (usize, usize),
    /// Содержимое `<script>` или `<style>`.
    raw: (usize, usize),
}

struct Scanner<'a> {
    source: &'a str,
    bytes: &'a [u8],
    at: usize,
    elements: Vec<Element>,
    attributes: Vec<Attribute>,
    /// Номера открытых элементов.
    open: Vec<usize>,
    /// Сколько открыто элементов каждого типа: чтобы не искать по стеку.
    counts: [usize; CUSTOM + 1],
    /// Дальше конца комментария `-->` в файле нет.
    no_comment_end: bool,
}

impl Scanner<'_> {
    fn byte(&self) -> u8 {
        byte_at(self.bytes, self.at)
    }

    fn at_end(&self) -> bool {
        self.at >= self.bytes.len()
    }

    fn skip_spaces(&mut self) {
        while let Some((found, length)) = char_at(self.bytes, self.at) {
            if !found.is_whitespace() {
                return;
            }
            self.at += length;
        }
    }

    /// Место за ближайшим `byte`, начиная с `at`; нет такого — конец файла.
    fn skip_past(&mut self, byte: u8) {
        while !self.at_end() {
            self.at += 1;
            if byte_at(self.bytes, self.at - 1) == byte {
                return;
            }
        }
    }

    /// Конец имени тега, которое начинается в `at`.
    fn name_end(&self, at: usize) -> usize {
        let mut end = at;
        while let Some((found, length)) = char_at(self.bytes, end) {
            if !found.is_alphanumeric() && found != '-' && found != ':' {
                break;
            }
            end += length;
        }
        end
    }

    fn top(&self) -> Option<Element> {
        let index = *self.open.last()?;
        self.elements.get(index).copied()
    }

    /// Закрывает верхний элемент; его текст кончается в `end`.
    fn pop(&mut self, end: usize) {
        if let Some(index) = self.open.pop() {
            if let Some(element) = self.elements.get_mut(index) {
                element.end = end;
                self.counts[element.kind] -= 1;
            }
        }
    }

    /// Тот же ли это тег: у неизвестных сравнивается имя без учёта регистра.
    fn same_tag(&self, element: &Element, kind: usize, name: (usize, usize)) -> bool {
        if element.kind != kind {
            return false;
        }
        let left = slice(self.source, element.name.0, element.name.1);
        let right = slice(self.source, name.0, name.1);
        kind != CUSTOM || left == right || left.to_uppercase() == right.to_uppercase()
    }

    fn run(&mut self) {
        while !self.at_end() {
            if self.byte() != b'<' {
                self.at += 1;
                continue;
            }
            match byte_at(self.bytes, self.at + 1) {
                b'!' => self.skip_markup(),
                b'/' => self.end_tag(),
                _ => self.start_tag(),
            }
        }
        self.finish();
    }

    /// `<!-- … -->` или `<!doctype …>`.
    fn skip_markup(&mut self) {
        self.at += 2;
        if self.byte() != b'-' || byte_at(self.bytes, self.at + 1) != b'-' || self.no_comment_end {
            self.skip_past(b'>');
            return;
        }
        let mut at = self.at + 2;
        let mut dashes = 0;
        while at < self.bytes.len() {
            match self.bytes[at] {
                b'-' => dashes += 1,
                b'>' if dashes >= 2 => {
                    self.at = at + 1;
                    return;
                }
                _ => dashes = 0,
            }
            at += 1;
        }
        self.no_comment_end = true;
        self.skip_past(b'>');
    }

    fn end_tag(&mut self) {
        let start = self.at;
        let near = (start + 2, self.name_end(start + 2));
        if near.1 > near.0 {
            let kind = tag_kind(slice(self.source, near.0, near.1));
            // Закрывающий тег не к верхнему элементу: пока где-то глубже открыт
            // тег того же типа, верхние закрываются сами.
            while let Some(top) = self.top() {
                if self.same_tag(&top, kind, near) || self.counts[kind] == 0 {
                    break;
                }
                self.pop(start);
            }
        }
        self.at = start + 2;
        self.skip_spaces();
        let name = (self.at, self.name_end(self.at));
        self.skip_past(b'>');
        if let Some(top) = self.top() {
            if name.1 > name.0
                && self.same_tag(&top, tag_kind(slice(self.source, name.0, name.1)), name)
            {
                self.pop(self.at);
            }
        }
    }

    fn start_tag(&mut self) {
        let start = self.at;
        let near_end = self.name_end(start + 1);
        let near = tag_kind(slice(self.source, start + 1, near_end));
        while let Some(top) = self.top() {
            if top.kind >= VOID && (near_end == start + 1 || can_contain(top.kind, near)) {
                break;
            }
            self.pop(start);
        }
        self.at = start + 1;
        self.skip_spaces();
        let name = (self.at, self.name_end(self.at));
        if name.0 == name.1 {
            // Просто знак «меньше».
            self.at = start + 1;
            return;
        }
        self.at = name.1;
        let first = self.attributes.len();
        let closed = match self.tag_rest() {
            Some(closed) => closed,
            None => return,
        };
        let kind = tag_kind(slice(self.source, name.0, name.1));
        let element = Element {
            kind,
            name,
            start,
            end: self.at,
            depth: self.open.len(),
            attributes: (first, self.attributes.len() - first),
            raw: (self.at, self.at),
        };
        self.open.push(self.elements.len());
        self.elements.push(element);
        self.counts[kind] += 1;
        let raw = is_raw(kind);
        if closed && raw {
            // `<script src="a.js"/>`: содержимого нет.
            self.open.pop();
            self.counts[kind] -= 1;
        } else if closed {
            self.pop(self.at);
        } else if raw {
            self.raw_text(kind);
        }
    }

    /// Атрибуты до `>` включительно. Ответ — был ли это `/>`; `None` — файл
    /// кончился внутри тега.
    fn tag_rest(&mut self) -> Option<bool> {
        loop {
            self.skip_spaces();
            match self.byte() {
                0 if self.at_end() => return None,
                b'>' => {
                    self.at += 1;
                    return Some(false);
                }
                // Комментарий грамматика пропускает и внутри тега.
                b'<' if self.bytes[self.at..].starts_with(b"<!--") => self.skip_markup(),
                // Забытая `>`: дальше уже следующий тег.
                b'<' => return Some(false),
                b'/' => {
                    self.at += 1;
                    if self.byte() == b'>' {
                        self.at += 1;
                        return Some(true);
                    }
                }
                b'"' | b'\'' => {
                    // Лишняя кавычка: остаток тега разобрать нельзя.
                    self.skip_past(b'>');
                    return Some(false);
                }
                b'=' => self.at += 1,
                _ => self.attribute()?,
            }
        }
    }

    /// `имя`, `имя=значение`, `имя="значение"`. `None` — значение не закрыто.
    fn attribute(&mut self) -> Option<()> {
        let start = self.at;
        self.skip_word(true);
        let name = (start, self.at);
        let mut value = (start, start);
        self.skip_spaces();
        if self.byte() == b'=' {
            self.at += 1;
            self.skip_spaces();
            let quote = self.byte();
            if quote == b'"' || quote == b'\'' {
                self.at += 1;
                let from = self.at;
                while self.byte() != quote {
                    if self.at_end() {
                        return None;
                    }
                    self.at += 1;
                }
                value = (from, self.at);
                self.at += 1;
            } else {
                let from = self.at;
                self.skip_word(false);
                value = (from, self.at);
            }
        }
        self.attributes.push(Attribute { name, value });
        Some(())
    }

    /// Имя атрибута (`slash` — кончается и на `/`) или значение без кавычек.
    fn skip_word(&mut self, slash: bool) {
        while let Some((found, length)) = char_at(self.bytes, self.at) {
            if found.is_whitespace()
                || matches!(found, '<' | '>' | '"' | '\'' | '=')
                || (slash && found == '/')
            {
                return;
            }
            self.at += length;
        }
    }

    /// Текст `<script>` или `<style>` до закрывающего тега. Поиск повторяет
    /// сканер: после несовпадения сравнение начинается с начала образца.
    fn raw_text(&mut self, kind: usize) {
        let start = self.at;
        let pattern: &[u8] = if tag_text(kind) == "script" {
            b"</script"
        } else {
            b"</style"
        };
        let mut matched = 0;
        let mut end = start;
        while !self.at_end() {
            let found = self.byte().to_ascii_lowercase() == byte_at(pattern, matched);
            self.at += 1;
            if !found {
                matched = 0;
                end = self.at;
                continue;
            }
            matched += 1;
            if matched == pattern.len() {
                self.skip_past(b'>');
                if let Some(&index) = self.open.last() {
                    self.elements[index].raw = (start, end);
                }
                self.pop(self.at);
                return;
            }
        }
    }

    /// Конец файла: что ещё открыто, закрывается само. Остальное — кусок страницы,
    /// у которого закрывающие теги лежат в другом файле (`header.html`): от такого
    /// элемента в индекс идёт открывающий тег.
    fn finish(&mut self) {
        let end = self.bytes.len();
        while let Some(top) = self.top() {
            let name = tag_text(top.kind);
            if top.kind >= VOID && !matches!(name, "html" | "head" | "body" | "colgroup") {
                break;
            }
            self.pop(end);
        }
        // Один незакрытый элемент tree-sitter достраивает, несколько — нет.
        if self.open.len() == 1 {
            let last = slice(self.source, 0, end).trim_end().len();
            self.pop(last);
        }
    }

    fn attribute_value(&self, element: &Element, name: &str) -> Option<String> {
        let (first, count) = element.attributes;
        for at in first..first + count {
            let found = self.attributes.get(at)?;
            if slice(self.source, found.name.0, found.name.1).eq_ignore_ascii_case(name) {
                return Some(slice(self.source, found.value.0, found.value.1).to_string());
            }
        }
        None
    }
}

fn is_raw(kind: usize) -> bool {
    matches!(tag_text(kind), "script" | "style")
}

/// Имя с номером строки: `inline_script_12`.
fn numbered(prefix: &str, line: usize) -> String {
    let mut name = prefix.to_string();
    name.push_str(line.to_string().as_str());
    name
}

struct Records {
    lines: LineIndex,
    result: ParseResult,
}

impl Records {
    fn import(&mut self, module: Option<String>, kind: &str, line: usize) {
        if module.is_some() {
            self.result.imports.push(ParsedImport {
                module,
                name: None,
                alias: None,
                line,
                kind: kind.to_string(),
            });
        }
    }

    fn variable(&mut self, name: String, value: Option<String>, line: usize) {
        self.result
            .variables
            .push(ParsedVariable { name, value, line });
    }

    fn raw_element(&mut self, scanner: &Scanner, element: &Element) {
        let line_start = self.lines.line_of(element.start);
        let script = tag_text(element.kind) == "script";
        if script {
            let src = scanner.attribute_value(element, "src");
            if src.is_some() {
                self.import(src, "script", line_start);
                return;
            }
        }
        let body = slice(scanner.source, element.raw.0, element.raw.1).to_string();
        if body.trim().is_empty() {
            return;
        }
        self.result.functions.push(ParsedFunction {
            name: numbered(
                if script {
                    "inline_script_"
                } else {
                    "inline_style_"
                },
                line_start,
            ),
            line_start,
            line_end: self.lines.line_of(element.end),
            node_hash: node_hash(&body),
            body,
            ..ParsedFunction::default()
        });
    }

    fn element(&mut self, scanner: &Scanner, element: &Element) {
        let line = self.lines.line_of(element.start);
        let tag = slice(scanner.source, element.name.0, element.name.1).to_lowercase();
        let id = scanner.attribute_value(element, "id");
        let name = scanner.attribute_value(element, "name");
        let class_name = if tag == "form" {
            match id.or_else(|| name.clone()) {
                Some(given) => {
                    let mut full = "form_".to_string();
                    full.push_str(given.as_str());
                    Some(full)
                }
                None => Some(numbered("form_", line)),
            }
        } else {
            id
        };
        if let Some(class_name) = class_name {
            let body = slice(scanner.source, element.start, element.end).to_string();
            self.result.classes.push(ParsedClass {
                name: class_name,
                line_start: line,
                line_end: self.lines.line_of(element.end),
                bases: Some(tag.clone()),
                docstring: None,
                node_hash: node_hash(&body),
                body,
            });
        }
        if matches!(tag.as_str(), "input" | "select" | "textarea") {
            if let Some(name) = name {
                let value = scanner
                    .attribute_value(element, "value")
                    .or_else(|| scanner.attribute_value(element, "type"));
                self.variable(name, value, line);
            }
        }
        if let Some(list) = scanner.attribute_value(element, "class") {
            self.style_classes(list.as_str(), tag.as_str(), line);
        }
        match tag.as_str() {
            "a" => self.import(scanner.attribute_value(element, "href"), "link", line),
            "link" => {
                let rel = scanner
                    .attribute_value(element, "rel")
                    .unwrap_or_else(|| "stylesheet".to_string());
                self.import(scanner.attribute_value(element, "href"), rel.as_str(), line);
            }
            "img" | "iframe" | "video" | "audio" | "source" | "embed" => {
                self.import(scanner.attribute_value(element, "src"), tag.as_str(), line);
            }
            _ => {}
        }
    }

    /// `class="a b"` — переменные `class:a` и `class:b`.
    fn style_classes(&mut self, list: &str, tag: &str, line: usize) {
        for word in list.split(|found: char| found.is_whitespace()) {
            if !word.is_empty() {
                let mut name = "class:".to_string();
                name.push_str(word);
                self.variable(name, Some(tag.to_string()), line);
            }
        }
    }
}

pub fn parse_html(source: &str) -> ParseResult {
    let mut scanner = Scanner {
        source,
        bytes: source.as_bytes(),
        at: 0,
        elements: Vec::new(),
        attributes: Vec::new(),
        open: Vec::new(),
        counts: [0; CUSTOM + 1],
        no_comment_end: false,
    };
    scanner.run();
    let mut records = Records {
        lines: LineIndex::new(source),
        result: ParseResult {
            lines_total: source.lines().count(),
            ..ParseResult::default()
        },
    };
    for element in &scanner.elements {
        if element.depth > MAX_VISIT_DEPTH {
            continue;
        }
        if is_raw(element.kind) {
            records.raw_element(&scanner, element);
        } else {
            records.element(&scanner, element);
        }
    }
    records.result
}
