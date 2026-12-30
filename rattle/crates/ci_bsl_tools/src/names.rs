//! Имена объектов 1С: ключи сравнения, виды метаданных, папки выгрузки, шаблоны поиска.

use ci_match::{Regex, Searcher, escape};

/// Вид объекта: по-английски в единственном и множественном числе, затем по-русски.
pub const META_FORMS: [(&str, &str, &str, &str); 19] = [
    ("Catalog", "Catalogs", "Справочник", "Справочники"),
    ("Document", "Documents", "Документ", "Документы"),
    ("Enum", "Enums", "Перечисление", "Перечисления"),
    (
        "InformationRegister",
        "InformationRegisters",
        "РегистрСведений",
        "РегистрыСведений",
    ),
    (
        "AccumulationRegister",
        "AccumulationRegisters",
        "РегистрНакопления",
        "РегистрыНакопления",
    ),
    (
        "AccountingRegister",
        "AccountingRegisters",
        "РегистрБухгалтерии",
        "РегистрыБухгалтерии",
    ),
    (
        "CalculationRegister",
        "CalculationRegisters",
        "РегистрРасчета",
        "РегистрыРасчета",
    ),
    (
        "ChartOfCharacteristicTypes",
        "ChartsOfCharacteristicTypes",
        "ПланВидовХарактеристик",
        "ПланыВидовХарактеристик",
    ),
    (
        "ChartOfAccounts",
        "ChartsOfAccounts",
        "ПланСчетов",
        "ПланыСчетов",
    ),
    (
        "ChartOfCalculationTypes",
        "ChartsOfCalculationTypes",
        "ПланВидовРасчета",
        "ПланыВидовРасчета",
    ),
    ("ExchangePlan", "ExchangePlans", "ПланОбмена", "ПланыОбмена"),
    (
        "BusinessProcess",
        "BusinessProcesses",
        "БизнесПроцесс",
        "БизнесПроцессы",
    ),
    ("Task", "Tasks", "Задача", "Задачи"),
    ("Report", "Reports", "Отчет", "Отчеты"),
    ("DataProcessor", "DataProcessors", "Обработка", "Обработки"),
    ("Constant", "Constants", "Константа", "Константы"),
    (
        "DocumentJournal",
        "DocumentJournals",
        "ЖурналДокументов",
        "ЖурналыДокументов",
    ),
    (
        "Sequence",
        "Sequences",
        "Последовательность",
        "Последовательности",
    ),
    (
        "FilterCriterion",
        "FilterCriteria",
        "КритерийОтбора",
        "КритерииОтбора",
    ),
];

/// Папка выгрузки и вид объекта для всех видов верхнего уровня.
pub const OBJECT_FOLDERS: [(&str, &str); 45] = [
    ("Subsystems", "Subsystem"),
    ("Catalogs", "Catalog"),
    ("Documents", "Document"),
    ("Enums", "Enum"),
    ("Constants", "Constant"),
    ("InformationRegisters", "InformationRegister"),
    ("AccumulationRegisters", "AccumulationRegister"),
    ("AccountingRegisters", "AccountingRegister"),
    ("CalculationRegisters", "CalculationRegister"),
    ("DataProcessors", "DataProcessor"),
    ("Reports", "Report"),
    ("CommonModules", "CommonModule"),
    ("ChartsOfCharacteristicTypes", "ChartOfCharacteristicTypes"),
    ("ChartsOfAccounts", "ChartOfAccounts"),
    ("ChartsOfCalculationTypes", "ChartOfCalculationTypes"),
    ("ExchangePlans", "ExchangePlan"),
    ("BusinessProcesses", "BusinessProcess"),
    ("Tasks", "Task"),
    ("DocumentJournals", "DocumentJournal"),
    ("FilterCriteria", "FilterCriterion"),
    ("EventSubscriptions", "EventSubscription"),
    ("ScheduledJobs", "ScheduledJob"),
    ("FunctionalOptions", "FunctionalOption"),
    ("FunctionalOptionsParameters", "FunctionalOptionsParameter"),
    ("DefinedTypes", "DefinedType"),
    ("CommonAttributes", "CommonAttribute"),
    ("DocumentNumerators", "DocumentNumerator"),
    ("StyleItems", "StyleItem"),
    ("SettingsStorages", "SettingsStorage"),
    ("WSReferences", "WSReference"),
    ("WebServices", "WebService"),
    ("HTTPServices", "HTTPService"),
    ("Styles", "Style"),
    ("Languages", "Language"),
    ("SessionParameters", "SessionParameter"),
    ("Roles", "Role"),
    ("CommonForms", "CommonForm"),
    ("CommonCommands", "CommonCommand"),
    ("CommandGroups", "CommandGroup"),
    ("CommonTemplates", "CommonTemplate"),
    ("CommonPictures", "CommonPicture"),
    ("XDTOPackages", "XDTOPackage"),
    ("Sequences", "Sequence"),
    ("Bots", "Bot"),
    ("ExternalDataSources", "ExternalDataSource"),
];

