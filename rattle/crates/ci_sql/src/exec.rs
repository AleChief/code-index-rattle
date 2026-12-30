//! Выполнение плана. Каждый SELECT отдаёт строки по одной в приёмник (`Sink`);
//! приёмник отвечает `false`, когда строк больше не нужно: так `LIMIT` и `EXISTS`
//! останавливают даже бесконечный рекурсивный `WITH`.

use crate::aggregate::{self, State};
use crate::ast::Compound;
use crate::error::{NO_OFFSET, Res, SqlError, check_time, run, unsupported};
use crate::func::Agg;
use crate::memo::Recall;
use crate::plan::{
    AggCall, CorePlan, GroupPlan, Inlining, Level, Lookup, Node, Program, SelectPlan, Source,
    columns_read, final_nodes,
};
use crate::planner::key_value;
use crate::set::{RowTable, ValueSet};
use crate::sort::{Heap, Order, Sorter, sorted};
use crate::tables::Table;
use crate::value::{Affinity, Collation, Value, hash_value, plain};
use std::rc::Rc;
use std::time::Instant;

pub type Vals<'a> = Rc<Vec<Value<'a>>>;

const NONE: u32 = u32::MAX;
/// Глубже SELECT друг в друга не вкладываются: столько хватает стека потока.
const MAX_RUN_DEPTH: usize = 400;
/// Предел памяти под промежуточные строки и отдельно под таблицы, байт.
pub const MAX_MEMORY: usize = 512 << 20;

/// Текущая строка номера `slot`.
#[derive(Debug, Clone, Default)]
pub enum Row<'a> {
    /// Нет строки: внешнее соединение без пары.
    #[default]
    Null,
    /// Таблица и строка в ней.
    At(u32, u32),
    Vals(Vals<'a>),
}

/// Куда SELECT отдаёт строки.
#[derive(Debug, Clone, Copy)]
pub enum Sink {
    /// В список: номер и сколько строк нужно.
    Rows(usize, usize),
    /// Достаточно узнать, что строка есть.
    Exists(usize),
    /// Строка — элемент уровня `at` другого SELECT.
    Level {
        select: usize,
        core: usize,
        at: usize,
    },
}

/// Строки элемента FROM, готовые к просмотру.
#[derive(Clone)]
enum Opened<'a> {
    Table(u32),
    /// Строки и их версия: указатель по старым строкам не годится.
    List(Rc<Vec<Vals<'a>>>, usize),
    Stream(usize),
}

/// Указатель по хешу: строки с одним хешем связаны по возрастанию номера.
struct HashIndex {
    heads: Vec<u32>,
    next: Vec<u32>,
    hashes: Vec<u64>,
    /// Строки, которые нужно проверять при любом значении.
    loose: Vec<u32>,
}

#[derive(Clone, Default)]
struct IndexState {
    calls: usize,
    version: usize,
    index: Option<Rc<HashIndex>>,
}

/// Строки, которые нужно просмотреть.
enum Walk {
    All(usize),
    Chain(Rc<HashIndex>, u64, u32),
    List(Vec<u32>, usize),
}

/// Агрегат одной группы.
struct AggSlot<'a> {
    state: State<'a>,
    distinct: Option<RowTable<'a>>,
    /// Для `ORDER BY` внутри агрегата: ключи и аргументы всех строк подряд.
    waiting: Vec<Value<'a>>,
}

struct Group<'a> {
    rows: Vec<Row<'a>>,
    aggs: Vec<AggSlot<'a>>,
    /// Последний вычисленный min или max изменился: `rows` берутся из этой строки.
    /// Повтор под DISTINCT его не вычисляет, и отметка остаётся от прошлой строки.
    fresh: bool,
}

/// Состояние простого SELECT во время выполнения.
#[derive(Default)]
struct CoreRun<'a> {
    distinct: Option<RowTable<'a>>,
    keys: RowTable<'a>,
    groups: Vec<Group<'a>>,
    /// Строки до оконных функций.
    waiting: Vec<Vec<Row<'a>>>,
    /// Открытые элементы FROM и память под их строки.
    opened: Vec<Option<(Opened<'a>, usize)>>,
    /// Строки RIGHT JOIN, у которых нашлась пара.
    matched: Vec<Vec<bool>>,
}

struct SelectRun<'a> {
    sink: Sink,
    skip: i64,
    /// Сколько строк ещё отдать; отрицательное — без предела.
    left: i64,
    stopped: bool,
    sorter: Option<Sorter<'a>>,
    /// Часть составного запроса складывает строки сюда.
    part: Option<Vec<Vals<'a>>>,
    /// Память, которая освободится вместе с этим состоянием.
    used: usize,
    core: CoreRun<'a>,
}

/// Что уже посчитано и от внешних строк не зависит.
#[derive(Clone, Default)]
struct Done<'a> {
    rows: Option<(Rc<Vec<Vals<'a>>>, usize)>,
    first: Option<Option<Vals<'a>>>,
    exists: Option<bool>,
    set: Option<ValueSet<'a>>,
    runs: usize,
}

pub struct Rt<'a, 'p> {
    pub program: &'p Program<'a>,
    pub tables: &'p [Table<'a>],
    pub rows: Vec<Row<'a>>,
    runs: Vec<Option<SelectRun<'a>>>,
    done: Vec<Done<'a>>,
    pub memos: Vec<crate::memo::Memo<'a>>,
    indexes: Vec<IndexState>,
    workings: Vec<Vals<'a>>,
    buffers: Vec<Vec<Vals<'a>>>,
    found: Vec<bool>,
    pub scalar: crate::scalar::Context<'a>,
    versions: usize,
    depth: usize,
    /// Строк после прошлой проверки срока и через сколько следующая.
    steps: u32,
    every: u32,
    checked: Instant,
    pub memory: usize,
    pub deadline: Option<Instant>,
}

