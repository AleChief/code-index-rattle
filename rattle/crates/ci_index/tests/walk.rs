//! Обход папки в несколько потоков находит то же, что и в один, и в том же порядке.

mod common;

use ci_index::config::{Settings, load};
use ci_index::default_options;
use ci_index::walk::walk;
use common::Folder;

fn settings(folder: &Folder) -> Settings {
    load(&folder.text(), &default_options(), &mut Vec::new()).unwrap()
}

/// Каталогов больше, чем один поток обходит сам.
const DIRS: usize = 1500;

#[test]
fn a_wide_and_deep_folder_is_walked_the_same_every_time() {
    let folder = Folder::new();
    let mut expected = Vec::new();
    for number in 0..DIRS {
        // Часть каталогов рядом, часть вложена друг в друга, часть пуста.
        let dir = match number % 3 {
            0 => format!("wide/d{number:04}"),
            1 => format!("deep/{}/d{number:04}", vec!["x"; number % 40 + 1].join("/")),
            _ => {
                std::fs::create_dir_all(folder.path(&format!("empty/d{number:04}"))).unwrap();
                continue;
            }
        };
        for name in ["a.py", "б.md"] {
            folder.write(&format!("{dir}/{name}"), b"x = 1\n");
            expected.push(format!("{dir}/{name}"));
        }
        folder.write(&format!("{dir}/node_modules/skip.py"), b"y = 1\n");
    }
    expected.sort();
    let settings = settings(&folder);
    for _ in 0..20 {
        let found = walk(&folder.text(), &settings).unwrap();
        let paths: Vec<&str> = found.files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, expected);
        assert!(found.unreadable.is_empty());
        assert_eq!(found.too_big, 0);
    }
}

/// Небольшую папку обходит один поток: ради неё другие не запускаются.
#[test]
fn a_small_folder_needs_one_thread() {
    let folder = Folder::new();
    for number in 0..100 {
        folder.write(&format!("d{number}/a.py"), b"x = 1\n");
    }
    let found = walk(&folder.text(), &settings(&folder)).unwrap();
    assert_eq!((found.files.len(), found.threads), (100, 1));
}
