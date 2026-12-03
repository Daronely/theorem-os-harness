use std::collections::VecDeque;

#[derive(Default)]
struct Evidence {
    active: Option<String>,
    output: bool,
    early_output: VecDeque<String>,
}

impl Evidence {
    /// Only the ID acknowledged by turn/start owns early output.
    pub fn bind(&mut self, id: String) {
        self.output |= self.early_output.contains(&id);
        self.early_output.clear();
        self.active = Some(id);
    }

    pub fn route(&self, id: String) -> &'static str {
        match self.active.as_deref() {
            None => "early",
            Some(active) if active == id => "active",
            Some(_) => "foreign",
        }
    }

    pub fn record_output(&mut self, id: Option<String>) {
        let Some(id) = id else {
            self.output = true;
            return;
        };
        if let Some(active) = &self.active {
            self.output |= active == &id;
            return;
        }
        if self.early_output.len() >= 32 {
            self.early_output.pop_front();
        }
        if !self.early_output.contains(&id) {
            self.early_output.push_back(id);
        }
    }

    pub fn outcome(
        &self,
        status: String,
        submitted: bool,
        checkpoint: bool,
        final_item: bool,
    ) -> String {
        match status.as_str() {
            "completed" if !submitted && !self.output && !final_item => "empty".into(),
            "interrupted" if submitted => "submitted".into(),
            "interrupted" if checkpoint => "checkpoint".into(),
            _ => status,
        }
    }
}

#[cfg(not(test))]
mod addon {
    use super::Evidence;
    use napi_derive::napi;

    #[napi]
    #[derive(Default)]
    pub struct CodexTurnEvidence {
        inner: Evidence,
    }

    #[napi]
    impl CodexTurnEvidence {
        #[napi(constructor)]
        pub fn new() -> Self {
            Self::default()
        }
        #[napi]
        pub fn bind(&mut self, id: String) {
            self.inner.bind(id)
        }
        #[napi]
        pub fn route(&self, id: String) -> String {
            self.inner.route(id).into()
        }
        #[napi]
        pub fn record_output(&mut self, id: Option<String>) {
            self.inner.record_output(id)
        }
        #[napi]
        pub fn outcome(
            &self,
            status: String,
            submitted: bool,
            checkpoint: bool,
            final_item: bool,
        ) -> String {
            self.inner
                .outcome(status, submitted, checkpoint, final_item)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn early_completion_only_counts_output_for_acknowledged_turn() {
        let mut evidence = Evidence::default();
        assert_eq!(evidence.route("other".into()), "early");
        evidence.record_output(Some("other".into()));
        evidence.bind("current".into());
        assert_eq!(evidence.route("other".into()), "foreign");
        evidence.record_output(Some("other".into()));
        assert_eq!(
            evidence.outcome("completed".into(), false, false, false),
            "empty"
        );
        assert_eq!(evidence.route("current".into()), "active");
        evidence.record_output(Some("current".into()));
        assert_eq!(
            evidence.outcome("completed".into(), false, false, false),
            "completed"
        );
    }

    #[test]
    fn eviction_and_interruption_follow_host_order() {
        let mut evidence = Evidence::default();
        for i in 0..33 {
            evidence.record_output(Some(format!("turn-{i}")));
        }
        evidence.bind("turn-0".into());
        assert_eq!(
            evidence.outcome("completed".into(), false, false, false),
            "empty"
        );
        assert_eq!(
            evidence.outcome("completed".into(), false, false, true),
            "completed"
        );
        assert_eq!(
            evidence.outcome("interrupted".into(), true, true, false),
            "submitted"
        );
        assert_eq!(
            evidence.outcome("interrupted".into(), false, true, false),
            "checkpoint"
        );
        evidence.record_output(None);
        assert_eq!(
            evidence.outcome("completed".into(), false, false, false),
            "completed"
        );
    }
}
