//! The native Anthropic connection on the wire: what the engine's chat request
//! becomes, what comes back, and what is kept as evidence. No real API is used.
#[path = "fixtures/upstream.rs"]
mod upstream;
use alt_cli::{
    config::{Preferences, Profile},
    inference::Relay,
    models, presets,
};
use serde_json::{Value, json};
use upstream::Reply;

fn events(rows: &[Value]) -> Reply {
    let mut reply = Reply::sse(&[]);
    reply.body = rows
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect();
    reply
}
fn start() -> Value {
    json!({"type":"message_start","message":{"id":"msg_1","model":"claude-opus-5-6","usage":{"input_tokens":12,"cache_read_input_tokens":100}}})
}
fn tool_turn() -> Reply {
    events(&[
        start(),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"SIGNED"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_9","name":"read","input":{}}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"a\"}"}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":30}}),
        json!({"type":"message_stop"}),
    ])
}
fn text_turn(text: &str) -> Reply {
    events(&[
        start(),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}}),
        json!({"type":"message_stop"}),
    ])
}
fn profile(root: &std::path::Path, endpoint: &str) -> Profile {
    alt_cli::keys::open(root);
    alt_cli::keys::set(root, "ANTHROPIC_FIXTURE_KEY", "sk-ant-fixture").unwrap();
    let mut profile = presets::find("anthropic")
        .unwrap()
        .profile(&Preferences::default());
    profile.endpoint = endpoint.into();
    profile.model = "claude-opus-5-6".into();
    profile.api_key_env = Some("ANTHROPIC_FIXTURE_KEY".into());
    profile
}

#[tokio::test]
async fn a_tool_loop_reaches_the_messages_api_with_its_signed_thinking() {
    let upstream = upstream::start(vec![
        tool_turn(),
        // The second call is refused for its replayed thinking, then accepted
        // without it: the conversation survives.
        Reply::status(
            400,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"Invalid signature in thinking block"}}"#,
        ),
        text_turn("Done."),
        Reply::status(
            401,
            r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#,
        ),
        Reply::json(json!({"data":[{"id":"claude-opus-5-6","display_name":"Claude Opus 5.6"}]})),
    ])
    .await;
    let root = tempfile::tempdir().unwrap();
    let profile = profile(root.path(), &upstream.endpoint);
    let relay = Relay::start(root.path(), &profile).await.unwrap();
    let client = reqwest::Client::new();
    let ask = |messages: Value| {
        let request = client
            .post(format!("{}/chat/completions", relay.endpoint))
            .json(&json!({"model":"claude-opus-5-6","stream":true,"temperature":0.2,"messages":messages,"tools":[{"type":"function","function":{"name":"read","description":"Read","parameters":{"type":"object","properties":{"path":{"type":"string"}}}}}]}));
        async move {
            let response = request.send().await.unwrap();
            (response.status().as_u16(), response.text().await.unwrap())
        }
    };
    let (status, first) =
        ask(json!([{"role":"system","content":"S"},{"role":"user","content":"Q"}])).await;
    assert_eq!(status, 200);
    assert!(
        first.contains(r#""finish_reason":"tool_calls""#) && first.ends_with("data: [DONE]\n\n"),
        "{first}"
    );
    let (status, second) = ask(json!([{"role":"system","content":"S"},{"role":"user","content":"Q"},
        {"role":"assistant","tool_calls":[{"id":"toolu_9","type":"function","function":{"name":"read","arguments":"{\"path\":\"a\"}"}}]},
        {"role":"tool","tool_call_id":"toolu_9","content":"file text"}])).await;
    assert_eq!(status, 200);
    assert!(second.contains(r#""content":"Done.""#), "{second}");
    let (status, refused) = ask(json!([{"role":"user","content":"Q"}])).await;
    assert_eq!(status, 401);
    assert!(refused.contains("invalid x-api-key"), "{refused}");
    // The model list uses the same key header.
    let listed = models::inventory(&profile).await.unwrap();
    assert_eq!(listed[0].id, "claude-opus-5-6");

    let requests = upstream.requests.lock().unwrap().clone();
    let (head, body) = &requests[0];
    let lower = head.to_lowercase();
    assert!(lower.starts_with("post /v1/messages "), "{head}");
    assert!(lower.contains("x-api-key: sk-ant-fixture"));
    assert!(lower.contains("anthropic-version: 2023-06-01"));
    assert!(!lower.contains("authorization:"));
    assert_eq!(body["thinking"]["type"], "adaptive");
    assert_eq!(body["max_tokens"], 32000);
    assert!(body.get("temperature").is_none());
    assert_eq!(
        requests[1].1["messages"][1]["content"][0]["signature"],
        "SIGNED"
    );
    assert_eq!(
        requests[2].1["messages"][1]["content"][0]["type"],
        "tool_use"
    );
    assert!(requests[4].0.to_lowercase().contains("get /v1/models?"));

    // Evidence keeps both the translated reply and the provider's own bytes,
    // and never the key.
    let files: Vec<_> = std::fs::read_dir(&relay.evidence)
        .unwrap()
        .map(|f| f.unwrap().path())
        .collect();
    assert!(
        files
            .iter()
            .any(|p| p.to_string_lossy().ends_with("-messages.raw"))
    );
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("sk-ant-fixture"), "{}", file.display());
    }
    let status = relay.status();
    assert_eq!(status.requests_issued, 3);
}
