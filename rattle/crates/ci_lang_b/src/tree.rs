//! Дерево разбора: узлы лежат в одном векторе и ссылаются друг на друга номерами.
//!
//! Вложенность узлов повторяет дерево tree-sitter: от неё зависит, что увидит
//! обход (предел глубины 500) и какие вызовы попадут в граф.

/// «Нет узла», «нет пары», «нет комментария».
pub const NONE: usize = usize::MAX;

/// Вид узла. Различаются только виды, которые важны обходу; остальные — `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Other,
    /// Лист-имя: идентификатор, свойство, `self`.
    Name,
    /// Строка в кавычках, без подстановок.
    Text,
    /// `a.b`: имя — в `Role::Name`.
    Member,
    /// Путь Rust `a::b::<T>`: последнее имя — в `Role::Name`.
    Path,
    /// `(выражение)`
    Paren,
    /// `выражение!` в TypeScript
    NonNull,
    Call,
    /// `await выражение`
    Await,
    Block,
    Function,
    /// Объявление генератора: `function* имя() {}`.
    Generator,
    /// `function () {}` и `function* () {}` внутри выражения.
    FunctionExpression,
    Method,
    /// Стрелочная функция.
    Arrow,
    /// Поле класса, значение которого — функция.
    FunctionField,
    Class,
    /// Класс внутри выражения: JavaScript его записывает, TypeScript — нет.
    ClassExpression,
    /// Перечисление TypeScript.
    EnumClass,
    Interface,
    TypeAlias,
    Import,
    ImportClause,
    ImportDefault,
    ImportNamespace,
    ImportSpecifier,
    /// `import Short = A.B`: псевдоним — в `Role::Alias`, путь — в `Role::Value`.
    ImportAlias,
    /// `export …`; у повторного экспорта есть `Role::Source`, а его имена — в
    /// `Role::Value`: `ImportSpecifier` либо `ImportNamespace`.
    Export,
    Declaration,
    Declarator,
    // Только Rust.
    Struct,
    Enum,
    Trait,
    Module,
    Impl,
    Use,
    /// `extern crate имя as псевдоним;`
    ExternCrate,
    Constant,
    Let,
    /// Скобки вызова макроса вместе с содержимым: первый токен узла — скобка.
    Macro,
    /// Правая часть правила `macro_rules!`.
    MacroRule,
}

/// Место узла в родителе (поле в терминах tree-sitter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Child,
    Name,
    Alias,
    Parameters,
    ReturnType,
    Body,
    Value,
    Callee,
    Heritage,
    Source,
    /// Тип параметра в TypeScript.
    Type,
}

#[derive(Debug, Clone, Copy)]
pub struct Node {
    pub kind: Kind,
    pub role: Role,
    pub is_async: bool,
    /// Границы в байтах.
    pub start: usize,
    pub end: usize,
    /// Номер первого токена: по нему ищется комментарий перед узлом.
    pub token: usize,
    pub first: usize,
    pub last: usize,
    pub next: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
}

impl Tree {
    pub fn add(&mut self, kind: Kind, start: usize, end: usize, token: usize) -> usize {
        self.nodes.push(Node {
            kind,
            role: Role::Child,
            is_async: false,
            start,
            end,
            token,
            first: NONE,
            last: NONE,
            next: NONE,
        });
        self.nodes.len() - 1
    }

    /// Приписывает `child` последним ребёнком. Каждый узел приписывают один раз.
    pub fn attach(&mut self, parent: usize, child: usize, role: Role) {
        if child >= self.nodes.len() || parent >= self.nodes.len() || child == parent {
            return;
        }
        self.nodes[child].role = role;
        let last = self.nodes[parent].last;
        if last == NONE {
            self.nodes[parent].first = child;
        } else if last < self.nodes.len() {
            self.nodes[last].next = child;
        }
        self.nodes[parent].last = child;
    }

    /// Первый ребёнок с ролью `role`.
    pub fn child(&self, node: usize, role: Role) -> Option<usize> {
        let mut at = self.nodes.get(node)?.first;
        while let Some(found) = self.nodes.get(at) {
            if found.role == role {
                return Some(at);
            }
            at = found.next;
        }
        None
    }

    pub fn set_end(&mut self, node: usize, end: usize) {
        if let Some(found) = self.nodes.get_mut(node) {
            if end > found.start {
                found.end = end;
            }
        }
    }
}
