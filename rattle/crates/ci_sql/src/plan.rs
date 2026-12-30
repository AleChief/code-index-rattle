//! Запрос после разбора имён. Каждый элемент FROM получает свой номер (`slot`),
//! единый на весь запрос: выражение находит строку по номеру, а не по имени.

use crate::ast::{BinaryOp, Compound, Exclude, FrameUnit};
use crate::error::{Res, check_time};
use crate::func::{Agg, Func, Win};
use crate::set::ValueSet;
use crate::value::{Affinity, Collation, Value};
use std::rc::Rc;
use std::time::Instant;

/// Номер строки таблицы вместо столбца (`rowid` без своего столбца).
pub const ROWID: usize = usize::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Is,
    IsNot,
}

#[derive(Debug, Clone)]
pub enum Node<'a> {
    Const(Value<'a>),
    /// Столбец строки `slot`. Так же читаются итоги группы и окна.
    Column {
        slot: usize,
        col: usize,
        affinity: Affinity,
        collation: Option<Collation>,
    },
    Not(Box<Node<'a>>),
    Negate(Box<Node<'a>>),
    BitNot(Box<Node<'a>>),
    /// `+x`: значение то же, сродства столбца уже нет.
    Plus(Box<Node<'a>>),
    And(Box<Node<'a>>, Box<Node<'a>>),
    Or(Box<Node<'a>>, Box<Node<'a>>),
    Arith(BinaryOp, Box<Node<'a>>, Box<Node<'a>>),
    Concat(Box<Node<'a>>, Box<Node<'a>>),
    Compare {
        op: CmpOp,
        left: Box<Node<'a>>,
        right: Box<Node<'a>>,
        affinity: Affinity,
        collation: Collation,
    },
    IsNull {
        not: bool,
        value: Box<Node<'a>>,
    },
    /// `x IS [NOT] TRUE`, `x IS [NOT] FALSE`.
    Truth {
        value: Box<Node<'a>>,
        not: bool,
        want: bool,
    },
    /// `x IN (a, b)`, где список зависит от строки.
    InList {
        value: Box<Node<'a>>,
        items: Vec<Node<'a>>,
        affinity: Affinity,
        collation: Collation,
    },
    /// `x IN (1, 2)`: список известен заранее.
    InSet {
        value: Box<Node<'a>>,
        set: Rc<ValueSet<'a>>,
        affinity: Affinity,
    },
    InSelect {
        values: Vec<Node<'a>>,
        select: usize,
        affinities: Vec<Affinity>,
        collations: Vec<Collation>,
    },
    Collate(Box<Node<'a>>, Collation),
    Cast(Box<Node<'a>>, Affinity),
    /// Пары «условие — значение» и значение по умолчанию.
    Case {
        arms: Vec<(Node<'a>, Node<'a>)>,
        other: Option<Box<Node<'a>>>,
    },
    /// `deferred` — `coalesce` из `FULL JOIN … USING`: сродство первого аргумента.
    Call {
        func: Func,
        args: Vec<Node<'a>>,
        collation: Collation,
        deferred: bool,
    },
    /// Столбец первой строки подзапроса.
    Query {
        select: usize,
        col: usize,
        affinity: Affinity,
        collation: Option<Collation>,
    },
    Exists(usize),
    /// Вычислить `value` один раз и читать его из `slot` внутри `body`.
    Let {
        slot: usize,
        value: Box<Node<'a>>,
        body: Box<Node<'a>>,
    },
}

/// Столбец таблицы или подзапроса.
#[derive(Debug, Clone, Default)]
pub struct Col {
    pub name: String,
    pub affinity: Affinity,
    pub collation: Option<Collation>,
    /// Аргумент табличной функции: `*` его не раскрывает.
    pub hidden: bool,
    /// Повтор столбца USING из скобок: `*` его не раскрывает.
    pub no_expand: bool,
}

#[derive(Debug, Clone)]
pub struct Key<'a> {
    pub node: Node<'a>,
    /// Номер столбца результата с этим же выражением: второй раз оно не считается,
    /// иначе `random()` в столбце и в `ORDER BY` дал бы разное.
    pub output: Option<usize>,
    pub collation: Collation,
    pub desc: bool,
    pub nulls_first: bool,
}

#[derive(Debug, Clone)]
pub enum Source {
    /// Номер в `Program::tables`.
    Table(usize),
    Derived(usize),
    /// Текущая строка рекурсивного `WITH`.
    Working(usize),
    /// `json_each` или `json_tree`.
    Json {
        tree: bool,
    },
    Pragma(crate::schema::Pragma),
}

/// Элемент FROM до выбора порядка.
#[derive(Debug, Clone)]
pub struct ItemPlan<'a> {
    pub slot: usize,
    pub source: Source,
    pub args: Vec<Node<'a>>,
    pub left: bool,
    pub right: bool,
    /// `LEFT JOIN` и `RIGHT JOIN`, которые внешними оставил бы SQLite. От этого зависят
    /// столбцы строки, которой нет (`no_row`).
    pub open_left: bool,
    pub open_right: bool,
    /// Порядок с соседями слева менять нельзя (`CROSS JOIN`).
    pub fixed: bool,
}

/// Условие; `on` — из ON или USING этого элемента, иначе из WHERE.
#[derive(Debug, Clone)]
pub struct Cond<'a> {
    pub node: Node<'a>,
    pub on: Option<usize>,
}

/// Поиск строк по равенствам: столбец элемента — выражение от прежних строк.
#[derive(Debug, Clone)]
pub struct Lookup<'a> {
    pub keys: Vec<LookupKey<'a>>,
    /// Условия на одну искомую строку: не прошедшие их в указатель не попадают.
    pub local: Rc<Vec<Node<'a>>>,
    /// Место готового указателя во время выполнения.
    pub cache: usize,
}

#[derive(Debug, Clone)]
pub struct LookupKey<'a> {
    pub inner: Node<'a>,
    /// Возможные значения: одно у `=`, несколько у `IN`.
    pub outer: Vec<Node<'a>>,
    pub affinity: Affinity,
    pub collation: Collation,
}

/// Один вложенный цикл.
#[derive(Debug, Clone)]
pub struct Level<'a> {
    pub item: usize,
    /// Условия соединения: без пары строка `LEFT JOIN` дополняется NULL.
    pub on: Vec<Node<'a>>,
    pub filter: Vec<Node<'a>>,
    /// Пусто — полный просмотр; несколько — объединение (условие с OR).
    pub lookups: Vec<Lookup<'a>>,
}

