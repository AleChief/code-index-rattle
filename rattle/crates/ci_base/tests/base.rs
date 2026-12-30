use ci_base::hash::sha256_hex;
use ci_base::lines::LineIndex;

#[test]
fn sha256_vectors() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let million = vec![b'a'; 1_000_000];
    assert_eq!(
        sha256_hex(&million),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn lines() {
    let index = LineIndex::new("a\nbc\n\nd");
    let lines: Vec<usize> = (0..7).map(|at| index.line_of(at)).collect();
    assert_eq!(lines, [1, 1, 2, 2, 2, 3, 4]);
}

#[test]
fn repo_files_live_in_the_index_folder() {
    use ci_base::paths::{INDEX_FILE, LOCK_FILE, repo_file};
    assert_eq!(
        repo_file("/srv/repo", INDEX_FILE),
        "/srv/repo/.code-index/index.rattle"
    );
    assert_eq!(
        repo_file("/srv/repo/", LOCK_FILE),
        "/srv/repo/.code-index/index.rattle.lock"
    );
    assert_eq!(repo_file("/", INDEX_FILE), "/.code-index/index.rattle");
}
