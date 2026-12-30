//! Обход дерева Rust: повторяет `parser/rust_lang.rs` оригинала.
//!
//! Оригинал обходит дерево рекурсивно, здесь — явный стек: порядок записей тот
//! же (сначала узел, потом дети слева направо), а переполнить его нельзя.

use crate::rust_lexer::{Comment, Token, lex};
use crate::rust_macros::macro_calls;
use crate::rust_types::Parser;
use crate::rust_use::use_imports;
use crate::text::{MAX_OWNER, cut, is_plain_name, short_value, slice};
use crate::tree::{Kind, NONE, Role, Tree};
use ci_base::lines::LineIndex;
use ci_base::types::{
    MAX_VISIT_DEPTH, ParseResult, ParsedCall, ParsedClass, ParsedFunction, ParsedImport,
    ParsedVariable, node_hash,
};

#[derive(Debug, Clone, Copy)]
struct Frame {
    node: usize,
    /// Номера в `Visitor::names`: объемлющий тип и объемлющая функция.
    owner: usize,
    function: usize,
    /// Родитель — сам файл.
    top: bool,
    depth: usize,
}

struct Visitor {
    tree: Tree,
    tokens: Vec<Token>,
    comments: Vec<Comment>,
    /// Номер последнего комментария перед каждым токеном.
    before: Vec<usize>,
    lines: LineIndex,
    names: Vec<String>,
    stack: Vec<Frame>,
    result: ParseResult,
}