#[derive(Debug, Clone)]
pub struct AggCall<'a> {
    pub agg: Agg,
    pub args: Vec<Node<'a>>,
    pub distinct: bool,
    pub order: Vec<Key<'a>>,
    pub filter: Option<Node<'a>>,
    pub collation: Collation,
}

#[derive(Debug, Clone)]
pub struct GroupPlan<'a> {
    /// Итоги группы лежат строкой в этом номере.
    pub slot: usize,
    pub keys: Vec<(Node<'a>, Collation)>,
    pub aggs: Vec<AggCall<'a>>,
    pub having: Option<Node<'a>>,
    /// За итогами в той же строке лежат значения ключей.
    pub shows_keys: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinFunc {
    Agg(Agg),
    Win(Win),
}

#[derive(Debug, Clone)]
pub enum BoundPlan<'a> {
    UnboundedPreceding,
    Preceding(Node<'a>),
    CurrentRow,
    Following(Node<'a>),
    UnboundedFollowing,
}

#[derive(Debug, Clone)]
pub struct WindowCall<'a> {
    pub func: WinFunc,
    pub args: Vec<Node<'a>>,
    pub filter: Option<Node<'a>>,
    pub collation: Collation,
    pub partition: Vec<Key<'a>>,
    pub order: Vec<Key<'a>>,
    pub unit: FrameUnit,
    pub start: BoundPlan<'a>,
    pub end: BoundPlan<'a>,
    pub exclude: Exclude,
}

#[derive(Debug, Clone)]
pub struct CorePlan<'a> {
    /// Номера этого SELECT и всего, что внутри него: от и до.
    pub slots: (usize, usize),
    pub items: Vec<ItemPlan<'a>>,
    pub conds: Vec<Cond<'a>>,
    /// Условия, не зависящие от строк этого SELECT.
    pub early: Vec<Node<'a>>,
    pub levels: Vec<Level<'a>>,
    pub group: Option<GroupPlan<'a>>,
    pub window_slot: usize,
    pub windows: Vec<WindowCall<'a>>,
    pub distinct: bool,
    pub outputs: Vec<Node<'a>>,
    /// Какие столбцы результата теряют признак JSON (`OP_ClrSubtype` и запись в таблицу).
    pub plain: Vec<bool>,
    /// Порядок простого SELECT; у составного он в `SelectPlan::order`.
    pub order: Vec<Key<'a>>,
}

#[derive(Debug, Clone)]
pub struct SelectPlan<'a> {
    pub cores: Vec<CorePlan<'a>>,
    pub ops: Vec<Compound>,
    /// Столбцы результата как столбцы таблицы.
    pub columns: Rc<Vec<Col>>,
    /// Правила сравнения столбцов в UNION, EXCEPT и INTERSECT.
    pub collations: Vec<Collation>,
    /// Имена столбцов для ответа.
    pub names: Vec<String>,
    /// Порядок составного запроса: номер столбца, сравнение, убывание, NULL.
    pub order: Vec<(usize, Collation, bool, bool)>,
    pub limit: Option<Node<'a>>,
    pub offset: Option<Node<'a>>,
    /// Чужие номера, от которых зависит результат. Пусто — он постоянен.
    pub outer: Vec<usize>,
    /// Они же по столбцам: по их значениям запоминается ответ.
    pub reads: Option<Vec<(usize, usize)>>,
    /// Рекурсивный `WITH`: первая рекурсивная часть и место текущей строки.
    pub recursive: Option<(usize, usize)>,
    /// `WITH … AS MATERIALIZED`: строки записываются во временную таблицу.
    pub stored: bool,
    /// Запрос назван в `WITH`.
    pub named: bool,
    /// Сколько раз на запрос ссылаются из FROM.
    pub uses: usize,
}

