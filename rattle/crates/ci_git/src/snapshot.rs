//! `git_show_file`: содержимое файла в заданной ревизии.

use std::rc::Rc;

use ci_base::form_bin::{form_module, is_form_bin};
use ci_json::Json;

use crate::answer::{Fields, finish, number, pin, put, text_page};
use crate::args::Args;
use crate::failure::GitError;
use crate::object::{TreeEntry, parse_tree};
use crate::odb::{Kind, ReadError};
use crate::place::{Place, Revision};
use crate::revparse::{Want, resolve};

/// Файл больше этого в память не читается. Ответ всё равно не длиннее `max_chars`, а
/// размер известен из заголовка объекта: сжатые килобайты разворачиваются в сотни мегабайт.
const MAX_SHOWN: u64 = 256 * 1024 * 1024;

pub fn git_show_file(place: &mut Place, args: &Args) -> Result<String, GitError> {
    let path = args.text("path").unwrap_or("");
    place.check_path(path)?;
    let max_chars = place.positive(args.count("max_chars"), 20_000, "max_chars")?;
    let line_start = args.count("line_start").unwrap_or(1);
    let line_end = args.count("line_end");
    let mistake = if line_start == 0 {
        "line_start должен быть >= 1"
    } else if line_end == Some(0) {
        "line_end должен быть >= 1"
    } else if line_end.is_some_and(|end: usize| end < line_start) {
        "line_end не может быть меньше line_start"
    } else {
        ""
    };
    if !mistake.is_empty() {
        return Err(place.error(mistake).with_path(path));
    }
    let rev = place.resolve(
        args.text("rev").unwrap_or("HEAD"),
        None,
        true,
        args.text("tz"),
    )?;
    let mistake = match info_of(place, &rev, path) {
        Some((Kind::Tree, _)) => format!("'{path}' — каталог, а не файл"),
        Some((_, size)) if size > MAX_SHOWN => {
            format!("'{path}' слишком велик: {size} байт при пределе {MAX_SHOWN}")
        }
        _ => String::new(),
    };
    if !mistake.is_empty() {
        return Err(place.error(mistake.as_str()).with_path(path));
    }
    let bytes = match read_file(place, &rev, path)? {
        Some(bytes) => bytes,
        None => {
            let message = format!("путь '{path}' отсутствует в ревизии '{}'", rev.input);
            return Err(place.error(message.as_str()).with_path(path));
        }
    };
    let bytes = module_of(path, bytes);
    if bytes[..bytes.len().min(8000)].contains(&0) {
        let message = format!("'{path}' — бинарное содержимое, не декодируется как текст");
        return Err(place.error(message.as_str()).with_path(path));
    }
    let content = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(_) => {
            let message = format!("'{path}' не декодируется как UTF-8");
            return Err(place.error(message.as_str()).with_path(path));
        }
    };
    let content = content.strip_prefix('\u{feff}').unwrap_or(content);
    let total = count_lines(content);
    let last = line_end.unwrap_or(total).min(total);
    let (selected, returned) = if line_start > last {
        ("", 0)
    } else {
        (between(content, line_start, last), last - line_start + 1)
    };
    let (text, page) = text_page(selected, args.count("offset").unwrap_or(0), max_chars);
    let mut out: Fields = Vec::new();
    put(&mut out, "repo", Json::text(place.alias.as_str()));
    put(&mut out, "rev", rev.to_json());
    put(&mut out, "path", Json::text(path));
    put(&mut out, "line_start", number(line_start));
    put(&mut out, "line_end", number(line_end.unwrap_or(total)));
    put(&mut out, "lines_total", number(total));
    put(&mut out, "lines_returned", number(returned));
    put(&mut out, "content", Json::String(text));
    put(&mut out, "max_chars", number(max_chars));
    put(&mut out, "truncated", Json::Bool(page.has_more));
    page.put_pinned(&mut out, pin(&[("rev", &rev)]));
    if page.has_more {
        let hint =
            "содержимое обрезано по max_chars: сузьте диапазон строк или увеличьте max_chars";
        put(&mut out, "hint", Json::text(hint));
    }
    Ok(finish(out))
}

/// Число строк; перевод строки в конце новой строки не начинает.
fn count_lines(text: &str) -> usize {
    let breaks = text.bytes().filter(|byte: &u8| *byte == b'\n').count();
    breaks + usize::from(!text.is_empty() && !text.ends_with('\n'))
}

/// Строки с `first` по `last`, считая с единицы, без перевода строки в конце.
fn between(text: &str, first: usize, last: usize) -> &str {
    let mut start = 0;
    let mut number = 1;
    for (at, byte) in text.bytes().enumerate() {
        if byte != b'\n' {
            continue;
        }
        if number == last {
            return &text[start..at];
        }
        number += 1;
        if number == first {
            start = at + 1;
        }
    }
    &text[start..]
}

/// Модуль обычной формы 1С вместо её контейнера; прочие файлы — как есть.
pub fn module_of(path: &str, bytes: Rc<Vec<u8>>) -> Rc<Vec<u8>> {
    if is_form_bin(path) {
        if let Some(module) = form_module(&bytes) {
            return Rc::new(module.into_bytes());
        }
    }
    bytes
}

/// Вид и размер объекта по пути в ревизии, если они известны без чтения.
fn info_of(place: &mut Place, rev: &Revision, path: &str) -> Option<(Kind, u64)> {
    let spec = format!("{}:{}", rev.hash.to_hex(), place.repo_path(path));
    let oid = resolve(&mut place.repo, spec.as_str(), Want::Any).ok()?;
    place.repo.odb.info(&oid)
}

pub fn size_of(place: &mut Place, rev: &Revision, path: &str) -> Option<u64> {
    Some(info_of(place, rev, path)?.1)
}

/// Байты файла в ревизии, у папки — её список. `None` — такого пути нет.
pub fn read_file(
    place: &mut Place,
    rev: &Revision,
    path: &str,
) -> Result<Option<Rc<Vec<u8>>>, GitError> {
    let spec = format!("{}:{}", rev.hash.to_hex(), place.repo_path(path));
    let oid = match resolve(&mut place.repo, spec.as_str(), Want::Any) {
        Ok(oid) => oid,
        Err(_) => return Ok(None),
    };
    let failure = match place.repo.odb.read(&oid) {
        Ok(object) if object.kind == Kind::Blob => return Ok(Some(object.data)),
        Ok(object) if object.kind == Kind::Tree => match parse_tree(&object.data) {
            Some(entries) => return Ok(Some(Rc::new(listing(spec.as_str(), &entries)))),
            None => format!("fatal: повреждено дерево {}", oid.to_hex()),
        },
        Err(ReadError::TooLarge) => format!("fatal: файл {} слишком велик", oid.to_hex()),
        // Подмодуль: его коммита в этом репозитории нет.
        _ => format!("fatal: bad object {spec}"),
    };
    Err(place.failed(failure.as_str()))
}

/// Содержимое папки, как его печатает `git show`: так `git_changed_functions` видит путь,
/// который в одном из снимков был папкой.
fn listing(spec: &str, entries: &[TreeEntry]) -> Vec<u8> {
    let mut out = format!("tree {spec}\n\n").into_bytes();
    for entry in entries {
        out.extend_from_slice(&entry.name);
        if entry.is_tree() {
            out.push(b'/');
        }
        out.push(b'\n');
    }
    out
}
