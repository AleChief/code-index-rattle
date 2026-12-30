//! Git LFS: в репозитории лежит указатель, а сам файл — в `.git/lfs/objects`.

use ci_base::hash::sha256_hex;
use ci_git::config::expand_home;
use ci_git::repo::Repo;

/// Указатели длиннее не бывают.
const MAX_POINTER: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Pointer {
    pub oid: String,
    pub size: u64,
}

pub fn pointer(data: &[u8]) -> Option<Pointer> {
    if data.len() > MAX_POINTER {
        return None;
    }
    let text = std::str::from_utf8(data).ok()?;
    if !text.starts_with("version https://git-lfs.github.com/spec/")
        && !text.starts_with("version https://hawser.github.com/spec/")
    {
        return None;
    }
    let mut oid = None;
    let mut size = None;
    for line in text.lines() {
        if let Some(hex) = line.strip_prefix("oid sha256:") {
            let is_hash = hex.len() == 64
                && hex
                    .bytes()
                    .all(|byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
            if !is_hash {
                return None;
            }
            oid = Some(hex.to_string());
        } else if let Some(number) = line.strip_prefix("size ") {
            size = number.parse::<u64>().ok();
        }
    }
    Some(Pointer {
        oid: oid?,
        size: size?,
    })
}

/// Указывает ли `blob` на содержимое `data`.
pub fn is_pointer_to(blob: &[u8], data: &[u8]) -> bool {
    match pointer(blob) {
        Some(pointer) => pointer.size == data.len() as u64 && pointer.oid == sha256_hex(data),
        None => false,
    }
}

/// Файл с содержимым, если оно уже скачано.
pub fn stored(repo: &Repo, pointer: &Pointer) -> Option<String> {
    let folder = match repo.config.get("lfs.storage") {
        Some(folder) if !folder.is_empty() => {
            let folder = expand_home(folder, &repo.home);
            if folder.starts_with('/') {
                folder
            } else {
                format!("{}/{folder}", repo.common_dir)
            }
        }
        _ => format!("{}/lfs", repo.common_dir),
    };
    let oid = pointer.oid.as_str();
    let path = format!("{folder}/objects/{}/{}/{oid}", &oid[..2], &oid[2..4]);
    match std::fs::metadata(path.as_str()) {
        Ok(meta) if meta.is_file() && meta.len() == pointer.size => Some(path),
        _ => None,
    }
}

/// Команда настроена так, чтобы оставлять указатели как есть.
pub fn is_skipped(command: &str) -> bool {
    let is_asked = match std::env::var("GIT_LFS_SKIP_SMUDGE") {
        Ok(value) => matches!(
            value.to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on" | "t"
        ),
        Err(_) => false,
    };
    is_asked || command.split(' ').any(|word: &str| word == "--skip")
}
