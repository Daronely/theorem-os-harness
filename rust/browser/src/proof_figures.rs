mod controls;
mod convex;
mod cover;
mod hadamard;
mod separation;
mod snaky;
mod triangle;
mod truffet;

struct ControlValue {
    value: f64,
    label: String,
    aria_text: Option<String>,
}

struct FigureStage {
    board: String,
    readout: String,
    state: Option<&'static str>,
    controls: Vec<ControlValue>,
}

impl FigureStage {
    fn new(board: String, readout: String) -> Self {
        Self {
            board,
            readout,
            state: None,
            controls: Vec::new(),
        }
    }
}

fn render(figure: &str, stage: &str, english: bool) -> Option<FigureStage> {
    match figure {
        "triangle-matchings" => triangle::render(stage, english),
        "convex-mass-section" => convex::render(stage, english),
        "four-corner-cover" => cover::render(stage, english),
        "color-separation" => separation::render(stage, english),
        "hadamard-fiber" => hadamard::render(stage, english),
        "snaky" => snaky::single(stage, english),
        "snaky-fork" => snaky::fork(stage, english),
        "truffet-elimination" => truffet::render(stage, english),
        _ => None,
    }
}
