//! Временная папка, случайные числа и порча под верными суммами.
#![allow(dead_code)]

pub mod rows;

use ci_base::hash::sha256;
use ci_bsl_base::{BslData, ProcedureTerms};
use ci_bsl_store::{Side, Tables};
use ci_words::pages::{PageWriter, Pages};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub const DIGEST: [u8; 32] = [7; 32];

pub struct Folder {
    pub root: PathBuf,
}

impl Folder {
    pub fn new() -> Folder {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("ci_bsl_store-{}-{number}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Folder { root }
    }

    pub fn path(&self, name: &str) -> String {
        self.root.join(name).to_str().unwrap().to_string()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// xorshift64*: последовательность одна и та же при каждом запуске.
pub struct Random(pub u64);

impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 16
    }

    pub fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }
}

pub fn side(path: &str) -> Side {
    Side {
        path: path.to_string(),
        size: u64::MAX,
        mtime: 1_600_000_000_000_000_001,
        read_at: 0,
        hash: [9; 32],
    }
}

/// Слова двух процедур: одни от модели, другие посчитаны.
pub fn words() -> Vec<ProcedureTerms> {
    let mut out = Vec::new();
    for (name, signature) in [("Б", "openai:m"), ("А", "mech:v1"), ("В", "openai:m")] {
        out.push(ProcedureTerms {
            proc_key: format!("Модуль.bsl::{name}").as_str().into(),
            terms: format!("заказ, склад {name}").as_str().into(),
            signature: signature.into(),
        });
    }
    out
}

/// Файл с данными во всех таблицах: его данные и оглавление.
pub fn saved(file: &str) -> (Vec<u8>, Vec<u8>) {
    let sides = [side("a"), side("б")];
    let tables = ci_bsl_store::build(&rows::data(), &words(), &DIGEST, &sides).unwrap();
    tables.save(file).unwrap();
    let pages = Pages::from_file(std::fs::File::open(file).unwrap()).unwrap();
    let head = pages.head().unwrap();
    let body = pages.read(0, pages.len() as usize - head.len()).unwrap();
    (body, head)
}

/// Байты файла с верными суммами.
pub fn sealed(body: &[u8], head: &[u8]) -> Vec<u8> {
    let mut pages = PageWriter::to_memory();
    pages.put(body).unwrap();
    pages.finish(head, sha256).unwrap().1
}

/// Новый файл на каждый раз: запись поверх прежнего ext4 сразу сбрасывает на диск.
pub fn put(file: &str, bytes: &[u8]) {
    let _ = std::fs::remove_file(file);
    std::fs::write(file, bytes).unwrap();
}

/// Читает всё, что есть в файле, всеми способами.
pub fn load(file: &str) -> Result<(BslData, Vec<ProcedureTerms>), String> {
    let tables = Tables::open(file).map_err(|error| error.to_string())?;
    tables.verify().map_err(|error| error.to_string())?;
    tables.sides().map_err(|error| error.to_string())?;
    tables.enriched().map_err(|error| error.to_string())?;
    let data = tables.to_data();
    for edge in &data.call_graph {
        tables.edges_from(edge.caller_proc_key.as_str());
        if let Some(key) = &edge.callee_proc_key {
            tables.edges_to(key.as_str());
        }
    }
    for export in &data.exported_procs {
        tables.exports(export.name.as_str());
    }
    let mut reader = tables.terms_reader();
    for number in tables.with_trigram("зак") {
        reader.row(number);
        reader.terms(number);
    }
    let terms = tables.terms().to_vec();
    match tables.problem() {
        Some(problem) => Err(problem.to_string()),
        None => Ok((data, terms)),
    }
}
