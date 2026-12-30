//! Замер: доказанное сопоставление против прежнего НКА в наборе из одной маски. Не запускается сам:
//!
//!   GLOB_PATHS=список.txt cargo test --release -p ci_match --test glob_speed -- --ignored --nocapture
//!
//! В файле — по пути на строке, например вывод `git ls-files`.

use ci_match::{Glob, GlobSet};
use std::time::Instant;

#[test]
#[ignore]
fn speed() {
    let Ok(file) = std::env::var("GLOB_PATHS") else {
        panic!("нужен GLOB_PATHS — файл с путями");
    };
    let list = std::fs::read_to_string(file).unwrap();
    let paths: Vec<&str> = list.lines().collect();
    let patterns = [
        "*.c",
        "**/test/**",
        "crypto/**/*.c",
        "**/*.{c,h}",
        "ssl/*",
        "**/ssl_lib.c",
        "*[0-9].h",
    ];
    for pattern in patterns {
        let mut set = GlobSet::new();
        set.add(Glob::new(pattern).unwrap());
        let start = Instant::now();
        let mut now = 0;
        for _ in 0..10 {
            now += paths.iter().filter(|path| set.is_match(path)).count();
        }
        let proved = start.elapsed();
        let start = Instant::now();
        let mut before = 0;
        for _ in 0..10 {
            before += paths
                .iter()
                .filter(|path| set.is_match_by_program(path))
                .count();
        }
        let program = start.elapsed();
        assert_eq!(now, before);
        println!(
            "{pattern:16} путей {} × 10: units {:7.1} мс, НКА {:7.1} мс",
            paths.len(),
            proved.as_secs_f64() * 1000.0,
            program.as_secs_f64() * 1000.0
        );
    }
}
