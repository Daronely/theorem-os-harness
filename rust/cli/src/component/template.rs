use crate::{Kind, Route, Task, ready_tasks};

pub const ID: &str = "__NAME__-v1";

// Reorder the eligible tasks. Bump ID when the strategy changes.
pub fn ready<'a>(tasks: &'a [Task], routes: &[Route]) -> Vec<&'a Task> {
    let mut candidates = ready_tasks(tasks, routes);
    candidates.sort_by_key(|task| task.kind != Kind::Goal);
    candidates
}