/// Все написания вида объекта в нижнем регистре: внешние обработки и отчёты, затем по каждому виду
/// английское и русское имя в единственном и множественном числе. Каждое написание встречается один
/// раз (проверяет `tests/names_table.rs`), поэтому ведёт к одному виду.
pub const KIND_SPELLINGS: [&str; 86] = [
    "externaldataprocessor",
    "externaldataprocessors",
    "внешняяобработка",
    "внешниеобработки",
    "externalreport",
    "externalreports",
    "внешнийотчет",
    "внешнийотчёт",
    "внешниеотчеты",
    "внешниеотчёты",
    "catalog",
    "справочник",
    "catalogs",
    "справочники",
    "document",
    "документ",
    "documents",
    "документы",
    "enum",
    "перечисление",
    "enums",
    "перечисления",
    "informationregister",
    "регистрсведений",
    "informationregisters",
    "регистрысведений",
    "accumulationregister",
    "регистрнакопления",
    "accumulationregisters",
    "регистрынакопления",
    "accountingregister",
    "регистрбухгалтерии",
    "accountingregisters",
    "регистрыбухгалтерии",
    "calculationregister",
    "регистррасчета",
    "calculationregisters",
    "регистрырасчета",
    "chartofcharacteristictypes",
    "планвидовхарактеристик",
    "chartsofcharacteristictypes",
    "планывидовхарактеристик",
    "chartofaccounts",
    "плансчетов",
    "chartsofaccounts",
    "планысчетов",
    "chartofcalculationtypes",
    "планвидоврасчета",
    "chartsofcalculationtypes",
    "планывидоврасчета",
    "exchangeplan",
    "планобмена",
    "exchangeplans",
    "планыобмена",
    "businessprocess",
    "бизнеспроцесс",
    "businessprocesses",
    "бизнеспроцессы",
    "task",
    "задача",
    "tasks",
    "задачи",
    "report",
    "отчет",
    "reports",
    "отчеты",
    "dataprocessor",
    "обработка",
    "dataprocessors",
    "обработки",
    "constant",
    "константа",
    "constants",
    "константы",
    "documentjournal",
    "журналдокументов",
    "documentjournals",
    "журналыдокументов",
    "sequence",
    "последовательность",
    "sequences",
    "последовательности",
    "filtercriterion",
    "критерийотбора",
    "filtercriteria",
    "критерииотбора",
];

/// Вид объекта для написания с тем же номером в `KIND_SPELLINGS`.
pub const SPELLING_KINDS: [&str; 86] = [
    "ExternalDataProcessor",
    "ExternalDataProcessor",
    "ExternalDataProcessor",
    "ExternalDataProcessor",
    "ExternalReport",
    "ExternalReport",
    "ExternalReport",
    "ExternalReport",
    "ExternalReport",
    "ExternalReport",
    "Catalog",
    "Catalog",
    "Catalog",
    "Catalog",
    "Document",
    "Document",
    "Document",
    "Document",
    "Enum",
    "Enum",
    "Enum",
    "Enum",
    "InformationRegister",
    "InformationRegister",
    "InformationRegister",
    "InformationRegister",
    "AccumulationRegister",
    "AccumulationRegister",
    "AccumulationRegister",
    "AccumulationRegister",
    "AccountingRegister",
    "AccountingRegister",
    "AccountingRegister",
    "AccountingRegister",
    "CalculationRegister",
    "CalculationRegister",
    "CalculationRegister",
    "CalculationRegister",
    "ChartOfCharacteristicTypes",
    "ChartOfCharacteristicTypes",
    "ChartOfCharacteristicTypes",
    "ChartOfCharacteristicTypes",
    "ChartOfAccounts",
    "ChartOfAccounts",
    "ChartOfAccounts",
    "ChartOfAccounts",
    "ChartOfCalculationTypes",
    "ChartOfCalculationTypes",
    "ChartOfCalculationTypes",
    "ChartOfCalculationTypes",
    "ExchangePlan",
    "ExchangePlan",
    "ExchangePlan",
    "ExchangePlan",
    "BusinessProcess",
    "BusinessProcess",
    "BusinessProcess",
    "BusinessProcess",
    "Task",
    "Task",
    "Task",
    "Task",
    "Report",
    "Report",
    "Report",
    "Report",
    "DataProcessor",
    "DataProcessor",
    "DataProcessor",
    "DataProcessor",
    "Constant",
    "Constant",
    "Constant",
    "Constant",
    "DocumentJournal",
    "DocumentJournal",
    "DocumentJournal",
    "DocumentJournal",
    "Sequence",
    "Sequence",
    "Sequence",
    "Sequence",
    "FilterCriterion",
    "FilterCriterion",
    "FilterCriterion",
    "FilterCriterion",
];

