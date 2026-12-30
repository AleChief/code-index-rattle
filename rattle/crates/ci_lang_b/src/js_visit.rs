//! Обход дерева JavaScript и TypeScript: повторяет `parser/javascript.rs` и
//! `parser/typescript.rs` оригинала вместе с их особенностями.
//!
//! Обход — на явном стеке: порядок записей тот же, что у рекурсии оригинала
//! (сначала узел, потом дети слева направо), а переполнить его нельзя.

use crate::js_lexer::{Comment, Lexed, lex};
use crate::js_types::Parser;
use crate::rust_visit::callee_name;
use crate::text::{MAX_MODULE, MAX_OWNER, cut, short_value, slice, unquote};
use crate::tree::{Kind, NONE, Role, Tree};
use ci_base::lines::LineIndex;
use ci_base::types::{
    MAX_VISIT_DEPTH, ParseResult, ParsedCall, ParsedClass, ParsedFunction, ParsedImport,
    ParsedVariable, node_hash,
};

#[derive(Debug, Clone, Copy)]
struct Frame {
    node: usize,
    /// Номера в `Visitor::names`: объемлющий класс и объемлющая функция.
    class: usize,
    function: usize,
    /// Родитель — файл или `export`: только там переменные идут в индекс.
    outer: bool,
    /// Узел `const …`, если это одно из его объявлений.
    declaration: usize,
    depth: usize,
}

struct Visitor {
    tree: Tree,
    comments: Vec<Comment>,
    /// Номер последнего комментария перед каждым токеном.
    before: Vec<usize>,
    lines: LineIndex,
    names: Vec<String>,
    stack: Vec<Frame>,
    result: ParseResult,
    typescript: bool,
}

