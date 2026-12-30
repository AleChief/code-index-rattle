//! `git_diff`: изменения одного файла между снимками.

use ci_base::form_bin::is_form_bin;
use ci_json::Json;

use crate::answer::{Fields, finish, number, pinned_range, put, put_empty_page, text_page};
use crate::args::Args;
use crate::changes::{ChangedFile, changed_files, head, tree};
use crate::failure::GitError;
use crate::form_diff::unified;
use crate::functions::text_at;
use crate::oid::Oid;
use crate::patch::{Differ, Renames};
use crate::pathspec::Pathspec;
use crate::place::{Place, Revision};
use crate::revparse::verify;

/// Оригинал передаёт число в `-U`, а git хранит его в 32 битах со знаком.
fn context_of(asked: usize) -> usize {
    let stored = asked as u32;
    if stored > i32::MAX as u32 {
        0
    } else {
        stored as usize
    }
}

pub fn git_diff(place: &mut Place, args: &Args) -> Result<String, GitError> {
    let path = args.text("path").unwrap_or("");
    place.check_path(path)?;
    let context = context_of(args.count("context_lines").unwrap_or(3));
    let max_chars = place.positive(args.count("max_chars"), 20_000, "max_chars")?;
    let (from, to) = place.range(args.text("from"), args.text("to"), args.text("tz"))?;
    let repo_path = place.repo_path(path);
    let mut is_known = false;
    for side in [&to, &from] {
        let spec = format!("{}:{repo_path}", side.hash.to_hex());
        is_known |= verify(&mut place.repo, spec.as_str()).is_some();
    }
    if !is_known {
        let message = format!(
            "путь '{path}' отсутствует в обоих снимках ({} → {})",
            from.input, to.input
        );
        return Err(place.error(message.as_str()).with_path(path));
    }
    let is_empty = from.hash == to.hash;
    let mut found = None;
    if !is_empty {
        for file in changed_files(place, &from.hash, &to.hash)? {
            if file.path == path || file.old_path.as_deref() == Some(path) {
                found = Some(file);
                break;
            }
        }
    }
    let mut out = head(place, &from, &to);
    put(&mut out, "path", Json::text(path));
    let mut paths = vec![path.to_string()];
    let mut is_binary = false;
    match &found {
        Some(file) => {
            put(&mut out, "status", Json::String(file.status.to_string()));
            put(&mut out, "insertions", number(file.insertions));
            put(&mut out, "deletions", number(file.deletions));
            is_binary = file.binary;
            if let Some(old_path) = &file.old_path {
                paths.push(old_path.clone());
            }
        }
        None => {
            put(&mut out, "status", Json::text("unchanged"));
            put(&mut out, "insertions", number(0));
            put(&mut out, "deletions", number(0));
        }
    }
    let offset = args.count("offset").unwrap_or(0);
    if let Some(file) = found.as_ref().filter(|_| is_binary && is_form_bin(path)) {
        return form_patch(place, file, (&from, &to), args, max_chars, out);
    }
    if is_binary || is_empty {
        put(&mut out, "binary", Json::Bool(is_binary));
        put(&mut out, "patch", Json::text(""));
        put(&mut out, "truncated", Json::Bool(false));
        put_empty_page(&mut out, offset);
        return Ok(finish(out));
    }
    let old = tree(place, &from.hash)?;
    let new = tree(place, &to.hash)?;
    let raw = match patch_of(place, &paths, &old, &new, context) {
        Ok(raw) => raw,
        Err(stderr) => return Err(place.failed(stderr.as_str())),
    };
    is_binary = raw.contains(&0);
    let is_readable = is_binary || std::str::from_utf8(&raw).is_ok();
    let text = if is_binary {
        String::new()
    } else {
        String::from_utf8_lossy(&raw).into_owned()
    };
    let (patch, page) = text_page(text.as_str(), offset, max_chars);
    put(&mut out, "binary", Json::Bool(is_binary));
    put(&mut out, "patch", Json::String(patch));
    put(&mut out, "max_chars", number(max_chars));
    put(&mut out, "truncated", Json::Bool(page.has_more));
    if !is_readable {
        let note =
            "Файл не в UTF-8: буквы, которые не удалось прочитать, заменены знаком \u{fffd}.";
        put(&mut out, "note", Json::text(note));
    }
    page.put_pinned(&mut out, pinned_range(&from, &to));
    if page.has_more {
        let hint = "патч обрезан по max_chars: уменьшите context_lines или увеличьте max_chars";
        put(&mut out, "hint", Json::text(hint));
    }
    Ok(finish(out))
}

/// Для git обычная форма 1С двоичная, но модуль в ней — текст: показываем его разницу.
fn form_patch(
    place: &mut Place,
    file: &ChangedFile,
    range: (&Revision, &Revision),
    args: &Args,
    max_chars: usize,
    mut out: Fields,
) -> Result<String, GitError> {
    let (from, to) = range;
    let old_path = file.old_path.as_deref().unwrap_or(file.path.as_str());
    let old = if file.status == 'A' || file.status == 'C' {
        None
    } else {
        text_at(place, from, old_path)?
    };
    let new = if file.status == 'D' {
        None
    } else {
        text_at(place, to, file.path.as_str())?
    };
    let (raw, insertions, deletions) = unified(
        old.unwrap_or_default().as_str(),
        new.unwrap_or_default().as_str(),
        args.count("context_lines").unwrap_or(3),
        place.repo.clock,
    );
    let offset = args.count("offset").unwrap_or(0);
    let (patch, page) = text_page(raw.as_str(), offset, max_chars);
    out.retain(|(name, _): &(String, Json)| name != "insertions" && name != "deletions");
    put(&mut out, "insertions", number(insertions));
    put(&mut out, "deletions", number(deletions));
    put(&mut out, "binary", Json::Bool(true));
    put(&mut out, "patch", Json::String(patch));
    put(&mut out, "max_chars", number(max_chars));
    put(&mut out, "truncated", Json::Bool(page.has_more));
    let note = "Обычная форма: в patch разница текста её модуля. Разметка формы двоичная, её \
                изменения не показаны.";
    put(&mut out, "note", Json::text(note));
    page.put_pinned(&mut out, pinned_range(from, to));
    Ok(finish(out))
}

/// Вывод `git diff` для путей. Пути действуют как образцы git, а не буквально.
fn patch_of(
    place: &mut Place,
    paths: &[String],
    old: &Oid,
    new: &Oid,
    context: usize,
) -> Result<Vec<u8>, String> {
    let repo = &mut place.repo;
    let spec = Pathspec::parse(
        paths,
        &repo.prefix,
        repo.work_tree.as_deref(),
        &repo.git_dir,
    )?;
    let prefix = repo.prefix.clone();
    let mut differ = Differ::new(repo)?;
    let changes = differ.changes(repo, old, new, &spec, prefix.as_str(), Renames::Configured)?;
    let mut out = Vec::new();
    for change in changes.iter() {
        out.extend_from_slice(&differ.patch(repo, change, context, prefix.as_str())?);
    }
    Ok(out)
}
