#[cfg(not(test))]
mod addon {
    use napi::{Error, Result};
    use napi_derive::napi;
    use serde_json::Value;
    use std::path::Path;

    #[napi]
    pub fn lean_package_mount(project: String, checkout: String) -> Result<Option<String>> {
        theoremos_lean::sandbox::package_mount(Path::new(&project), Path::new(&checkout))
            .map(|path| path.map(|p| p.to_string_lossy().into_owned()))
            .map_err(Error::from_reason)
    }

    #[napi]
    pub fn lean_sandbox_package_files(
        project: String,
        sandbox_project: String,
        packages: String,
        mount: Option<String>,
        temp: String,
        sealed: bool,
    ) -> Result<Value> {
        theoremos_lean::sandbox::package_files(
            Path::new(&project),
            Path::new(&sandbox_project),
            Path::new(&packages),
            mount.as_deref().map(Path::new),
            Path::new(&temp),
            sealed,
        )
        .map(|files| {
            files.map_or(
                Value::Null,
                |f| serde_json::json!({"overrides":f.overrides,"manifest":f.manifest}),
            )
        })
        .map_err(Error::from_reason)
    }

    #[napi]
    pub fn lean_sandbox_arguments(input: Value) -> Result<Vec<String>> {
        let spec: theoremos_solver::sandbox::Bwrap =
            serde_json::from_value(input).map_err(|e| Error::from_reason(e.to_string()))?;
        spec.arguments(false).map_err(Error::from_reason)
    }

    #[napi]
    pub fn solver_lake_module(source_root: String, output: String, file: String) -> Vec<String> {
        theoremos_solver::statement::lake_module(&source_root, &output, &file)
    }

    #[napi]
    pub fn parse_solver_options(argv: Vec<String>, entry: String) -> Result<Value> {
        theoremos_solver::options(&argv, &entry).map_err(Error::from_reason)
    }
    #[napi]
    pub fn solver_strategy(
        values: Value,
        saved: Option<Value>,
        model_specified: bool,
        custom_modules: bool,
    ) -> Result<Value> {
        theoremos_solver::strategy(
            &values,
            &saved.unwrap_or(Value::Null),
            model_specified,
            custom_modules,
        )
        .map_err(Error::from_reason)
    }
    #[napi]
    pub fn solver_limits(values: Value, strategy: Value, saved_approval: bool) -> Result<Value> {
        theoremos_solver::limits(&values, &strategy, saved_approval).map_err(Error::from_reason)
    }
    #[napi]
    pub fn solver_frozen_configuration(saved: Value, expected: Value) -> Result<Value> {
        theoremos_solver::frozen(&saved, &expected).map_err(Error::from_reason)
    }
}
