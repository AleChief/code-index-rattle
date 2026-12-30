//! Список функций SQL: имена, число аргументов, вид.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Func {
    Abs,
    Changes,
    Char,
    Coalesce,
    Concat,
    ConcatWs,
    Date,
    DateTime,
    CurrentDate,
    CurrentTime,
    CurrentTimestamp,
    Format,
    Glob,
    Hex,
    Iif,
    Instr,
    JsonArray,
    JsonArrayInsert,
    JsonArrayLength,
    JsonArrow,
    JsonArrowText,
    JsonErrorPosition,
    JsonExtract,
    JsonInsert,
    JsonObject,
    JsonPatch,
    JsonPretty,
    JsonQuote,
    JsonRemove,
    JsonReplace,
    JsonSet,
    JsonType,
    JsonValid,
    JulianDay,
    Length,
    Like,
    Likely,
    Lower,
    LTrim,
    Max,
    Min,
    Nfc,
    NullIf,
    OctetLength,
    Quote,
    Random,
    RandomBlob,
    /// `MATCH` вне полнотекстовых таблиц: ошибка, если дойдёт до вычисления.
    LoadExtension,
    Match,
    Regexp,
    Replace,
    Round,
    RTrim,
    Sign,
    Soundex,
    SourceId,
    StrfTime,
    Substr,
    Subtype,
    Time,
    TimeDiff,
    Trim,
    TypeOf,
    Unhex,
    Unicode,
    Unistr,
    UnistrQuote,
    UnixEpoch,
    Upper,
    Version,
    ZeroBlob,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agg {
    Count,
    Sum,
    Total,
    Avg,
    Min,
    Max,
    GroupConcat,
    StringAgg,
    JsonArray,
    JsonObject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Win {
    RowNumber,
    Rank,
    DenseRank,
    PercentRank,
    CumeDist,
    NTile,
    Lead,
    Lag,
    FirstValue,
    LastValue,
    NthValue,
}

/// Что стоит за именем при данном числе аргументов.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    Scalar(Func),
    Agg(Agg),
    Win(Win),
    /// Функция есть в SQLite, но не здесь.
    Missing,
    WrongArgs,
    Unknown,
}

const ANY: usize = 1000;

const SCALARS: &[(&str, Func, usize, usize)] = &[
    ("->", Func::JsonArrow, 2, 2),
    ("->>", Func::JsonArrowText, 2, 2),
    ("abs", Func::Abs, 1, 1),
    ("changes", Func::Changes, 0, 0),
    ("char", Func::Char, 0, ANY),
    ("coalesce", Func::Coalesce, 2, ANY),
    ("concat", Func::Concat, 1, ANY),
    ("concat_ws", Func::ConcatWs, 2, ANY),
    ("current_date", Func::CurrentDate, 0, 0),
    ("current_time", Func::CurrentTime, 0, 0),
    ("current_timestamp", Func::CurrentTimestamp, 0, 0),
    ("date", Func::Date, 0, ANY),
    ("datetime", Func::DateTime, 0, ANY),
    ("format", Func::Format, 0, ANY),
    ("glob", Func::Glob, 2, 2),
    ("hex", Func::Hex, 1, 1),
    ("if", Func::Iif, 2, ANY),
    ("ifnull", Func::Coalesce, 2, 2),
    ("iif", Func::Iif, 2, ANY),
    ("instr", Func::Instr, 2, 2),
    ("json", Func::JsonRemove, 1, 1),
    ("json_array", Func::JsonArray, 0, ANY),
    ("json_array_insert", Func::JsonArrayInsert, 0, ANY),
    ("json_array_length", Func::JsonArrayLength, 1, 2),
    ("json_error_position", Func::JsonErrorPosition, 1, 1),
    ("json_extract", Func::JsonExtract, 0, ANY),
    ("json_insert", Func::JsonInsert, 0, ANY),
    ("json_object", Func::JsonObject, 0, ANY),
    ("json_patch", Func::JsonPatch, 2, 2),
    ("json_pretty", Func::JsonPretty, 1, 2),
    ("json_quote", Func::JsonQuote, 1, 1),
    ("json_remove", Func::JsonRemove, 0, ANY),
    ("json_replace", Func::JsonReplace, 0, ANY),
    ("json_set", Func::JsonSet, 0, ANY),
    ("json_type", Func::JsonType, 1, 2),
    ("json_valid", Func::JsonValid, 1, 2),
    ("julianday", Func::JulianDay, 0, ANY),
    ("last_insert_rowid", Func::Changes, 0, 0),
    ("length", Func::Length, 1, 1),
    ("like", Func::Like, 2, 3),
    ("likelihood", Func::Likely, 2, 2),
    ("likely", Func::Likely, 1, 1),
    ("lower", Func::Lower, 1, 1),
    ("ltrim", Func::LTrim, 1, 2),
    ("load_extension", Func::LoadExtension, 1, 2),
    ("match", Func::Match, 2, 2),
    ("max", Func::Max, 2, ANY),
    ("min", Func::Min, 2, ANY),
    ("nullif", Func::NullIf, 2, 2),
    ("octet_length", Func::OctetLength, 1, 1),
    ("printf", Func::Format, 0, ANY),
    ("quote", Func::Quote, 1, 1),
    ("random", Func::Random, 0, 0),
    ("randomblob", Func::RandomBlob, 1, 1),
    ("regexp", Func::Regexp, 2, 2),
    ("replace", Func::Replace, 3, 3),
    ("round", Func::Round, 1, 2),
    ("rtrim", Func::RTrim, 1, 2),
    ("sign", Func::Sign, 1, 1),
    ("soundex", Func::Soundex, 1, 1),
    ("sqlite_source_id", Func::SourceId, 0, 0),
    ("sqlite_version", Func::Version, 0, 0),
    ("strftime", Func::StrfTime, 0, ANY),
    ("substr", Func::Substr, 2, 3),
    ("substring", Func::Substr, 2, 3),
    ("subtype", Func::Subtype, 1, 1),
    ("time", Func::Time, 0, ANY),
    ("timediff", Func::TimeDiff, 2, 2),
    ("total_changes", Func::Changes, 0, 0),
    ("trim", Func::Trim, 1, 2),
    ("typeof", Func::TypeOf, 1, 1),
    ("unhex", Func::Unhex, 1, 2),
    ("unicode", Func::Unicode, 1, 1),
    ("unicode_nfc", Func::Nfc, 1, 1),
    ("unistr", Func::Unistr, 1, 1),
    ("unistr_quote", Func::UnistrQuote, 1, 1),
    ("unixepoch", Func::UnixEpoch, 0, ANY),
    ("unlikely", Func::Likely, 1, 1),
    ("upper", Func::Upper, 1, 1),
    ("zeroblob", Func::ZeroBlob, 1, 1),
];

