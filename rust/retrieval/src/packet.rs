//! Bound the complete JSON result in UTF-8 bytes, retaining UTF-16 preview semantics.
use super::compare;
use serde::{Serialize, Serializer, ser::Error};
use serde_json::value::RawValue;

pub struct Preview(Vec<u16>);
impl Preview {
    pub fn new(s: &str, limit: usize) -> Self {
        Self(s.encode_utf16().take(limit).collect())
    }
    fn halve(&mut self) -> bool {
        if self.0.is_empty() {
            return false;
        }
        self.0.truncate(self.0.len() / 2);
        true
    }
}
impl Serialize for Preview {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut units = self.0.as_slice();
        let last = units
            .last()
            .copied()
            .filter(|u| (0xd800..=0xdbff).contains(u));
        if last.is_some() {
            units = &units[..units.len() - 1];
        }
        let text = String::from_utf16(units).map_err(S::Error::custom)?;
        if let Some(high) = last {
            let mut quoted = serde_json::to_string(&text).map_err(S::Error::custom)?;
            quoted.pop();
            quoted.push_str(&format!(r#"\u{high:04x}""#));
            RawValue::from_string(quoted)
                .map_err(S::Error::custom)?
                .serialize(serializer)
        } else {
            serializer.serialize_str(&text)
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Generation {
    pub from: String,
    pub r#type: Preview,
    pub type_truncated: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub name: String,
    pub qualified_name: String,
    pub source_line: usize,
    pub kind: String,
    pub source_header: Preview,
    pub header_truncated: bool,
    pub source_context: Preview,
    pub context_truncated: bool,
    pub source_module: String,
    pub source_file: String,
    pub package_name: String,
    pub score: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub application: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub generation: Option<Generation>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Results {
    query: String,
    total_matches: usize,
    truncated: bool,
    results: Vec<Hit>,
}
impl Results {
    pub fn new(query: &str) -> Self {
        Self {
            query: query.into(),
            total_matches: 0,
            truncated: false,
            results: vec![],
        }
    }
    fn prune(&mut self, limit: usize) {
        self.results.sort_by(|a, b| {
            b.score
                .cmp(&a.score)
                .then_with(|| compare(&a.name, &b.name))
                .then_with(|| compare(&a.source_module, &b.source_module))
                .then_with(|| compare(&a.source_file, &b.source_file))
        });
        self.results.truncate(limit);
    }
    pub fn push(&mut self, hit: Hit, limit: usize) {
        self.total_matches += 1;
        self.results.push(hit);
        if self.results.len() == 2 * limit {
            self.prune(limit);
        }
    }
    pub fn finish(mut self, limit: usize, budget: usize) -> Self {
        self.prune(limit);
        for hit in std::mem::take(&mut self.results) {
            self.results.push(hit);
            let fits = |list: &Self| serde_json::to_vec(list).unwrap().len() <= budget;
            if self.results.len() == 1 {
                while !fits(&self) {
                    let hit = &mut self.results[0];
                    if hit.source_context.halve() {
                        hit.context_truncated = true;
                        continue;
                    }
                    if hit.source_header.halve() {
                        hit.header_truncated = true;
                        continue;
                    }
                    if let Some(generation) = &mut hit.generation
                        && generation.r#type.halve()
                    {
                        generation.type_truncated = true;
                        continue;
                    }
                    break;
                }
            }
            if !fits(&self) {
                self.results.pop();
                break;
            }
        }
        self.truncated = self.results.len() < self.total_matches;
        self
    }
}
