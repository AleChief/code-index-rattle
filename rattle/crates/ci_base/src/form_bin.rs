//! Обычная форма 1С. Конфигуратор выгружает её не текстом, а контейнером
//! `<Форма>/Ext/Form.bin`: в нём документы `form` (разметка) и `module` (код формы, текст
//! UTF-8 без сжатия). Файл индексируется как модуль BSL, строки считаются от начала
//! документа `module`. Соответствует `indexer/form_bin.rs`.

const SIGNATURE: [u8; 4] = [0xFF, 0xFF, 0xFF, 0x7F];
/// Заголовок контейнера и заголовок блока: `\r\n<размер> <блок> <следующий> \r\n`.
const CONTAINER_HEADER: usize = 16;
const BLOCK_HEADER: usize = 31;
/// «Адреса нет»: конец цепочки блоков.
const NONE: usize = 0x7FFF_FFFF;
/// Запись оглавления: адрес заголовка, адрес данных, служебное слово.
const ENTRY: usize = 12;
/// Перед именем документа идут две даты и служебное слово.
const NAME_AT: usize = 20;

/// Содержимое обычной формы: `.../Forms/<Имя>/Ext/Form.bin` или
/// `CommonForms/<Имя>/Ext/Form.bin`. Разделитель пути — `/`.
pub fn is_form_bin(path: &str) -> bool {
    match path.strip_suffix("Ext/Form.bin") {
        Some(folder) => folder.is_empty() || folder.ends_with('/'),
        None => false,
    }
}

/// Файл с кодом BSL: модуль `.bsl` или содержимое обычной формы.
pub fn is_bsl_module(path: &str) -> bool {
    let name = match path.rfind('/') {
        Some(at) => &path[at + 1..],
        None => path,
    };
    match name.rfind('.') {
        Some(at) if at > 0 => name[at + 1..].eq_ignore_ascii_case("bsl") || is_form_bin(path),
        _ => false,
    }
}

/// Текст модуля обычной формы. `None` — это не контейнер, он повреждён либо модуль
/// закрыт: тогда файл остаётся двоичным.
pub fn form_module(bytes: &[u8]) -> Option<String> {
    text_document(bytes, "module")
}

/// Разметка обычной формы: элементы, их свойства и обработчики событий.
pub fn form_layout(bytes: &[u8]) -> Option<String> {
    text_document(bytes, "form")
}

fn address(entry: &[u8], at: usize) -> Option<usize> {
    let bytes = entry.get(at..at + 4)?;
    let value = (bytes[0] as u32)
        | ((bytes[1] as u32) << 8)
        | ((bytes[2] as u32) << 16)
        | ((bytes[3] as u32) << 24);
    Some(value as usize)
}

/// Имя документа в UTF-16LE до нулевого знака.
fn name_of(header: &[u8]) -> Option<String> {
    let bytes = header.get(NAME_AT..)?;
    let mut units: Vec<u16> = Vec::new();
    let mut at = 0;
    while at + 1 < bytes.len() {
        let unit = (bytes[at] as u16) | ((bytes[at + 1] as u16) << 8);
        if unit == 0 {
            break;
        }
        units.push(unit);
        at += 2;
    }
    Some(String::from_utf16_lossy(&units))
}

/// Документ одной записи оглавления, если его зовут `wanted`.
fn entry_text(bytes: &[u8], entry: &[u8], wanted: &str) -> Option<String> {
    let header = document(bytes, address(entry, 0)?)?;
    if name_of(&header)?.as_str() != wanted {
        return None;
    }
    let text = String::from_utf8(document(bytes, address(entry, 4)?)?).ok()?;
    if text.contains('\0') {
        return None;
    }
    Some(text)
}

fn text_document(bytes: &[u8], wanted: &str) -> Option<String> {
    if !bytes.starts_with(&SIGNATURE) {
        return None;
    }
    let contents = document(bytes, CONTAINER_HEADER)?;
    let mut at = 0;
    while at + ENTRY <= contents.len() {
        let found = entry_text(bytes, &contents[at..at + ENTRY], wanted);
        if found.is_some() {
            return found;
        }
        at += ENTRY;
    }
    None
}

/// Число из восьми шестнадцатеричных знаков.
fn field(header: &[u8], at: usize) -> Option<usize> {
    let text = std::str::from_utf8(header.get(at..at + 8)?).ok()?;
    Some(u32::from_str_radix(text, 16).ok()? as usize)
}

/// Документ, начатый блоком по адресу `address`: блоки связаны в цепочку, полный размер
/// записан в первом.
fn document(bytes: &[u8], address: usize) -> Option<Vec<u8>> {
    let mut address = address;
    let mut size = None;
    let mut out: Vec<u8> = Vec::new();
    loop {
        let start = address.checked_add(BLOCK_HEADER)?;
        let header = bytes.get(address..start)?;
        if !header.starts_with(b"\r\n") || !header.ends_with(b" \r\n") {
            return None;
        }
        let whole = match size {
            Some(whole) => whole,
            None => field(header, 2)?,
        };
        size = Some(whole);
        let block = field(header, 11)?;
        let next = field(header, 20)?;
        // Размер из повреждённого файла не должен резервировать память.
        if whole > bytes.len() || out.len() > whole {
            return None;
        }
        let take = block.min(whole - out.len());
        out.extend_from_slice(bytes.get(start..start.checked_add(take)?)?);
        if out.len() == whole {
            return Some(out);
        }
        // Пустой блок или шаг без данных зациклили бы разбор.
        if next == NONE || take == 0 {
            return None;
        }
        address = next;
    }
}