/// Папки `OBJECT_FOLDERS` в нижнем регистре латиницы, по тем же номерам.
pub const FOLDER_KEYS: [&str; 45] = [
    "subsystems",
    "catalogs",
    "documents",
    "enums",
    "constants",
    "informationregisters",
    "accumulationregisters",
    "accountingregisters",
    "calculationregisters",
    "dataprocessors",
    "reports",
    "commonmodules",
    "chartsofcharacteristictypes",
    "chartsofaccounts",
    "chartsofcalculationtypes",
    "exchangeplans",
    "businessprocesses",
    "tasks",
    "documentjournals",
    "filtercriteria",
    "eventsubscriptions",
    "scheduledjobs",
    "functionaloptions",
    "functionaloptionsparameters",
    "definedtypes",
    "commonattributes",
    "documentnumerators",
    "styleitems",
    "settingsstorages",
    "wsreferences",
    "webservices",
    "httpservices",
    "styles",
    "languages",
    "sessionparameters",
    "roles",
    "commonforms",
    "commoncommands",
    "commandgroups",
    "commontemplates",
    "commonpictures",
    "xdtopackages",
    "sequences",
    "bots",
    "externaldatasources",
];

pub fn nfc(text: &str) -> String {
    ci_bsl_base::nfc::nfc(text)
}

/// Ключ имени: `lower(unicode_nfc(имя))` запросов оригинала.
pub fn name_key(name: &str) -> String {
    nfc(name).to_lowercase()
}

/// Папка выгрузки по виду объекта: `Document` → `Documents`.
pub fn plural_folder(meta_type: &str) -> Option<&'static str> {
    for (folder, kind) in OBJECT_FOLDERS.iter() {
        if *kind == meta_type {
            return Some(*folder);
        }
    }
    None
}

/// Вид объекта по имени папки; регистр латиницы не важен.
pub fn meta_type_by_folder(folder: &str) -> Option<&'static str> {
    let key = folder.to_ascii_lowercase();
    match ci_proved::listed(key.as_str(), &FOLDER_KEYS) {
        Some(at) => Some(OBJECT_FOLDERS[at].1),
        None => None,
    }
}

/// Папка, под которой лежат формы и модули объекта. Незнакомый вид получает «s».
pub fn meta_type_to_folder(meta_type: &str) -> Option<String> {
    let folder = match meta_type {
        "ChartOfCharacteristicTypes" => "ChartsOfCharacteristicTypes",
        "ChartOfAccounts" => "ChartsOfAccounts",
        "ChartOfCalculationTypes" => "ChartsOfCalculationTypes",
        "BusinessProcess" => "BusinessProcesses",
        "FilterCriterion" => "FilterCriteria",
        "" => return None,
        other => return Some(format!("{other}s")),
    };
    Some(folder.to_string())
}

/// Вид объекта по русскому или английскому имени в любом числе и регистре. Написание ищет
/// доказанная `ci_proved::listed`: найденное место держит это написание, незнакомое не находится
/// и даёт `None`, а не другой вид.
pub fn canonical_meta_type(meta_type: &str) -> Option<&'static str> {
    let key = meta_type.to_lowercase();
    if let Some(at) = ci_proved::listed(key.as_str(), &KIND_SPELLINGS) {
        return Some(SPELLING_KINDS[at]);
    }
    meta_type_by_folder(meta_type)
}

