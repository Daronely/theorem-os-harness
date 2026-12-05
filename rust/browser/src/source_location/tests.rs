use super::*;
use std::collections::BTreeMap;

const CODE: &str = "-- first line\n\ntheorem final : True := by\n  trivial\n";
const NAME: &str = "proofs/示例 proof.lean";
const DIGEST: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

fn parse(params: &BTreeMap<&str, String>) -> Option<Location> {
    read_location(|key| params.get(key).cloned())
}

fn fixture() -> (BTreeMap<&'static str, String>, Location, Context) {
    let params: BTreeMap<_, _> = [
        ("proof", "unseen-proof"),
        ("tab", "process"),
        ("source", NAME),
        ("sourceSha256", DIGEST),
        ("line", "3"),
        ("endLine", "4"),
        ("run", "saved-run"),
        ("step", "check:saved-check"),
        ("code", "source"),
    ]
    .into_iter()
    .map(|(key, value)| (key, value.to_owned()))
    .collect();
    let context = Context {
        record: params["proof"].clone(),
        tab: params["tab"].clone(),
        run: params["run"].clone(),
        step: params["step"].clone(),
        code: params["code"].clone(),
    };
    let location = parse(&params).unwrap();
    (params, location, context)
}

fn write(
    location: &Location,
    context: &Context,
    loaded: bool,
    lines: Option<u64>,
) -> BTreeMap<String, String> {
    let mut params = BTreeMap::new();
    location.write(
        context,
        loaded,
        || lines,
        |key, value| {
            params.insert(key.to_owned(), value.to_owned());
        },
    );
    params
}

#[test]
fn round_trips_an_exact_checked_range_and_defaults_to_a_single_line() {
    let (mut params, location, context) = fixture();
    let written = write(&location, &context, true, Some(4));
    assert_eq!(written["source"], NAME);
    assert_eq!(written["sourceSha256"], DIGEST);
    assert_eq!(written["line"], "3");
    assert_eq!(written["endLine"], "4");
    for key in ["source", "sourceSha256", "line", "endLine"] {
        params.insert(key, written[key].clone());
    }
    assert_eq!(parse(&params), Some(location.clone()));
    params.remove("endLine");
    assert_eq!(
        parse(&params),
        Some(Location {
            end_line: 3,
            ..location
        })
    );
}

#[test]
fn rejects_malformed_url_fields_without_interpreting_a_numeric_expression() {
    let (params, _, _) = fixture();
    for (key, value) in [
        ("proof", ""),
        ("line", "0"),
        ("line", "-1"),
        ("line", "+1"),
        ("line", "1.5"),
        ("line", "Infinity"),
        ("line", "9007199254740992"),
        ("line", "1e1"),
        ("line", "1\n"),
        ("line", "３"),
        ("endLine", "2"),
        ("endLine", "NaN"),
        ("sourceSha256", "wrong-digest"),
        ("source", ""),
        ("run", ""),
        ("step", "acceptance"),
        ("code", "closed"),
        ("tab", "overview"),
    ] {
        let mut altered = params.clone();
        altered.insert(key, value.to_owned());
        assert_eq!(parse(&altered), None, "{key}={value:?}");
    }
}

#[test]
fn preserves_a_pending_check_link_until_its_source_identity_can_be_verified() {
    let (_, mut location, mut context) = fixture();
    location.digest = "a".repeat(64);
    assert_eq!(
        write(&location, &context, false, None)["sourceSha256"],
        location.digest
    );
    assert!(!location.verify(&context, || None));
    assert!(write(&location, &context, true, None).is_empty());
    context.code = "closed".to_owned();
    assert!(write(&location, &context, false, None).is_empty());
}

#[test]
fn requires_the_same_record_run_step_path_digest_and_file_bounds() {
    let (_, location, context) = fixture();
    assert!(location.verify(&context, || Some(source_line_count(CODE))));
    assert_eq!(source_line_count(""), 0);
    assert_eq!(source_line_count("a\r\n\r\n"), 2);
    assert_eq!(source_line_count(CODE), 4);
    for invalid in [
        Location {
            record: "different-proof".into(),
            ..location.clone()
        },
        Location {
            run: Some("different-run".into()),
            ..location.clone()
        },
        Location {
            step: Some("check:different-check".into()),
            ..location.clone()
        },
        Location {
            tab: Tab::Source,
            ..location.clone()
        },
        Location {
            line: 0,
            ..location.clone()
        },
        Location {
            line: 4,
            end_line: 3,
            ..location.clone()
        },
        Location {
            end_line: 5,
            ..location.clone()
        },
        Location {
            line: 1,
            end_line: MAX_SAFE_LINE,
            ..location.clone()
        },
        Location {
            line: 1,
            end_line: MAX_SAFE_LINE + 1,
            ..location.clone()
        },
    ] {
        assert!(!invalid.verify(&context, || Some(source_line_count(CODE))));
        assert!(write(&invalid, &context, true, Some(source_line_count(CODE))).is_empty());
    }
    assert!(location.matches_checked_source(NAME, DIGEST, DIGEST));
    assert!(!location.matches_checked_source("wrong.lean", DIGEST, DIGEST));
    assert!(!location.matches_checked_source(NAME, &"b".repeat(64), DIGEST));
    assert!(!location.matches_checked_source(NAME, DIGEST, &"c".repeat(64)));
}

#[test]
fn binds_an_archived_file_range_to_metadata_even_without_process_evidence() {
    let (mut params, _, mut context) = fixture();
    params.insert("tab", "source".to_owned());
    context.tab = "source".to_owned();
    let location = parse(&params).unwrap();
    assert_eq!(location.run, None);
    assert_eq!(location.step, None);
    assert!(location.matches_source(NAME, DIGEST));
    assert!(!location.matches_source("missing.lean", DIGEST));
    assert!(location.verify(&context, || Some(4)));
    assert!(!location.verify(&context, || Some(3)));
    assert!(!location.verify(&context, || None));
    assert_eq!(write(&location, &context, false, Some(4))["source"], NAME);
    context.tab = "overview".to_owned();
    assert!(!location.verify(&context, || Some(4)));
}
