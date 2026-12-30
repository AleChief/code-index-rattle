//! Таблицы написаний видов объектов 1С сходятся с `META_FORMS` и `OBJECT_FOLDERS`, и каждое
//! написание встречается один раз: иначе одно написание вело бы к двум видам.

use ci_bsl_tools::names::{
    FOLDER_KEYS, KIND_SPELLINGS, META_FORMS, OBJECT_FOLDERS, SPELLING_KINDS,
};

#[test]
fn every_spelling_is_listed_once() {
    for (at, spelling) in KIND_SPELLINGS.iter().enumerate() {
        assert_eq!(spelling.to_lowercase(), *spelling, "{spelling}");
        for other in &KIND_SPELLINGS[at + 1..] {
            assert_ne!(spelling, other, "написание {spelling} встречается дважды");
        }
    }
    for (at, folder) in FOLDER_KEYS.iter().enumerate() {
        assert_eq!(*folder, OBJECT_FOLDERS[at].0.to_ascii_lowercase());
        for other in &FOLDER_KEYS[at + 1..] {
            assert_ne!(folder, other);
        }
    }
}

#[test]
fn spellings_lead_to_their_kinds() {
    for (spelling, kind) in KIND_SPELLINGS.iter().zip(SPELLING_KINDS.iter()) {
        assert_eq!(
            ci_bsl_tools::names::canonical_meta_type(spelling),
            Some(*kind)
        );
        assert_eq!(
            ci_bsl_tools::names::canonical_meta_type(&spelling.to_uppercase()),
            Some(*kind)
        );
    }
    assert_eq!(ci_bsl_tools::names::canonical_meta_type("Справочн"), None);
    assert_eq!(
        ci_bsl_tools::names::canonical_meta_type("Constants"),
        Some("Constant")
    );
}

#[test]
fn spellings_come_from_the_forms() {
    let mut derived = Vec::new();
    for (kind, plural, ru, ru_plural) in META_FORMS.iter() {
        for form in [kind, ru, plural, ru_plural] {
            derived.push((form.to_lowercase(), *kind));
        }
    }
    let tail: Vec<(String, &str)> = KIND_SPELLINGS[10..]
        .iter()
        .zip(SPELLING_KINDS[10..].iter())
        .map(|(spelling, kind)| (spelling.to_string(), *kind))
        .collect();
    assert_eq!(tail, derived);
}
