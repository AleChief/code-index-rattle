//! Новые данные из прежних: пересчитывается только то, что могла изменить правка.
//!
//! Правила те же, что и при построении с нуля: строки файла даёт `OwnReader`, вызовы
//! связывает `Linker`, а здесь решается, для каких файлов это повторить. Остальные строки
//! остаются прежними.

use crate::compare::Difference;
use crate::words;
use ci_base::index::Index;
use ci_bsl_base::{
    BslData, CallGraphEdge, CodeUsage, ConfigManifest, DataLink, DcsDataset, DcsSchema,
    DirectEdgeFile, EventSubscription, ExportedProc, MetadataForm, MetadataModule, MetadataObject,
    MetadataParseIssue, ModuleVariableUser, Procedure, ProcedureTerms, RoleRight, RoleRightsDetail,
    RoleRightsFlags, SourceFile, SubscriptionDefinedType,
};
use ci_bsl_graph::affected::{Changes, State};
use ci_bsl_graph::facts::Facts;
use ci_bsl_graph::graph::Linker;
use ci_bsl_graph::layers;
use ci_bsl_graph::own::OwnReader;
use ci_bsl_graph::terms::{Synonyms, synonym_of, synonyms, terms_of_module};
use ci_bsl_graph::usages::xml_usages;
use ci_bsl_graph::world::World;
use ci_bsl_store::{Patch, Row, Tables};
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::mem::take;

/// Новые строки таблицы по номерам новых файлов.
type Fresh<T> = BTreeMap<usize, Vec<T>>;

/// Число по каждой таблице, где строки идут по файлам.
type Rows = [usize; 7];

const PROCEDURES: usize = 0;
const EXPORTS: usize = 1;
const DIRECT: usize = 2;
const USERS: usize = 3;
const EDGES: usize = 4;
const USAGES: usize = 5;
const TERMS: usize = 6;

fn counts(file: &SourceFile) -> Rows {
    [
        file.procedures,
        file.exports,
        file.direct,
        file.users,
        file.edges,
        file.usages,
        file.terms,
    ]
}

/// Прежние данные и место строк каждого файла в них.
struct Old<'a> {
    tables: &'a Tables,
    files: &'a [SourceFile],
    starts: Vec<Rows>,
    /// Где кончаются строки последнего файла.
    ends: Rows,
    /// Рёбра подписок, форм и расширений: в графе они стоят перед прямыми вызовами.
    layers: usize,
}

impl<'a> Old<'a> {
    fn new(tables: &'a Tables, files: &'a [SourceFile]) -> Old<'a> {
        let mut edges = 0;
        for file in files {
            edges += file.edges;
        }
        let layers = tables.count::<CallGraphEdge>().saturating_sub(edges);
        let mut at = Rows::default();
        at[EDGES] = layers;
        let mut starts = Vec::with_capacity(files.len());
        for file in files {
            starts.push(at);
            let counts = counts(file);
            let mut table = 0;
            while table < counts.len() {
                at[table] += counts[table];
                table += 1;
            }
        }
        Old {
            tables,
            files,
            starts,
            ends: at,
            layers,
        }
    }

    /// Начало и число строк файла в таблице.
    fn range(&self, file: Option<usize>, table: usize) -> (usize, usize) {
        match file {
            Some(file) => (self.starts[file][table], counts(&self.files[file])[table]),
            None => (0, 0),
        }
    }

    fn rows<T: Row>(&self, file: Option<usize>, table: usize) -> io::Result<Vec<T>> {
        let (start, len) = self.range(file, table);
        self.tables.slice(start, len)
    }

    fn all<T: Row>(&self) -> io::Result<Vec<T>> {
        all_rows(self.tables)
    }
}

fn all_rows<T: Row>(tables: &Tables) -> io::Result<Vec<T>> {
    tables.slice(0, tables.count::<T>())
}

/// Пересчитанные строки.
#[derive(Default)]
struct New {
    /// Все файлы нового состояния.
    files: Vec<SourceFile>,
    procedures: Fresh<Procedure>,
    exports: Fresh<ExportedProc>,
    direct: Fresh<DirectEdgeFile>,
    users: Fresh<ModuleVariableUser>,
    usages: Fresh<CodeUsage>,
    edges: Fresh<CallGraphEdge>,
    terms: Fresh<ProcedureTerms>,
    /// `None` — прежние.
    layers: Option<Vec<CallGraphEdge>>,
    /// Слова от модели для пропавших процедур; `None` — прежние.
    lost_terms: Option<Vec<ProcedureTerms>>,
}