/// Что записать о функции, кроме общего для всех видов.
struct Signature {
    name: String,
    /// Узел с параметрами и типом результата.
    head: usize,
    args: Option<String>,
    docstring: Option<String>,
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
        self.push_some(parent, frame, &[]);
    }

    /// То же для детей на местах `roles`; пустой список — для всех.
    fn push_some(&mut self, parent: usize, frame: Frame, roles: &[Role]) {
        let bottom = self.stack.len();
        let mut at = match self.tree.nodes.get(parent) {
            Some(node) => node.first,
            None => NONE,
        };
        while let Some(child) = self.tree.nodes.get(at) {
            if roles.is_empty() || roles.contains(&child.role) {
                self.stack.push(Frame { node: at, ..frame });
            }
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

    /// Значения параметров, образцы и декораторы, но не типы: в `(a: {b(): void})`
    /// функции `b` нет.
    fn push_parameters(&mut self, head: usize, frame: Frame) {
        let mut parameters = Vec::new();
        let mut at = match self.tree.child(head, Role::Parameters) {
            Some(list) => self.tree.nodes[list].first,
            None => NONE,
        };
        while let Some(parameter) = self.tree.nodes.get(at) {
            parameters.push(at);
            at = parameter.next;
        }
        while let Some(parameter) = parameters.pop() {
            self.push_some(parameter, frame, &[Role::Child]);
        }
    }

    /// `/** … */` вплотную перед узлом.
    fn docstring(&self, source: &str, node: usize) -> Option<String> {
        let token = self.tree.nodes.get(node)?.token;
        let comment = self.comments.get(*self.before.get(token)?)?;
        let text = slice(source, comment.start, comment.end);
        if text.starts_with("/**") {
            Some(text.to_string())
        } else {
            None
        }
    }

    /// Комментарий перед `const a = () => 1, b = () => 2` достаётся каждой стрелке,
    /// но целиком — только первой: он бывает длинным, а стрелок — тысячи.
    fn shared_docstring(&self, source: &str, frame: Frame) -> Option<String> {
        let full = self.docstring(source, frame.declaration)?;
        if self.tree.nodes.get(frame.declaration)?.first == frame.node {
            return Some(full);
        }
        Some(cut(full.as_str(), MAX_OWNER).to_string())
    }

    fn line(&self, node: usize) -> usize {
        match self.tree.nodes.get(node) {
            Some(found) => self.lines.line_of(found.start),
            None => 0,
        }
    }

    fn visit(&mut self, source: &str, frame: Frame) {
        let kind = match self.tree.nodes.get(frame.node) {
            Some(node) => node.kind,
            None => return,
        };
        // Объявление переменной глубину не прибавляет: оригинал зовёт его напрямую.
        if frame.depth > MAX_VISIT_DEPTH && kind != Kind::Declarator {
            self.result.mark_too_deep();
            return;
        }
        let below = Frame {
            outer: false,
            depth: frame.depth + 1,
            ..frame
        };
        match kind {
            // У метода те же поля, что у функции: имя, параметры, тело.
            Kind::Function | Kind::Generator | Kind::Method => {
                let name = self
                    .child_text(source, frame.node, Role::Name)
                    .unwrap_or_default();
                let args = self.child_text(source, frame.node, Role::Parameters);
                let docstring = self.docstring(source, frame.node);
                self.visit_function(
                    source,
                    frame,
                    Signature {
                        name,
                        head: frame.node,
                        args,
                        docstring,
                    },
                );
            }
            Kind::FunctionField => self.visit_declarator(source, frame),
            // Описания типов Flow в JavaScript оригинал не записывает.
            Kind::Interface | Kind::EnumClass | Kind::TypeAlias if !self.typescript => {}
            Kind::Class | Kind::Interface | Kind::EnumClass => self.visit_class(source, frame),
            Kind::ClassExpression if !self.typescript => self.visit_class(source, frame),
            Kind::TypeAlias => self.visit_alias(source, frame.node),
            Kind::Import => self.visit_import(source, frame.node),
            Kind::ImportAlias => self.visit_import_alias(source, frame.node),
            Kind::Call => {
                self.visit_call(source, frame);
                self.push_children(frame.node, below);
            }
            Kind::Declaration => self.push_children(
                frame.node,
                Frame {
                    declaration: frame.node,
                    ..frame
                },
            ),
            Kind::Declarator => self.visit_declarator(source, frame),
            Kind::Export => {
                self.visit_reexports(source, frame.node);
                let bottom = self.stack.len();
                self.push_children(
                    frame.node,
                    Frame {
                        outer: true,
                        ..frame
                    },
                );
                for at in bottom..self.stack.len() {
                    let child = match self.tree.nodes.get(self.stack[at].node) {
                        Some(child) => child.kind,
                        None => Kind::Other,
                    };
                    if !matches!(
                        child,
                        Kind::Function | Kind::Class | Kind::Interface | Kind::Declaration
                    ) {
                        self.stack[at].depth += 1;
                    }
                }
            }
            _ => self.push_children(frame.node, below),
        }
    }

    /// Записывает функцию и ставит в очередь её тело. Границы и текст берутся у
    /// `frame.node`, параметры и тип — у `signature.head`.
    fn visit_function(&mut self, source: &str, frame: Frame, signature: Signature) {
        if signature.name.is_empty() {
            return;
        }
        let node = match self.tree.nodes.get(frame.node) {
            Some(node) => *node,
            None => return,
        };
        let marked = match self.tree.nodes.get(signature.head) {
            Some(head) => head.is_async,
            None => false,
        };
        let name = signature.name;
        let qualified_name = self.names.get(frame.class).map(|class: &String| {
            let mut full = class.clone();
            full.push('.');
            full.push_str(name.as_str());
            full
        });
        let return_type = match self.tree.child(signature.head, Role::ReturnType) {
            Some(result) => Some(
                self.text(source, result)
                    .trim_start_matches(':')
                    .trim()
                    .to_string(),
            ),
            None => None,
        };
        let body = slice(source, node.start, node.end).to_string();
        // Оригинал ищет ребёнка с текстом `async`: подходит и имя, и параметр стрелки.
        let by_name = self
            .child_text(source, signature.head, Role::Name)
            .as_deref()
            == Some("async");
        let by_parameter =
            signature.head != frame.node && signature.args.as_deref() == Some("async");
        self.result.functions.push(ParsedFunction {
            qualified_name,
            line_start: self.lines.line_of(node.start),
            line_end: self.lines.line_of(node.end),
            args: signature.args,
            return_type,
            docstring: signature.docstring,
            node_hash: node_hash(&body),
            body,
            is_async: marked || by_name || by_parameter,
            name: name.clone(),
            override_type: None,
            override_target: None,
        });
        let function = self.name(name);
        let inside = Frame {
            node: NONE,
            function,
            outer: false,
            depth: frame.depth + 1,
            ..frame
        };
        if let Some(body) = self.tree.child(signature.head, Role::Body) {
            if signature.head == frame.node {
                self.push_children(body, inside);
            } else {
                // Телом стрелки бывает и выражение, `x => g(x)`: обходится сам узел.
                self.stack.push(Frame {
                    node: body,
                    ..inside
                });
            }
        }
        // Значения параметров вычисляются внутри функции, а имя `[f()]` и декораторы — снаружи.
        self.push_parameters(signature.head, inside);
        let outside = Frame {
            function: frame.function,
            ..inside
        };
        self.push_some(frame.node, outside, &[Role::Child, Role::Name]);
    }

    fn visit_class(&mut self, source: &str, frame: Frame) {
        let node = frame.node;
        let name = self
            .child_text(source, node, Role::Name)
            .unwrap_or_default();
        // У `export default class {…}` и `const A = class {…}` имени нет: класс не
        // записывается, но его методы и вызовы из них видны.
        let class = if name.is_empty() {
            if self.typescript {
                return;
            }
            NONE
        } else {
            let kind = match self.tree.nodes.get(node) {
                Some(found) => found.kind,
                None => return,
            };
            let parents = self.child_text(source, node, Role::Heritage);
            let bases = match (kind, parents) {
                (Kind::Interface, Some(parents)) => Some(format!("interface {parents}")),
                (Kind::Interface, None) => Some("interface".to_string()),
                (Kind::EnumClass, _) => Some("enum".to_string()),
                (_, parents) => parents,
            };
            let docstring = self.docstring(source, node);
            self.push_class(source, node, name.clone(), bases, docstring);
            self.name(name)
        };
        if let Some(body) = self.tree.child(node, Role::Body) {
            self.push_children(
                body,
                Frame {
                    class,
                    outer: false,
                    depth: frame.depth + 1,
                    ..frame
                },
            );
        }
        // Декораторы и `extends f(…)`; у интерфейса там одни типы.
        let head = Frame {
            outer: false,
            depth: frame.depth + 1,
            ..frame
        };
        if matches!(self.tree.nodes.get(node), Some(found) if found.kind != Kind::Interface) {
            self.push_some(node, head, &[Role::Child, Role::Heritage]);
        }
    }

    fn push_class(
        &mut self,
        source: &str,
        node: usize,
        name: String,
        bases: Option<String>,
        docstring: Option<String>,
    ) {
        let found = match self.tree.nodes.get(node) {
            Some(found) => *found,
            None => return,
        };
        let body = slice(source, found.start, found.end).to_string();
        self.result.classes.push(ParsedClass {
            name,
            line_start: self.lines.line_of(found.start),
            line_end: self.lines.line_of(found.end),
            bases,
            docstring,
            node_hash: node_hash(&body),
            body,
        });
    }

    fn visit_alias(&mut self, source: &str, node: usize) {
        let name = self
            .child_text(source, node, Role::Name)
            .unwrap_or_default();
        if !name.is_empty() {
            let bases = self.child_text(source, node, Role::Value);
            self.push_class(source, node, name, bases, None);
        }
    }

    fn visit_declarator(&mut self, source: &str, frame: Frame) {
        let name = self
            .child_text(source, frame.node, Role::Name)
            .unwrap_or_default();
        let value = match self.tree.child(frame.node, Role::Value) {
            Some(value) if !name.is_empty() => value,
            _ => return,
        };
        let function = match self.tree.nodes.get(value) {
            Some(found) => matches!(found.kind, Kind::Arrow | Kind::FunctionExpression),
            None => return,
        };
        if function {
            let args = self.child_text(source, value, Role::Parameters);
            let field = match self.tree.nodes.get(frame.node) {
                Some(found) => found.kind == Kind::FunctionField,
                None => false,
            };
            // Комментарий стоит перед `const`, а не перед именем.
            let docstring = if field {
                self.docstring(source, frame.node)
            } else if self.typescript {
                None
            } else {
                self.shared_docstring(source, frame)
            };
            self.visit_function(
                source,
                frame,
                Signature {
                    name,
                    head: value,
                    args,
                    docstring,
                },
            );
            return;
        }
        if frame.outer {
            self.result.variables.push(ParsedVariable {
                name,
                value: Some(short_value(self.text(source, value))),
                line: self.line(frame.node),
            });
        }
        let inside = Frame {
            node: value,
            outer: false,
            depth: frame.depth + 1,
            ..frame
        };
        self.stack.push(inside);
        // `const {a = f()} = b`
        self.push_some(frame.node, inside, &[Role::Name]);
    }

    fn visit_import(&mut self, source: &str, node: usize) {
        let line = self.line(node);
        let module = match self.tree.child(node, Role::Source) {
            Some(found) => Some(unquote(self.text(source, found)).to_string()),
            None => None,
        };
        let clause = match self.tree.child(node, Role::Child) {
            Some(clause) => clause,
            None => {
                // `import "побочный эффект"` и `import fs = require("fs")`.
                let name = self.child_text(source, node, Role::Name);
                self.push_import(module, name, None, line, "import");
                return;
            }
        };
        let mut at = match self.tree.nodes.get(clause) {
            Some(found) => found.first,
            None => NONE,
        };
        let shared = module
            .as_ref()
            .map(|text: &String| cut(text.as_str(), MAX_MODULE).to_string());
        while let Some(&item) = self.tree.nodes.get(at) {
            match item.kind {
                Kind::ImportNamespace => {
                    let alias = self.child_text(source, at, Role::Alias);
                    self.push_import(module.clone(), Some("*".to_string()), alias, line, "import");
                }
                Kind::ImportSpecifier => {
                    let name = self.child_text(source, at, Role::Name);
                    let alias = self.child_text(source, at, Role::Alias);
                    self.push_import(shared.clone(), name, alias, line, "from");
                }
                _ => {
                    let name = Some(self.text(source, at).to_string());
                    self.push_import(module.clone(), name, None, line, "import");
                }
            }
            at = item.next;
        }
    }

    /// `import Short = Namespace.Inner;`
    fn visit_import_alias(&mut self, source: &str, node: usize) {
        let alias = self.child_text(source, node, Role::Alias);
        let module = self.child_text(source, node, Role::Value);
        let line = self.line(node);
        self.push_import(module, None, alias, line, "import");
    }

    /// Повторный экспорт — зависимость от модуля, как импорт: `export {a as b} from "m"`,
    /// `export * from "m"`, `export * as ns from "m"`.
    fn visit_reexports(&mut self, source: &str, node: usize) {
        let Some(from) = self.tree.child(node, Role::Source) else {
            return;
        };
        let Some(clause) = self.tree.child(node, Role::Value) else {
            return;
        };
        let module = unquote(self.text(source, from)).to_string();
        let shared = cut(module.as_str(), MAX_MODULE).to_string();
        let line = self.line(node);
        let mut at = match self.tree.nodes.get(clause) {
            Some(found) => found.first,
            None => NONE,
        };
        if at == NONE {
            // `export {} from "m"`
            self.push_import(Some(module), None, None, line, "export");
            return;
        }
        while let Some(&item) = self.tree.nodes.get(at) {
            let alias = self
                .child_text(source, at, Role::Alias)
                .map(|text: String| unquote(text.as_str()).to_string());
            let name = if item.kind == Kind::ImportNamespace {
                Some("*".to_string())
            } else {
                self.child_text(source, at, Role::Name)
                    .map(|text: String| unquote(text.as_str()).to_string())
            };
            self.push_import(Some(shared.clone()), name, alias, line, "export");
            at = item.next;
        }
    }

    fn push_import(
        &mut self,
        module: Option<String>,
        name: Option<String>,
        alias: Option<String>,
        line: usize,
        kind: &str,
    ) {
        self.result.imports.push(ParsedImport {
            module,
            name,
            alias,
            line,
            kind: kind.to_string(),
        });
    }

    /// Модуль из `require('fs')`: вызов с одним строковым аргументом — это импорт.
    /// `require(переменная)` остаётся обычным вызовом. То же для `import('m')` — загрузки
    /// модуля во время работы; `word` — которое из двух слов искать.
    fn required_module(&self, source: &str, call: usize, word: &str) -> Option<String> {
        let callee = self.tree.child(call, Role::Callee)?;
        if self.tree.nodes.get(callee)?.kind != Kind::Name || self.text(source, callee) != word {
            return None;
        }
        // Аргументы — последний ребёнок вызова: перед ними бывают аргументы типа.
        let arguments = self.tree.nodes.get(self.tree.nodes.get(call)?.last)?;
        let first = self.tree.nodes.get(arguments.first)?;
        if first.kind != Kind::Text || first.next != NONE {
            return None;
        }
        let module = unquote(self.text(source, arguments.first));
        if module.is_empty() {
            None
        } else {
            Some(module.to_string())
        }
    }

    fn visit_call(&mut self, source: &str, frame: Frame) {
        if let Some(module) = self.required_module(source, frame.node, "require") {
            let line = self.line(frame.node);
            self.push_import(Some(module), None, None, line, "require");
            return;
        }
        if let Some(module) = self.required_module(source, frame.node, "import") {
            let line = self.line(frame.node);
            self.push_import(Some(module), None, None, line, "import");
        }
        let callee = match self.tree.child(frame.node, Role::Callee) {
            Some(callee) => callee_name(source, &self.tree, callee),
            None => return,
        };
        if callee.is_empty() {
            return;
        }
        let caller = match self.names.get(frame.function) {
            Some(name) => name.clone(),
            None => "<module>".to_string(),
        };
        let line = self.line(frame.node);
        self.result.calls.push(ParsedCall {
            caller,
            callee,
            line,
        });
    }
}

/// Стоит ли в комментариях перед кодом `@flow` или `@noflow`: в обоих случаях в файле есть типы.
fn is_flow(source: &str, lexed: &Lexed) -> bool {
    let first = match lexed.tokens.first() {
        Some(token) => token.start,
        None => return false,
    };
    for comment in &lexed.comments {
        if comment.start >= first {
            return false;
        }
        let text = slice(source, comment.start, comment.end);
        if text.contains("@flow") || text.contains("@noflow") {
            return true;
        }
    }
    false
}

fn parse(source: &str, typescript: bool, jsx: bool) -> ParseResult {
    let lexed = lex(source, typescript, jsx, false);
    let mut flow = !typescript && is_flow(source, &lexed);
    let mut parser = Parser::new(source, lexed, typescript, false);
    let mut root = 0;
    if !flow {
        root = parser.parse_file();
        flow = parser.typed;
    }
    if flow {
        // JavaScript с типами: разбирается заново, уже зная о них.
        let lexed = lex(source, true, jsx, true);
        parser = Parser::new(source, lexed, true, true);
        root = parser.parse_file();
    }
    let mut before: Vec<usize> = Vec::with_capacity(parser.tokens.len());
    for token in &parser.tokens {
        before.push(token.comment);
    }
    let too_deep = parser.too_deep;
    let mut visitor = Visitor {
        tree: parser.tree,
        comments: parser.comments,
        before,
        lines: LineIndex::new(source),
        names: Vec::new(),
        stack: Vec::new(),
        result: ParseResult {
            lines_total: source.lines().count(),
            ..ParseResult::default()
        },
        typescript,
    };
    let top = Frame {
        node: root,
        class: NONE,
        function: NONE,
        outer: true,
        declaration: NONE,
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

pub fn parse_javascript(source: &str) -> ParseResult {
    parse(source, false, true)
}

pub fn parse_typescript(source: &str, tsx: bool) -> ParseResult {
    parse(source, true, tsx)
}
