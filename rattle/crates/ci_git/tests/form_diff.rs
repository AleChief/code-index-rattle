//! Тесты оригинала `git_tools/form_diff.rs`.

use ci_git::clock::Clock;
use ci_git::form_diff::{Lines, changed_ranges, unified};

fn diff(old: &str, new: &str, context: usize) -> (String, usize, usize) {
    unified(old, new, context, Clock::default())
}

#[test]
fn unified_diff_names_changed_lines_only() {
    let old = "а\nб\nв\nг\nд\nе\nж\nз\nи\nк";
    let new = "а\nБ\nв\nг\nд\nе\nж\nз\nи\nк\nл";
    let (patch, added, deleted) = diff(old, new, 1);
    assert_eq!((added, deleted), (2, 1));
    assert_eq!(
        patch,
        "@@ -1,3 +1,3 @@\n а\n-б\n+Б\n в\n@@ -10,1 +10,2 @@\n к\n+л\n"
    );
    assert_eq!(diff(old, old, 3), (String::new(), 0, 0));
    assert_eq!(diff("", "а", 3).0, "@@ -0,0 +1,1 @@\n+а\n");
}

/// Правка строки и новая процедура за ней — два изменения, хотя между ними только
/// повторяющиеся строки.
#[test]
fn neighbour_procedures_are_not_merged() {
    let old = ["П В()", "б", "Конец", "", "П Т()", "в", "Конец"];
    let new = [
        "П В()",
        "б2",
        "Конец",
        "",
        "П Н()",
        "г",
        "Конец",
        "",
        "П Т()",
        "в",
        "Конец",
    ];
    assert_eq!(
        changed_ranges(&old, &new, Clock::default()),
        [
            (Lines::of(1, 2), Lines::of(1, 2)),
            (Lines::of(4, 4), Lines::of(4, 8))
        ]
    );
}

/// Применённые отрезки обязаны давать новый текст, как бы строки ни повторялись.
#[test]
fn ranges_rebuild_the_new_text() {
    let mut seed = 7u32;
    let mut next = |limit: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % limit
    };
    for _ in 0..500 {
        let mut text = |len: u32| -> Vec<String> {
            let mut out = Vec::new();
            for _ in 0..len {
                out.push(next(9).to_string());
            }
            out
        };
        let (old, new) = (text(17), text(14));
        let old: Vec<&str> = old.iter().map(|line| line.as_str()).collect();
        let new: Vec<&str> = new.iter().map(|line| line.as_str()).collect();
        let (mut built, mut at) = (Vec::new(), 0);
        for (gone, came) in changed_ranges(&old, &new, Clock::default()) {
            assert!(gone.start >= at);
            built.extend_from_slice(&old[at..gone.start]);
            built.extend_from_slice(&new[came.start..came.end]);
            at = gone.end;
        }
        built.extend_from_slice(&old[at..]);
        assert_eq!(built, new);
    }
}