/// Таблицы выгрузки из готовых данных и обращения из её XML: то же, что при построении, но без
/// чтения с диска.
pub fn config_of(tables: &Tables) -> io::Result<(BslData, Vec<CodeUsage>)> {
    let mut own = 0;
    for file in tables.slice::<SourceFile>(0, tables.count::<SourceFile>())? {
        own += file.usages;
    }
    let usages = tables.slice(own, tables.count::<CodeUsage>().saturating_sub(own))?;
    let config = BslData {
        modules: all_rows(tables)?,
        objects: all_rows(tables)?,
        manifest: all_rows(tables)?,
        data_links: all_rows(tables)?,
        parse_issues: all_rows(tables)?,
        forms: all_rows(tables)?,
        subscriptions: all_rows(tables)?,
        subscription_types: all_rows(tables)?,
        role_rights: all_rows(tables)?,
        role_flags: all_rows(tables)?,
        role_details: all_rows(tables)?,
        dcs_schemas: all_rows(tables)?,
        dcs_datasets: all_rows(tables)?,
        ..BslData::default()
    };
    Ok((config, usages))
}

/// Что взять из прежних данных, а что заменить. `config` — новые таблицы выгрузки, если
/// она изменилась; `usages` — обращения из её XML, если они уже известны.
pub fn renew<'a>(
    tables: &'a Tables,
    files: &[SourceFile],
    difference: &Difference,
    index: &Index,
    config: Option<BslData>,
    usages: Option<Vec<CodeUsage>>,
) -> io::Result<Patch<'a>> {
    let old = Old::new(tables, files);
    let mut new = New::default();
    read_changed(&old, difference, index, &mut new);
    link(&old, difference, index, config.as_ref(), &mut new)?;
    count_terms(&old, difference, index, config.as_ref(), &mut new)?;
    let mut patch = Patch::new(tables);
    match config {
        Some(config) => put_config(&mut patch, tables, config)?,
        None => keep_config(&mut patch, tables),
    }
    let usages = match usages {
        None if difference.is_xml => Some(xml_usages(index)),
        usages => usages,
    };
    put_files(&mut patch, &old, difference, new, usages)?;
    Ok(patch)
}

/// Разбирает изменённые файлы.
fn read_changed(old: &Old, difference: &Difference, index: &Index, new: &mut New) {
    for place in &difference.files {
        new.files.push(match place.old {
            Some(number) => old.files[number].clone(),
            None => SourceFile::default(),
        });
    }
    let mut reader = OwnReader::new();
    for number in &difference.changed {
        let own = reader.read(index, difference.files[*number].at);
        new.files[*number] = own.file;
        new.procedures.insert(*number, own.procedures);
        new.exports.insert(*number, own.exports);
        new.direct.insert(*number, own.direct);
        new.users.insert(*number, own.users);
        new.usages.insert(*number, own.usages);
    }
}

/// Таблица нового состояния: прежние строки файлов и новые — изменённых.
fn joined<T: Row + Clone>(
    old: &Old,
    difference: &Difference,
    rows: &[T],
    table: usize,
    fresh: &Fresh<T>,
) -> Vec<T> {
    let mut out = Vec::with_capacity(rows.len());
    for (number, place) in difference.files.iter().enumerate() {
        let (start, len) = old.range(place.old, table);
        let known = rows.get(start..start + len).unwrap_or(&[]);
        out.extend_from_slice(match fresh.get(&number) {
            Some(new) => new,
            None => known,
        });
    }
    out
}

/// Что правка значит для вызовов из других файлов.
fn changes(old: &Old, difference: &Difference, rows: &[Procedure], new: &New) -> Changes {
    let mut out = Changes::default();
    let before = |number: usize| {
        let (start, len) = old.range(Some(number), PROCEDURES);
        State {
            file: &old.files[number],
            procedures: rows.get(start..start + len).unwrap_or(&[]),
        }
    };
    for number in &difference.changed {
        let file = &new.files[*number];
        let procedures = match new.procedures.get(number) {
            Some(rows) => rows.as_slice(),
            None => &[],
        };
        let after = State { file, procedures };
        let place = difference.files[*number];
        out.add(file.path.as_str(), place.old.map(before), Some(after));
    }
    for number in &difference.removed {
        let path = old.files[*number].path.as_str();
        out.add(path, Some(before(*number)), None);
    }
    out
}

/// Файлы, вызовы которых связываются заново.
fn linked(
    old: &Old,
    difference: &Difference,
    changes: &Changes,
    files: &[SourceFile],
    modules: (&[MetadataModule], &[MetadataModule]),
) -> io::Result<BTreeSet<usize>> {
    let mut out = BTreeSet::new();
    for number in &difference.changed {
        out.insert(*number);
    }
    let paired = changes.paired(files, modules.0, modules.1);
    let calls = if changes.has_names() {
        old.all::<DirectEdgeFile>()?
    } else {
        Vec::new()
    };
    for (number, place) in difference.files.iter().enumerate() {
        if changes.is_everything || paired.contains(files[number].path.as_str()) {
            out.insert(number);
            continue;
        }
        let (start, len) = old.range(place.old, DIRECT);
        for call in calls.get(start..start + len).unwrap_or(&[]) {
            if changes.touches_call(call.callee.as_str()) {
                out.insert(number);
                break;
            }
        }
    }
    Ok(out)
}

