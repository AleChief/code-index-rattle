//! Макеты объектов: в перечень попадает паспорт, а не содержимое.

use crate::common::template_owner_from_path;
use crate::externals::is_external_object_dir;
use crate::files::Repo;
use crate::mdo_header::MdoTemplate;
use crate::scan::RepoScan;
use crate::{header, paths};
use ci_base::index::Index;
use ci_bsl_base::MetadataObject;
use ci_json::Json;
use std::cmp::Ordering;

const NO_FILE: &str = "у макета нет файла содержимого в выгрузке — есть только его описание";
const SPREADSHEET: &str = "табличный документ (.mxlx / .mxl) в индекс не берётся: печатные формы доходят до 79 МБ, искать по разметке ячеек нечего; сам макет существует";
const BINARY: &str = "содержимое макета двоичное (внешняя компонента, двоичные данные) — в индекс не берётся; сам макет существует";
const TOO_LARGE: &str = "содержимое макета не проиндексировано: файл превышает предел размера текстового файла (настройка max_file_size) — поиск по его тексту работать не будет, сам макет существует";

/// Расширения файла содержимого по виду макета: первое — у выгрузки Конфигуратора,
/// остальные — у EDT.
fn extensions_of(template_type: Option<&str>) -> &'static [&'static str] {
    match template_type {
        Some("DataCompositionSchema") => &["xml", "dcs"],
        Some("DataCompositionAppearanceTemplate") => &["xml", "dcsat"],
        Some("SpreadsheetDocument") => &["xml", "mxlx"],
        Some("HTMLDocument") => &["xml", "htmldoc"],
        Some("GraphicalSchema") => &["xml", "scheme"],
        Some("TextDocument") => &["txt"],
        Some("BinaryData") | Some("ActiveDocument") => &["bin"],
        Some("AddIn") => &["bin", "addin"],
        _ => &[],
    }
}

/// Файл содержимого в папке макета: `Template` с любым расширением. Файлов бывает несколько,
/// например остался от прежнего вида макета: берётся подходящий виду, а если такого нет —
/// первый по имени.
pub fn content_file(repo: &Repo, dir: &str, template_type: Option<&str>) -> Option<String> {
    let mut first: Option<String> = None;
    let expected = extensions_of(template_type);
    for entry in repo.list(dir).ok()? {
        let path = paths::join(dir, entry.name.as_str());
        if paths::stem(path.as_str()) != Some("Template") || !repo.is_file(path.as_str()) {
            continue;
        }
        let own = paths::extension(path.as_str()).unwrap_or("");
        for extension in expected {
            if extension.eq_ignore_ascii_case(own) {
                return Some(path);
            }
        }
        if first.is_none() {
            first = Some(path);
        }
    }
    first
}

/// Почему содержимого макета нет в индексе.
fn missing_note(content: Option<&str>) -> &'static str {
    let path = match content {
        Some(path) => path,
        None => return NO_FILE,
    };
    let extension = match path.rfind('.') {
        Some(at) => path[at + 1..].to_lowercase(),
        None => path.to_lowercase(),
    };
    match extension.as_str() {
        "xml" | "txt" | "html" | "htm" | "json" | "css" | "js" | "dcs" => TOO_LARGE,
        "mxlx" | "mxl" => SPREADSHEET,
        _ => BINARY,
    }
}

/// Строка перечня. `dir` — папка, где лежит содержимое макета.
fn row(
    repo: &Repo,
    index: &Index,
    owner: &str,
    name: &str,
    synonym: Option<String>,
    template_type: Option<String>,
    dir: &str,
) -> MetadataObject {
    let content = content_file(repo, dir, template_type.as_deref());
    let indexed = match &content {
        Some(path) => index.file(path.as_str()).is_some(),
        None => false,
    };
    let mut fields = vec![
        ("owner".to_string(), Json::text(owner)),
        ("content_indexed".to_string(), Json::Bool(indexed)),
    ];
    if let Some(template_type) = template_type {
        fields.push(("template_type".to_string(), Json::String(template_type)));
    }
    if let Some(path) = &content {
        fields.push(("content_file".to_string(), Json::text(path.as_str())));
        if let Some(size) = repo.size(path.as_str()) {
            let size = i64::try_from(size).unwrap_or(i64::MAX);
            fields.push(("content_size_bytes".to_string(), Json::Int(size)));
        }
    }
    if !indexed {
        let note = missing_note(content.as_deref());
        fields.push(("content_note".to_string(), Json::text(note)));
    }
    let mut passport = Json::Object(fields);
    passport.sort_keys();
    MetadataObject {
        full_name: format!("{owner}.Template.{name}"),
        meta_type: "Template".to_string(),
        name: name.to_string(),
        synonym,
        attributes_json: Some(passport.to_text()),
        ..MetadataObject::default()
    }
}

/// Макеты выгрузки Конфигуратора. При совпадении полных имён остаётся первый,
/// поэтому порядок задан: по областям, вне областей — последними, затем по пути.
pub fn configurator_rows(repo: &Repo, index: &Index, scan: &RepoScan) -> Vec<MetadataObject> {
    let mut ordered: Vec<(usize, &str)> = Vec::new();
    for path in &scan.template_descriptors {
        let mut rank = usize::MAX;
        if let Some(area) = scan.sub_root_of(path.as_str()) {
            for at in 0..scan.sub_roots.len() {
                if scan.sub_roots[at] == area {
                    rank = at;
                    break;
                }
            }
        }
        ordered.push((rank, path.as_str()));
    }
    ordered.sort_by(|a: &(usize, &str), b: &(usize, &str)| match a.0.cmp(&b.0) {
        Ordering::Equal => paths::compare(a.1, b.1),
        order => order,
    });
    let mut rows: Vec<MetadataObject> = Vec::new();
    for (_, path) in ordered {
        if let Some(row) = configurator_row(repo, index, path) {
            rows.push(row);
        }
    }
    rows
}

fn configurator_row(repo: &Repo, index: &Index, path: &str) -> Option<MetadataObject> {
    let owner = template_owner_from_path(path)?;
    // Макеты внешних обработок ведёт свой слой, под своими именами.
    if is_external_object_dir(repo, paths::parent(paths::parent(path)?)?) {
        return None;
    }
    row_of_owner(repo, index, path, owner.as_str())
}

/// Макет из описания `path`, владелец которого уже известен.
pub fn row_of_owner(repo: &Repo, index: &Index, path: &str, owner: &str) -> Option<MetadataObject> {
    let xml = repo.read(path).ok()?;
    let header = header::parse(xml.as_str())?;
    if header.meta_type != "Template" {
        return None;
    }
    let dir = paths::join(paths::without_extension(path), "Ext");
    Some(row(
        repo,
        index,
        owner,
        header.name.as_str(),
        header.synonym,
        header::template_type(xml.as_str()),
        dir.as_str(),
    ))
}

/// Макет EDT: описание — в `.mdo` владельца, содержимое — в
/// `Templates/<Имя>/Template.<расширение>`.
pub fn edt_row(
    repo: &Repo,
    index: &Index,
    owner: &str,
    object_dir: &str,
    template: &MdoTemplate,
) -> MetadataObject {
    let dir = paths::join(
        paths::join(object_dir, "Templates").as_str(),
        template.name.as_str(),
    );
    row(
        repo,
        index,
        owner,
        template.name.as_str(),
        template.synonym.clone(),
        Some(template.template_type.clone()),
        dir.as_str(),
    )
}
