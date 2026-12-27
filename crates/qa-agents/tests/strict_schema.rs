//! Spec `docs/specs/qa-agents.md` section 5: the answers we ask the AI for fit strict providers
//! (Groq, `OpenAI`), and the older answer shapes still parse.

use qa_agents::{FunctionalPlan, SecurityPlan};
use qa_core::types::{DocAck, ReportOutput, ReqCoverage, SecurityStep};
use schemars::{JsonSchema, schema_for};
use serde_json::{Value, json};

/// Walks a schema and lists what a strict provider refuses.
fn problems(path: &str, schema: &Value, out: &mut Vec<String>) {
    match schema {
        Value::Object(object) => {
            if let Some(extra) = object.get("additionalProperties")
                && extra != &Value::Bool(false)
            {
                out.push(format!("{path}: open map (additionalProperties)"));
            }
            if object.contains_key("format") {
                out.push(format!("{path}: format"));
            }
            for key in ["anyOf", "oneOf"] {
                for (i, branch) in object
                    .get(key)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    if branch.get("type") == Some(&json!("null")) {
                        out.push(format!("{path}/{key}/{i}: null branch"));
                    }
                }
            }
            for key in ["properties", "$defs"] {
                for (name, sub) in object
                    .get(key)
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    if sub == &Value::Bool(true) || sub == &json!({}) {
                        out.push(format!("{path}/{key}/{name}: accepts anything"));
                    }
                }
            }
            for (key, sub) in object {
                problems(&format!("{path}/{key}"), sub, out);
            }
        }
        Value::Array(list) => {
            for (i, sub) in list.iter().enumerate() {
                problems(&format!("{path}/{i}"), sub, out);
            }
        }
        _ => {}
    }
}

fn check<T: JsonSchema>() {
    let mut found = Vec::new();
    problems("", &schema_for!(T).to_value(), &mut found);
    assert!(
        found.is_empty(),
        "strict providers refuse:\n{}",
        found.join("\n")
    );
}

#[test]
fn c5_1_the_answer_schemas_fit_strict_providers() {
    check::<FunctionalPlan>();
    check::<SecurityPlan>();
    check::<ReportOutput>();
}

#[test]
fn c5_2_a_map_is_read_from_a_list_or_the_old_object() {
    let ack = |map: Value| {
        serde_json::from_value::<DocAck>(
            json!({"role_pack_hash": "a", "doc_hash": "b", "sections": [], "map": map}),
        )
        .unwrap()
    };
    let cover = json!({"test_ids": ["FT-A"]});
    let old = ack(json!({"FR-01": cover}));
    let new = ack(json!([{"key": "FR-01", "value": cover}]));
    assert_eq!(old, new);
    assert_eq!(
        old.map["FR-01"],
        ReqCoverage::TestIds(vec!["FT-A".to_owned()])
    );

    let step = |headers: Value| {
        serde_json::from_value::<SecurityStep>(
            json!({"step": "request", "method": "GET", "target": "/", "headers": headers}),
        )
        .unwrap()
    };
    assert_eq!(
        step(json!({"Origin": "https://evil.test"})),
        step(json!([{"key": "Origin", "value": "https://evil.test"}])),
    );
}

#[test]
fn c5_3_a_body_is_read_from_json_text_or_a_value() {
    let body = |body: Value| match serde_json::from_value::<SecurityStep>(
        json!({"step": "request", "method": "POST", "target": "/", "body": body}),
    )
    .unwrap()
    {
        SecurityStep::Request { body, .. } => body,
        other => panic!("not a request: {other:?}"),
    };
    let object = json!({"email": "a@example.com"});
    assert_eq!(
        body(json!(r#"{"email":"a@example.com"}"#)),
        Some(object.clone())
    );
    assert_eq!(body(object.clone()), Some(object));
    assert_eq!(body(json!("plain text")), Some(json!("plain text")));
    assert_eq!(body(Value::Null), None);
}

#[test]
fn c5_4_an_optional_enum_may_be_null() {
    let step = |auth: Value| {
        serde_json::from_value::<SecurityStep>(
            json!({"step": "request", "method": "GET", "target": "/", "auth": auth}),
        )
    };
    assert!(step(Value::Null).is_ok());
    assert!(step(json!("session")).is_ok());
    assert!(step(json!("replay_captured_cookie")).is_ok());
    assert!(step(json!("nonsense")).is_err());
    let schema = schema_for!(SecurityStep).to_value().to_string();
    assert!(schema.contains("replay_captured_cookie"));
}
