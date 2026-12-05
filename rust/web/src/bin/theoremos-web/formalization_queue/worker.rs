use super::*;
use chrono::DateTime;
use tokio::time::Duration;

fn reason(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    ["formalization_", "math_", "lean_task_"]
        .into_iter()
        .filter_map(|prefix| text.strip_prefix(prefix))
        .any(|suffix| {
            (1..=100).contains(&suffix.len())
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        })
        .then_some(text)
}

fn count(value: &Value) -> Option<u64> {
    let number = value.as_f64()?;
    (number.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&number))
        .then_some(number as u64)
}

fn message(line: &str, audit: bool) -> Option<Value> {
    let message: Value = serde_json::from_str(line).ok()?;
    let fields = message.as_object()?.len();
    let valid = match (audit, message["type"].as_str()?) {
        (true, "audit-progress") => fields == 2 && count(&message["tokens"]).is_some(),
        (true, "audit-result") => fields == 2 && message["result"].is_object(),
        (true, "audit-error") => fields == 2 && reason(&message["reason"]).is_some(),
        (false, "progress") => {
            fields == 2
                && matches!(
                    message["progress"]["phase"].as_str(),
                    Some(
                        "preparing"
                            | "planning"
                            | "generating"
                            | "compiling"
                            | "translating"
                            | "reviewing"
                            | "finishing"
                    )
                )
                && message["progress"].as_object()?.iter().all(|(key, value)| {
                    key == "phase"
                        || matches!(key.as_str(), "round" | "tokens") && count(value).is_some()
                })
        }
        (false, "activity") => {
            fields == 2
                && message["activity"]["type"] == "step"
                && message["activity"]["step"].is_object()
                && serde_json::to_vec(&message["activity"]).ok()?.len() <= 256 * 1024
        }
        (false, "result") => {
            fields == 3
                && match message["status"].as_str()? {
                    "approved" => message["evidence"].is_object(),
                    "error" | "exhausted" => reason(&message["reason"]).is_some(),
                    _ => false,
                }
        }
        _ => false,
    };
    valid.then_some(message)
}

fn audit_error(item: &mut Value, reason: &str) {
    let review = &mut item["backgroundReview"];
    review["status"] = "error".into();
    review["reason"] = reason.into();
    review["finishedAt"] = now().into();
    item["updatedAt"] = review["finishedAt"].clone();
}

impl Queue {
    pub(super) fn pump(self: &Arc<Self>) {
        let mut state = self.state.lock().unwrap();
        if state.closing {
            return;
        }
        for audit in [false, true] {
            if state.running.keys().any(|key| key.audit == audit) {
                continue;
            }
            if let Some(index) = state
                .waiting
                .iter()
                .position(|work| work.key.audit == audit)
            {
                let work = state.waiting.remove(index).unwrap();
                let (send, received) = oneshot::channel();
                state
                    .running
                    .insert(work.key.clone(), Active { cancel: Some(send) });
                let queue = self.clone();
                tokio::spawn(async move {
                    let key = work.key.clone();
                    queue.execute(work, received).await;
                    queue.state.lock().unwrap().running.remove(&key);
                    queue.changed.notify_one();
                    queue.pump();
                });
            }
        }
    }

    fn update<R>(
        &self,
        key: &Key,
        edit: impl FnOnce(&mut State, &mut Value) -> Result<R>,
    ) -> Result<Option<R>> {
        let mut state = self.state.lock().unwrap();
        if state
            .running
            .get(key)
            .is_none_or(|entry| entry.cancel.is_none())
        {
            return Ok(None);
        }
        let mut saved = self.load(&key.task)?;
        let result = edit(&mut state, &mut saved)?;
        self.save(&key.task, &saved)?;
        Ok(Some(result))
    }

