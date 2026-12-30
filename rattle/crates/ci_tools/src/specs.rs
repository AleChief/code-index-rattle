//! Описания инструментов слово в слово как в оригинале: имя, описание, схема входа.

/// По возрастанию имени.
pub const TOOLS: [(&str, &str, &str); 20] = [
    (
        "find_path",
        r#"Цепочка вызовов между двумя функциями за ОДИН вызов. Бери его на вопросы вида «есть ли путь от A до B», «как из A попадают в B», «через что A вызывает B»: кратчайший путь по графу ищет сервер. НЕ восстанавливай цепочку вручную — обход через get_callers/get_callees по одному узлу и чтение тел стоит десятки вызовов и даёт тот же ответ. Параметры: from, to — имена функций либо `путь::имя`, чтобы взять одну из одноимённых; max_depth по умолчанию 5, [1..10]. Универсальный, любой язык. Возвращает {from,to,found,path:[{caller,callee,line,path,callee_path}],from_found,to_found}. from_found/to_found=false — имени нет ни среди объявленных функций, ни в графе вызовов: обход не выполняется, увеличение max_depth не поможет. Пути нет — ответ различает «дошли до потолка» и «подграф исчерпан». Одноимённые функции разных файлов различаются. У языков, где получатель вызова не записан (`db.save()` и `save()` — одно имя), сначала ищется путь по однозначным вызовам; если есть только путь через неоднозначное имя, ответ содержит `ambiguous_names`, и его надо проверить. Для 1С вид вызова (событие формы, подписка, перехват) показывает find_path_bsl."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "from": {
      "description": "Имя функции-источника (caller) — начало пути. `путь::имя` — функция этого файла.",
      "type": "string"
    },
    "language": {
      "description": "Опциональный фильтр по языку файла-источника ребра (rust/python/bsl/…).",
      "type": [
        "string",
        "null"
      ]
    },
    "max_depth": {
      "description": "Максимальная длина пути (число рёбер), [1..10]. По умолчанию 5.",
      "format": "int64",
      "type": [
        "integer",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    },
    "to": {
      "description": "Имя функции-цели (callee) — конец пути. `путь::имя` — функция этого файла.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "from",
    "to"
  ],
  "type": "object"
}"#,
    ),
    (
        "find_symbol",
        r#"Навигация: ГДЕ определён символ по ТОЧНОМУ имени — локации функций/классов/переменных/импортов БЕЗ тел (как search_*). Тело конкретного — get_function/get_class. Возвращает {functions, classes, variables, imports} (облегчённые: имя/путь/строки/сигнатура). Голым именем зови ТОЛЬКО для уникального имени: если имя — стандартный обработчик объекта/набора записей или просто распространённое, вернутся сотни локаций (truncated) — для таких сразу задавай path_glob (фильтр по пути)."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Сколько записей каждого вида вернуть (default 50, предел 500).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "name": {
      "description": "Точное имя символа. Запасные имена на входе (модели путают ключ):\n`symbol`, `query` принимаются как `name` — иначе слепой вызов падал\nс тёмной ошибкой разборщика «missing field name» (потерянный ход).",
      "type": "string"
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "Синоним `path_glob`: имя ключа переносится из встроенных инструментов\nчтения (`path`), и раньше он отбрасывался — отбор по файлу не срабатывал,\nа ответ выглядел исправным (issue #23).",
      "type": [
        "string",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path (Phase 1, post-filter).",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "name"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_call_tree",
        r#"Дерево вызовов на НЕСКОЛЬКО уровней за ОДИН вызов. Бери его на вопросы вида «кто вызывает того, кто вызывает X», «цепочка вызовов вверх/вниз», «дерево вызовов на N уровней»: обход по уровням делает сервер. НЕ собирай такое дерево вручную — перебор узлов через get_callers/get_callees/grep_code/find_symbol стоит десятки лишних вызовов и даёт тот же ответ. Параметры: root — имя функции; direction: callers/up (кто вызывает root — для вопросов «кто выше по цепочке») либо callees/down (что вызывает сам root, по умолчанию); max_depth (синоним depth) по умолчанию 3, [1..10]; max_nodes cap (default 200). Для 1С обход ВВЕРХ добавляет платформенные точки входа, которых нет в таблице calls: событие и команда формы, подписка на событие, перехват расширением, обработчик по соглашению об имени. Ветви одноимённых процедур 1С не смешиваются: каждая идёт по своему модулю, callee_path — файл определения, если он не в файле вызова. Вызов без подтверждённого адреса остаётся листом. Корень задаётся именем: если его носят несколько процедур, в ответе есть ambiguous_name. Большой ответ сокращается по размеру: дальние рёбра отбрасываются, поля tree нет, в ответе truncated, edges_total, edges_shown и hint — как сузить запрос. Универсальный, любой язык. Возвращает {root,direction,edges:[{caller,callee,line,depth,path,callee_path}],tree:{name,children}}."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "depth": {
      "description": "Алиас для `max_depth`: у соседних инструментов (и в системных промптах)\nтот же смысл носит короткое имя `depth`. Ключ принимался молча и не\nприменялся — обход шёл на дефолтной глубине (issue #22). Если заданы\nоба, главнее `max_depth`.",
      "format": "int64",
      "type": [
        "integer",
        "null"
      ]
    },
    "direction": {
      "description": "Направление: \"callees\"/\"down\" (что вызывает root, вглубь — по умолчанию)\nили \"callers\"/\"up\" (кто вызывает root).",
      "type": [
        "string",
        "null"
      ]
    },
    "language": {
      "description": "Опциональный фильтр по языку файла-источника ребра.",
      "type": [
        "string",
        "null"
      ]
    },
    "max_depth": {
      "description": "Глубина дерева (число уровней), [1..10]. По умолчанию 3.",
      "format": "int64",
      "type": [
        "integer",
        "null"
      ]
    },
    "max_nodes": {
      "description": "Cap на число рёбер, [1..5000]. По умолчанию 200; при обрезке — truncated=true.",
      "format": "int64",
      "type": [
        "integer",
        "null"
      ]
    },
    "max_response_bytes": {
      "description": "Бюджет размера ответа в байтах; по умолчанию — бюджет сервера.\nНе уместившиеся дальние рёбра отбрасываются — в ответе truncated,\nedges_total, edges_shown и hint.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    },
    "root": {
      "description": "Имя функции-корня дерева.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "root"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_callees",
        r#"Что вызывает данная функция (callees) — весь список за ОДИН вызов. В каждой записи уже есть caller, callee, line, path файла с вызовом, а для однозначных имён ещё и callee_path/callee_line — место, где вызываемая процедура ОПРЕДЕЛЕНА. У ПродолжитьВызов в перехватчике &Вместо это исходный метод, его имя в override_target. Искать каждое вызываемое имя отдельным find_symbol/get_function НЕ нужно; если callee_path нет, значит имя носят несколько процедур — тогда спрашивай их одним grep_code с перечислением через | , а не по вызову на имя. limit — cap (default 200); при обрезке {truncated,total,limit}. Цепочка до конкретной функции — find_path, дерево на несколько уровней — get_call_tree. path_glob — фильтр по пути файла-источника вызова; если имя делят несколько функций, в ответе есть `ambiguous_name` с их определениями."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "function_name": {
      "description": "Точное имя функции. Запасные ключи на входе (модели путают параметр\nс get_function): `name`, `symbol` принимаются как `function_name` —\nиначе слепой вызов get_callers/get_callees падал тёмной ошибкой\nразборщика «missing field function_name» (потерянный ход).",
      "type": "string"
    },
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Cap на число рёбер графа вызовов (default 200). При обрезке в ответе —\n{truncated, total, limit}. Защищает от мегабайтных ответов на «горячих» функциях.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по ПУТИ ФАЙЛА-ИСТОЧНИКА вызова (SQL-pushdown). Нужен там, где имя\nнеоднозначно: у `Dispose`, `RunAsync`, `new` вызовы разных классов\nложатся в один список, а класса (типа приёмника) в ребре графа нет —\nотбор по файлу остаётся единственным проверяемым сужением.",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "function_name"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_callers",
        r#"Кто вызывает функцию. path_glob отбирает файлы вызывающих. В BSL callee_path_glob отбирает файлы определений по графу (function_name без модуля), включая вызовы через переменную. С этим фильтром видны только прямые вызовы с подтверждённым адресом; в пустом ответе callee_path_found=false — glob не отобрал ни одного определения (их пути — в definitions). Без него одноимённые определения дают общий список с ambiguous_name, после кода идут декларативные привязки (kind). limit по умолчанию 200, при усечении возвращаются truncated, total и limit."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "callee_path_glob": {
      "description": "BSL: glob по файлу определения вызываемой процедуры. Только прямые вызовы с адресом в графе.",
      "type": [
        "string",
        "null"
      ]
    },
    "function_name": {
      "description": "Точное имя функции. Запасные ключи на входе (модели путают параметр\nс get_function): `name`, `symbol` принимаются как `function_name` —\nиначе слепой вызов get_callers/get_callees падал тёмной ошибкой\nразборщика «missing field function_name» (потерянный ход).",
      "type": "string"
    },
    "include_event_xml": {
      "description": "For form event bindings, include the original name from the indexed Form.xml.",
      "type": [
        "boolean",
        "null"
      ]
    },
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Cap на число рёбер графа вызовов (default 200). При обрезке в ответе —\n{truncated, total, limit}. Защищает от мегабайтных ответов на «горячих» функциях.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по ПУТИ ФАЙЛА-ИСТОЧНИКА вызова (SQL-pushdown). Нужен там, где имя\nнеоднозначно: у `Dispose`, `RunAsync`, `new` вызовы разных классов\nложатся в один список, а класса (типа приёмника) в ребре графа нет —\nотбор по файлу остаётся единственным проверяемым сужением.",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "function_name"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_class",
        r#"Тело класса/структуры по ТОЧНОМУ имени (с исходником). НЕуникальное имя (совпадений > порога) → тела опускаются, локации + hint, уточните path_glob. Навигация без тел — find_symbol; поиск по словам — search_class. Возвращает JSON-массив ClassRecord (или локации при множестве). МАССОВЫЙ РЕЖИМ ('names'): батчи список ТОЛЬКО когда точно нужны тела ВСЕХ этих классов и результат одного не отменит надобность в остальных (например, правишь их все). Если ОТБИРАЕШЬ, какие из кандидатов релевантны, — НЕ батчи, бери по одному с остановкой по ходу. Сомневаешься — по одному. Ответ на батч — {results:[...]} в порядке запроса."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "name": {
      "description": "Имя ОДНОГО символа. Для нескольких — `names`.",
      "type": [
        "string",
        "null"
      ]
    },
    "names": {
      "description": "Список имён для МАССОВОГО запроса. Применяй ТОЛЬКО когда заведомо нужны все из набора (см. описание инструмента); отбираешь релевантные — по одному 'name'.\nОтвет — {results:[...]} в порядке запроса. Передавайте либо `name`, либо `names`.",
      "items": {
        "type": "string"
      },
      "type": [
        "array",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "Синоним `path_glob` — см. `NameParams::path` (issue #23).",
      "type": [
        "string",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path (Phase 1, post-filter).",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_file_summary",
        r#"Карта/оглавление файла БЕЗ тел функций/классов (безопасно на больших модулях): имена, сигнатуры (args/return_type), диапазоны строк, обрезанные docstring, импорты, переменные + functions_total/classes_total. Тело конкретной функции — get_function(name) или read_file(line_start,line_end). Возвращает JSON-объект."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "list": {
      "description": "Отдать карту плоским списком items, страницами по размеру ответа. Нужен для\nбольшого модуля: готовый вызов — в `page.next_call`.",
      "type": [
        "boolean",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "path"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_function",
        r#"Тело функции по ТОЧНОМУ имени (с исходником). Уникальное имя → одно тело. НЕуникальное (совпадений > порога) → тела опускаются, возвращаются локации + hint: уточните path_glob к нужному файлу. Навигация «где символ» без тел — find_symbol; поиск по словам — search_function. Возвращает JSON-массив FunctionRecord (или облегчённые локации при множестве). МАССОВЫЙ РЕЖИМ ('names'): батчи список ТОЛЬКО когда точно нужны тела ВСЕХ этих функций и результат одной не отменит надобность в остальных (например, правишь их все). Если ОТБИРАЕШЬ, какие из кандидатов релевантны, — НЕ батчи, бери по одному с остановкой по ходу. Сомневаешься — по одному. Ответ на батч — {results:[...]} в порядке запроса."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "name": {
      "description": "Имя ОДНОГО символа. Для нескольких — `names`.",
      "type": [
        "string",
        "null"
      ]
    },
    "names": {
      "description": "Список имён для МАССОВОГО запроса. Применяй ТОЛЬКО когда заведомо нужны все из набора (см. описание инструмента); отбираешь релевантные — по одному 'name'.\nОтвет — {results:[...]} в порядке запроса. Передавайте либо `name`, либо `names`.",
      "items": {
        "type": "string"
      },
      "type": [
        "array",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "Синоним `path_glob` — см. `NameParams::path` (issue #23).",
      "type": [
        "string",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path (Phase 1, post-filter).",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_imports",
        r#"Импорты файла (path) или все места, где импортируют модуль (module), в указанном репо; path вместе с module — импорты этого модуля в одном файле. В каждой строке file_path, line, module, name, alias, kind. limit — cap (default 200); при обрезке {truncated,total,limit}."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "file_id": {
      "description": "Внутренний номер файла. Инструменты его не показывают — указывай `path`.",
      "format": "int64",
      "type": [
        "integer",
        "null"
      ]
    },
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Cap на число импортов в ответе (default 200). При обрезке — {truncated, total, limit}.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "module": {
      "description": "Имя модуля, как в import-операторе: все места, где его импортируют.",
      "type": [
        "string",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "Путь файла в индексе: импорты этого файла. Вместе с `module` — только импорты\nэтого модуля.",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "get_stats",
        r#"Статистика индекса. Если repo указан — для одного репо, иначе — массив по всем подключённым репо."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "repo": {
      "description": "Алиас репозитория. Если не указан — возвращается статистика по всем подключённым репо.",
      "type": [
        "string",
        "null"
      ]
    }
  },
  "type": "object"
}"#,
    ),
    (
        "grep_body",
        r#"Поиск ТОЛЬКО в телах функций и классов (module-level код — объявления Перем, таблицы инициализации/маршрутизации, константы и строковые литералы ВНЕ процедур — НЕ виден; для поиска по всему файлу бери grep_code). Плюс grep_body в том, что показывает, в какой ИМЕННО функции/классе найден паттерн. pattern — буквальная подстрока без учёта регистра (кириллица тоже; `%` и `_` — обычные символы), regex — регулярное выражение; query — алиас regex; приоритет непустых критериев pattern → regex → query, конфликт виден в search_param_conflict. path_glob (синоним glob=) — фильтр по пути (SQL pushdown; альтернативы `{a,b}` поддерживаются). context_lines — N строк до/после совпадения. limit — число находок (default 30); при обрезке truncated=true. Возвращает {files: {"<path>": ["<name> (<kind>) L<start>-<end>: <строки>(+N)", …]}, shown, limit, truncated} — по одной строке-локатору на функцию/класс; контекст (context_lines>0) дописан строками "N: текст"."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "context_lines": {
      "description": "Сколько строк до/после совпадения возвращать в `context`.\n0 (по умолчанию) — без контекста, как раньше.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "glob": {
      "description": "Алиас для `path_glob` — как у `grep_code`/`grep_text`: одно имя не должно\nзначить в семействе разное (issue #22).",
      "type": [
        "string",
        "null"
      ]
    },
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Максимум находок в ответе. Default 30. При обрезке — `truncated=true`.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path для сужения поиска. SQL-pushdown.",
      "type": [
        "string",
        "null"
      ]
    },
    "pattern": {
      "description": "Подстрока: ищется буквально, регистр не учитывается (в том числе у\nкириллицы). Подстановочных знаков нет — `%` и `_` обычные символы.",
      "type": [
        "string",
        "null"
      ]
    },
    "query": {
      "description": "Алиас для `regex` (частая путаница: модели передают `query`).\nЕсли ни `pattern`, ни `regex` не заданы — используется `query` как regex.",
      "type": [
        "string",
        "null"
      ]
    },
    "regex": {
      "description": "Регулярное выражение (REGEXP).",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "grep_code",
        r#"Regex-поиск по ПОЛНОМУ тексту code-файлов (Phase 2, v0.8.0; параметр regex=, синоним query=; pattern= — буквальная подстрока без учёта регистра, как в grep_body); приоритет непустых критериев regex → query → pattern, конфликт виден в search_param_conflict: ищет по ВСЕМУ файлу — и module-level (объявления Перем, таблицы маршрутизации/инициализации, константы, строковые литералы, комментарии, импорты), И внутри тел функций/классов. Это НАДмножество grep_body по покрытию текста. Для поиска ВСЕХ вхождений имени/строки где угодно в файле (например имя веб-сервиса в таблице маршрутизации + его же использование в теле) — бери grep_code, НЕ grep_body (тот видит только тела и пропустит module-level). grep_body — когда нужно узнать, в какой ИМЕННО функции/процедуре встречается паттерн. Источник — таблица file_contents (zstd). path_glob (синоним glob=) ИЛИ language обязательно желателен (full-scan дорогой из-за zstd-decode каждого файла); альтернативы `{a,b}` в path_glob поддерживаются. Файлы oversize=true пропускаются. limit — число совпадений (default 30); при обрезке truncated=true (дошлите больший limit). Возвращает {files: {"<path>": ["N: content", …]}, shown, limit, truncated} — строки "номер: содержимое"; контекст (context_lines>0) влит в тот же массив, отсортирован по номеру строки."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "context_lines": {
      "description": "Сколько строк до/после совпадения возвращать в `context`. 0 — без контекста.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "glob": {
      "description": "Алиас для `path_glob` (см. одноимённое поле `grep_text`): молча\nотброшенный ключ опаснее отказа — ответ выглядит исправным, а отбор не\nсработал (issue #22).",
      "type": [
        "string",
        "null"
      ]
    },
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Максимум совпадений в ответе. Default 100. При достижении — `truncated=true`.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path. Хотя бы один из {path_glob, language} желателен —\nиначе full-scan по всем code-файлам репо (zstd-decode каждого) дорогой.",
      "type": [
        "string",
        "null"
      ]
    },
    "pattern": {
      "description": "Буквальная подстрока без учёта регистра — как одноимённый параметр\n`grep_body` (подстановочных знаков нет). Берётся, когда не заданы ни\n`regex`, ни `query`: модели переносят имя из соседних инструментов\nсемейства, и без этого ключа вызов терял ход на подсказке.",
      "type": [
        "string",
        "null"
      ]
    },
    "query": {
      "description": "Алиас для `regex` (частая путаница: модели передают `query`).\nЕсли `regex` не задан — используется `query` как regex.",
      "type": [
        "string",
        "null"
      ]
    },
    "regex": {
      "description": "Регулярное выражение (синтаксис crate `regex`).",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "grep_text",
        r#"Regex-поиск по содержимому text-файлов (параметр regex=, синоним query=; pattern= — буквальная подстрока без учёта регистра, как в grep_body); приоритет непустых критериев regex → query → pattern, конфликт виден в search_param_conflict. path_glob (синоним glob=) ИЛИ language обязательно желателен (full-scan по всем text-файлам — дорого); альтернативы `{a,b}` в path_glob поддерживаются. context_lines — N строк до/после. limit — число находок (default 30 при full-scan); при обрезке truncated=true. Возвращает {files: {"<path>": ["N: content", …]}, shown, limit, truncated} — строки "номер: содержимое"; контекст (context_lines>0) влит в тот же массив, отсортирован по номеру строки."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "context_lines": {
      "description": "Сколько строк до/после совпадения возвращать в `context`. 0 — без контекста.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "glob": {
      "description": "Алиас для `path_glob` — так называется тот же фильтр у встроенного\nпоиска в ряде клиентов. Ключ отбрасывался молча, и ответ без отбора\nвыглядел исправным (issue #22). Если заданы оба, главнее `path_glob`.",
      "type": [
        "string",
        "null"
      ]
    },
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Максимум находок в ответе (default 100; при заданном path_glob/language — 500). При обрезке — `truncated=true`.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path. Хотя бы один из {path_glob, language} желателен —\nиначе работает full-scan по всем text-файлам.",
      "type": [
        "string",
        "null"
      ]
    },
    "pattern": {
      "description": "Буквальная подстрока без учёта регистра — как одноимённый параметр\n`grep_body` (подстановочных знаков нет). Берётся, когда не заданы ни\n`regex`, ни `query`: модели переносят имя из соседних инструментов\nсемейства, и без этого ключа вызов терял ход на подсказке.",
      "type": [
        "string",
        "null"
      ]
    },
    "query": {
      "description": "Алиас для `regex` (частая путаница: модели передают `query`).\nЕсли `regex` не задан — используется `query` как regex.",
      "type": [
        "string",
        "null"
      ]
    },
    "regex": {
      "description": "Регулярное выражение (синтаксис crate `regex`).",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "health",
        r#"Проверка живости MCP-сервера и демона индексации. brief=true возвращает компактную сводку, по умолчанию — подробности по всем репо."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "brief": {
      "default": false,
      "description": "Вернуть версию, статус демона и число репозиториев по состояниям без списка алиасов и путей. По умолчанию возвращается полный отчёт.",
      "type": "boolean"
    }
  },
  "type": "object"
}"#,
    ),
    (
        "list_files",
        r#"Список файлов в индексе с фильтрами. pattern — glob по пути (`**/*.py`; альтернативы `{a,b}`: `**/*.{rs,toml}`), path_prefix — префикс (`src/auth/`), language — язык. Алиасы: glob и path_glob для pattern, path для path_prefix. Возвращает JSON-массив строк "<path> | <lang> | <N> lines | <size>" (mtime — в _meta.file_mtimes). limit — максимум файлов в ответе (default 500); если подходящих файлов больше, ответ несёт {truncated, total, shown, limit}, где total — сколько их всего."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "glob": {
      "description": "Синоним pattern. Если заданы оба параметра, используется pattern.",
      "type": [
        "string",
        "null"
      ]
    },
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "description": "Максимум файлов в ответе. Default 500. При обрезке в ответе —\n{truncated, total, shown, limit}.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "Синоним path_prefix. Если заданы оба параметра, используется path_prefix.",
      "type": [
        "string",
        "null"
      ]
    },
    "path_glob": {
      "description": "Синоним pattern. Приоритет: pattern, glob, path_glob.",
      "type": [
        "string",
        "null"
      ]
    },
    "path_prefix": {
      "description": "Префикс по path (`src/auth/`). Опционально.",
      "type": [
        "string",
        "null"
      ]
    },
    "pattern": {
      "description": "Glob по path (`**/*.py`, `Documents/**/*.bsl`). Опционально.",
      "type": [
        "string",
        "null"
      ]
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo"
  ],
  "type": "object"
}"#,
    ),
    (
        "read_file",
        r#"Прочитать содержимое файла из индекса. ОБЯЗАТЕЛЬНЫ оба параметра: repo (алиас репозитория, список — get_stats) и path. Отдаёт реальный content и для text-файлов (yaml/md/json/toml/xml/sh и др.), и для code-файлов (zstd-decode из file_contents, Phase 2 v0.8.0+); поле category в ответе — "text" или "code". Oversize code-файлы (> max_code_file_size_bytes) возвращают oversize=true и пустой content (их читать через get_function/grep_body/grep_code). line_start/line_end (синонимы start_line/end_line) — 1-based, inclusive. Без диапазона — до 32 КиБ содержимого. При обрезке указаны truncated=true и подсказка о диапазоне. Явный диапазон — до 5000 строк / 500 КиБ, hard-cap 2 МиБ."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "end_line": {
      "description": "Алиас для `line_end` (см. `start_line`).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "line_end": {
      "description": "1-based, inclusive. None — до конца.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "line_start": {
      "description": "1-based, inclusive. None — с начала.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path": {
      "description": "Путь к файлу как он хранится в индексе (см. list_files).",
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    },
    "start_line": {
      "description": "Алиас для `line_start` — так называется начало диапазона у встроенных\nинструментов чтения и у соседних MCP-серверов. Раньше ключ отбрасывался\nмолча, и вместо строк 1-5 приходил файл целиком (issue #22).",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    }
  },
  "required": [
    "repo",
    "path"
  ],
  "type": "object"
}"#,
    ),
    (
        "search_class",
        r#"Нечёткий FTS-поиск классов/структур по СЛОВАМ (bm25): имя важнее docstring; запрос из одного имени ставит классы с этим именем (без учёта регистра) первыми. Выдача БЕЗ тел — только локации (имя/путь/строки/bases). Тело конкретного класса — get_class; локации по ТОЧНОМУ имени — find_symbol. path_glob — фильтр по пути. При 0 совпадений — hint."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path для сужения поиска (Phase 1, post-filter в MCP-слое).\nНапример `src/**/*.py` или `Documents/**`.",
      "type": [
        "string",
        "null"
      ]
    },
    "query": {
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "query"
  ],
  "type": "object"
}"#,
    ),
    (
        "search_function",
        r#"Нечёткий FTS-поиск функций по СЛОВАМ (bm25, OR между словами, префиксные термы): имя важнее qualified_name/docstring. Принимает и точное имя, и описание из слов ('расчёт цены продажи реализация'); запрос из одного имени ставит функции с этим именем (без учёта регистра) первыми. Выдача БЕЗ тел — только локации (имя/путь/строки/сигнатура/обрезанный docstring). Тело конкретной функции — get_function; локации по ТОЧНОМУ имени — find_symbol; regex по коду — grep_code. path_glob — фильтр по пути. При 0 совпадений — hint; на BSL-репо он подсказывает search_terms (поиск процедур по смысловым термам)."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path для сужения поиска (Phase 1, post-filter в MCP-слое).\nНапример `src/**/*.py` или `Documents/**`.",
      "type": [
        "string",
        "null"
      ]
    },
    "query": {
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "query"
  ],
  "type": "object"
}"#,
    ),
    (
        "search_text",
        r#"FTS поиск по текстовым файлам (md, txt, yaml, toml) в указанном репо. path_glob — опциональный фильтр по пути. Возвращает JSON-массив [{path, snippet}]."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "language": {
      "type": [
        "string",
        "null"
      ]
    },
    "limit": {
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "offset": {
      "description": "Сколько записей пропустить. Для следующей страницы бери готовый вызов из\n`page.next_call` ответа.",
      "format": "uint",
      "minimum": 0,
      "type": [
        "integer",
        "null"
      ]
    },
    "path_glob": {
      "description": "Glob по path для сужения поиска (Phase 1, post-filter в MCP-слое).\nНапример `src/**/*.py` или `Documents/**`.",
      "type": [
        "string",
        "null"
      ]
    },
    "query": {
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "query"
  ],
  "type": "object"
}"#,
    ),
    (
        "stat_file",
        r#"Метаданные файла из индекса: existence, размер, mtime, lines_total, language, category. Чистая выборка из таблицы files (быстро). ОБЯЗАТЕЛЬНЫ оба параметра: repo (алиас репозитория, список — get_stats) и path."#,
        r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "properties": {
    "path": {
      "description": "Путь к файлу как он хранится в индексе (см. list_files).",
      "type": "string"
    },
    "repo": {
      "description": "ОБЯЗАТЕЛЕН. Алиас репозитория (из --path alias=dir при запуске сервера).\nБез него вызов не пройдёт. Список доступных алиасов — get_stats.",
      "type": "string"
    }
  },
  "required": [
    "repo",
    "path"
  ],
  "type": "object"
}"#,
    ),
];
