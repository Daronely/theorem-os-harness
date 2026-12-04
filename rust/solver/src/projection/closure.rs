//! Propagate a removed or parameterized declaration through its possible consumers.
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Deserialize)]
pub struct Rule {
    pub id: String,
    pub any: Vec<String>,
    pub all: Vec<Vec<String>>,
}

/// A normal declaration may refer to any candidate. An overloaded notation or
/// instance group disappears only after every possible provider has changed.
pub fn propagate(rules: &[Rule], initially_changed: &[String]) -> Vec<String> {
    let mut dependents: HashMap<String, Vec<usize>> = HashMap::new();
    let mut gates = Vec::new();
    let mut add = |consumer: &str, inputs: &[String], required: usize| {
        let index = gates.len();
        gates.push((consumer.to_owned(), required));
        for input in inputs {
            dependents.entry(input.clone()).or_default().push(index);
        }
    };
    for rule in rules {
        if !rule.any.is_empty() {
            add(&rule.id, &rule.any, 1)
        }
        for group in &rule.all {
            add(&rule.id, group, group.len())
        }
    }
    let mut pending = VecDeque::new();
    let mut seen = HashSet::new();
    for id in initially_changed {
        if seen.insert(id.clone()) {
            pending.push_back(id.clone())
        }
    }
    let mut removed = Vec::new();
    // An empty "all" group has no provider remaining.
    for (id, required) in &gates {
        if *required == 0 && seen.insert(id.clone()) {
            pending.push_back(id.clone());
            removed.push(id.clone());
        }
    }
    while let Some(changed) = pending.pop_front() {
        for &gate in dependents.get(changed.as_str()).into_iter().flatten() {
            let (id, remaining) = &mut gates[gate];
            if *remaining == 0 {
                continue;
            }
            *remaining -= 1;
            if *remaining == 0 && seen.insert(id.clone()) {
                removed.push(id.clone());
                pending.push_back(id.clone());
            }
        }
    }
    removed
}
