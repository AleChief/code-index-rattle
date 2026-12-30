//! Общее для тестов: временные папки.
#![allow(dead_code)]

/// Новая пустая папка. Имя должно быть своим у каждого теста.
pub fn folder(name: &str) -> String {
    let path = format!("{}/ci_daemon-{name}", env!("CARGO_TARGET_TMPDIR"));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::canonicalize(path)
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}

pub fn write(root: &str, path: &str, text: &str) {
    let full = format!("{root}/{path}");
    std::fs::create_dir_all(std::path::Path::new(&full).parent().unwrap()).unwrap();
    std::fs::write(full, text).unwrap();
}

/// Отодвигает время файла в прошлое: недавно изменённым файлам сверка не доверяет.
pub fn age(root: &str, path: &str, seconds: u64) {
    let file = std::fs::File::options()
        .write(true)
        .open(format!("{root}/{path}"))
        .unwrap();
    let time = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
    file.set_modified(time).unwrap();
}

/// Задаёт время файла: так делают `cp -p`, `tar` и `touch -r`.
pub fn date(root: &str, path: &str, seconds: u64) {
    let file = std::fs::File::options()
        .write(true)
        .open(format!("{root}/{path}"))
        .unwrap();
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
    file.set_modified(time).unwrap();
}

/// Ждёт, пока ctime файлов, созданных тестом, не станет для сверки старым.
pub fn wait_old() {
    std::thread::sleep(std::time::Duration::from_millis(2100));
}

/// Сообщение о пропуске идёт в обход `println!`: вывод прошедших тестов cargo не показывает.
pub fn skipped(test: &str, reason: &str) {
    let line = format!("ПРОПУЩЕНО: {test}: {reason}\n");
    let _ = std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes());
}
