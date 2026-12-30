//! Файлы, от которых зависят данные 1С.

use ci_base::index::Category;
use ci_base::info::FileInfo;
use ci_base::segment::FORMAT_VERSION;
use ci_bsl_meta::externals::is_marker;
use ci_bsl_parts::paths;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Need {
    Nothing,
    /// Начало, а если это текст, то всё: в макете может лежать схема компоновки.
    Head,
    Whole,
}

/// Какая часть файла выгрузки влияет на данные.
pub fn need(name: &str) -> Need {
    let extension = paths::extension(name).unwrap_or("").to_lowercase();
    match extension.as_str() {
        "xml" | "mdo" | "form" | "rights" | "dcs" | "bsl" => Need::Whole,
        // Обычная форма и признак разобранной внешней обработки.
        _ if name == "Form.bin" || is_marker(name) => Need::Whole,
        _ if paths::stem(name) == "Template" => Need::Head,
        _ => Need::Nothing,
    }
}

/// Код любого языка влияет на граф вызовов: он общий на весь репозиторий.
pub fn is_source(file: &FileInfo) -> bool {
    file.category == Category::Code || need(paths::file_name(file.path.as_str())) != Need::Nothing
}

/// Модуль 1С в файле `.bsl`: из его текста берутся только процедуры, вызовы и обращения, а на метаданные
/// влияет одно то, что он есть.
pub fn is_module(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".bsl") && paths::stem(path) != "Template"
}

/// Признаки файла, кроме содержимого. В них входит версия разбора кода: новый разбор даёт
/// другие данные при тех же файлах.
pub fn marks(file: &FileInfo) -> usize {
    let mut marks = FORMAT_VERSION as usize * 4;
    if file.category == Category::Code {
        marks += 1;
    }
    if file.oversize {
        marks += 2;
    }
    marks
}