#[derive(Debug, Clone)]
pub struct TableUse {
    /// Номер в списке таблиц схемы.
    pub table: usize,
    pub used: Vec<bool>,
}

#[derive(Debug, Clone, Default)]
pub struct Program<'a> {
    pub selects: Vec<SelectPlan<'a>>,
    pub top: usize,
    pub tables: Vec<TableUse>,
    pub slots: usize,
    pub lookups: usize,
    pub workings: usize,
}

impl Program<'_> {
    pub fn mark_reads(&mut self, deadline: Option<Instant>) -> Res<()> {
        let mut select = 0;
        while select < self.selects.len() {
            check_time(deadline)?;
            let reads = outer_columns(select, &self.selects);
            self.selects[select].reads = reads;
            select += 1;
        }
        Ok(())
    }

    /// Убрать то, чего SQLite не вычисляет: ORDER BY подзапроса, порядок которого ничего
    /// не меняет, и столбцы подзапросов, которые никто не читает. Иначе в них нашлась бы
    /// ошибка, а порядок равных строк был бы другим.
    pub fn drop_idle(&mut self, deadline: Option<Instant>) -> Res<()> {
        let idle = self.idle_orders();
        let mut at = 0;
        while at < idle.len() {
            if idle[at] {
                self.selects[at].order.clear();
                for core in &mut self.selects[at].cores {
                    core.order.clear();
                }
            }
            at += 1;
        }
        let mut reads = Reads {
            children: vec![None; self.slots],
            seen: vec![false; self.selects.len()],
            columns: vec![None; self.selects.len()],
        };
        // Подзапрос из FROM всегда разобран раньше тех, кто его читает.
        while at > 0 {
            at -= 1;
            check_time(deadline)?;
            if let Some(columns) = reads.columns[at].take() {
                hide_columns(&mut self.selects[at], columns);
            }
            reads.of_select(&self.selects[at], &self.selects);
        }
        Ok(())
    }

    /// У каких подзапросов из FROM SQLite отбрасывает ORDER BY.
    fn idle_orders(&self) -> Vec<bool> {
        let mut out = vec![false; self.selects.len()];
        let mut kept = vec![false; self.selects.len()];
        // Куда вставлен сам SELECT: порядок внутри него судят уже по тому месту.
        let mut places: Vec<Option<Inlining>> = vec![None; self.selects.len()];
        let mut at = self.selects.len();
        while at > 0 {
            at -= 1;
            let select = &self.selects[at];
            let cut = select.limit.is_some() || select.offset.is_some();
            let stored = select.stored || select.recursive.is_some();
            out[at] = out[at] && !kept[at] && !cut && !stored;
            let mut core = 0;
            while core < select.cores.len() {
                let own = &select.cores[core];
                // У строк `VALUES` подзапросов в FROM нет, а строк бывает и сто тысяч.
                if own.items.is_empty() {
                    core += 1;
                    continue;
                }
                // Нумерация и рамка оконных функций зависят от порядка строк.
                let windows = !own.windows.is_empty();
                let way = places[at].unwrap_or_else(|| Inlining::of(select, core));
                let mut item = 0;
                while item < own.items.len() {
                    if let Source::Derived(child) = own.items[item].source {
                        let way = way.inside(own, item);
                        out[child] = true;
                        kept[child] = kept[child] || windows || !way.drops_order();
                        if way.takes(&self.selects[child]) {
                            places[child] = Some(way);
                        }
                    }
                    item += 1;
                }
                core += 1;
            }
        }
        out
    }

    /// Признак JSON не переживает границу подзапроса, если значение дала функция
    /// или строки подзапроса записывались во временную таблицу.
    pub fn mark_plain(&mut self) {
        let mut number = 0;
        for select in &mut self.selects {
            let top = number == self.top;
            number += 1;
            let stored = select.stored || select.recursive.is_some();
            let mut kept = select.ops.is_empty() && !stored;
            for core in &mut select.cores {
                kept = kept && !core.distinct && core.group.is_none();
                kept = kept && core.order.is_empty();
                let lost = |node: &Node| !top && (!kept || node.finds(gives_json));
                core.plain = core.outputs.iter().map(lost).collect();
            }
        }
    }
}

