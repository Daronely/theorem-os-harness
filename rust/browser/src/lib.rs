#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "public-site",
        feature = "workbench",
        feature = "formalization-report"
    )
))]
mod archive_assets;
#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "public-site",
        feature = "workbench",
        feature = "formalization-report"
    )
))]
mod archive_chrome;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_details;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_directory;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_evidence;
#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "public-site",
        feature = "workbench",
        feature = "formalization-report"
    )
))]
mod archive_export;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_figures;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_markup;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_navigation;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_page;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_process;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_process_navigation;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_process_text;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_reading;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_research_evidence;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_roadmap;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_roadmap_controls;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_solution_navigation;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_solution_route;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_source;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod archive_steps;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod background_review;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "workbench"))]
#[path = "research_brief/fonts.rs"]
mod brief_fonts;
#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "public-site",
        feature = "workbench",
        feature = "formalization-report"
    )
))]
mod browser;
#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "public-site",
        feature = "workbench",
        feature = "formalization-report"
    )
))]
mod browser_prose;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod browser_translate;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_answer;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_artifact;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_composer_input;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_conversations;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_draft;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_guidance_receipt;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_history;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_history_view;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_mathematics;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_message_content;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_original;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_plan_decision;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_proof_status;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_reading_position;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_reference;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_statement_decision;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod chat_thread;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod collaboration_inbox;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod collaboration_message_summary;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod community;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod correspondence_view;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod draft_autosave;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod draft_recovery;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod explanation_chrome;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod explanation_lean;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod explanation_reader;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod explanation_solution_route;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod explanation_view;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod first_research_budget;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod first_research_start;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod formalization_draft;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod formalization_evidence_view;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod formalization_quotes;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod formalization_report;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod generated_proof_explanation;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod global_trajectory;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod guidance_outcome;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod installed_library_directory;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod installed_library_module;
#[cfg(all(target_arch = "wasm32", feature = "public-site"))]
mod landing;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod library_trial_history;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod login;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
#[path = "../../web/src/bin/theoremos-web/login_return.rs"]
mod login_return;
#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "public-site",
        feature = "workbench",
        feature = "proof-figures",
        feature = "formalization-report"
    )
))]
mod markup_text;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod owned_drafts;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod paper_page;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod personal_approval;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod plan_decision_summary;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod practice_page;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod problem_draft_lifecycle;
#[cfg(all(target_arch = "wasm32", feature = "proof-figures"))]
mod proof_figures;
#[cfg(any(
    test,
    all(
        target_arch = "wasm32",
        any(feature = "public-site", feature = "workbench")
    )
))]
mod proof_reading_location;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod proof_solution;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod proof_source_mathematics;
#[cfg(all(target_arch = "wasm32", feature = "public-site"))]
mod public_feedback;
#[cfg(all(target_arch = "wasm32", feature = "public-site"))]
mod public_pages;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod reference_page;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod replay;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_asset_follow;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_brief;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_changes_since_read;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_check_reader;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_chrome;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_discussion;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_draft_store;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_evolution;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_inbox;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_invite;
#[cfg(all(feature = "workbench", any(test, target_arch = "wasm32")))]
mod research_journey_model;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_journey_source;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_journey_task_detail;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_journey_markup;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_journey_view;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_library_directory;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_library_draft;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_library_publication;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_library_release;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_library_selection;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_mutation;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_overview_card;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_overview_markup;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_overview_model;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_overview_view;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_page;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_people;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_problem_comparison;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_problem_navigation;
#[cfg(any(test, all(target_arch = "wasm32", feature = "workbench")))]
mod research_problem_routes;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_project_editors;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_release_comparison;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_run_notifications;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_run_sharing;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_run_status;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_stage_notes;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_start_cost;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_task_evidence;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_transport;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod research_workspace;
#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "workbench",
        feature = "formalization-report",
        feature = "public-site"
    )
))]
mod rich_prose;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod run_snapshot;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod run_updates;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod share;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod share_continuation;
#[cfg(any(
    test,
    all(
        target_arch = "wasm32",
        any(feature = "public-site", feature = "workbench")
    )
))]
mod solution_route_model;
#[cfg(all(
    target_arch = "wasm32",
    any(
        feature = "public-site",
        feature = "workbench",
        feature = "formalization-report"
    )
))]
mod solution_route_ui;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod source_diff;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod source_diff_markup;
#[cfg(any(
    test,
    all(
        target_arch = "wasm32",
        any(feature = "public-site", feature = "workbench")
    )
))]
mod source_location;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod status;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod submission_identity;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod task_draft;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod task_graph;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_agent_panels;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_collaboration_navigation;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_collaboration_progress;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_diagnostic_location;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_editor;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_editor_navigation;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_editor_review;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_explanation;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_formalization;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_graph_viewport;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_lean_feedback;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_mathematical_changes;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_navigation;
#[cfg(all(
    any(test, target_arch = "wasm32"),
    any(feature = "workbench", feature = "formalization-report")
))]
mod workbench_messages;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "workbench", feature = "formalization-report")
))]
mod workbench_presentation;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_public_example;
#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
mod workbench_research_roadmap;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_review_view;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_run_history;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_run_source;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_run_submission;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_run_writes;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_side_viewer;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_solution_route;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_source_indent;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_source_search;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_task_board;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_task_browser;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_task_evidence;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_task_import;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_task_inspector;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_task_source;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_task_usage;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_axis;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_markup;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_page;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_poll;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_questions;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_reader;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_source;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_summary;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workbench_trajectory_timeline;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workspace_records;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workspace_search;
#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
mod workspace_usage;

#[cfg(all(target_arch = "wasm32", feature = "workbench"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn lean_token_offsets(source: &str) -> Vec<u32> {
    theoremos_lean_source::utf16_token_offsets(source)
}

#[cfg(all(
    target_arch = "wasm32",
    any(feature = "public-site", feature = "workbench")
))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn mount_language_links() -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::{JsCast, JsValue, closure::Closure};
    use web_sys::{Event, HtmlAnchorElement};
    let window = web_sys::window().ok_or_else(|| JsValue::from_str("Missing window"))?;
    let document = window
        .document()
        .ok_or_else(|| JsValue::from_str("Missing document"))?;
    let links = document.query_selector_all("a.lang-link")?;
    for index in 0..links.length() {
        let Some(link) = links
            .item(index)
            .and_then(|node| node.dyn_into::<HtmlAnchorElement>().ok())
        else {
            continue;
        };
        let update = link.clone();
        let location = window.location();
        let sync = Closure::<dyn FnMut(Event)>::new(move |_| {
            if let Ok(hash) = location.hash() {
                update.set_hash(&hash);
            }
        });
        for event in [
            "pointerdown",
            "mousedown",
            "focus",
            "click",
            "auxclick",
            "contextmenu",
        ] {
            link.add_event_listener_with_callback(event, sync.as_ref().unchecked_ref())?;
        }
        sync.forget();
    }
    Ok(())
}
