//! Match the normalized variables in a theorem conclusion to subterms of a search goal.
use std::collections::{BTreeMap, HashMap};

fn indexed(token: &str, prefix: &str) -> bool {
    token
        .strip_prefix(prefix)
        .is_some_and(super::syntax::number)
}

pub struct Specialization {
    goal: Vec<String>,
    pairs: HashMap<usize, usize>,
    equality: Option<usize>,
}

impl Specialization {
    pub fn new(goal: Vec<String>, whole_equality: bool) -> Self {
        let mut pairs = HashMap::new();
        let mut stack = Vec::new();
        let mut depth = 0;
        let mut equality = None;
        for (i, token) in goal.iter().enumerate() {
            let closer = match token.as_str() {
                "(" => Some(")"),
                "[" => Some("]"),
                "{" => Some("}"),
                "⟨" => Some("⟩"),
                "⦃" => Some("⦄"),
                _ => None,
            };
            if let Some(closer) = closer {
                stack.push((i, closer));
                depth += 1;
            } else if matches!(token.as_str(), ")" | "]" | "}" | "⟩" | "⦄") {
                depth -= 1;
                if let Some((start, end)) = stack.pop()
                    && token == end
                {
                    pairs.insert(start, i);
                }
            } else if whole_equality && depth == 0 && equality.is_none() && token == "=" {
                equality = Some(i);
            }
        }
        Self {
            goal,
            pairs,
            equality,
        }
    }

    pub fn match_theorem(&self, theorem: &[String]) -> Option<BTreeMap<String, Vec<String>>> {
        let get = |i| self.goal.get(i).map(String::as_str);
        let mut args = BTreeMap::new();
        let mut specialized = false;
        let mut index = 0;
        for (slot, token) in theorem.iter().enumerate() {
            if !indexed(token, "$") {
                if get(index) != Some(token.as_str()) {
                    return None;
                }
                index += 1;
                continue;
            }
            let previous = slot
                .checked_sub(1)
                .and_then(|i| theorem.get(i))
                .map(String::as_str);
            let next = theorem.get(slot + 1).map(String::as_str);
            let mut end = index;
            if previous == Some("‖") && next == Some("‖") {
                while let Some(part) = get(end) {
                    if part == "‖" {
                        break;
                    }
                    if matches!(part, ")" | "]" | "}" | "⟩" | "⦄") {
                        return None;
                    }
                    end = self.pairs.get(&end).copied().unwrap_or(end) + 1;
                }
                if get(end) != Some("‖") {
                    return None;
                }
            } else if slot == 0
                && next == Some("=")
                && let Some(eq) = self.equality
            {
                end = eq;
            } else if self.equality.is_some_and(|eq| index == eq + 1)
                && slot + 1 == theorem.len()
                && previous == Some("=")
            {
                end = self.goal.len();
            } else if get(index) == Some("(")
                && let Some(pair) = self.pairs.get(&index)
            {
                end = pair + 1;
            } else if get(index).is_some_and(|t| indexed(t, "$") || indexed(t, "")) {
                end = index + 1;
            }
            let consumed = end.checked_sub(index)?;
            let mut start = index;
            index = end;
            while get(start) == Some("(")
                && end
                    .checked_sub(1)
                    .is_some_and(|last| self.pairs.get(&start) == Some(&last))
            {
                start += 1;
                end -= 1;
            }
            if end <= start {
                return None;
            }
            let value = &self.goal[start..end];
            if value.iter().any(|part| indexed(part, "$i"))
                || args
                    .get(token)
                    .is_some_and(|prior: &Vec<String>| prior.as_slice() != value)
            {
                return None;
            }
            args.insert(token.clone(), value.to_owned());
            specialized |= consumed > 1 || !indexed(&value[0], "$");
        }
        (specialized && index == self.goal.len()).then_some(args)
    }
}