/// Русские имена видов, которых нет в `canonical_meta_type`: там только виды с менеджером в
/// коде, и по той же таблице переводятся литералы `bsl_sql`, где `'Роль.Записать'` может быть
/// вызовом метода переменной.
pub const RU_KINDS: [(&str, &str, &str); 31] = [
    ("ОбщийМодуль", "ОбщиеМодули", "CommonModule"),
    ("Подсистема", "Подсистемы", "Subsystem"),
    (
        "ПодпискаНаСобытие",
        "ПодпискиНаСобытия",
        "EventSubscription",
    ),
    ("РегламентноеЗадание", "РегламентныеЗадания", "ScheduledJob"),
    (
        "ФункциональнаяОпция",
        "ФункциональныеОпции",
        "FunctionalOption",
    ),
    (
        "ПараметрФункциональныхОпций",
        "ПараметрыФункциональныхОпций",
        "FunctionalOptionsParameter",
    ),
    ("ОпределяемыйТип", "ОпределяемыеТипы", "DefinedType"),
    ("ОбщийРеквизит", "ОбщиеРеквизиты", "CommonAttribute"),
    ("Роль", "Роли", "Role"),
    ("ОбщаяФорма", "ОбщиеФормы", "CommonForm"),
    ("ОбщаяКоманда", "ОбщиеКоманды", "CommonCommand"),
    ("ГруппаКоманд", "ГруппыКоманд", "CommandGroup"),
    ("ОбщийМакет", "ОбщиеМакеты", "CommonTemplate"),
    ("ОбщаяКартинка", "ОбщиеКартинки", "CommonPicture"),
    ("ПараметрСеанса", "ПараметрыСеанса", "SessionParameter"),
    ("HTTPСервис", "HTTPСервисы", "HTTPService"),
    ("WebСервис", "WebСервисы", "WebService"),
    ("ВебСервис", "ВебСервисы", "WebService"),
    ("WSСсылка", "WSСсылки", "WSReference"),
    ("ПакетXDTO", "ПакетыXDTO", "XDTOPackage"),
    (
        "НумераторДокументов",
        "НумераторыДокументов",
        "DocumentNumerator",
    ),
    ("ХранилищеНастроек", "ХранилищаНастроек", "SettingsStorage"),
    ("ЭлементСтиля", "ЭлементыСтиля", "StyleItem"),
    ("Стиль", "Стили", "Style"),
    ("Язык", "Языки", "Language"),
    ("Бот", "Боты", "Bot"),
    ("Макет", "Макеты", "Template"),
    (
        "ВнешнийИсточникДанных",
        "ВнешниеИсточникиДанных",
        "ExternalDataSource",
    ),
    ("ВнешнийОтчет", "ВнешниеОтчеты", "ExternalReport"),
    ("ВнешнийОтчёт", "ВнешниеОтчёты", "ExternalReport"),
    (
        "ВнешняяОбработка",
        "ВнешниеОбработки",
        "ExternalDataProcessor",
    ),
];

/// Английское имя вида в единственном числе по русскому или английскому, в любом числе и
/// регистре. Для имён, которые передали инструменту: в тексте кода и `bsl_sql` то же слово может
/// быть переменной, там — `canonical_meta_type`.
pub fn english_kind(kind: &str) -> Option<&'static str> {
    if let Some(known) = canonical_meta_type(kind) {
        return Some(known);
    }
    let key = kind.to_lowercase();
    for (one, many, english) in RU_KINDS.iter() {
        if one.to_lowercase() == key
            || many.to_lowercase() == key
            || english.eq_ignore_ascii_case(kind)
        {
            return Some(*english);
        }
    }
    None
}

/// Вид, который назван сегментом литерала `bsl_sql`: точное русское имя, а в начале — и папка
/// (`ОбщиеМодули` остаётся папкой `CommonModules`).
fn sql_kind(part: &str, is_first: bool) -> Option<&'static str> {
    for (one, many, english) in RU_KINDS.iter() {
        if *one == part {
            return Some(*english);
        }
        if is_first && *many == part {
            return match *english {
                // Внешних объектов нет в составе конфигурации, поэтому нет и в перечне папок.
                "ExternalReport" => Some("ExternalReports"),
                "ExternalDataProcessor" => Some("ExternalDataProcessors"),
                english => plural_folder(english),
            };
        }
    }
    None
}

/// Литерал `bsl_sql` с русским видом: `ОбщийМодуль.X` → `CommonModule.X`. `None` — замена не
/// нужна. Виды с менеджером переводит `normalize_sql_object_refs`.
///
/// `Роль.Записать` в запросе по коду бывает вызовом метода переменной, поэтому вне таблиц с
/// именами объектов вызывающий проверяет, что такое имя есть в конфигурации.
pub fn sql_object_ref(value: &str) -> Option<String> {
    let mut parts: Vec<&str> = value.split('.').collect();
    let mut changed = false;
    let mut at = 0;
    while at < parts.len() {
        if let Some(kind) = sql_kind(parts[at], at == 0) {
            parts[at] = kind;
            changed = true;
        }
        at += 2;
    }
    if changed && parts.len() > 1 {
        Some(parts.join("."))
    } else {
        None
    }
}

