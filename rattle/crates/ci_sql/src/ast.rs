//! Дерево разбора запроса. `at` — место в тексте, оно попадает в ошибки.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    BitAnd,
    BitOr,
    ShiftLeft,
    ShiftRight,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Concat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    BitNot,
    Plus,
    Minus,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub at: usize,
    /// Высота дерева по счёту SQLite.
    pub height: usize,
    /// Внутри есть вызов функции.
    pub has_func: bool,
    pub node: Node,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub expr: Expr,
    pub desc: bool,
    /// `NULLS FIRST` или `NULLS LAST`, если указано явно.
    pub nulls_first: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum InSet {
    List(Vec<Expr>),
    Query(Box<Select>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameUnit {
    Rows,
    Range,
    Groups,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bound {
    UnboundedPreceding,
    Preceding(Box<Expr>),
    CurrentRow,
    Following(Box<Expr>),
    UnboundedFollowing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exclude {
    No,
    CurrentRow,
    Group,
    Ties,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub unit: FrameUnit,
    pub start: Bound,
    pub end: Bound,
    pub exclude: Exclude,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Window {
    /// Имя окна, на котором основано это.
    pub base: Option<String>,
    pub partition: Vec<Expr>,
    pub order: Vec<Order>,
    pub frame: Option<Frame>,
    /// `OVER имя` без скобок.
    pub reference: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub name: String,
    pub args: Vec<Expr>,
    pub star: bool,
    pub distinct: bool,
    pub order: Vec<Order>,
    pub filter: Option<Expr>,
    pub over: Option<Window>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
    /// Имя столбца; `quoted` — в двойных кавычках, оно может оказаться строкой.
    Name {
        name: String,
        quoted: bool,
    },
    Dotted {
        db: Option<String>,
        table: String,
        name: String,
    },
    Param(usize),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Is {
        not: bool,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    IsNull {
        not: bool,
        value: Box<Expr>,
    },
    Between {
        value: Box<Expr>,
        low: Box<Expr>,
        high: Box<Expr>,
    },
    In {
        value: Box<Expr>,
        set: InSet,
    },
    Collate(Box<Expr>, String),
    Cast(Box<Expr>, String),
    Case {
        base: Option<Box<Expr>>,
        arms: Vec<(Expr, Expr)>,
        other: Option<Box<Expr>>,
    },
    Call(Box<Call>),
    Exists(Box<Select>),
    Query(Box<Select>),
    Row(Vec<Expr>),
    /// Постоянная истина или ложь: `x IN ()`.
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResultColumn {
    Star {
        at: usize,
    },
    TableStar {
        table: String,
        at: usize,
    },
    Expr {
        expr: Expr,
        alias: Option<String>,
        span: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Join {
    pub natural: bool,
    pub left: bool,
    pub right: bool,
    pub cross: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Table {
        db: Option<String>,
        name: String,
        args: Option<Vec<Expr>>,
        at: usize,
    },
    Query(Box<Select>),
    Group(Vec<FromItem>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FromItem {
    pub source: Source,
    pub alias: Option<String>,
    /// Чем элемент присоединён к предыдущим.
    pub join: Join,
    pub on: Option<Expr>,
    pub using: Vec<String>,
    /// `INDEXED BY имя`.
    pub index: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Core {
    /// `VALUES (…), (…)`: строки значений, остальное пусто.
    pub values: Vec<Vec<Expr>>,
    pub distinct: bool,
    pub columns: Vec<ResultColumn>,
    pub from: Vec<FromItem>,
    pub filter: Option<Expr>,
    pub group: Vec<Expr>,
    pub having: Option<Expr>,
    pub windows: Vec<(String, Window)>,
    pub order: Vec<Order>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compound {
    Union,
    UnionAll,
    Except,
    Intersect,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cte {
    pub name: String,
    pub columns: Vec<String>,
    pub materialized: bool,
    pub select: Select,
}

/// Составной запрос: `ORDER BY` и `LIMIT` последней части относятся ко всему.
#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub with: Vec<Cte>,
    pub first: Core,
    pub rest: Vec<(Compound, Core)>,
    pub order: Vec<Order>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
}