/// Какие столбцы подзапросов из FROM кто-нибудь читает.
struct Reads {
    /// Подзапрос, строка которого лежит в этом номере.
    children: Vec<Option<usize>>,
    /// На подзапрос уже ссылались из FROM.
    seen: Vec<bool>,
    /// Прочитанные столбцы; `None` — нужны все.
    columns: Vec<Option<Vec<bool>>>,
}

impl Reads {
    fn of_select(&mut self, select: &SelectPlan, selects: &[SelectPlan]) {
        let mut stack: Vec<&Node> = Vec::new();
        let mut core = 0;
        while core < select.cores.len() {
            let own = &select.cores[core];
            let mut at = 0;
            for item in &own.items {
                if let Source::Derived(child) = item.source {
                    let way = Inlining::of(select, core);
                    self.children[item.slot] = Some(child);
                    let first = !std::mem::replace(&mut self.seen[child], true);
                    if !way.inside(own, at).hides(own, &selects[child]) {
                        self.columns[child] = None;
                    } else if first {
                        self.columns[child] = Some(vec![false; selects[child].columns.len()]);
                    }
                }
                at += 1;
            }
            stack.extend(core_nodes(own));
            core += 1;
        }
        stack.extend(select.limit.iter().chain(&select.offset));
        while let Some(node) = stack.pop() {
            if let Node::Column { slot, col, .. } = node {
                if let Some(Some(child)) = self.children.get(*slot) {
                    if let Some(read) = &mut self.columns[*child] {
                        if let Some(read) = read.get_mut(*col) {
                            *read = true;
                        }
                    }
                }
            }
            node.parts(&mut stack);
        }
    }
}

/// Непрочитанный столбец становится NULL, если по нему не сортируют.
fn hide_columns(select: &mut SelectPlan, mut read: Vec<bool>) {
    let mut sorted: Vec<usize> = select.order.iter().map(|key| key.0).collect();
    for core in &select.cores {
        sorted.extend(core.order.iter().filter_map(|key| key.output));
    }
    for col in sorted {
        if let Some(read) = read.get_mut(col) {
            *read = true;
        }
    }
    for core in &mut select.cores {
        for (node, read) in core.outputs.iter_mut().zip(&read) {
            if !read {
                *node = Node::Const(Value::Null);
            }
        }
    }
}

/// Функция из тех, чей ответ помечен как JSON (`SQLITE_RESULT_SUBTYPE`).
fn gives_json(node: &Node) -> bool {
    let func = match node {
        Node::Call { func, .. } => func,
        _ => return false,
    };
    let make = [
        Func::JsonArray,
        Func::JsonObject,
        Func::JsonQuote,
        Func::JsonExtract,
    ];
    let edit = [
        Func::JsonInsert,
        Func::JsonReplace,
        Func::JsonSet,
        Func::JsonArrayInsert,
    ];
    let more = [Func::JsonRemove, Func::JsonPatch, Func::JsonArrow];
    make.contains(func) || edit.contains(func) || more.contains(func)
}

pub fn has_random(node: &Node) -> bool {
    node.finds(|x| {
        matches!(
            x,
            Node::Call {
                func: Func::Random | Func::RandomBlob,
                ..
            }
        )
    })
}

fn add(slot: usize, out: &mut Vec<usize>) {
    if !out.contains(&slot) {
        out.push(slot);
    }
}

fn list_slots(list: &[Node], selects: &[SelectPlan], out: &mut Vec<usize>) {
    for node in list {
        node.slots(selects, out);
    }
}

pub fn key_slots(list: &[Key], selects: &[SelectPlan], out: &mut Vec<usize>) {
    for key in list {
        key.node.slots(selects, out);
    }
}

impl<'a> Node<'a> {
    /// Номера строк, от которых зависит значение.
    pub fn slots(&self, selects: &[SelectPlan], out: &mut Vec<usize>) {
        match self {
            Node::Const(_) => {}
            Node::Column { slot, .. } => add(*slot, out),
            Node::Not(x) | Node::Negate(x) | Node::BitNot(x) | Node::Plus(x) => {
                x.slots(selects, out)
            }
            Node::Collate(x, _) | Node::Cast(x, _) => x.slots(selects, out),
            Node::IsNull { value, .. } | Node::Truth { value, .. } => value.slots(selects, out),
            Node::InSet { value, .. } => value.slots(selects, out),
            Node::And(x, y) | Node::Or(x, y) | Node::Concat(x, y) | Node::Arith(_, x, y) => {
                x.slots(selects, out);
                y.slots(selects, out);
            }
            Node::Compare { left, right, .. } => {
                left.slots(selects, out);
                right.slots(selects, out);
            }
            Node::InList { value, items, .. } => {
                value.slots(selects, out);
                list_slots(items, selects, out);
            }
            Node::InSelect { values, select, .. } => {
                list_slots(values, selects, out);
                select_slots(*select, selects, out);
            }
            Node::Case { arms, other } => {
                for (when, then) in arms {
                    when.slots(selects, out);
                    then.slots(selects, out);
                }
                if let Some(other) = other {
                    other.slots(selects, out);
                }
            }
            Node::Call { args, .. } => list_slots(args, selects, out),
            Node::Query { select, .. } | Node::Exists(select) => {
                select_slots(*select, selects, out)
            }
            Node::Let { slot, value, body } => {
                value.slots(selects, out);
                let mut inner = Vec::new();
                body.slots(selects, &mut inner);
                for found in inner {
                    if found != *slot {
                        add(found, out);
                    }
                }
            }
        }
    }

