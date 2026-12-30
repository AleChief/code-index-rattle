//! Тексты подсказок оригинала (`mcp/tools.rs`), слово в слово.

pub const HINT_SEARCH_EMPTY: &str = "0 совпадений: этих слов нет ни в имени, ни в docstring, ни в теле. \
Точное имя — find_symbol, regex по коду — grep_code, текст xml/md/yaml — grep_text.";

pub const HINT_SEARCH_EMPTY_BSL: &str = "0 совпадений: этих слов нет ни в имени, ни в docstring, ни в теле. \
Синоним объекта и комментарий к процедуре ищет search_terms: 1-3 слова, лучше основа слова. \
Точное имя — find_symbol, regex по коду — grep_code.";

/// Пусто при заданном `language` или `path_glob`: слово может быть в другом месте.
pub const HINT_SEARCH_EMPTY_FILTERED: &str = "С этим language/path_glob совпадений нет. Снимите фильтр, чтобы проверить весь \
репозиторий: слово может быть на другом языке или в другой папке.";

pub const HINT_GET_EMPTY: &str = "0 символов с таким ТОЧНЫМ именем (регистр игнорируется). \
Для нечёткого поиска по словам — search_function('<слова>') / search_class('<слова>'); универсально (функции+классы+переменные+импорты) — find_symbol('<имя>').";

pub const HINT_CALL_GRAPH_EMPTY: &str = "0 рёбер в графе вызовов. Имя должно быть ТОЧНЫМ \
(без скобок и имени модуля-владельца) — проверьте через get_function/find_symbol. \
Пусто также когда функцию реально никто не вызывает / она ничего не вызывает. \
ВАЖНО: 0 вызовов ≠ мёртвый код — функция может вызываться ДИНАМИЧЕСКИ \
(Выполнить/Вычислить со сборкой имени из строк, типовой паттерн диспетчеров) — \
проверьте grep_code по фрагменту имени: он найдёт и строковые литералы.";

pub const HINT_CALL_GRAPH_EMPTY_WITH_GLOB: &str = "0 рёбер при заданном path_glob= — \
фильтр по пути файла-ИСТОЧНИКА вызова мог убрать все записи: снимите его или расширьте образец. \
Имя тоже проверьте — оно должно быть ТОЧНЫМ (без скобок и имени модуля-владельца): get_function/find_symbol.";

pub const HINT_LIST_FILES_EMPTY: &str = "0 файлов. pattern — glob от корня репо \
(например '**/*.bsl', '**/Documents/**'). Проверьте path_prefix=/language=; \
файлы без расширения не индексируются.";

pub const HINT_IMPORTS_FILE_EMPTY: &str = "0 импортов: в файле нет import-конструкций. \
Для BSL это норма — в языке нет импортов; зависимости кода — get_callers/get_callees/get_file_summary.";

pub const HINT_IMPORTS_MODULE_EMPTY: &str = "0 импортов. module — ИМЯ импортируемого \
модуля как в import-операторе ('os', 'serde_json'), НЕ путь к файлу. Импорты внутри \
конкретного файла — get_imports(path=…) или get_file_summary(path). Для BSL импортов \
нет в принципе — зависимости через get_callers/get_callees.";

pub const HINT_GET_MULTI: &str = "Совпадений больше порога — тела опущены, показаны локации \
(имя/путь/строки/сигнатура). Тело конкретного — get_function/get_class с path_glob к нужному файлу, \
либо read_file(line_start,line_end). Навигация без тел — find_symbol.";

pub const HINT_FIND_SYMBOL_EMPTY: &str = "Символ не найден среди функций/классов/переменных/импортов (точное имя, регистр игнорируется). \
По словам ищут search_function/search_class, по коду — grep_code.";

pub const HINT_GREP_CODE_EMPTY: &str =
    "0 совпадений в коде. Тексты xml/md/yaml/json ищет grep_text.";

