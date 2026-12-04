// Compiled together with one local component by 'theorem-os component check'.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Research,
    Goal,
}

#[derive(Clone, Copy)]
pub struct Task {
    pub id: &'static str,
    pub kind: Kind,
    pub route: &'static str,
    pub depends_on: &'static [&'static str],
    pub paused: bool,
    pub complete: bool,
}

#[derive(Clone, Copy)]
pub struct Route {
    pub id: &'static str,
    pub stopped: bool,
    pub turns: u32,
    pub max_turns: Option<u32>,
}

pub fn ready_tasks<'a>(tasks: &'a [Task], routes: &[Route]) -> Vec<&'a Task> {
    tasks
        .iter()
        .filter(|task| {
            !task.paused
                && !task.complete
                && routes.iter().any(|route| {
                    route.id == task.route
                        && !route.stopped
                        && route.max_turns.is_none_or(|limit| route.turns < limit)
                })
                && task
                    .depends_on
                    .iter()
                    .all(|id| tasks.iter().any(|t| t.id == *id && t.complete))
        })
        .collect()
}

fn verify(
    tasks: &[Task],
    routes: &[Route],
    expected: &[&str],
) -> Result<Vec<&'static str>, &'static str> {
    let ordered = component::ready(tasks, routes);
    if ordered.len() != expected.len()
        || expected.iter().any(|id| {
            let original = tasks.iter().find(|task| task.id == *id).unwrap();
            ordered
                .iter()
                .filter(|task| std::ptr::eq(**task, original))
                .count()
                != 1
        })
    {
        return Err(
            "Return each ready task exactly once. Blocked, paused and stopped tasks must stay excluded.",
        );
    }
    Ok(ordered.into_iter().map(|task| task.id).collect())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let goal = Task {
        id: "goal",
        kind: Kind::Goal,
        route: "main",
        depends_on: &[],
        paused: false,
        complete: false,
    };
    let tasks = [
        Task {
            id: "research",
            kind: Kind::Research,
            ..goal
        },
        goal,
        Task {
            id: "blocked",
            depends_on: &["goal"],
            ..goal
        },
        Task {
            id: "paused",
            paused: true,
            ..goal
        },
        Task {
            id: "stopped",
            kind: Kind::Research,
            route: "stopped",
            ..goal
        },
    ];
    let main = Route {
        id: "main",
        stopped: false,
        turns: 0,
        max_turns: None,
    };
    let routes = [
        main,
        Route {
            id: "stopped",
            stopped: true,
            ..main
        },
    ];
    let order = verify(&tasks, &routes, &["research", "goal"])?;
    let exhausted = routes.map(|route| Route {
        turns: 1,
        max_turns: Some(1),
        ..route
    });
    if !component::ready(&tasks, &exhausted).is_empty() {
        return Err("An exhausted route must not receive new tasks.".into());
    }
    let mut progressed = tasks;
    progressed[1].complete = true;
    verify(&progressed, &routes, &["research", "blocked"])?;
    // Preserve the component ID verbatim, even if it contains a newline or quote.
    let result = std::env::args_os().nth(1).unwrap();
    std::fs::write(result, format!("{}\n{}", order.join(","), component::ID))?;
    Ok(())
}