/// Имя с переведёнными видами: `Подсистема.А.Подсистема.Б` → `Subsystem.А.Subsystem.Б`. После
/// имени объекта видом считаются только вложенная подсистема и макет: табличная часть `Задачи` —
/// это имя. `None` — переводить нечего.
pub fn with_english_kinds(name: &str) -> Option<String> {
    let mut parts: Vec<&str> = name.split('.').collect();
    let mut translated = false;
    let mut at = 0;
    while at + 1 < parts.len() {
        let english = match english_kind(parts[at]) {
            Some(kind) if at == 0 || kind == "Subsystem" || kind == "Template" => kind,
            _ => parts[at],
        };
        if english != parts[at] {
            parts[at] = english;
            translated = true;
        }
        at += 2;
    }
    if translated {
        Some(parts.join("."))
    } else {
        None
    }
}

/// `Документы.Заказ` → `Document.Заказ`, `Роль.Полная` → `Role.Полная`. Незнакомый вид остаётся
/// как есть.
pub fn normalize_object_ref(name: &str) -> String {
    let normalized = nfc(name);
    match with_english_kinds(normalized.as_str()) {
        Some(translated) => translated,
        None => normalized,
    }
}

/// Шаблон `name_like`: `%` — любые символы, `_` — ровно один, остальное буквально.
/// Ищется внутри строки, регистр и форма Unicode не важны.
pub struct LikePattern {
    searcher: Searcher,
}

impl LikePattern {
    /// `None` — шаблон длиннее, чем умеет `regex`: такой ни с чем не совпадает.
    pub fn new(pattern: &str) -> Option<LikePattern> {
        // `(?s)`: `_` и `%` захватывают и перевод строки, как в SQLite.
        let mut source = String::from("(?s)");
        let mut literal = String::new();
        for c in nfc(pattern).chars() {
            if c != '%' && c != '_' {
                literal.push(c);
                continue;
            }
            source.push_str(escape(literal.as_str()).as_str());
            literal.clear();
            source.push_str(if c == '%' { ".*" } else { "." });
        }
        source.push_str(escape(literal.as_str()).as_str());
        match Regex::with_options(source.as_str(), false, true) {
            Ok(regex) => Some(LikePattern {
                searcher: regex.searcher(),
            }),
            Err(_) => None,
        }
    }

    pub fn is_match(&mut self, text: &str) -> bool {
        self.searcher.is_match(nfc(text).as_str())
    }
}

/// Начинается ли строка с `prefix` без учёта регистра латиницы (`LIKE 'префикс%'`).
pub fn starts_like(text: &str, prefix: &str) -> bool {
    let (text, prefix) = (text.as_bytes(), prefix.as_bytes());
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Первые `limit` символов.
pub fn take_chars(text: &str, limit: usize) -> &str {
    let mut count = 0;
    for (at, _) in text.char_indices() {
        if count == limit {
            return &text[..at];
        }
        count += 1;
    }
    text
}

/// Порядок колонок TEXT в SQLite — по байтам UTF-8.
pub fn by_bytes(a: &str, b: &str) -> std::cmp::Ordering {
    a.as_bytes().cmp(b.as_bytes())
}

/// `LIKE` из SQLite: `%`, `_`, регистр не важен только у латиницы.
pub fn sql_like(pattern: &str, text: &str, escape: Option<char>) -> bool {
    let mut parts: Vec<(char, bool)> = Vec::new();
    let mut escaped = false;
    for c in pattern.chars() {
        if escaped {
            parts.push((c, true));
            escaped = false;
        } else if Some(c) == escape {
            escaped = true;
        } else {
            parts.push((c, false));
        }
    }
    if escaped {
        return false;
    }
    let text: Vec<char> = text.chars().collect();
    let mut at = 0;
    let mut part = 0;
    // Куда вернуться при несовпадении: за последним `%` и на символ дальше.
    let mut retry: Option<(usize, usize)> = None;
    while at < text.len() {
        if part < parts.len() && parts[part] == ('%', false) {
            part += 1;
            retry = Some((part, at));
            continue;
        }
        let same = part < parts.len()
            && (parts[part] == ('_', false) || parts[part].0.eq_ignore_ascii_case(&text[at]));
        if same {
            at += 1;
            part += 1;
            continue;
        }
        match retry {
            Some((back, from)) => {
                part = back;
                at = from + 1;
                retry = Some((back, from + 1));
            }
            None => return false,
        }
    }
    while part < parts.len() && parts[part] == ('%', false) {
        part += 1;
    }
    part == parts.len()
}