    /// Части выражения; внутрь подзапросов не заходит.
    fn parts<'n>(&'n self, out: &mut Vec<&'n Node<'a>>) {
        match self {
            Node::Not(x) | Node::Negate(x) | Node::BitNot(x) | Node::Plus(x) => out.push(x),
            Node::Collate(x, _) | Node::Cast(x, _) => out.push(x),
            Node::IsNull { value, .. } | Node::Truth { value, .. } => out.push(value),
            Node::InSet { value, .. } => out.push(value),
            Node::And(x, y) | Node::Or(x, y) | Node::Concat(x, y) | Node::Arith(_, x, y) => {
                out.push(x);
                out.push(y);
            }
            Node::Compare { left, right, .. } => {
                out.push(left);
                out.push(right);
            }
            Node::InList { value, items, .. } => {
                out.push(value);
                out.extend(items);
            }
            Node::InSelect { values, .. } => out.extend(values),
            Node::Case { arms, other } => {
                for (when, then) in arms {
                    out.push(when);
                    out.push(then);
                }
                if let Some(other) = other {
                    out.push(other);
                }
            }
            Node::Call { args, .. } => out.extend(args),
            Node::Let { value, body, .. } => {
                out.push(value);
                out.push(body);
            }
            Node::Const(_) | Node::Column { .. } | Node::Query { .. } | Node::Exists(_) => {}
        }
    }

    /// Есть ли в выражении часть, про которую `test` говорит «да».
    pub fn finds(&self, test: fn(&Node) -> bool) -> bool {
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            if test(node) {
                return true;
            }
            node.parts(&mut stack);
        }
        false
    }

    pub fn affinity(&self) -> Affinity {
        match self {
            Node::Column { affinity, .. } | Node::Query { affinity, .. } => *affinity,
            Node::Cast(_, affinity) => *affinity,
            Node::Collate(x, _) => x.affinity(),
            Node::Call {
                args,
                deferred: true,
                ..
            } => match args.first() {
                Some(first) => first.affinity(),
                None => Affinity::None,
            },
            _ => Affinity::None,
        }
    }

    /// Есть ли в выражении явный COLLATE (`EP_Collate`).
    pub fn has_collate(&self) -> bool {
        match self {
            Node::Collate(..) => true,
            Node::Not(x) | Node::Negate(x) | Node::BitNot(x) | Node::Plus(x) => x.has_collate(),
            Node::Cast(x, _) => x.has_collate(),
            Node::IsNull { value, .. } | Node::Truth { value, .. } => value.has_collate(),
            Node::InSet { value, .. } | Node::InList { value, .. } => value.has_collate(),
            Node::And(x, y) | Node::Or(x, y) | Node::Concat(x, y) | Node::Arith(_, x, y) => {
                x.has_collate() || y.has_collate()
            }
            Node::Compare { left, right, .. } => left.has_collate() || right.has_collate(),
            Node::Case { arms, other } => {
                arms.iter()
                    .any(|arm| arm.0.has_collate() || arm.1.has_collate())
                    || other.as_ref().is_some_and(|x| x.has_collate())
            }
            Node::Call { args, .. } => args.iter().any(|x| x.has_collate()),
            Node::Let { value, body, .. } => value.has_collate() || body.has_collate(),
            _ => false,
        }
    }

    /// Правило сравнения выражения (`sqlite3ExprCollSeq`); `None` — не задано.
    pub fn collation(&self) -> Option<Collation> {
        match self {
            Node::Column { collation, .. } | Node::Query { collation, .. } => *collation,
            Node::Collate(_, collation) => Some(*collation),
            Node::Cast(x, _) | Node::Plus(x) => x.collation(),
            Node::Call {
                args,
                deferred: true,
                ..
            } => match args.first() {
                Some(first) => first.collation(),
                None => None,
            },
            _ if !self.has_collate() => None,
            Node::Not(x) | Node::Negate(x) | Node::BitNot(x) => x.collation(),
            Node::IsNull { value, .. } | Node::Truth { value, .. } => value.collation(),
            Node::InSet { value, .. } | Node::InList { value, .. } => value.collation(),
            Node::And(x, y) | Node::Or(x, y) | Node::Concat(x, y) | Node::Arith(_, x, y) => {
                if x.has_collate() {
                    x.collation()
                } else {
                    y.collation()
                }
            }
            Node::Compare { left, right, .. } => {
                if left.has_collate() {
                    left.collation()
                } else {
                    right.collation()
                }
            }
            Node::Call { args, .. } => {
                for arg in args {
                    if arg.has_collate() {
                        return arg.collation();
                    }
                }
                None
            }
            Node::Case { arms, other } => {
                for (when, then) in arms {
                    for part in [when, then] {
                        if part.has_collate() {
                            return part.collation();
                        }
                    }
                }
                match other {
                    Some(other) => other.collation(),
                    None => None,
                }
            }
            Node::Let { value, body, .. } => {
                if value.has_collate() {
                    value.collation()
                } else {
                    body.collation()
                }
            }
            _ => None,
        }
    }

    /// Правило сортировки и группировки: по умолчанию побайтовое.
    pub fn sort_collation(&self) -> Collation {
        self.collation().unwrap_or(Collation::Binary)
    }

    /// Какие типы возможны: 1 — число, 2 — текст, 4 — blob (`sqlite3ExprDataType`).
    pub fn data_type(&self) -> u8 {
        match self {
            Node::Const(Value::Null) => 0,
            Node::Const(Value::Int(_) | Value::Real(_)) => 1,
            Node::Const(Value::Blob(_)) => 4,
            Node::Const(_) => 2,
            Node::Collate(x, _) | Node::Plus(x) => x.data_type(),
            Node::Concat(..) => 6,
            Node::Call { .. } => 7,
            Node::Column { .. } | Node::Query { .. } | Node::Cast(..) => {
                let affinity = self.affinity();
                if affinity.is_numeric() {
                    5
                } else if affinity == Affinity::Text {
                    6
                } else {
                    7
                }
            }
            Node::Case { arms, other } => {
                let mut mask = 0;
                for (_, then) in arms {
                    mask |= then.data_type();
                }
                if let Some(other) = other {
                    mask |= other.data_type();
                }
                mask
            }
            Node::Let { body, .. } => body.data_type(),
            _ => 1,
        }
    }

    /// Можно ли повторить выражение вместо того, чтобы запомнить значение.
    pub fn is_simple(&self) -> bool {
        match self {
            Node::Const(_) | Node::Column { .. } => true,
            Node::Collate(x, _) | Node::Plus(x) => x.is_simple(),
            _ => false,
        }
    }

    pub fn is_const(&self) -> bool {
        match self {
            Node::Const(_) => true,
            Node::Negate(x) | Node::Plus(x) | Node::Collate(x, _) => x.is_const(),
            _ => false,
        }
    }
}

