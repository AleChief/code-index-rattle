//! Единственное место, где подключается `bsl_sql` из крейта `ci_bsl_sql`.

use ci_bsl_tools::BslRepo;
use ci_json::Json;
use ci_tools::{Limits, Reply, ToolSpec};

pub const NAME: &str = "bsl_sql";

pub fn specs() -> Vec<ToolSpec> {
    ci_bsl_sql::specs()
}

pub fn call(repo: &BslRepo, args: &Json, limits: &Limits) -> Option<Reply> {
    Some(ci_bsl_sql::call(repo, args, limits))
}