/// Вызовы, адреса которых могли измениться.
fn link(
    old: &Old,
    difference: &Difference,
    index: &Index,
    config: Option<&BslData>,
    new: &mut New,
) -> io::Result<()> {
    let procedures = old.all::<Procedure>()?;
    let changes = changes(old, difference, &procedures, new);
    let known_modules = old.all::<MetadataModule>()?;
    let modules = match config {
        Some(config) => &config.modules,
        None => &known_modules,
    };
    let files = linked(
        old,
        difference,
        &changes,
        &new.files,
        (&known_modules, modules),
    )?;
    let exports = old.all::<ExportedProc>()?;
    let mut facts = Facts::new(
        take(&mut new.files),
        joined(old, difference, &procedures, PROCEDURES, &new.procedures),
        joined(old, difference, &exports, EXPORTS, &new.exports),
    );
    drop(procedures);
    drop(exports);
    {
        let world = World::new(&facts, modules);
        let mut linker = Linker::new(index, &world);
        for number in files {
            let place = difference.files[number];
            let edges = match (new.direct.get(&number), new.users.get(&number)) {
                (Some(direct), Some(users)) => linker.link(number, direct, users),
                _ => {
                    let direct = old.rows::<DirectEdgeFile>(place.old, DIRECT)?;
                    let users = old.rows::<ModuleVariableUser>(place.old, USERS)?;
                    linker.link(number, &direct, &users)
                }
            };
            new.edges.insert(number, edges);
        }
    }
    if let Some(config) = config {
        let (events, forms) = (&config.subscriptions, &config.forms);
        new.layers = Some(layers::edges(index, &facts, modules, events, forms));
    } else if changes.touches_layers() {
        let (events, forms) = (old.all()?, old.all()?);
        new.layers = Some(layers::edges(index, &facts, modules, &events, &forms));
    }
    for (number, edges) in &new.edges {
        facts.files[*number].edges = edges.len();
    }
    new.files = take(&mut facts.files);
    Ok(())
}

/// Слова процедур изменённых файлов и файлов, у объекта которых теперь другой синоним.
fn count_terms(
    old: &Old,
    difference: &Difference,
    index: &Index,
    config: Option<&BslData>,
    new: &mut New,
) -> io::Result<()> {
    let known: Synonyms = old.tables.synonyms()?.into_iter().collect();
    let mut files = BTreeSet::new();
    for number in &difference.changed {
        files.insert(*number);
    }
    let synonyms = match config {
        Some(config) => {
            let synonyms = synonyms(&config.objects);
            for (number, file) in new.files.iter().enumerate() {
                let path = file.path.as_str();
                if file.procedures > 0 && synonym_of(&known, path) != synonym_of(&synonyms, path) {
                    files.insert(number);
                }
            }
            synonyms
        }
        None => known,
    };
    let mut counted = Vec::new();
    for number in &files {
        let at = difference.files[*number].at;
        let synonym = synonym_of(&synonyms, new.files[*number].path.as_str());
        let mut rows = terms_of_module(index, at, synonym);
        new.files[*number].terms = rows.len();
        counted.append(&mut rows);
    }
    let mut rows = if old.tables.has_enriched() {
        let displaced = displaced_terms(old, difference, &files)?;
        words::join(counted, &words::alive(index, displaced))
    } else {
        counted
    }
    .into_iter();
    for number in &files {
        let mut own = Vec::new();
        while own.len() < new.files[*number].terms {
            match rows.next() {
                Some(row) => own.push(row),
                None => break,
            }
        }
        new.terms.insert(*number, own);
    }
    if old.tables.has_enriched() {
        new.lost_terms = Some(rows.collect());
    }
    Ok(())
}

/// Слова от модели, место которых могло измениться, в прежнем порядке: из пересчитанных и
/// пропавших файлов, затем для пропавших раньше процедур.
fn displaced_terms(
    old: &Old,
    difference: &Difference,
    files: &BTreeSet<usize>,
) -> io::Result<Vec<ProcedureTerms>> {
    let mut numbers = BTreeSet::new();
    for number in files {
        if let Some(number) = difference.files[*number].old {
            numbers.insert(number);
        }
    }
    for number in &difference.removed {
        numbers.insert(*number);
    }
    let mut out = Vec::new();
    for number in numbers {
        out.append(&mut old.rows::<ProcedureTerms>(Some(number), TERMS)?);
    }
    let start = old.ends[TERMS];
    let count = old.tables.terms_count().saturating_sub(start);
    out.append(&mut old.tables.slice(start, count)?);
    out.retain(|row: &ProcedureTerms| row.is_enriched());
    Ok(out)
}