fn select_slots(select: usize, selects: &[SelectPlan], out: &mut Vec<usize>) {
    if let Some(plan) = selects.get(select) {
        for slot in &plan.outer {
            add(*slot, out);
        }
    }
}

/// Сродство сравнения (`sqlite3CompareAffinity`).
pub fn compare_affinity(a: Affinity, b: Affinity) -> Affinity {
    if a != Affinity::None && b != Affinity::None {
        if a.is_numeric() || b.is_numeric() {
            return Affinity::Numeric;
        }
        return Affinity::Blob;
    }
    if a == Affinity::None { b } else { a }
}

/// Правило сравнения двух выражений (`sqlite3BinaryCompareCollSeq`).
pub fn compare_collation(left: &Node, right: &Node) -> Collation {
    let found = if left.has_collate() {
        left.collation()
    } else if right.has_collate() {
        right.collation()
    } else {
        match left.collation() {
            Some(collation) => Some(collation),
            None => right.collation(),
        }
    };
    found.unwrap_or(Collation::Binary)
}

pub fn compare_node<'a>(op: CmpOp, left: Node<'a>, right: Node<'a>) -> Node<'a> {
    let affinity = compare_affinity(left.affinity(), right.affinity());
    let collation = compare_collation(&left, &right);
    Node::Compare {
        op,
        left: Box::new(left),
        right: Box::new(right),
        affinity,
        collation,
    }
}

impl CorePlan<'_> {
    /// Итог без GROUP BY — одна строка: её SQLite не сортирует и ошибок в порядке не видит.
    pub fn is_sorted(&self) -> bool {
        let total = self.group.as_ref().is_some_and(|g| g.keys.is_empty());
        !self.order.is_empty() && !(total && self.windows.is_empty())
    }
}

/// Вставит ли SQLite подзапрос из FROM в сам SELECT с итогом (`flattenSubquery`).
#[derive(Debug, Clone, Copy)]
pub struct Inlining {
    /// Элемент стоит в FROM первым.
    first: bool,
    /// В FROM не один элемент.
    many: bool,
    /// У SELECT есть свой ORDER BY.
    ordered: bool,
    /// Ответ агрегата зависит от порядка строк: ORDER BY подзапроса отбросить нельзя.
    strict: bool,
}

