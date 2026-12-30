//! Знание о 1С для общих инструментов (`get_callers`, `get_callees`, `get_function` и
//! других).

use crate::BslRepo;
use crate::common::add_form_events;
use crate::declarative_bindings as declarative;
use crate::json::str_of;
use crate::literals::literal_hint;
use crate::qualified_callers as qualified;
use ci_base::index::{Index, Ref};
use ci_json::Json;
use ci_tools::bindings::Bindings;
use std::collections::{BTreeSet, HashMap};

/// `index` во всех методах — тот же, что в `BslRepo`.
impl Bindings for BslRepo<'_> {
    fn problem(&self) -> Option<String> {
        Some(self.data.problem()?.to_string())
    }

    fn add_event_xml(&self, _index: &Index, bindings: &mut Vec<Json>) {
        let mut paths: BTreeSet<String> = BTreeSet::new();
        for binding in bindings.iter() {
            let is_event = str_of(binding, "kind") == Some("form_binding")
                && str_of(binding, "binding") == Some("event");
            if let (true, Some(path)) = (is_event, str_of(binding, "path")) {
                paths.insert(path.to_string());
            }
        }
        if !paths.is_empty() {
            let paths: Vec<String> = paths.into_iter().collect();
            add_form_events(self, bindings, &paths);
        }
    }

    fn indirect_call_hint(&self, _index: &Index, name: &str) -> Option<String> {
        literal_hint(self, name)
    }

    fn declarative_callers(&self, _index: &Index, name: &str) -> Vec<Json> {
        declarative::declarative_bindings(self, name)
    }

    fn bindings_of_definition(&self, _index: &Index, name: &str, path: &str) -> Vec<Json> {
        declarative::bindings_of_definition(self, name, path)
    }

    fn function_overrides(&self, _index: &Index, name: &str, path: &str) -> Vec<Json> {
        declarative::function_overrides(self, name, path)
    }

    fn indexed_entry_points(&self, _index: &Index, path: &str, name: &str) -> Vec<Json> {
        let mut out = declarative::scheduled_job_bindings(self, path, name);
        if let Some(service) = declarative::service_bindings(self, path, name) {
            out.push(service);
        }
        out
    }

    fn qualified_callers(&self, _index: &Index, name: &str) -> Vec<Ref> {
        qualified::qualified_callers(self, name)
    }

    fn resolved_callers(
        &self,
        _index: &Index,
        name: &str,
        accept_path: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<Ref>, String> {
        Ok(qualified::resolved_callers(self, name, accept_path))
    }

    fn callers_of_definition(&self, _index: &Index, name: &str, path: &str) -> Vec<Ref> {
        qualified::callers_of_definition(self, name, path)
    }

    fn addressed_callers(&self, _index: &Index, name: &str) -> Vec<(String, String)> {
        qualified::addressed_callers(self, name)
    }

    fn bound_callees(
        &self,
        _index: &Index,
        caller_path: &str,
        caller: &str,
    ) -> HashMap<String, (String, String)> {
        qualified::bound_callees(self, caller_path, caller)
    }
}
