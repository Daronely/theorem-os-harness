use super::{Walkthrough, anchor, escape_html, number, text};
use std::{collections::HashMap, fmt::Write};

pub(super) fn render(walkthrough: &Walkthrough, english: bool, expanded: bool) -> String {
    let Some(first) = walkthrough.steps.first() else {
        return String::new();
    };
    let indexes: HashMap<_, _> = walkthrough
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| (step.id.as_str(), index))
        .collect();
    let stage_starts: HashMap<_, _> = walkthrough
        .stages
        .iter()
        .filter_map(|stage| Some((stage.step_ids.first()?.as_str(), stage)))
        .enumerate()
        .map(|(index, (id, stage))| (id, (index, stage)))
        .collect();
    let mut edges = String::new();
    let mut nodes = String::new();
    for (index, step) in walkthrough.steps.iter().enumerate() {
        let id = escape_html(&step.id);
        for previous in &step.depends_on {
            write!(edges, r##"<path class="proof-route-edge" data-proof-edge data-from="{}" data-to="{id}" fill="none" marker-end="url(#proof-route-arrow)"></path>"##,
                escape_html(previous)).unwrap();
        }
        let title = step.title.html(english);
        let target = anchor(&step.id);
        let dependencies = if step.depends_on.is_empty() {
            text(english, "起点", "Starting point").to_owned()
        } else {
            let labels = step
                .depends_on
                .iter()
                .filter_map(|id| indexes.get(id.as_str()))
                .copied()
                .map(number)
                .collect::<Vec<_>>();
            format!(
                "{} {}",
                text(english, "用到", "Uses"),
                labels.join(text(english, "、", ", "))
            )
        };
        let stage =
            stage_starts
                .get(step.id.as_str())
                .map_or_else(String::new, |(index, stage)| {
                    format!(
                        r#"<span class="proof-route-stage-tag">{} {} · {}</span>"#,
                        text(english, "阶段", "Part"),
                        index + 1,
                        stage.title.html(english)
                    )
                });
        let figure = if step.figure.is_some() {
            format!(
                r#"<span class="proof-route-figure">{}</span>"#,
                text(english, "图示", "Figure")
            )
        } else {
            String::new()
        };
        let end = if index + 1 == walkthrough.steps.len() {
            format!(
                r#"<span class="proof-route-finish" role="img" aria-label="{}">✓</span>"#,
                text(english, "证明完成", "Proof complete")
            )
        } else {
            String::new()
        };
        write!(nodes, r#"<li data-proof-route-node="{id}">{stage}<button type="button" data-global-scroll="{target}" data-proof-route-step="{id}" data-proof-route-number="{number}" data-proof-route-title="{title}" aria-controls="{target}"{current}>
      <span class="proof-route-number">{number}</span><span class="proof-route-node-copy"><strong class="proof-route-title">{title}</strong><small class="proof-route-dependencies">{dependencies}{figure}</small></span>{end}
    </button></li>"#,
            number = number(index),
            current = if index == 0 { r#" aria-current="step""# } else { "" },
            dependencies = escape_html(&dependencies),
        ).unwrap();
    }
    format!(
        r#"<nav class="proof-walkthrough-route" aria-label="{aria}">
    <details class="proof-route-panel"{open}>
      <summary aria-controls="proof-route-map"><span class="proof-route-summary-label">{route}</span><span class="proof-route-count">{count} {steps}</span><span class="proof-route-current"><span data-proof-reading-count>01 / {total}</span><span data-proof-reading-title>{first}</span></span></summary>
      <div class="proof-route-map" id="proof-route-map">
        <svg class="proof-route-edges" xmlns="http://www.w3.org/2000/svg" aria-hidden="true" focusable="false"><defs><marker id="proof-route-arrow" markerWidth="6" markerHeight="6" refX="5" refY="3" orient="auto"><polygon points="0,0 6,3 0,6" fill="context-stroke"></polygon></marker></defs>{edges}</svg>
        <ol class="proof-route-nodes">{nodes}</ol>
      </div>
      <p class="proof-route-legend"><span aria-hidden="true">→</span> {legend}</p>
    </details>
  </nav>"#,
        aria = text(english, "逐步阅读证明", "Read the proof step by step"),
        open = if expanded { " open" } else { "" },
        route = text(english, "证明路线", "Proof route"),
        count = walkthrough.steps.len(),
        steps = text(english, "步", "steps"),
        total = number(walkthrough.steps.len() - 1),
        first = first.title.html(english),
        legend = text(
            english,
            "箭头表示结论依赖",
            "Arrows show which results a step uses"
        ),
    )
}