impl Inlining {
    pub fn of(select: &SelectPlan, core: usize) -> Inlining {
        let own = &select.cores[core];
        let mut ordered = !own.order.is_empty() || !select.order.is_empty();
        ordered = ordered || select.ops.iter().any(|op| *op != Compound::UnionAll);
        let mut strict = false;
        if own.windows.is_empty() {
            if let Some(group) = &own.group {
                strict = group
                    .aggs
                    .iter()
                    .any(|call| !matches!(call.agg, Agg::Count | Agg::Min | Agg::Max));
            }
        } else {
            // Итог для оконных функций SQLite считает вложенным SELECT с порядком окна.
            ordered = own
                .windows
                .iter()
                .any(|call| !call.partition.is_empty() || !call.order.is_empty());
        }
        Inlining {
            first: true,
            many: false,
            ordered,
            strict,
        }
    }

    /// То же для элемента `at` этого FROM.
    pub fn inside(self, core: &CorePlan, at: usize) -> Inlining {
        Inlining {
            first: self.first && at == 0,
            many: self.many || core.items.len() > 1,
            ..self
        }
    }

    /// Не нужен ли ORDER BY подзапроса.
    pub fn drops_order(self) -> bool {
        !self.strict && (self.many || self.ordered)
    }

    /// Не вычисляет ли SQLite непрочитанные столбцы подзапроса
    /// (`flattenSubquery`, `disableUnusedSubqueryResultColumns`). `core` — кто читает.
    fn hides(mut self, core: &CorePlan, child: &SelectPlan) -> bool {
        // Порядок подзапроса при вставке становится порядком самого SELECT.
        self.ordered = self.ordered || (core.group.is_none() && core.windows.is_empty());
        if self.takes(child) {
            return true;
        }
        let whole =
            |core: &CorePlan| core.distinct || core.group.is_some() || !core.windows.is_empty();
        !child.named
            && child.outer.is_empty()
            && child.recursive.is_none()
            && child.ops.iter().all(|op| *op == Compound::UnionAll)
            && !child.cores.iter().any(whole)
    }

    pub fn takes(self, select: &SelectPlan) -> bool {
        let core = &select.cores[0];
        let whole = select.cores.len() == 1 && select.limit.is_none() && select.offset.is_none();
        if !whole || select.stored || select.recursive.is_some() || core.items.is_empty() {
            return false;
        }
        if core.distinct || core.group.is_some() || !core.windows.is_empty() {
            return false;
        }
        if !core.order.is_empty() && !self.drops_order() {
            return false;
        }
        self.first || !core.items.iter().any(|item| item.right)
    }
}

/// Все выражения простого SELECT, кроме вложенных запросов.
fn core_nodes<'n, 'a>(core: &'n CorePlan<'a>) -> Vec<&'n Node<'a>> {
    let mut out = final_nodes(core);
    for item in &core.items {
        out.extend(&item.args);
    }
    out.extend(core.conds.iter().map(|cond| &cond.node));
    if let Some(group) = &core.group {
        out.extend(group.keys.iter().map(|key| &key.0));
        for call in &group.aggs {
            out.extend(&call.args);
            out.extend(call.order.iter().map(|key| &key.node));
            out.extend(&call.filter);
        }
    }
    out
}

/// Выражения, которые вычисляются после группировки.
pub fn final_nodes<'n, 'a>(core: &'n CorePlan<'a>) -> Vec<&'n Node<'a>> {
    let mut out: Vec<&Node> = Vec::new();
    if let Some(group) = &core.group {
        out.extend(&group.having);
    }
    for call in &core.windows {
        out.extend(&call.args);
        out.extend(
            call.partition
                .iter()
                .chain(&call.order)
                .map(|key| &key.node),
        );
        out.extend(&call.filter);
        for bound in [&call.start, &call.end] {
            if let BoundPlan::Preceding(node) | BoundPlan::Following(node) = bound {
                out.push(node);
            }
        }
    }
    out.extend(&core.outputs);
    if core.is_sorted() {
        out.extend(core.order.iter().map(|key| &key.node));
    }
    out
}

/// Какие из `width` столбцов строки `slot` читают выражения. Вложенный запрос может
/// прочесть любой.
pub fn columns_read(nodes: &[&Node], slot: usize, width: usize) -> Vec<bool> {
    let mut out = vec![false; width];
    let mut stack = nodes.to_vec();
    while let Some(node) = stack.pop() {
        match node {
            Node::Column { slot: own, col, .. } if *own == slot => {
                if let Some(read) = out.get_mut(*col) {
                    *read = true;
                }
            }
            Node::Query { .. } | Node::Exists(_) | Node::InSelect { .. } => {
                return vec![true; width];
            }
            _ => {}
        }
        node.parts(&mut stack);
    }
    out
}