fn optional(text: &str) -> Option<String> {
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

impl Visitor {
    fn text<'a>(&self, source: &'a str, node: usize) -> &'a str {
        match self.tree.nodes.get(node) {
            Some(found) => slice(source, found.start, found.end),
            None => "",
        }
    }

    fn child_text(&self, source: &str, node: usize, role: Role) -> Option<String> {
        let child = self.tree.child(node, role)?;
        Some(self.text(source, child).to_string())
    }

    fn name(&mut self, text: String) -> usize {
        self.names.push(cut(text.as_str(), MAX_OWNER).to_string());
        self.names.len() - 1
    }

    /// Кладёт детей узла в стек так, чтобы первый оказался сверху.
    fn push_children(&mut self, parent: usize, frame: Frame) {
        let bottom = self.stack.len();
        let mut at = match self.tree.nodes.get(parent) {
            Some(node) => node.first,
            None => NONE,
        };
        while let Some(child) = self.tree.nodes.get(at) {
            self.stack.push(Frame { node: at, ..frame });
            at = child.next;
        }
        let mut low = bottom;
        let mut high = self.stack.len();
        while low + 1 < high {
            high -= 1;
            self.stack.swap(low, high);
            low += 1;
        }
    }

    /// Документирующие комментарии вплотную перед узлом: цепочка `///` или один `/**`.
    fn docstring(&self, source: &str, node: usize) -> Option<String> {
        let token = self.tree.nodes.get(node)?.token;
        let mut at = *self.before.get(token)?;
        let mut parts: Vec<&str> = Vec::new();
        while let Some(comment) = self.comments.get(at) {
            if comment.token != token {
                break;
            }
            let text = slice(source, comment.start, comment.end);
            if comment.line {
                if !text.starts_with("///") {
                    break;
                }
                parts.push(text);
            } else {
                if text.starts_with("/**") {
                    parts.push(text);
                }
                break;
            }
            if at == 0 {
                break;
            }
            at -= 1;
        }
        if parts.is_empty() {
            return None;
        }
        let mut joined = String::new();
        while let Some(part) = parts.pop() {
            joined.push_str(part);
            if !parts.is_empty() {
                joined.push('\n');
            }
        }
        Some(joined)
    }

    fn line(&self, node: usize) -> usize {
        match self.tree.nodes.get(node) {
            Some(found) => self.lines.line_of(found.start),
            None => 0,
        }
    }

    fn end_line(&self, node: usize) -> usize {
        match self.tree.nodes.get(node) {
            Some(found) => self.lines.line_of(found.end),
            None => 0,
        }
    }

    fn visit(&mut self, source: &str, frame: Frame) {
        if frame.depth > MAX_VISIT_DEPTH {
            self.result.mark_too_deep();
            return;
        }
        let kind = match self.tree.nodes.get(frame.node) {
            Some(node) => node.kind,
            None => return,
        };
        let below = Frame {
            top: false,
            depth: frame.depth + 1,
            ..frame
        };
        match kind {
            Kind::Function => self.visit_function(source, frame),
            Kind::Impl => {
                let owner = self
                    .child_text(source, frame.node, Role::Name)
                    .unwrap_or_default();
                let owner = if owner.is_empty() {
                    NONE
                } else {
                    self.name(owner)
                };
                if let Some(body) = self.tree.child(frame.node, Role::Body) {
                    self.push_children(body, Frame { owner, ..below });
                }
            }
            Kind::Struct => {
                self.visit_type(source, frame.node, None);
            }
            Kind::Enum => {
                self.visit_type(source, frame.node, Some("enum"));
            }
            Kind::Trait => {
                let name = self.visit_type(source, frame.node, Some("trait"));
                if name.is_empty() {
                    return;
                }
                let owner = self.name(name);
                if let Some(body) = self.tree.child(frame.node, Role::Body) {
                    self.push_children(body, Frame { owner, ..below });
                }
            }
            Kind::Module => {
                if self.visit_type(source, frame.node, Some("mod")).is_empty() {
                    return;
                }
                if let Some(body) = self.tree.child(frame.node, Role::Body) {
                    self.push_children(
                        body,
                        Frame {
                            owner: NONE,
                            ..below
                        },
                    );
                }
            }
            Kind::Use => self.visit_use(source, frame.node),
            Kind::ExternCrate => self.visit_extern_crate(source, frame.node),
            Kind::Constant => {
                self.visit_variable(source, frame.node);
                if let Some(value) = self.tree.child(frame.node, Role::Value) {
                    self.stack.push(Frame {
                        node: value,
                        ..below
                    });
                }
            }
            Kind::Macro | Kind::MacroRule => {
                self.visit_macro(source, frame, kind == Kind::MacroRule);
            }
            Kind::Call => {
                self.visit_call(source, frame);
                self.push_children(frame.node, below);
            }
            _ => {
                if kind == Kind::Let && frame.top {
                    self.visit_variable(source, frame.node);
                }
                self.push_children(frame.node, below);
            }
        }
    }

    fn visit_function(&mut self, source: &str, frame: Frame) {
        let node = frame.node;
        let name = self
            .child_text(source, node, Role::Name)
            .unwrap_or_default();
        if name.is_empty() {
            return;
        }
        let qualified_name = self.names.get(frame.owner).map(|owner: &String| {
            let mut full = owner.clone();
            full.push_str("::");
            full.push_str(name.as_str());
            full
        });
        let body = self.text(source, node).to_string();
        let marked = match self.tree.nodes.get(node) {
            Some(found) => found.is_async,
            None => false,
        };
        self.result.functions.push(ParsedFunction {
            qualified_name,
            line_start: self.line(node),
            line_end: self.end_line(node),
            args: self.child_text(source, node, Role::Parameters),
            return_type: self.child_text(source, node, Role::ReturnType),
            docstring: self.docstring(source, node),
            node_hash: node_hash(&body),
            body,
            is_async: marked || name == "async",
            name: name.clone(),
            override_type: None,
            override_target: None,
        });
        let function = self.name(name);
        if let Some(body) = self.tree.child(node, Role::Body) {
            self.push_children(
                body,
                Frame {
                    function,
                    top: false,
                    depth: frame.depth + 1,
                    ..frame
                },
            );
        }
    }

    /// Тип, трейт или модуль. Возвращает имя.
    fn visit_type(&mut self, source: &str, node: usize, bases: Option<&str>) -> String {
        let name = self
            .child_text(source, node, Role::Name)
            .unwrap_or_default();
        if name.is_empty() {
            return name;
        }
        let body = self.text(source, node).to_string();
        self.result.classes.push(ParsedClass {
            name: name.clone(),
            line_start: self.line(node),
            line_end: self.end_line(node),
            bases: bases.map(|text: &str| text.to_string()),
            docstring: self.docstring(source, node),
            node_hash: node_hash(&body),
            body,
        });
        name
    }

    fn visit_use(&mut self, source: &str, node: usize) {
        let line = self.line(node);
        let Some(tree) = self.tree.child(node, Role::Value) else {
            return;
        };
        let (from, end) = match self.tree.nodes.get(tree) {
            Some(found) => (found.token, found.end),
            None => return,
        };
        let to = self
            .tokens
            .partition_point(|token: &Token| token.start < end);
        for import in use_imports(source, &self.tokens, from, to) {
            let path = import.path.as_str();
            let (module, name) = match path.rfind("::") {
                Some(cut) => (slice(path, 0, cut), slice(path, cut + 2, path.len())),
                None => ("", path),
            };
            self.result.imports.push(ParsedImport {
                module: optional(module),
                name: Some(name.to_string()),
                alias: import.alias,
                line,
                kind: "use".to_string(),
            });
        }
    }

    /// Внешний крейт — тоже импорт.
    fn visit_extern_crate(&mut self, source: &str, node: usize) {
        let name = self.child_text(source, node, Role::Name);
        let alias = self.child_text(source, node, Role::Alias);
        let line = self.line(node);
        self.result.imports.push(ParsedImport {
            module: None,
            name,
            alias,
            line,
            kind: "extern crate".to_string(),
        });
    }

    fn visit_variable(&mut self, source: &str, node: usize) {
        let name = self
            .child_text(source, node, Role::Name)
            .unwrap_or_default();
        if name.is_empty() {
            return;
        }
        let value = match self.tree.child(node, Role::Value) {
            Some(value) => Some(short_value(self.text(source, value))),
            None => None,
        };
        let line = self.line(node);
        self.result
            .variables
            .push(ParsedVariable { name, value, line });
    }

    fn caller(&self, frame: Frame) -> String {
        match self.names.get(frame.function) {
            Some(name) => name.clone(),
            None => "<module>".to_string(),
        }
    }

    fn visit_macro(&mut self, source: &str, frame: Frame, rules: bool) {
        let open = match self.tree.nodes.get(frame.node) {
            Some(found) => found.token,
            None => return,
        };
        let (calls, too_deep) = macro_calls(
            source,
            &self.tokens,
            &self.comments,
            open,
            frame.depth,
            rules,
        );
        if too_deep {
            self.result.mark_too_deep();
        }
        for (start, end) in calls {
            self.result.calls.push(ParsedCall {
                caller: self.caller(frame),
                callee: slice(source, start, end).to_string(),
                line: self.lines.line_of(start),
            });
        }
    }

    fn visit_call(&mut self, source: &str, frame: Frame) {
        let callee = match self.tree.child(frame.node, Role::Callee) {
            Some(callee) => callee_name(source, &self.tree, callee),
            None => return,
        };
        if callee.is_empty() {
            return;
        }
        let caller = self.caller(frame);
        let line = self.line(frame.node);
        self.result.calls.push(ParsedCall {
            caller,
            callee,
            line,
        });
    }
}