const AGGREGATES: &[(&str, Agg, usize, usize)] = &[
    ("avg", Agg::Avg, 1, 1),
    ("count", Agg::Count, 0, 1),
    ("group_concat", Agg::GroupConcat, 1, 2),
    ("json_group_array", Agg::JsonArray, 1, 1),
    ("json_group_object", Agg::JsonObject, 2, 2),
    ("max", Agg::Max, 1, 1),
    ("min", Agg::Min, 1, 1),
    ("string_agg", Agg::StringAgg, 2, 2),
    ("sum", Agg::Sum, 1, 1),
    ("total", Agg::Total, 1, 1),
];

const WINDOWS: &[(&str, Win, usize, usize)] = &[
    ("cume_dist", Win::CumeDist, 0, 0),
    ("dense_rank", Win::DenseRank, 0, 0),
    ("first_value", Win::FirstValue, 1, 1),
    ("lag", Win::Lag, 1, 3),
    ("last_value", Win::LastValue, 1, 1),
    ("lead", Win::Lead, 1, 3),
    ("nth_value", Win::NthValue, 2, 2),
    ("ntile", Win::NTile, 1, 1),
    ("percent_rank", Win::PercentRank, 0, 0),
    ("rank", Win::Rank, 0, 0),
    ("row_number", Win::RowNumber, 0, 0),
];

/// Есть в сборке SQLite оригинала, но в порте не нужны или невозможны.
const MISSING: &[&str] = &[
    "bm25",
    "fts3_tokenizer",
    "fts5",
    "fts5_get_locale",
    "fts5_insttoken",
    "fts5_locale",
    "fts5_source_id",
    "highlight",
    "jsonb",
    "jsonb_array",
    "jsonb_array_insert",
    "jsonb_extract",
    "jsonb_group_array",
    "jsonb_group_object",
    "jsonb_insert",
    "jsonb_object",
    "jsonb_patch",
    "jsonb_remove",
    "jsonb_replace",
    "jsonb_set",
    "matchinfo",
    "offsets",
    "optimize",
    "rtreecheck",
    "rtreedepth",
    "rtreenode",
    "snippet",
    "sqlite_compileoption_get",
    "sqlite_compileoption_used",
    "sqlite_log",
];

pub fn find(name: &str, args: usize) -> Found {
    let name = name.to_ascii_lowercase();
    let name = name.as_str();
    let mut known = false;
    for (entry, func, min, max) in SCALARS {
        if *entry == name {
            known = true;
            if args >= *min && args <= *max {
                return Found::Scalar(*func);
            }
        }
    }
    for (entry, agg, min, max) in AGGREGATES {
        if *entry == name {
            known = true;
            if args >= *min && args <= *max {
                return Found::Agg(*agg);
            }
        }
    }
    for (entry, win, min, max) in WINDOWS {
        if *entry == name {
            known = true;
            if args >= *min && args <= *max {
                return Found::Win(*win);
            }
        }
    }
    if known {
        return Found::WrongArgs;
    }
    if MISSING.contains(&name) {
        Found::Missing
    } else {
        Found::Unknown
    }
}