/// Примерный размер строки в памяти вместе с запасом растущих списков.
pub fn weight(row: &[Value]) -> usize {
    let mut size = 96 + row.len() * 24;
    for value in row {
        size += match value {
            Value::Str(s) | Value::Json(s) => s.len() + 40,
            Value::Blob(b) => b.len() + 40,
            _ => 0,
        };
    }
    size
}

fn rows_weight(rows: &[Vals]) -> usize {
    rows.iter().map(|row| weight(row)).sum()
}

pub fn no_memory<T>() -> Res<T> {
    run("запросу нужно больше 512 МБ памяти под промежуточные строки")
}

impl<'a, 'p> Rt<'a, 'p> {
    pub fn new(
        program: &'p Program<'a>,
        tables: &'p [Table<'a>],
        deadline: Option<Instant>,
    ) -> Rt<'a, 'p> {
        let mut runs = Vec::new();
        for _ in &program.selects {
            runs.push(None);
        }
        let nothing: Vals = Rc::new(Vec::new());
        Rt {
            program,
            tables,
            rows: vec![Row::Null; program.slots],
            runs,
            done: vec![Done::default(); program.selects.len()],
            memos: vec![crate::memo::Memo::default(); program.selects.len()],
            indexes: vec![IndexState::default(); program.lookups],
            workings: vec![nothing; program.workings],
            buffers: Vec::new(),
            found: Vec::new(),
            scalar: crate::scalar::Context::new(deadline),
            versions: 0,
            depth: 0,
            steps: 0,
            every: 1,
            checked: Instant::now(),
            memory: 0,
            deadline,
        }
    }

    /// Проверка срока; вызывается на каждую просмотренную строку. Строка бывает и на сто
    /// мегабайт, поэтому промежуток подбирается так, чтобы на него уходили миллисекунды.
    pub fn tick(&mut self) -> Res<()> {
        self.steps += 1;
        if self.steps < self.every {
            return Ok(());
        }
        self.steps = 0;
        let now = Instant::now();
        self.every = match now.duration_since(self.checked).as_millis() {
            0..=1 => (self.every * 2).min(512),
            2..=9 => self.every,
            _ => (self.every / 4).max(1),
        };
        self.checked = now;
        self.check_time()
    }

    pub fn check_time(&self) -> Res<()> {
        check_time(self.deadline)
    }

    pub fn use_memory(&mut self, size: usize) -> Res<()> {
        self.memory = self.memory.saturating_add(size);
        if self.memory > MAX_MEMORY {
            return no_memory();
        }
        Ok(())
    }

    /// Память до конца выполнения SELECT.
    pub fn charge(&mut self, select: usize, size: usize) -> Res<()> {
        self.state(select)?.used += size;
        self.use_memory(size)
    }

    /// Память, занятая с тех пор, как её было `before`, освободится вместе с SELECT.
    pub fn adopt(&mut self, select: usize, before: usize) -> Res<()> {
        let grown = self.memory.saturating_sub(before);
        self.state(select)?.used += grown;
        Ok(())
    }

    pub fn release(&mut self, select: usize, size: usize) -> Res<()> {
        let run = self.state(select)?;
        let size = size.min(run.used);
        run.used -= size;
        self.memory = self.memory.saturating_sub(size);
        Ok(())
    }

    /// Все строки SELECT, но не больше `limit`. Память под них учтена, пока он
    /// выполняется; дольше её учитывает тот, кто строки хранит.
    pub fn collect(&mut self, select: usize, limit: usize) -> Res<Vec<Vals<'a>>> {
        self.buffers.push(Vec::new());
        let buffer = self.buffers.len() - 1;
        let done = self.run_select(select, Sink::Rows(buffer, limit));
        let rows = self.buffers.pop().unwrap_or_default();
        done?;
        self.memory = self.memory.saturating_sub(rows_weight(&rows));
        Ok(rows)
    }

    /// Первая строка подзапроса; независимый подзапрос считается один раз.
    pub fn first_row(&mut self, select: usize) -> Res<Option<Vals<'a>>> {
        if let Some(first) = &self.done[select].first {
            return Ok(first.clone());
        }
        let recall = self.recall(select);
        if let Recall::Known(first) = recall {
            return Ok(first);
        }
        let first = self.collect(select, 1)?.into_iter().next();
        if self.program.selects[select].outer.is_empty() {
            self.use_memory(first.as_ref().map_or(0, |row| weight(row)))?;
            self.done[select].first = Some(first.clone());
        } else if let Recall::New(key) = recall {
            self.remember(select, key, first.clone())?;
        }
        Ok(first)
    }

    pub fn exists(&mut self, select: usize) -> Res<bool> {
        if let Some(exists) = self.done[select].exists {
            return Ok(exists);
        }
        let recall = self.recall(select);
        if let Recall::Known(first) = recall {
            return Ok(first.is_some());
        }
        self.found.push(false);
        let done = self.run_select(select, Sink::Exists(self.found.len() - 1));
        let exists = self.found.pop().unwrap_or(false);
        done?;
        if self.program.selects[select].outer.is_empty() {
            self.done[select].exists = Some(exists);
        } else if let Recall::New(key) = recall {
            // Пустая строка вместо «да»: сами строки EXISTS не нужны.
            let answer = if exists {
                Some(Rc::new(Vec::new()))
            } else {
                None
            };
            self.remember(select, key, answer)?;
        }
        Ok(exists)
    }

    /// `row IN (SELECT …)`; `affinities` и `collations` — правила столбцов SELECT.
    pub fn in_select(
        &mut self,
        select: usize,
        row: &[Value<'a>],
        affinities: &[Affinity],
        collations: &[Collation],
    ) -> Res<Option<bool>> {
        let mut set = match self.done[select].set.take() {
            Some(set) => set,
            None => self.value_set(select, affinities, collations)?,
        };
        let found = set.contains(row, self.deadline);
        if self.program.selects[select].outer.is_empty() {
            self.done[select].set = Some(set);
        }
        found
    }

    fn value_set(
        &mut self,
        select: usize,
        affinities: &[Affinity],
        collations: &[Collation],
    ) -> Res<ValueSet<'a>> {
        let mut set = ValueSet::new(collations.to_vec());
        let rows = self.collect(select, usize::MAX)?;
        if self.program.selects[select].outer.is_empty() {
            self.use_memory(rows_weight(&rows))?;
        }
        for row in rows {
            self.tick()?;
            let mut values = Vec::with_capacity(row.len());
            let mut at = 0;
            while at < row.len() {
                values.push(row[at].clone().apply(affinities[at]));
                at += 1;
            }
            set.add(&values);
        }
        Ok(set)
    }

    // ── SELECT целиком ────────────────────────────────────────────────────

    fn limits(&mut self, plan: &'p SelectPlan<'a>) -> Res<(i64, i64)> {
        let mut out = [-1, 0];
        let mut at = 0;
        for node in [&plan.limit, &plan.offset] {
            if let Some(node) = node {
                out[at] = match self.eval(node)?.apply(Affinity::Numeric) {
                    Value::Int(n) => n,
                    _ => return run("datatype mismatch"),
                };
            }
            at += 1;
        }
        Ok((out[0], out[1].max(0)))
    }

    /// Выполнить SELECT. `false` — приёмнику строки больше не нужны.
    pub fn run_select(&mut self, select: usize, sink: Sink) -> Res<bool> {
        self.depth += 1;
        if self.depth > MAX_RUN_DEPTH {
            return unsupported("слишком глубокая вложенность подзапросов", NO_OFFSET);
        }
        self.check_time()?;
        let plan = &self.program.selects[select];
        self.done[select].runs += 1;
        let (left, skip) = self.limits(plan)?;
        let mut stopped = false;
        if left != 0 {
            let fresh = SelectRun {
                sink,
                skip,
                left,
                stopped: false,
                sorter: None,
                part: None,
                used: 0,
                core: CoreRun::default(),
            };
            let saved = self.runs[select].replace(fresh);
            let done = self.run_plan(select, plan);
            let run = std::mem::replace(&mut self.runs[select], saved);
            done?;
            if let Some(run) = run {
                stopped = run.stopped;
                self.memory = self.memory.saturating_sub(run.used);
            }
        }
        self.depth -= 1;
        Ok(!stopped)
    }

    fn state(&mut self, select: usize) -> Res<&mut SelectRun<'a>> {
        match &mut self.runs[select] {
            Some(run) => Ok(run),
            None => run("внутренняя ошибка: SELECT не запущен"),
        }
    }

    fn run_plan(&mut self, select: usize, plan: &'p SelectPlan<'a>) -> Res<()> {
        if let Some((first, working)) = plan.recursive {
            return self.run_recursive(select, plan, first, working);
        }
        if plan.cores.len() == 1 {
            let core = &plan.cores[0];
            if core.is_sorted() {
                let order = Order::of_keys(&core.order);
                self.start_sorter(select, order)?;
            }
            self.run_core(select, 0)?;
            return self.finish_sorter(select);
        }
        let plain = plan.ops.iter().all(|op| *op == Compound::UnionAll) || is_limit_one(plan);
        if plain && plan.order.is_empty() {
            let mut core = 0;
            while core < plan.cores.len() {
                if !self.run_core(select, core)? {
                    break;
                }
                core += 1;
            }
            return Ok(());
        }
        let rows = self.compound(select, plan)?;
        for row in rows {
            if !self.deliver(select, row)? {
                break;
            }
        }
        Ok(())
    }

    /// Предел сортировки: больше первых `LIMIT + OFFSET` строк хранить незачем.
    fn start_sorter(&mut self, select: usize, order: Order) -> Res<()> {
        let deadline = self.deadline;
        let run = self.state(select)?;
        let mut keep = usize::MAX;
        if run.left >= 0 {
            keep = run.left.saturating_add(run.skip) as usize;
        }
        // Приёмник возьмёт не больше `limit` строк.
        if let Sink::Rows(_, limit) = run.sink {
            keep = keep.min(limit.saturating_add(run.skip as usize));
        }
        run.sorter = Some(Sorter::new(order, keep, deadline));
        Ok(())
    }

    fn finish_sorter(&mut self, select: usize) -> Res<()> {
        let sorter = match self.state(select)?.sorter.take() {
            Some(sorter) => sorter,
            None => return Ok(()),
        };
        for row in sorter.finish()? {
            if !self.deliver(select, row)? {
                break;
            }
        }
        Ok(())
    }

    /// Строки части составного запроса; память под них остаётся учтённой.
    fn part_rows(&mut self, select: usize, core: usize) -> Res<Vec<Vals<'a>>> {
        self.state(select)?.part = Some(Vec::new());
        self.run_core(select, core)?;
        Ok(self.state(select)?.part.take().unwrap_or_default())
    }

    /// `UNION`, `EXCEPT`, `INTERSECT`: SQLite сливает отсортированные части, поэтому
    /// строки выходят по порядку столбцов.
    fn compound(&mut self, select: usize, plan: &'p SelectPlan<'a>) -> Res<Vec<Vals<'a>>> {
        let mut left = self.part_rows(select, 0)?;
        let width = plan.columns.len();
        let mut core = 1;
        for op in &plan.ops {
            core += 1;
            if left.is_empty() && matches!(op, Compound::Except | Compound::Intersect) {
                // Правая часть уже ничего не изменит.
                continue;
            }
            let mut right = self.part_rows(select, core - 1)?;
            if *op == Compound::UnionAll {
                left.append(&mut right);
                if !plan.order.is_empty() {
                    let order = Order::of_columns(&plan.order, 0, &plan.collations);
                    left = order.sort_rows(left, self.deadline)?;
                }
                continue;
            }
            let mut table = RowTable::new(plan.collations.clone());
            let mut out = Vec::new();
            if *op == Compound::Union {
                // Из равных строк остаётся первая из правой части.
                for row in right.into_iter().chain(left) {
                    self.tick()?;
                    if table.insert(&row).1 {
                        out.push(row);
                    }
                }
            } else {
                for row in &right {
                    self.tick()?;
                    table.insert(row);
                }
                let mut seen = RowTable::new(plan.collations.clone());
                for row in left {
                    self.tick()?;
                    let found = table.find(&row).is_some();
                    if found == (*op == Compound::Intersect) && seen.insert(&row).1 {
                        out.push(row);
                    }
                }
            }
            let order = Order::of_columns(&plan.order, width, &plan.collations);
            left = order.sort_rows(out, self.deadline)?;
        }
        Ok(left)
    }

    /// Готовая строка SELECT: `OFFSET`, `LIMIT` и приёмник.
    fn deliver(&mut self, select: usize, row: Vals<'a>) -> Res<bool> {
        let run = self.state(select)?;
        if run.skip > 0 {
            run.skip -= 1;
            return Ok(true);
        }
        let sink = run.sink;
        if run.left > 0 {
            run.left -= 1;
        }
        let last = run.left == 0;
        let go = match sink {
            Sink::Rows(buffer, limit) => {
                self.use_memory(weight(&row))?;
                let rows = &mut self.buffers[buffer];
                rows.push(row);
                rows.len() < limit
            }
            Sink::Exists(at) => {
                self.found[at] = true;
                false
            }
            Sink::Level { select, core, at } => self.streamed(select, core, at, row)?,
        };
        if !go {
            self.state(select)?.stopped = true;
        }
        Ok(go && !last)
    }

    fn run_recursive(
        &mut self,
        select: usize,
        plan: &'p SelectPlan<'a>,
        first: usize,
        working: usize,
    ) -> Res<()> {
        let distinct = plan.ops.iter().any(|op| *op != Compound::UnionAll);
        let mut seen = RowTable::new(plan.collations.clone());
        let mut queue = Heap::new(Order::of_columns(&plan.order, 0, &plan.collations));
        let mut core = 0;
        let mut rows = Vec::new();
        while core < first {
            rows.append(&mut self.part_rows(select, core)?);
            core += 1;
        }
        loop {
            for row in rows {
                let size = weight(&row);
                if !distinct {
                    queue.push(row);
                } else if seen.insert(&row).1 {
                    self.charge(select, size)?;
                    queue.push(row);
                } else {
                    self.release(select, size)?;
                }
            }
            self.tick()?;
            let row = match queue.pop() {
                Some(row) => row,
                None => return Ok(()),
            };
            self.release(select, weight(&row))?;
            if !self.deliver(select, row.clone())? {
                return Ok(());
            }
            self.workings[working] = row;
            rows = Vec::new();
            let mut core = first;
            while core < plan.cores.len() {
                rows.append(&mut self.part_rows(select, core)?);
                core += 1;
            }
        }
    }

    // ── Простой SELECT ────────────────────────────────────────────────────

    fn run_core(&mut self, select: usize, core: usize) -> Res<bool> {
        let plan = &self.program.selects[select].cores[core];
        let count = plan.levels.len();
        let mut fresh = CoreRun {
            opened: vec![None; count],
            matched: vec![Vec::new(); count],
            ..CoreRun::default()
        };
        if plan.distinct {
            let rules = plan
                .outputs
                .iter()
                .map(|node| node.sort_collation())
                .collect();
            fresh.distinct = Some(RowTable::new(rules));
        }
        if let Some(group) = &plan.group {
            fresh.keys = RowTable::new(group.keys.iter().map(|key| key.1).collect());
        }
        let saved = std::mem::replace(&mut self.state(select)?.core, fresh);
        let done = self.run_loops(select, core, plan);
        self.state(select)?.core = saved;
        done
    }

    fn run_loops(&mut self, select: usize, core: usize, plan: &'p CorePlan<'a>) -> Res<bool> {
        let mut go = true;
        if self.all(&plan.early)? {
            go = self.level(select, core, 0)?;
            if go && plan.items.iter().any(|item| item.right) {
                go = self.right_rows(select, core, plan)?;
            }
        }
        if let Some(group) = &plan.group {
            go = self.finish_groups(select, core, plan, group)?;
        }
        if !plan.windows.is_empty() {
            let waiting = std::mem::take(&mut self.state(select)?.core.waiting);
            for rows in self.windows(select, plan, waiting)? {
                self.restore(plan, &rows);
                go = self.emit(select, core)?;
                if !go {
                    break;
                }
            }
        }
        Ok(go)
    }

    /// Все условия истинны.
    fn all(&mut self, conds: &'p [Node<'a>]) -> Res<bool> {
        for cond in conds {
            if self.test(cond)? != Some(true) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn open(&mut self, select: usize, core: usize, at: usize, item: usize) -> Res<Opened<'a>> {
        let item = &self.program.selects[select].cores[core].items[item];
        match &item.source {
            Source::Table(table) => return Ok(Opened::Table(*table as u32)),
            Source::Working(number) => {
                let row = self.workings[*number].clone();
                return Ok(self.list(vec![row]));
            }
            Source::Json { tree } => {
                let args = self.arguments(&item.args)?;
                let room = MAX_MEMORY.saturating_sub(self.memory);
                let (rows, size) = crate::json_fn::each(&args, *tree, room)?;
                let opened = self.list(rows);
                return self.keep(select, at, opened, size);
            }
            Source::Pragma(pragma) => {
                let args = self.arguments(&item.args)?;
                let rows = pragma_rows(*pragma, &args);
                return Ok(self.list(rows));
            }
            Source::Derived(child) => {
                if let Some((opened, _)) = &self.state(select)?.core.opened[at] {
                    return Ok(opened.clone());
                }
                return self.open_select(select, *child, at);
            }
        }
    }

    /// Запомнить открытый элемент FROM: место прежнего освобождается.
    fn keep(
        &mut self,
        select: usize,
        at: usize,
        opened: Opened<'a>,
        size: usize,
    ) -> Res<Opened<'a>> {
        let old = self.state(select)?.core.opened[at].replace((opened.clone(), size));
        self.release(select, old.map_or(0, |old| old.1))?;
        self.charge(select, size)?;
        Ok(opened)
    }

    fn list(&mut self, rows: Vec<Vals<'a>>) -> Opened<'a> {
        self.versions += 1;
        Opened::List(Rc::new(rows), self.versions)
    }

    /// Подзапрос из FROM: строки либо сразу идут дальше, либо сохраняются.
    fn open_select(&mut self, select: usize, child: usize, at: usize) -> Res<Opened<'a>> {
        let plan = &self.program.selects[child];
        let fixed = plan.outer.is_empty();
        if let Some((rows, version)) = &self.done[child].rows {
            let opened = Opened::List(rows.clone(), *version);
            return self.keep(select, at, opened, 0);
        }
        if at == 0 && (!fixed || (plan.uses < 2 && self.done[child].runs == 0)) {
            return Ok(Opened::Stream(child));
        }
        let rows = self.collect(child, usize::MAX)?;
        let size = rows_weight(&rows);
        let opened = self.list(rows);
        if !fixed {
            return self.keep(select, at, opened, size);
        }
        self.use_memory(size)?;
        if let Opened::List(rows, version) = &opened {
            self.done[child].rows = Some((rows.clone(), *version));
        }
        self.keep(select, at, opened, 0)
    }

    fn arguments(&mut self, args: &'p [Node<'a>]) -> Res<Vec<Value<'a>>> {
        let mut out = Vec::with_capacity(args.len());
        for arg in args {
            out.push(self.eval(arg)?);
        }
        Ok(out)
    }

    /// Вложенный цикл номер `at`; за последним — готовая строка соединения.
    fn level(&mut self, select: usize, core: usize, at: usize) -> Res<bool> {
        let plan = &self.program.selects[select].cores[core];
        let level = match plan.levels.get(at) {
            Some(level) => level,
            None => return self.joined(select, core, plan),
        };
        let item = &plan.items[level.item];
        let opened = self.open(select, core, at, level.item)?;
        if let Opened::Stream(child) = opened {
            return self.run_select(child, Sink::Level { select, core, at });
        }
        let mut walk = self.walk(level, item.slot, &opened)?;
        let mut matched = false;
        let mut row = 0;
        while let Some(found) = next_row(&mut walk, &mut row) {
            self.tick()?;
            self.rows[item.slot] = row_of(&opened, found);
            if !self.all(&level.on)? {
                continue;
            }
            matched = true;
            if item.right {
                self.mark(select, at, found, &opened)?;
            }
            if self.all(&level.filter)? && !self.level(select, core, at + 1)? {
                return Ok(false);
            }
        }
        if !matched && item.left {
            self.rows[item.slot] = Row::Null;
            if self.all(&level.filter)? {
                return self.level(select, core, at + 1);
            }
        }
        Ok(true)
    }

    /// Строка подзапроса, который отдаёт их по одной.
    fn streamed(&mut self, select: usize, core: usize, at: usize, row: Vals<'a>) -> Res<bool> {
        self.tick()?;
        let plan = &self.program.selects[select].cores[core];
        let level = &plan.levels[at];
        self.rows[plan.items[level.item].slot] = Row::Vals(row);
        if self.all(&level.on)? && self.all(&level.filter)? {
            return self.level(select, core, at + 1);
        }
        Ok(true)
    }

    fn mark(&mut self, select: usize, at: usize, row: usize, opened: &Opened<'a>) -> Res<()> {
        let count = self.count(opened);
        let matched = &mut self.state(select)?.core.matched[at];
        if matched.len() < count {
            matched.resize(count, false);
        }
        matched[row] = true;
        Ok(())
    }

    fn count(&self, opened: &Opened<'a>) -> usize {
        match opened {
            Opened::Table(table) => self.tables[*table as usize].rows,
            Opened::List(rows, _) => rows.len(),
            Opened::Stream(_) => 0,
        }
    }

    /// Строки RIGHT и FULL JOIN, которым не нашлось пары.
    fn right_rows(&mut self, select: usize, core: usize, plan: &'p CorePlan<'a>) -> Res<bool> {
        let mut at = 0;
        while at < plan.levels.len() {
            let level = &plan.levels[at];
            let item = &plan.items[level.item];
            if item.right {
                let opened = self.open(select, core, at, level.item)?;
                for before in &plan.levels[..at] {
                    self.rows[plan.items[before.item].slot] = Row::Null;
                }
                let matched = std::mem::take(&mut self.state(select)?.core.matched[at]);
                let mut row = 0;
                while row < self.count(&opened) {
                    self.tick()?;
                    if !matched.get(row).copied().unwrap_or(false) {
                        self.rows[item.slot] = row_of(&opened, row);
                        if self.all(&level.filter)? && !self.level(select, core, at + 1)? {
                            return Ok(false);
                        }
                    }
                    row += 1;
                }
            }
            at += 1;
        }
        Ok(true)
    }

    // ── Поиск по хешу ─────────────────────────────────────────────────────

    fn walk(&mut self, level: &'p Level<'a>, slot: usize, opened: &Opened<'a>) -> Res<Walk> {
        let count = self.count(opened);
        if level.lookups.is_empty() || count < 8 {
            return Ok(Walk::All(count));
        }
        let mut lists: Vec<u32> = Vec::new();
        for lookup in &level.lookups {
            let index = match self.index(lookup, slot, opened)? {
                Some(index) => index,
                None => return Ok(Walk::All(count)),
            };
            let hashes = self.hashes(lookup)?;
            if level.lookups.len() == 1 && hashes.len() == 1 && index.loose.is_empty() {
                let hash = hashes[0];
                let head = index.heads[hash as usize & (index.heads.len() - 1)];
                return Ok(Walk::Chain(index, hash, head));
            }
            for hash in hashes {
                let mut at = index.heads[hash as usize & (index.heads.len() - 1)];
                while at != NONE {
                    if index.hashes[at as usize] == hash {
                        lists.push(at);
                    }
                    at = index.next[at as usize];
                }
            }
            lists.extend_from_slice(&index.loose);
        }
        lists.sort_unstable();
        lists.dedup();
        Ok(Walk::List(lists, 0))
    }

    /// Хеши значений, которые ищут; со значением NULL искать нечего.
    fn hashes(&mut self, lookup: &'p Lookup<'a>) -> Res<Vec<u64>> {
        let mut out = vec![0u64];
        for key in &lookup.keys {
            let mut next = Vec::new();
            for outer in &key.outer {
                let value = key_value(self.eval(outer)?, key.affinity);
                if value.is_null() {
                    continue;
                }
                for hash in &out {
                    next.push(hash_value(&value, key.collation, *hash));
                }
            }
            out = next;
        }
        Ok(out)
    }

    /// Указатель строится со второго обращения: ради одного прохода он не нужен.
    fn index(
        &mut self,
        lookup: &'p Lookup<'a>,
        slot: usize,
        opened: &Opened<'a>,
    ) -> Res<Option<Rc<HashIndex>>> {
        let version = match opened {
            Opened::List(_, version) => *version,
            _ => 0,
        };
        let state = &mut self.indexes[lookup.cache];
        if state.version != version {
            *state = IndexState {
                version,
                ..IndexState::default()
            };
        }
        state.calls += 1;
        if state.index.is_some() || state.calls < 2 {
            return Ok(state.index.clone());
        }
        // Указателей в запросе бывает много. Без места под них строки просматриваются подряд.
        if self.memory.saturating_add(self.count(opened) * 32) > MAX_MEMORY / 2 {
            return Ok(None);
        }
        let index = Rc::new(self.build_index(lookup, slot, opened)?);
        self.indexes[lookup.cache].index = Some(index.clone());
        Ok(Some(index))
    }

    /// Ложно ли хоть одно условие. Ошибка в условии всплывёт, если до строки дойдёт дело.
    fn may_pass(&mut self, conds: &'p [Node<'a>]) -> Res<bool> {
        for cond in conds {
            match self.test(cond) {
                Ok(Some(true)) => {}
                Ok(_) => return Ok(false),
                Err(SqlError::Timeout) => return Err(SqlError::Timeout),
                Err(_) => {}
            }
        }
        Ok(true)
    }

    fn build_index(
        &mut self,
        lookup: &'p Lookup<'a>,
        slot: usize,
        opened: &Opened<'a>,
    ) -> Res<HashIndex> {
        let count = self.count(opened);
        let mut size = 16;
        while size < count {
            size *= 2;
        }
        self.use_memory(count * 12 + size * 4)?;
        let mut index = HashIndex {
            heads: vec![NONE; size],
            next: vec![NONE; count],
            hashes: vec![0; count],
            loose: Vec::new(),
        };
        let mut row = count;
        while row > 0 {
            row -= 1;
            self.tick()?;
            self.rows[slot] = row_of(opened, row);
            if !self.may_pass(&lookup.local)? {
                continue;
            }
            let mut hash = 0;
            let mut null = false;
            let mut loose = false;
            for key in &lookup.keys {
                let value = self.eval(&key.inner)?;
                // Числа под текстовым сравнением равны и как числа, и как текст.
                loose = loose
                    || (key.affinity == Affinity::Text && !value.is_text() && !value.is_null());
                let value = key_value(value, key.affinity);
                null = null || value.is_null();
                hash = hash_value(&value, key.collation, hash);
            }
            if null {
                continue;
            }
            if loose {
                index.loose.push(row as u32);
                continue;
            }
            let head = hash as usize & (size - 1);
            index.hashes[row] = hash;
            index.next[row] = index.heads[head];
            index.heads[head] = row as u32;
        }
        Ok(index)
    }

    // ── Строка соединения: группы, окна, результат ────────────────────────

    fn joined(&mut self, select: usize, core: usize, plan: &'p CorePlan<'a>) -> Res<bool> {
        if let Some(group) = &plan.group {
            self.group_row(select, plan, group)?;
            return Ok(true);
        }
        if !plan.windows.is_empty() {
            self.forget_json(plan);
            return self.wait(select, plan);
        }
        self.emit(select, core)
    }

    /// Строки, записанные во временную таблицу, теряют признак JSON.
    fn forget_json(&mut self, plan: &CorePlan<'a>) {
        for item in &plan.items {
            if matches!(item.source, Source::Table(_) | Source::Pragma(_)) {
                continue;
            }
            let row = match &self.rows[item.slot] {
                Row::Vals(row) => row.clone(),
                _ => continue,
            };
            if row.iter().any(|value| matches!(value, Value::Json(_))) {
                let row = row.iter().map(|value| plain(value.clone())).collect();
                self.rows[item.slot] = Row::Vals(Rc::new(row));
            }
        }
    }

    fn snapshot(&self, plan: &CorePlan<'a>) -> Vec<Row<'a>> {
        let mut rows = Vec::with_capacity(plan.items.len() + 2);
        for item in &plan.items {
            rows.push(self.rows[item.slot].clone());
        }
        rows
    }

    /// Отложить строку до оконных функций.
    fn wait(&mut self, select: usize, plan: &'p CorePlan<'a>) -> Res<bool> {
        let mut rows = self.snapshot(plan);
        if let Some(group) = &plan.group {
            rows.push(self.rows[group.slot].clone());
        }
        self.charge(select, 64 + rows.len() * 24)?;
        self.state(select)?.core.waiting.push(rows);
        Ok(true)
    }

    /// Вернуть строки на их места. За элементами FROM идут итоги группы и окна.
    pub fn restore(&mut self, plan: &CorePlan<'a>, rows: &[Row<'a>]) {
        let mut slots: Vec<usize> = plan.items.iter().map(|item| item.slot).collect();
        if let Some(group) = &plan.group {
            slots.push(group.slot);
        }
        slots.push(plan.window_slot);
        for (slot, row) in slots.iter().zip(rows) {
            self.rows[*slot] = row.clone();
        }
    }

    fn emit(&mut self, select: usize, core: usize) -> Res<bool> {
        let plan = &self.program.selects[select].cores[core];
        let run = self.state(select)?;
        if run.skip > 0 && !plan.distinct && run.sorter.is_none() && run.part.is_none() {
            // Строку отбросит OFFSET, и её столбцы вычислять незачем.
            run.skip -= 1;
            return Ok(true);
        }
        let mut row = Vec::with_capacity(plan.outputs.len());
        for node in &plan.outputs {
            let value = self.eval(node)?;
            let lost = plan.plain.get(row.len()) == Some(&true);
            row.push(if lost { plain(value) } else { value });
        }
        if let Some(seen) = &mut self.state(select)?.core.distinct {
            if !seen.insert(&row).1 {
                return Ok(true);
            }
            self.charge(select, weight(&row))?;
        }
        let row = Rc::new(row);
        if self.state(select)?.part.is_some() {
            self.charge(select, weight(&row))?;
            if let Some(part) = &mut self.state(select)?.part {
                part.push(row);
            }
            return Ok(true);
        }
        if self.state(select)?.sorter.is_some() {
            let mut keys = Vec::with_capacity(plan.order.len());
            for key in &plan.order {
                keys.push(match key.output {
                    Some(at) => row[at].clone(),
                    None => self.eval(&key.node)?,
                });
            }
            let size = weight(&row) + weight(&keys);
            if let Some(sorter) = &mut self.state(select)?.sorter {
                let (used, freed) = sorter.push(keys, row, size)?;
                self.charge(select, used)?;
                self.release(select, freed)?;
            }
            return Ok(true);
        }
        self.deliver(select, row)
    }

    // ── Группы ────────────────────────────────────────────────────────────

    fn new_group(&self, group: &GroupPlan<'a>, rows: Vec<Row<'a>>) -> Group<'a> {
        let mut aggs = Vec::with_capacity(group.aggs.len());
        for call in &group.aggs {
            let distinct = call.distinct.then(|| RowTable::new(vec![call.collation]));
            aggs.push(AggSlot {
                state: State::new(call.agg),
                distinct,
                waiting: Vec::new(),
            });
        }
        Group {
            rows,
            aggs,
            fresh: true,
        }
    }

    fn group_row(
        &mut self,
        select: usize,
        plan: &'p CorePlan<'a>,
        group: &'p GroupPlan<'a>,
    ) -> Res<()> {
        let mut keys = Vec::with_capacity(group.keys.len());
        for (node, _) in &group.keys {
            keys.push(self.eval(node)?);
        }
        if !keys.is_empty() {
            self.forget_json(plan);
        }
        let (at, new) = self.state(select)?.core.keys.insert(&keys);
        if new {
            self.charge(
                select,
                weight(&keys) + 64 + plan.items.len() * 24 + group.aggs.len() * 160,
            )?;
            let fresh = self.new_group(group, self.snapshot(plan));
            self.state(select)?.core.groups.push(fresh);
        }
        let best = |call: &AggCall<'a>| matches!(call.agg, Agg::Min | Agg::Max);
        let always = group.aggs.iter().any(|c| best(c) && c.filter.is_none());
        let mut chosen = false;
        let mut fresh = self.state(select)?.core.groups[at].fresh;
        let mut number = 0;
        for call in &group.aggs {
            if best(call) {
                chosen = true;
                if !always {
                    fresh = new;
                }
            }
            if let Some(better) = self.feed(select, at, number, call)? {
                fresh = better;
            }
            number += 1;
        }
        // Столбцы вне агрегатов берутся из строки, на которой сработал min или max.
        if chosen {
            let rows = (fresh && !new).then(|| self.snapshot(plan));
            let group = &mut self.state(select)?.core.groups[at];
            group.fresh = fresh;
            if let Some(rows) = rows {
                group.rows = rows;
            }
        }
        Ok(())
    }

    /// Передать строку агрегату; для min и max ответ — стала ли она лучшей.
    fn feed(
        &mut self,
        select: usize,
        group: usize,
        number: usize,
        call: &'p AggCall<'a>,
    ) -> Res<Option<bool>> {
        if let Some(filter) = &call.filter {
            if self.test(filter)? != Some(true) {
                return Ok(None);
            }
        }
        let args = self.arguments(&call.args)?;
        let mut keys = Vec::new();
        for key in &call.order {
            keys.push(self.eval(&key.node)?);
        }
        let mut size = 0;
        let slot = &mut self.state(select)?.core.groups[group].aggs[number];
        if let Some(seen) = &mut slot.distinct {
            if !seen.insert(&args).1 {
                return Ok(None);
            }
            size += weight(&args);
        }
        let mut better = None;
        if call.order.is_empty() {
            size += slot.state.grows(&args);
            better = slot.state.step(&args, call.collation)?;
        } else {
            size += (weight(&keys) + weight(&args)).saturating_sub(160);
            slot.waiting.append(&mut keys);
            slot.waiting.extend(args);
        }
        if size > 0 {
            self.charge(select, size)?;
        }
        Ok(better)
    }

    /// Строки FROM, когда считать итог не по чему. Таблицы дают NULL, а простой подзапрос
    /// SQLite вставляет в сам SELECT, и его столбцы вычисляются от этих NULL:
    /// `SELECT k, count(*) FROM (SELECT 'a' AS k FROM t WHERE 0)` — это `a`, 0.
    /// `nodes` — выражения, которые эти строки прочтут.
    fn no_row(&mut self, plan: &'p CorePlan<'a>, nodes: &[&Node<'a>], way: Inlining) -> Res<()> {
        let mut right = false;
        let mut at = plan.items.len();
        while at > 0 {
            at -= 1;
            let item = &plan.items[at];
            let outer = item.open_left || item.open_right || right;
            right = right || item.open_right;
            self.rows[item.slot] = Row::Null;
            let child = match item.source {
                Source::Derived(child) if !outer => &self.program.selects[child],
                _ => continue,
            };
            let way = way.inside(plan, at);
            if !way.takes(child) {
                continue;
            }
            let core = &child.cores[0];
            let read = columns_read(nodes, item.slot, core.outputs.len());
            let mut inner = Vec::new();
            for (node, read) in core.outputs.iter().zip(&read) {
                if *read {
                    inner.push(node);
                }
            }
            self.no_row(core, &inner, way)?;
            let mut row = Vec::with_capacity(core.outputs.len());
            for (node, read) in core.outputs.iter().zip(&read) {
                let value = if *read { self.eval(node)? } else { Value::Null };
                let lost = core.plain.get(row.len()) == Some(&true);
                row.push(if lost { plain(value) } else { value });
            }
            self.rows[item.slot] = Row::Vals(Rc::new(row));
        }
        Ok(())
    }

    fn finish_groups(
        &mut self,
        select: usize,
        core: usize,
        plan: &'p CorePlan<'a>,
        group: &'p GroupPlan<'a>,
    ) -> Res<bool> {
        let run = &mut self.state(select)?.core;
        let keys = std::mem::take(&mut run.keys);
        let mut groups = std::mem::take(&mut run.groups);
        if groups.is_empty() && group.keys.is_empty() {
            let way = Inlining::of(&self.program.selects[select], core);
            self.no_row(plan, &final_nodes(plan), way)?;
            let rows = self.snapshot(plan);
            groups.push(self.new_group(group, rows));
        }
        let rules = Order::of_group(&group.keys);
        let order = sorted(groups.len(), self.deadline, |a, b| {
            rules.compare(keys.row(a), keys.row(b))
        })?;
        for at in order {
            self.tick()?;
            let found = &mut groups[at as usize];
            let mut values = Vec::with_capacity(group.aggs.len());
            let mut number = 0;
            for call in &group.aggs {
                let slot = &mut found.aggs[number];
                values.push(aggregate::finish(
                    &mut slot.state,
                    &mut slot.waiting,
                    call,
                    self.deadline,
                )?);
                number += 1;
            }
            if group.shows_keys {
                values.extend_from_slice(keys.row(at as usize));
            }
            let rows = std::mem::take(&mut found.rows);
            self.restore(plan, &rows);
            self.rows[group.slot] = Row::Vals(Rc::new(values));
            if let Some(having) = &group.having {
                if self.test(having)? != Some(true) {
                    continue;
                }
            }
            if !plan.windows.is_empty() {
                self.wait(select, plan)?;
            } else if !self.emit(select, core)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// `UNION` с `LIMIT 1` SQLite выполняет без сортировки.
fn is_limit_one(plan: &SelectPlan) -> bool {
    plan.ops.last() == Some(&Compound::Union)
        && plan
            .ops
            .iter()
            .all(|op| *op == Compound::Union || *op == Compound::UnionAll)
        && plan.offset.is_none()
        && matches!(plan.limit, Some(Node::Const(Value::Int(1))))
}

fn row_of<'a>(opened: &Opened<'a>, row: usize) -> Row<'a> {
    match opened {
        Opened::Table(table) => Row::At(*table, row as u32),
        Opened::List(rows, _) => match rows.get(row) {
            Some(row) => Row::Vals(row.clone()),
            None => Row::Null,
        },
        Opened::Stream(_) => Row::Null,
    }
}

fn next_row(walk: &mut Walk, at: &mut usize) -> Option<usize> {
    match walk {
        Walk::All(count) => {
            if *at >= *count {
                return None;
            }
            *at += 1;
            Some(*at - 1)
        }
        Walk::Chain(index, hash, next) => {
            while *next != NONE {
                let row = *next as usize;
                *next = index.next[row];
                if index.hashes[row] == *hash {
                    return Some(row);
                }
            }
            None
        }
        Walk::List(rows, place) => {
            let row = rows.get(*place).copied()?;
            *place += 1;
            Some(row as usize)
        }
    }
}

/// Строки `pragma_*`: за столбцами идут сами аргументы.
fn pragma_rows<'a>(pragma: crate::schema::Pragma, args: &[Value<'a>]) -> Vec<Vals<'a>> {
    let name = args.first().map(|arg| arg.to_owned_text());
    let mut out = Vec::new();
    for mut row in pragma.rows(name.as_deref()) {
        row.push(args.first().cloned().unwrap_or(Value::Null));
        row.push(args.get(1).cloned().unwrap_or(Value::Null));
        out.push(Rc::new(row));
    }
    out
}