/// Имя вызываемого; пустая строка — имени нет (вызывается результат выражения).
/// То же, что `callee_name` в callee.rs оригинала: не больше 16 спусков.
pub fn callee_name(source: &str, tree: &Tree, node: usize) -> String {
    let mut at = match tree.nodes.get(node) {
        // TypeScript: `await load<T>(1)` грамматика разбирает как `(await load)<T>(1)`.
        // Только без скобок: в `(await handler)(1)` вызывается результат ожидания.
        Some(found) if found.kind == Kind::Await => found.first,
        _ => node,
    };
    let mut step = 0;
    while step < 16 {
        let found = match tree.nodes.get(at) {
            Some(found) => found,
            None => return String::new(),
        };
        match found.kind {
            Kind::Paren | Kind::NonNull => at = found.first,
            Kind::Member | Kind::Path => match tree.child(at, Role::Name) {
                Some(name) => at = name,
                None => return String::new(),
            },
            _ => break,
        }
        step += 1;
    }
    let text = match tree.nodes.get(at) {
        Some(found) => slice(source, found.start, found.end),
        None => "",
    };
    if is_plain_name(text) {
        text.to_string()
    } else {
        String::new()
    }
}

pub fn parse_rust(source: &str) -> ParseResult {
    let lexed = lex(source);
    let mut before: Vec<usize> = Vec::with_capacity(lexed.tokens.len());
    for token in &lexed.tokens {
        before.push(token.comment);
    }
    let mut parser = Parser::new(lexed);
    let root = parser.parse_file();
    let too_deep = parser.too_deep;
    let mut visitor = Visitor {
        tree: parser.tree,
        tokens: parser.tokens,
        comments: parser.comments,
        before,
        lines: LineIndex::new(source),
        names: Vec::new(),
        stack: Vec::new(),
        result: ParseResult {
            lines_total: source.lines().count(),
            ..ParseResult::default()
        },
    };
    let top = Frame {
        node: root,
        owner: NONE,
        function: NONE,
        top: true,
        depth: 0,
    };
    visitor.push_children(root, top);
    while let Some(frame) = visitor.stack.pop() {
        visitor.visit(source, frame);
    }
    if too_deep {
        visitor.result.mark_too_deep();
    }
    visitor.result
}
