//! Длительности и количества для журнала, который читает человек.

/// `45 с`, `3 мин 12 с`, `3 ч 12 мин`.
pub fn duration(seconds: u64) -> String {
    if seconds < 60 {
        format!("{seconds} с")
    } else if seconds < 3600 {
        format!("{} мин {} с", seconds / 60, seconds % 60)
    } else {
        format!("{} ч {} мин", seconds / 3600, seconds % 3600 / 60)
    }
}

/// `832 мс`, `5,3 с`, `1 мин 54 с`.
pub fn millis(millis: u128) -> String {
    if millis < 1000 {
        format!("{millis} мс")
    } else if millis < 60_000 {
        format!("{},{} с", millis / 1000, millis % 1000 / 100)
    } else {
        duration(u64::try_from(millis / 1000).unwrap_or(u64::MAX))
    }
}

/// Число со словом в нужном падеже: `1 файл`, `3 файла`, `11 файлов`.
pub fn plural(count: u64, one: &str, few: &str, many: &str) -> String {
    let form = if count % 100 >= 11 && count % 100 <= 14 {
        many
    } else if count % 10 == 1 {
        one
    } else if count % 10 >= 2 && count % 10 <= 4 {
        few
    } else {
        many
    };
    format!("{count} {form}")
}

pub fn files(count: usize) -> String {
    plural(count as u64, "файл", "файла", "файлов")
}

/// Память процесса: `812 МБ` либо `сведений нет`.
pub fn memory() -> String {
    if let Ok(text) = std::fs::read_to_string("/proc/self/status") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let digits = rest.trim().trim_end_matches("kB").trim();
                if let Ok(kilobytes) = digits.parse::<u64>() {
                    return format!("{} МБ", kilobytes / 1024);
                }
            }
        }
    }
    "сведений нет".to_string()
}