fn put_table<T: Row + PartialEq>(
    patch: &mut Patch,
    tables: &Tables,
    rows: Vec<T>,
) -> io::Result<()> {
    patch.put(0, tables.count::<T>(), rows)
}

/// Таблицы выгрузки.
fn put_config(patch: &mut Patch, tables: &Tables, config: BslData) -> io::Result<()> {
    put_table(patch, tables, config.modules)?;
    put_table(patch, tables, config.objects)?;
    put_table(patch, tables, config.manifest)?;
    put_table(patch, tables, config.data_links)?;
    put_table(patch, tables, config.parse_issues)?;
    put_table(patch, tables, config.forms)?;
    put_table(patch, tables, config.subscriptions)?;
    put_table(patch, tables, config.subscription_types)?;
    put_table(patch, tables, config.role_rights)?;
    put_table(patch, tables, config.role_flags)?;
    put_table(patch, tables, config.role_details)?;
    put_table(patch, tables, config.dcs_schemas)?;
    put_table(patch, tables, config.dcs_datasets)
}

fn keep_table<T: Row>(patch: &mut Patch, tables: &Tables) {
    patch.keep::<T>(0, tables.count::<T>());
}

fn keep_config(patch: &mut Patch, tables: &Tables) {
    keep_table::<MetadataModule>(patch, tables);
    keep_table::<MetadataObject>(patch, tables);
    keep_table::<ConfigManifest>(patch, tables);
    keep_table::<DataLink>(patch, tables);
    keep_table::<MetadataParseIssue>(patch, tables);
    keep_table::<MetadataForm>(patch, tables);
    keep_table::<EventSubscription>(patch, tables);
    keep_table::<SubscriptionDefinedType>(patch, tables);
    keep_table::<RoleRight>(patch, tables);
    keep_table::<RoleRightsFlags>(patch, tables);
    keep_table::<RoleRightsDetail>(patch, tables);
    keep_table::<DcsSchema>(patch, tables);
    keep_table::<DcsDataset>(patch, tables);
}

/// Таблица, где строки идут по файлам: у пересчитанных файлов они новые.
fn put_rows<T: Row + PartialEq>(
    patch: &mut Patch,
    old: &Old,
    difference: &Difference,
    table: usize,
    mut fresh: Fresh<T>,
) -> io::Result<()> {
    for (number, place) in difference.files.iter().enumerate() {
        let (start, len) = old.range(place.old, table);
        match fresh.remove(&number) {
            Some(rows) => patch.put(start, len, rows)?,
            None => patch.keep::<T>(start, len),
        }
    }
    Ok(())
}

/// Строки перед файлами или после них: новые или прежние.
fn put_rest<T: Row + PartialEq>(
    patch: &mut Patch,
    start: usize,
    end: usize,
    rows: Option<Vec<T>>,
) -> io::Result<()> {
    let len = end.saturating_sub(start);
    match rows {
        Some(rows) => patch.put(start, len, rows),
        None => {
            patch.keep::<T>(start, len);
            Ok(())
        }
    }
}

/// Таблицы кода. `usages` — новые обращения из XML.
fn put_files(
    patch: &mut Patch,
    old: &Old,
    difference: &Difference,
    new: New,
    usages: Option<Vec<CodeUsage>>,
) -> io::Result<()> {
    let tables = old.tables;
    put_rest(patch, 0, old.layers, new.layers)?;
    put_rows(patch, old, difference, EDGES, new.edges)?;
    put_rows(patch, old, difference, EXPORTS, new.exports)?;
    put_rows(patch, old, difference, DIRECT, new.direct)?;
    put_rows(patch, old, difference, USERS, new.users)?;
    put_rows(patch, old, difference, USAGES, new.usages)?;
    let end = tables.count::<CodeUsage>();
    put_rest(patch, old.ends[USAGES], end, usages)?;
    put_rows(patch, old, difference, PROCEDURES, new.procedures)?;
    put_rows(patch, old, difference, TERMS, new.terms)?;
    let end = tables.count::<ProcedureTerms>();
    put_rest(patch, old.ends[TERMS], end, new.lost_terms)?;
    for (place, file) in difference.files.iter().zip(new.files) {
        match place.old {
            Some(number) if old.files[number] == file => patch.keep::<SourceFile>(number, 1),
            Some(number) => patch.put(number, 1, vec![file])?,
            None => patch.put(0, 0, vec![file])?,
        }
    }
    Ok(())
}