pub const HINT_GREP_BODY_EMPTY: &str = "0 совпадений в телах функций/классов. Код вне тел и комментарии ищет grep_code, тексты xml/md/yaml — grep_text.";

pub const HINT_GREP_TEXT_EMPTY: &str = "0 совпадений в text-файлах (md/yaml/json/toml и прочий текст). \
Для кода .bsl/.py/.rs и т.п. — grep_code(regex=…) или grep_body. Проверьте path_glob=/language=. \
▸ XML-дескрипторы объектов 1С (например, Catalogs/Имя.xml и Forms/Имя.xml) ищет grep_code. \
Разметку формы (Ext/Form.xml), Configuration.xml и другие текстовые XML ищет grep_text.";

pub const HINT_SEARCH_TEXT_EMPTY: &str = "0 совпадений в text-файлах. Это нечёткий FTS-поиск по словам. \
Для regex по тексту — grep_text(regex=…); для кода — grep_code(regex=…)/grep_body.";

pub const HINT_GREP_CODE_EMPTY_BSL: &str = "0 совпадений в коде. По смыслу ищет search_terms: 1-3 слова, лучше основа слова. Тексты xml/md/yaml/json — grep_text.";

pub const HINT_GREP_BODY_EMPTY_BSL: &str = "0 совпадений в телах функций/классов. По смыслу ищет search_terms: 1-3 слова, лучше основа слова. \
Код вне тел и комментарии — grep_code, тексты xml/md/yaml — grep_text.";

pub const HINT_FIND_SYMBOL_EMPTY_BSL: &str = "Символ не найден среди функций/классов/переменных/импортов (точное имя, регистр игнорируется). \
По смыслу ищет search_terms: 1-3 слова, лучше основа слова. По коду — grep_code.";

pub const HINT_GET_LOST: &str = "процедура объявлена в тексте файла, но разбор файла неполный \
     (см. parse_incomplete) и её нет в индексе; текст — read_file по пути и строкам рядом с line";

pub const HINT_EMPTY_INDEX: &str = "В индексе этого репозитория 0 файлов.";

pub const CALL_TREE_OMITTED_HINT: &str =
    "Поле tree опущено по размеру ответа: все рёбра — в edges, уровень каждого — в depth.";

pub const CALL_TREE_AMBIGUOUS_ROOT_NOTE: &str = "Имя корня носят несколько процедур: первый уровень собран по всем определениям, дальше каждая \
     ветвь идёт по своему модулю (path, callee_path). Вызовы одного определения: get_callers с \
     callee_path_glob или get_callees с path_glob.";

pub const HINT_DECLARATIVE_CALLERS: &str = "Часть записей — декларативные привязки \
(поле kind): вызова в коде у них нет, процедуру выполняет платформа по записи в описании \
объекта. Строка привязки — в файле из поля path.";

/// То же для обработчиков, имя которых код отдаёт платформе (`source::CALLBACK_KIND`).
pub const HINT_CALLBACK_CALLERS: &str = "Записи callback_binding — не вызовы: имя процедуры \
отдано платформе строкой, по нему она её и выполнит. Где это сделано — в полях path и line.";

/// Дополнение к пустому `grep_body`, когда искали составное имя.
pub const HINT_COMPOSITE_NAME: &str = " Составное имя (Объект.Поле) в коде и в тексте запроса бывает \
разорвано переносом: возьмите одно слово или regex Объект\\s*\\.\\s*Поле.";

pub const HINT_PATH_NODES_CAPPED: &str = "Обход остановлен на потолке узлов графа — «пути нет» отсюда НЕ следует. \
     Сузьте поиск: задайте language= или возьмите более специфичный конец пути.";

pub const HINT_PATH_DEPTH: &str = "Пути в пределах max_depth нет, но обход упёрся в эту границу — \
     «пути не существует» отсюда НЕ следует. Увеличьте max_depth.";

pub const HINT_NO_PATH: &str = "Путь не найден: обход исчерпал достижимый подграф целиком (не обрывался). \
     Проверьте точные имена функций (get_function) или снимите language=.";