    async fn execute(self: &Arc<Self>, mut work: Work, mut received: oneshot::Receiver<()>) {
        if let Some(deadline) = work.deadline {
            let remaining = deadline - chrono::Utc::now().timestamp_millis();
            if remaining <= 0 {
                let _ = self.update(&work.key, |_, saved| {
                    audit_error(&mut saved["formalization"], "formalization_time_limit");
                    Ok(())
                });
                return;
            }
            work.input["maxRunSeconds"] = ((remaining + 999) / 1000).into();
        }
        let started = self.update(&work.key, |_, saved| {
            let item = &mut saved["formalization"];
            let at = now();
            item["updatedAt"] = at.clone().into();
            if work.key.audit {
                item["backgroundReview"]["status"] = "running".into();
                item["backgroundReview"]["startedAt"] = at.into();
            } else {
                item["status"] = "running".into();
                item["progress"] = json!({"phase":"preparing","updatedAt":at});
            }
            Ok(())
        });
        if !matches!(started, Ok(Some(()))) {
            return;
        }
        let mut result = Value::Null;
        let mut write_error = false;
        let (stop, cancel) = oneshot::channel();
        let deadline = work.deadline;
        let mut timed_out = false;
        let execution = language_worker::run(
            Language::Formalization,
            &self.helper,
            &self.image,
            &work.input,
            cancel,
            |line| message(line, work.key.audit),
            |message| match message["type"].as_str() {
                Some("result" | "audit-result" | "audit-error") => result = message,
                _ if !write_error => {
                    write_error = self.record_message(&work.key, &message).is_err();
                }
                _ => {}
            },
        );
        let status = {
            tokio::pin!(execution);
            tokio::select! {
                status = &mut execution => status,
                _ = &mut received => {
                    let _ = stop.send(());
                    execution.await
                }
                _ = async {
                    if let Some(deadline) = deadline {
                        let left = (deadline - chrono::Utc::now().timestamp_millis()).max(0);
                        tokio::time::sleep(Duration::from_millis(left as u64)).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    timed_out = true;
                    let _ = stop.send(());
                    execution.await
                }
            }
        };
        let outcome = if timed_out {
            Err("formalization_time_limit")
        } else if write_error {
            Err("formalization_failed")
        } else {
            status.map(|()| result)
        };
        let completed = self.update(&work.key, |state, saved| {
            if work.key.audit {
                self.finish_audit(&work, saved, outcome)?;
                return Ok(false);
            }
            self.finish_generation(&work, state, saved, outcome)
        });
        if completed.is_err() {
            let _ = self.update(&work.key, |_, saved| {
                let item = &mut saved["formalization"];
                if work.key.audit {
                    audit_error(item, "formalization_audit_binding_mismatch");
                } else {
                    finished(item, "error", Some("formalization_failed"));
                }
                Ok(())
            });
        }
        self.pump();
        if matches!(completed, Ok(Some(true))) {
            let key = work.input["apiKey"].as_str().unwrap_or_default().to_owned();
            let (status, result) = self.handoff(work.key.task.clone(), None, key).await;
            let _ = self.update(&work.key, |_, saved| {
                let item = &mut saved["formalization"];
                if status == 200 {
                    item["runId"] = result["runId"].clone();
                    item.as_object_mut().unwrap().remove("researchError");
                } else {
                    item["researchError"] = "formalization_research_queue_failed".into();
                }
                item["updatedAt"] = now().into();
                Ok(())
            });
        }
    }

    fn record_message(&self, key: &Key, message: &Value) -> Result<()> {
        self.update(key, |_, saved| {
            let item = &mut saved["formalization"];
            let at = now();
            item["updatedAt"] = at.clone().into();
            match message["type"].as_str() {
                Some("audit-progress") => {
                    item["backgroundReview"]["tokens"] = message["tokens"].clone()
                }
                Some("progress") => {
                    item["progress"] = message["progress"].clone();
                    item["progress"]["updatedAt"] = at.into();
                }
                Some("activity") => {
                    let tally = &mut item["activity"];
                    let count = tally["count"].as_u64().unwrap_or(0);
                    if count >= 3_000 {
                        tally["dropped"] = (tally["dropped"].as_u64().unwrap_or(0) + 1).into();
                    } else {
                        let mut activity = message["activity"].clone();
                        activity["sequence"] = (count + 1).into();
                        activity["at"] = at.into();
                        write_record(
                            &self
                                .dir(&key.task)
                                .join("activity")
                                .join(format!("{}.json", count + 1)),
                            &activity,
                        )?;
                        tally["count"] = (count + 1).into();
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        Ok(())
    }

    fn finish_generation(
        &self,
        work: &Work,
        state: &mut State,
        saved: &mut Value,
        outcome: std::result::Result<Value, &str>,
    ) -> Result<bool> {
        let item = &mut saved["formalization"];
        let result = match outcome {
            Ok(result) => result,
            Err(reason) => {
                finished(item, "error", Some(reason));
                return Ok(false);
            }
        };
        if result["status"] != "approved" {
            finished(
                item,
                result["status"].as_str().unwrap_or("error"),
                reason(&result["reason"]),
            );
            return Ok(false);
        }
        let evidence = formalization::parse(&result["evidence"]).map_err(|_| INVALID)?;
        let hash = value_digest(&evidence);
        saved["evidenceSha256"] = hash.clone().into();
        checked(&evidence, saved)?;
        if lean_task::environment_digest(work.input["environment"].as_str().unwrap_or_default())
            .is_none_or(|current| current != evidence["request"]["environmentDigest"])
        {
            return Err(INVALID);
        }
        write_record(&self.dir(&work.key.task).join("evidence.json"), &evidence)?;
        let item = &mut saved["formalization"];
        let solve = item["workflow"] == "solve" && item["humanReview"] != true;
        finished(item, if solve { "confirmed" } else { "review" }, None);
        if solve {
            item["confirmation"] = "automatic".into();
            item["confirmedAt"] = item["finishedAt"].clone();
        }
        let at = now();
        item["backgroundReview"] = json!({
            "status":"queued","evidenceSha256":hash,"sourceSha256":evidence["sourceSha256"],"queuedAt":at,"tokens":0
        });
        if state.waiting.iter().filter(|work| work.key.audit).count()
            + state.running.keys().filter(|key| key.audit).count()
            >= QUEUE_LIMIT
        {
            audit_error(item, "formalization_audit_queue_full");
            return Ok(solve);
        }
        let limit = work.input["maxTotalTokens"].as_u64().unwrap_or(0);
        let mut used = 0u64;
        for session in evidence["sessions"].as_array().into_iter().flatten() {
            let usage = &session["usage"];
            let tokens = count(&usage["totalTokens"]).or_else(|| {
                count(&usage["inputTokens"])?.checked_add(count(&usage["outputTokens"])?)
            });
            if limit > 0 && tokens.is_none() {
                audit_error(item, "formalization_usage_missing");
                return Ok(solve);
            }
            used = used.saturating_add(tokens.unwrap_or(0));
        }
        let remaining =
            limit.saturating_sub(used.max(count(&item["progress"]["tokens"]).unwrap_or(0)));
        if limit > 0 && remaining == 0 {
            audit_error(item, "formalization_token_limit");
            return Ok(solve);
        }
        let seconds = work.input["maxRunSeconds"].as_i64().unwrap_or(0);
        let deadline = (seconds > 0).then(|| {
            DateTime::parse_from_rfc3339(&work.queued)
                .unwrap_or_default()
                .timestamp_millis()
                + seconds * 1000
        });
        state.waiting.push_back(Work {
            key: Key { task: work.key.task.clone(), audit: true },
            input: json!({
                "operation":"audit","id":work.input["id"],"original":work.input["original"],
                "environment":work.input["environment"],"model":work.input["model"],"effort":work.input["effort"],
                "provider":work.input["provider"],"apiKey":work.input["apiKey"],"evidence":evidence,
                "maxRunSeconds":0,"maxTotalTokens":remaining,
            }),
            queued: at,
            deadline,
        });
        Ok(solve)
    }

    fn finish_audit(
        &self,
        work: &Work,
        saved: &mut Value,
        outcome: std::result::Result<Value, &str>,
    ) -> Result<()> {
        let result = match outcome {
            Ok(message) if message["type"] == "audit-result" => message["result"].clone(),
            Ok(message) => {
                audit_error(
                    &mut saved["formalization"],
                    reason(&message["reason"]).unwrap_or("formalization_failed"),
                );
                return Ok(());
            }
            Err(reason) => {
                audit_error(&mut saved["formalization"], reason);
                return Ok(());
            }
        };
        let dir = self.dir(&work.key.task);
        let evidence = checked(&record(&dir.join("evidence.json"))?.ok_or(INVALID)?, saved)?;
        let sha = saved["evidenceSha256"].clone();
        let item = &mut saved["formalization"];
        let at = now();
        let review = &mut item["backgroundReview"];
        review["status"] = result["review"]["verdict"].clone();
        review["result"] = result.clone();
        review["finishedAt"] = at.clone().into();
        item["updatedAt"] = at.into();
        let file = dir.join("audit.json");
        write_record(&file, &result)?;
        if !formalization_reads::audit_matches(&dir, &evidence, item, &sha) {
            fs::remove_file(file)?;
            return Err(INVALID);
        }
        Ok(())
    }
}
