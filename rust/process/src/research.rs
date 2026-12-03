#[cfg(not(test))]
mod addon {
    use napi::{Error, Result};
    use napi_derive::napi;

    #[napi]
    pub fn prepare_worker_project(worktree: String, problem: serde_json::Value) -> Result<String> {
        let path = theoremos_solver::problem::prepare_worker_project(worktree.as_ref(), &problem)
            .map_err(Error::from_reason)?;
        path.into_os_string()
            .into_string()
            .map_err(|_| Error::from_reason("math_path_invalid"))
    }

    #[napi]
    pub fn save_team_research_checkpoint(request: serde_json::Value) -> Result<serde_json::Value> {
        let checkpoint =
            serde_json::from_value(request).map_err(|e| Error::from_reason(e.to_string()))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        runtime
            .block_on(theoremos_library::team_research::save(checkpoint))
            .map_err(Error::from_reason)
    }

    #[napi]
    pub fn next_team_member(request: serde_json::Value) -> Result<serde_json::Value> {
        let member =
            serde_json::from_value(request).map_err(|e| Error::from_reason(e.to_string()))?;
        Ok(theoremos_solver::team::next_member(member))
    }

    #[napi]
    pub fn team_workspace(request: serde_json::Value) -> Result<()> {
        let request =
            serde_json::from_value(request).map_err(|e| Error::from_reason(e.to_string()))?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| Error::from_reason(e.to_string()))?;
        runtime
            .block_on(theoremos_solver::team::workspace(request))
            .map_err(|e| Error::from_reason(e.to_string()))
    }
    #[napi]
    pub fn solver_conclusion(report: serde_json::Value) -> Result<serde_json::Value> {
        Ok(theoremos_solver::research::conclusion(
            serde_json::from_value(report).map_err(|e| Error::from_reason(e.to_string()))?,
        ))
    }
    #[napi]
    pub fn next_research_step(event: serde_json::Value) -> Result<&'static str> {
        Ok(theoremos_solver::research::next(
            serde_json::from_value(event).map_err(|e| {
                Error::from_reason(format!("math_research_observation_invalid: {e}"))
            })?,
        ))
    }
}