/// Все номера, которые читает SELECT, включая его собственные.
pub fn core_slots(core: &CorePlan, selects: &[SelectPlan], out: &mut Vec<usize>) {
    for item in &core.items {
        if let Source::Derived(select) = &item.source {
            select_slots(*select, selects, out);
        }
    }
    for node in core_nodes(core) {
        node.slots(selects, out);
    }
}

/// Столбцы внешних строк, от которых зависит подзапрос; `None` — запоминать ответ
/// бесполезно или нельзя.
fn outer_columns(select: usize, selects: &[SelectPlan]) -> Option<Vec<(usize, usize)>> {
    let outer = &selects[select].outer;
    if outer.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut seen = vec![select];
    let mut next = 0;
    while next < seen.len() {
        let plan = &selects[seen[next]];
        next += 1;
        let mut stack: Vec<&Node> = Vec::new();
        let mut inner = Vec::new();
        for core in &plan.cores {
            stack.extend(core_nodes(core));
            for item in &core.items {
                if let Source::Derived(child) = &item.source {
                    inner.push(*child);
                }
            }
        }
        stack.extend(plan.limit.iter().chain(&plan.offset));
        while let Some(node) = stack.pop() {
            match node {
                Node::Column { slot, col, .. } if outer.contains(slot) => {
                    if !out.contains(&(*slot, *col)) {
                        out.push((*slot, *col));
                    }
                }
                Node::Call {
                    func: Func::Random | Func::RandomBlob,
                    ..
                } => return None,
                Node::Query { select, .. } | Node::Exists(select) => inner.push(*select),
                Node::InSelect { select, .. } => inner.push(*select),
                _ => {}
            }
            node.parts(&mut stack);
        }
        for child in inner {
            if !seen.contains(&child) {
                seen.push(child);
            }
        }
    }
    Some(out)
}

fn same_const(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Int(x), Value::Int(y)) => x == y,
        (Value::Real(x), Value::Real(y)) => x.to_bits() == y.to_bits(),
        (Value::Blob(x), Value::Blob(y)) => x == y,
        _ => a.is_text() && b.is_text() && a.text() == b.text(),
    }
}

fn same_list(a: &[Node], b: &[Node]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| same_node(x, y))
}

/// Одинаково ли записаны выражения (`sqlite3ExprCompare`), пусть и с `random()` внутри.
pub fn same_node(a: &Node, b: &Node) -> bool {
    match (a, b) {
        (Node::Const(x), Node::Const(y)) => same_const(x, y),
        (
            Node::Column {
                slot: s, col: c, ..
            },
            Node::Column { slot, col, .. },
        ) => s == slot && c == col,
        (Node::Not(x), Node::Not(y))
        | (Node::Negate(x), Node::Negate(y))
        | (Node::BitNot(x), Node::BitNot(y))
        | (Node::Plus(x), Node::Plus(y)) => same_node(x, y),
        (Node::And(x, y), Node::And(z, w))
        | (Node::Or(x, y), Node::Or(z, w))
        | (Node::Concat(x, y), Node::Concat(z, w)) => same_node(x, z) && same_node(y, w),
        (Node::Arith(p, x, y), Node::Arith(q, z, w)) => {
            p == q && same_node(x, z) && same_node(y, w)
        }
        (
            Node::Compare {
                op: p,
                left: x,
                right: y,
                collation: c,
                ..
            },
            Node::Compare {
                op,
                left,
                right,
                collation,
                ..
            },
        ) => p == op && c == collation && same_node(x, left) && same_node(y, right),
        (Node::IsNull { not: n, value: x }, Node::IsNull { not, value }) => {
            n == not && same_node(x, value)
        }
        (Node::Collate(x, c), Node::Collate(y, d)) => c == d && same_node(x, y),
        (Node::Cast(x, c), Node::Cast(y, d)) => c == d && same_node(x, y),
        (
            Node::Call {
                func: f, args: x, ..
            },
            Node::Call { func, args, .. },
        ) => f == func && same_list(x, args),
        (Node::Case { arms: x, other: o }, Node::Case { arms, other }) => {
            let same_other = match (o, other) {
                (Some(x), Some(y)) => same_node(x, y),
                (None, None) => true,
                _ => false,
            };
            same_other
                && x.len() == arms.len()
                && x.iter()
                    .zip(arms)
                    .all(|(p, q)| same_node(&p.0, &q.0) && same_node(&p.1, &q.1))
        }
        _ => false,
    }
}

/// Тот же агрегат от тех же значений: считать его второй раз не нужно.
pub fn same_call(a: &AggCall, b: &AggCall) -> bool {
    let filter = match (&a.filter, &b.filter) {
        (Some(x), Some(y)) => same_node(x, y),
        (None, None) => true,
        _ => false,
    };
    filter
        && a.agg == b.agg
        && a.distinct == b.distinct
        && a.collation == b.collation
        && a.order.is_empty()
        && b.order.is_empty()
        && same_list(&a.args, &b.args)
}
