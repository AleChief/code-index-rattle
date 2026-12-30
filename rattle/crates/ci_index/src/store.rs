//! Запись и открытие файла индекса. Его устройство — в `ci_base::segment`.

use crate::file_list;
use ci_base::index::{Changes, Index};
use ci_base::segment::{Segment, SegmentWriter};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Список файлов лежит рядом с индексом: `index.rattle` и `index.rattle.files`.
pub fn file_list_path(file: &str) -> String {
    format!("{file}.files")
}

fn folder_of(file: &str) -> PathBuf {
    match Path::new(file).parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

/// Новый файл с незанятым именем: одновременные записи друг другу не мешают.
fn create_beside(file: &str) -> io::Result<(File, String)> {
    let mut attempt = 0;
    loop {
        let name = format!("{file}.{}-{attempt}.tmp", std::process::id());
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(name.as_str())
        {
            Ok(output) => return Ok((output, name)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempt < 1000 => {
                attempt += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

/// Сбрасывает временный файл на диск и переименовывает: обрыв в любой момент оставляет
/// либо прежний файл, либо новый целиком.
fn put_in_place(output: &File, temporary: &str, file: &str) -> io::Result<()> {
    output.sync_all()?;
    std::fs::rename(temporary, file)?;
    // Чтобы переименование пережило отключение питания. Не всякая ФС это умеет.
    if let Ok(folder) = File::open(folder_of(file)) {
        let _ = folder.sync_all();
    }
    Ok(())
}

fn replace(file: &str, bytes: &[u8]) -> io::Result<()> {
    let (mut output, temporary) = create_beside(file)?;
    let written = match output.write_all(bytes) {
        Ok(()) => put_in_place(&output, temporary.as_str(), file),
        Err(error) => Err(error),
    };
    if written.is_err() {
        let _ = std::fs::remove_file(temporary.as_str());
    }
    written
}

/// Индекс, который пишется во временный файл рядом с будущим. Незаконченный удаляется
/// в `abandon`.
pub(crate) struct Draft {
    file: String,
    temporary: String,
    pub writer: SegmentWriter,
}

impl Draft {
    /// Создаёт и папку индекса, но не то, что над ней: если корень репозитория удалили,
    /// возвращать его незачем.
    pub fn create(file: &str) -> io::Result<Draft> {
        match std::fs::create_dir(folder_of(file)) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
        let (output, temporary) = create_beside(file)?;
        Ok(Draft {
            file: file.to_string(),
            temporary,
            writer: SegmentWriter::to_file(output)?,
        })
    }

    pub fn abandon(self) {
        let _ = std::fs::remove_file(self.temporary.as_str());
    }

    /// Ставит готовый индекс на место прежнего и открывает его.
    pub fn publish(self, note: &str) -> io::Result<Segment> {
        let temporary = self.temporary;
        let placed = match self.writer.finish(note) {
            Ok((Some(output), _)) => match prepare(self.file.as_str()) {
                Ok(()) => match put_in_place(&output, temporary.as_str(), self.file.as_str()) {
                    Ok(()) => Ok(output),
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            },
            Ok((None, _)) => Err(io::Error::other("индекс записан не в файл")),
            Err(error) => Err(error),
        };
        match placed {
            Ok(output) => Segment::from_file(output),
            Err(error) => {
                let _ = std::fs::remove_file(temporary.as_str());
                Err(error)
            }
        }
    }
}

/// Прежний список файлов не должен пережить свой индекс.
fn prepare(file: &str) -> io::Result<()> {
    match std::fs::remove_file(file_list_path(file).as_str()) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Пишет рядом с индексом список его файлов. Список только ускоряет хук, поэтому неудача
/// не ошибка.
pub(crate) fn save_list(segment: &Segment, file: &str) {
    let list = file_list_path(file);
    let _ = replace(list.as_str(), &file_list::encode(segment.files()));
}

/// Сохраняет индекс вместе с изменениями одним слоем и лёгкий список его файлов
/// (`file_list`). Обрыв в любой момент оставляет либо прежний индекс, либо новый целиком,
/// а чужого списка рядом не бывает. Возвращает открытый новый индекс.
pub fn save(index: &Index, file: &str) -> io::Result<Arc<Segment>> {
    let mut draft = Draft::create(file)?;
    let mut at = 0;
    while at < index.files.len() {
        let written = match index.entry(at) {
            Ok(entry) => draft.writer.add(&entry),
            Err(error) => Err(error),
        };
        if let Err(error) = written {
            draft.abandon();
            return Err(error);
        }
        at += 1;
    }
    let segment = draft.publish(index.root.as_str())?;
    save_list(&segment, file);
    Ok(Arc::new(segment))
}

/// Пишет файл изменений; `note` — его пометка. Список файлов нужен хуку только у индекса.
pub fn write_changes(changes: &Changes, note: &str, file: &str) -> io::Result<Arc<Segment>> {
    let mut draft = Draft::create(file)?;
    for entry in &changes.files {
        if let Err(error) = draft.writer.add(entry) {
            draft.abandon();
            return Err(error);
        }
    }
    Ok(Arc::new(draft.publish(note)?))
}

/// Открывает файл индекса или изменений. Ошибка называет файл.
pub fn open(file: &str) -> io::Result<Segment> {
    let opened = match File::open(file) {
        Ok(input) => Segment::from_file(input),
        Err(error) => return Err(io::Error::new(error.kind(), format!("{file}: {error}"))),
    };
    match opened {
        Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{file}: {error}; индекс нужно построить заново"),
        )),
        Err(error) => Err(io::Error::new(error.kind(), format!("{file}: {error}"))),
        Ok(segment) => Ok(segment),
    }
}

/// Открывает индекс из одного файла, без изменений после него.
pub fn load(file: &str) -> io::Result<Index> {
    let segment = open(file)?;
    let root = segment.note().to_string();
    Ok(Index::new(root, Arc::new(segment), None, &[]))
}
