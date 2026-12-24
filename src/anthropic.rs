//! Anthropic Messages API, spoken natively by the inference relay.
//!
//! The engine only speaks OpenAI chat completions. This module translates each
//! request to `POST /v1/messages` and its event stream back, so prompt caching,
//! adaptive thinking and tool loops work as Anthropic documents them instead of
//! through the reduced OpenAI-compatibility endpoint. Raw HTTP is deliberate:
//! the relay keeps the exact bytes of every provider response as evidence.
use crate::inference::Thinking;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

pub const VERSION: &str = "2023-06-01";

/// Attach the headers this API needs.
pub fn authenticate(
    request: reqwest::RequestBuilder,
    key: Option<&str>,
) -> reqwest::RequestBuilder {
    let request = request.header("anthropic-version", VERSION);
    match key {
        Some(key) => request.header("x-api-key", key),
        None => request,
    }
}

/// Assistant turns exactly as Claude produced them, by first tool-call id.
/// Claude signs its thinking; a tool loop must send those blocks back unchanged
/// and in order, but the chat-completions format has no field to carry them.
#[derive(Clone, Default)]
pub struct Turns(Arc<Mutex<Saved>>);
/// Turns by id, and the ids oldest first.
type Saved = (HashMap<String, Vec<Value>>, VecDeque<String>);
impl Turns {
    fn remember(&self, content: Vec<Value>) {
        let Some(id) = content
            .iter()
            .find(|b| b["type"] == "tool_use")
            .and_then(|b| b["id"].as_str())
            .map(str::to_owned)
        else {
            return;
        };
        let mut state = self.0.lock().expect("anthropic turns");
        if state.0.insert(id.clone(), content).is_none() {
            state.1.push_back(id);
        }
        while state.1.len() > 128 {
            if let Some(old) = state.1.pop_front() {
                state.0.remove(&old);
            }
        }
    }
    fn exact(&self, ids: &[&str]) -> Option<Vec<Value>> {
        let state = self.0.lock().expect("anthropic turns");
        let content = state.0.get(*ids.first()?)?;
        let saved: Vec<&str> = content
            .iter()
            .filter(|b| b["type"] == "tool_use")
            .filter_map(|b| b["id"].as_str())
            .collect();
        (saved == ids).then(|| content.clone())
    }
}

/// Models before Claude 4.6 take neither adaptive thinking nor effort.
fn legacy_model(model: &str) -> bool {
    ["claude-3", "-4-0", "-4-1", "-4-5", "claude-instant"]
        .iter()
        .any(|m| model.contains(m))
        || model.starts_with("claude-opus-4-2025")
        || model.starts_with("claude-sonnet-4-2025")
}

/// The thinking fields for this choice, also recorded in the receipt.
pub fn thinking_fields(model: &str, thinking: Thinking) -> Map<String, Value> {
    let mut fields = Map::new();
    if legacy_model(model) {
        return fields;
    }
    // Current models cannot switch thinking off; low effort is Anthropic's
    // documented way to spend the least on it.
    let effort = match thinking {
        Thinking::Default | Thinking::Budget(_) => None,
        Thinking::Off | Thinking::Low => Some("low"),
        Thinking::Medium => Some("medium"),
        Thinking::High => Some("high"),
    };
    fields.insert(
        "thinking".into(),
        json!({"type":"adaptive","display":"summarized"}),
    );
    if let Some(effort) = effort {
        fields.insert("output_config".into(), json!({"effort":effort}));
    }
    fields
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|p| p["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}
fn blocks(content: &Value) -> Vec<Value> {
    let Value::Array(parts) = content else {
        let text = text_of(content);
        return if text.trim().is_empty() {
            Vec::new()
        } else {
            vec![json!({"type":"text","text":text})]
        };
    };
    parts
        .iter()
        .filter_map(|part| {
            if let Some(url) = part["image_url"]["url"].as_str() {
                let source = match url
                    .strip_prefix("data:")
                    .and_then(|rest| rest.split_once(";base64,"))
                {
                    Some((media, data)) => {
                        json!({"type":"base64","media_type":media,"data":data})
                    }
                    None => json!({"type":"url","url":url}),
                };
                return Some(json!({"type":"image","source":source}));
            }
            let text = part["text"].as_str()?;
            (!text.trim().is_empty()).then(|| json!({"type":"text","text":text}))
        })
        .collect()
}
fn tool_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Translate a chat-completions request. Fields Alt already merged from the
/// user's extra JSON are passed through when Anthropic knows them.
pub fn request(body: &Value, thinking: Thinking, turns: &Turns) -> Value {
    let model = body["model"].as_str().unwrap_or_default();
    let mut system = Vec::new();
    let mut messages: Vec<(String, Vec<Value>)> = Vec::new();
    let mut push = |role: &str, content: Vec<Value>| {
        if content.is_empty() {
            return;
        }
        match messages.last_mut() {
            // Parallel tool results must share one user message.
            Some((last, blocks)) if last == role => blocks.extend(content),
            _ => messages.push((role.into(), content)),
        }
    };
    for message in body["messages"].as_array().into_iter().flatten() {
        match message["role"].as_str().unwrap_or("user") {
            "system" | "developer" => {
                let text = text_of(&message["content"]);
                if !text.trim().is_empty() {
                    system.push(json!({"type":"text","text":text}));
                }
            }
            "assistant" => {
                let calls: Vec<&Value> = message["tool_calls"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .collect();
                let ids: Vec<String> = calls
                    .iter()
                    .map(|c| tool_id(c["id"].as_str().unwrap_or_default()))
                    .collect();
                let borrowed: Vec<&str> = ids.iter().map(String::as_str).collect();
                if let Some(exact) = turns.exact(&borrowed) {
                    push("assistant", exact);
                    continue;
                }
                let mut content = blocks(&message["content"]);
                for (call, id) in calls.iter().zip(&ids) {
                    let input = call["function"]["arguments"]
                        .as_str()
                        .and_then(|a| serde_json::from_str::<Value>(a).ok())
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({}));
                    content.push(json!({"type":"tool_use","id":id,"name":call["function"]["name"],"input":input}));
                }
                push("assistant", content);
            }
            "tool" => {
                let mut content = blocks(&message["content"]);
                if content.is_empty() {
                    content.push(json!({"type":"text","text":"(no output)"}));
                }
                push(
                    "user",
                    vec![
                        json!({"type":"tool_result","tool_use_id":tool_id(message["tool_call_id"].as_str().unwrap_or_default()),"content":content}),
                    ],
                );
            }
            _ => push("user", blocks(&message["content"])),
        }
    }
    let mut out = Map::new();
    out.insert("model".into(), json!(model));
    out.insert(
        "max_tokens".into(),
        body.get("max_tokens")
            .or_else(|| body.get("max_completion_tokens"))
            .cloned()
            .unwrap_or(json!(8192)),
    );
    out.insert("stream".into(), json!(true));
    if let Some(last) = system.last_mut() {
        last["cache_control"] = json!({"type":"ephemeral"});
        out.insert("system".into(), json!(system));
    }
    // Also cache the growing conversation, so each tool step rereads cheaply.
    out.insert("cache_control".into(), json!({"type":"ephemeral"}));
    out.insert(
        "messages".into(),
        messages
            .into_iter()
            .map(|(role, content)| json!({"role":role,"content":content}))
            .collect(),
    );
    let tools: Vec<Value> = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let f = &t["function"];
            let mut tool = json!({"name":f["name"].as_str()?,"input_schema":f.get("parameters").filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({"type":"object","properties":{}}))});
            if let Some(description) = f["description"].as_str() {
                tool["description"] = json!(description);
            }
            Some(tool)
        })
        .collect();
    if !tools.is_empty() {
        out.insert("tools".into(), json!(tools));
        // Current models refuse a forced tool; `none` is the only other choice.
        if body["tool_choice"] == "none" {
            out.insert("tool_choice".into(), json!({"type":"none"}));
        }
    }
    match &body["stop"] {
        Value::String(stop) => {
            out.insert("stop_sequences".into(), json!([stop]));
        }
        Value::Array(stop) if !stop.is_empty() => {
            out.insert("stop_sequences".into(), json!(stop));
        }
        _ => {}
    }
    for (key, value) in thinking_fields(model, thinking) {
        out.insert(key, value);
    }
    for key in [
        "metadata",
        "service_tier",
        "speed",
        "inference_geo",
        "output_config",
        "thinking",
    ] {
        if let Some(value) = body.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    Value::Object(out)
}

/// Remove replayed thinking, for a server that rejects it. True if any was sent.
pub fn drop_thinking(body: &mut Value) -> bool {
    let mut dropped = false;
    for message in body["messages"].as_array_mut().into_iter().flatten() {
        if let Some(content) = message["content"].as_array_mut() {
            let before = content.len();
            content.retain(|b| b["type"] != "thinking" && b["type"] != "redacted_thinking");
            dropped |= content.len() != before;
        }
    }
    dropped
}

/// Turns the Messages event stream into chat-completions output: event chunks
/// when the engine streams, or one JSON object at the end when it does not.
pub struct Transcoder {
    streaming: bool,
    turns: Turns,
    pending: Vec<u8>,
    id: String,
    model: String,
    content: Vec<Value>,
    partial_json: String,
    tools: usize,
    usage: Map<String, Value>,
    stop: Option<String>,
    started: bool,
    done: bool,
}
impl Transcoder {
    pub fn new(streaming: bool, turns: Turns) -> Self {
        Self {
            streaming,
            turns,
            pending: Vec::new(),
            id: String::new(),
            model: String::new(),
            content: Vec::new(),
            partial_json: String::new(),
            tools: 0,
            usage: Map::new(),
            stop: None,
            started: false,
            done: false,
        }
    }
    fn chunk(&self, delta: Value, finish: Value) -> Vec<u8> {
        if !self.streaming {
            return Vec::new();
        }
        let value = json!({"id":self.id,"object":"chat.completion.chunk","created":0,"model":self.model,"choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
        format!("data: {value}\n\n").into_bytes()
    }
    pub fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            let line = String::from_utf8_lossy(&line);
            if let Some(data) = line.trim_end().strip_prefix("data:")
                && let Ok(event) = serde_json::from_str::<Value>(data.trim())
            {
                out.extend(self.event(&event));
            }
        }
        out
    }
    fn merge_usage(&mut self, usage: &Value) {
        for (key, value) in usage.as_object().into_iter().flatten() {
            if value.is_u64() {
                self.usage.insert(key.clone(), value.clone());
            }
        }
    }
    fn chat_usage(&self) -> Value {
        let n = |key: &str| self.usage.get(key).and_then(Value::as_u64).unwrap_or(0);
        let read = n("cache_read_input_tokens");
        let prompt = n("input_tokens") + read + n("cache_creation_input_tokens");
        json!({"prompt_tokens":prompt,"completion_tokens":n("output_tokens"),"total_tokens":prompt+n("output_tokens"),"prompt_tokens_details":{"cached_tokens":read}})
    }
    fn event(&mut self, event: &Value) -> Vec<u8> {
        if self.done {
            return Vec::new();
        }
        match event["type"].as_str().unwrap_or_default() {
            "message_start" => {
                let message = &event["message"];
                self.started = true;
                self.id = message["id"].as_str().unwrap_or("msg").into();
                self.model = message["model"].as_str().unwrap_or_default().into();
                self.merge_usage(&message["usage"]);
                self.chunk(json!({"role":"assistant","content":""}), Value::Null)
            }
            "content_block_start" => {
                let block = event["content_block"].clone();
                self.partial_json.clear();
                let out = if block["type"] == "tool_use" {
                    self.tools += 1;
                    self.chunk(json!({"tool_calls":[{"index":self.tools-1,"id":block["id"],"type":"function","function":{"name":block["name"],"arguments":""}}]}), Value::Null)
                } else {
                    Vec::new()
                };
                self.content.push(block);
                out
            }
            "content_block_delta" => {
                let delta = &event["delta"];
                let Some(block) = self.content.last_mut() else {
                    return Vec::new();
                };
                let mut append = |key: &str, text: &str| {
                    let mut value = block[key].as_str().unwrap_or_default().to_owned();
                    value.push_str(text);
                    block[key] = json!(value);
                };
                match delta["type"].as_str().unwrap_or_default() {
                    "text_delta" => {
                        let text = delta["text"].as_str().unwrap_or_default();
                        append("text", text);
                        self.chunk(json!({"content":text}), Value::Null)
                    }
                    "thinking_delta" => {
                        let text = delta["thinking"].as_str().unwrap_or_default();
                        append("thinking", text);
                        self.chunk(json!({"reasoning_content":text}), Value::Null)
                    }
                    "signature_delta" => {
                        append("signature", delta["signature"].as_str().unwrap_or_default());
                        Vec::new()
                    }
                    "input_json_delta" => {
                        let text = delta["partial_json"].as_str().unwrap_or_default();
                        self.partial_json.push_str(text);
                        self.chunk(
                            json!({"tool_calls":[{"index":self.tools.saturating_sub(1),"function":{"arguments":text}}]}),
                            Value::Null,
                        )
                    }
                    _ => Vec::new(),
                }
            }
            "content_block_stop" => {
                let partial = std::mem::take(&mut self.partial_json);
                if let Some(block) = self.content.last_mut()
                    && block["type"] == "tool_use"
                {
                    block["input"] = serde_json::from_str::<Value>(&partial)
                        .ok()
                        .filter(Value::is_object)
                        .unwrap_or_else(|| json!({}));
                }
                Vec::new()
            }
            "message_delta" => {
                self.merge_usage(&event["usage"]);
                let mut out = Vec::new();
                if let Some(stop) = event["delta"]["stop_reason"].as_str() {
                    self.stop = Some(stop.into());
                    if stop == "refusal" {
                        // Alt never switches models on its own, so say what
                        // happened instead of asking for a fallback model.
                        let category = event["delta"]["stop_details"]["category"].as_str();
                        let text = format!(
                            "Claude declined this request{}. Nothing was sent to another model. Rephrase it, or choose another source.",
                            category.map(|c| format!(" ({c})")).unwrap_or_default()
                        );
                        self.content.push(json!({"type":"text","text":text}));
                        out.extend(self.chunk(json!({"content":text}), Value::Null));
                    }
                }
                out
            }
            "message_stop" => self.finish(),
            "error" => {
                self.done = true;
                let message = event["error"]["message"]
                    .as_str()
                    .unwrap_or("The provider stopped the response");
                let value = json!({"error":{"message":message,"type":event["error"]["type"]}});
                if self.streaming {
                    format!("data: {value}\n\n").into_bytes()
                } else {
                    value.to_string().into_bytes()
                }
            }
            _ => Vec::new(),
        }
    }
    fn finish(&mut self) -> Vec<u8> {
        self.done = true;
        let finish = match self.stop.as_deref() {
            Some("max_tokens" | "model_context_window_exceeded") => "length",
            Some("tool_use") => "tool_calls",
            Some("refusal") => "content_filter",
            _ => "stop",
        };
        // Only a finished tool turn may be replayed.
        if finish == "tool_calls" {
            let content = self
                .content
                .iter()
                .filter(|b| {
                    b["type"] != "text" || b["text"].as_str().is_some_and(|t| !t.trim().is_empty())
                })
                .cloned()
                .collect();
            self.turns.remember(content);
        }
        if self.streaming {
            let mut out = self.chunk(json!({}), json!(finish));
            let usage = json!({"id":self.id,"object":"chat.completion.chunk","created":0,"model":self.model,"choices":[],"usage":self.chat_usage()});
            out.extend(format!("data: {usage}\n\ndata: [DONE]\n\n").into_bytes());
            return out;
        }
        let join = |kind: &str| -> String {
            self.content
                .iter()
                .filter(|b| b["type"] == kind)
                .filter_map(|b| b[kind].as_str())
                .collect()
        };
        let calls: Vec<Value> = self
            .content
            .iter()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| json!({"id":b["id"],"type":"function","function":{"name":b["name"],"arguments":b["input"].to_string()}}))
            .collect();
        let mut message = json!({"role":"assistant","content":join("text")});
        let thinking = join("thinking");
        if !thinking.is_empty() {
            message["reasoning_content"] = json!(thinking);
        }
        if !calls.is_empty() {
            message["tool_calls"] = json!(calls);
        }
        json!({"id":self.id,"object":"chat.completion","created":0,"model":self.model,"choices":[{"index":0,"message":message,"finish_reason":finish}],"usage":self.chat_usage()})
            .to_string()
            .into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STREAM: &str = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"model\":\"claude-x\",\"usage\":{\"input_tokens\":10,\"cache_read_input_tokens\":90,\"output_tokens\":1}}}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hm\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"SIG\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",\"name\":\"read\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"é.md\\\"}\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "data: {\"type\":\"ping\"}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":42}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );

    #[test]
    fn a_tool_stream_becomes_chat_chunks_at_any_split_and_replays_signed_thinking() {
        for size in [1, 7, 4096] {
            let turns = Turns::default();
            let mut transcoder = Transcoder::new(true, turns.clone());
            let mut raw = Vec::new();
            for part in STREAM.as_bytes().chunks(size) {
                raw.extend(transcoder.push(part));
            }
            assert!(crate::inference::response_complete(&raw, true));
            let text = String::from_utf8(raw).unwrap();
            assert!(text.contains(r#""reasoning_content":"hm""#), "{text}");
            assert!(text.contains(r#""finish_reason":"tool_calls""#));
            assert!(text.contains(r#""prompt_tokens":100"#));
            assert!(text.contains(r#""completion_tokens":42"#));
            let next = request(
                &json!({"model":"claude-opus-5-6","max_tokens":1000,"temperature":0.3,"messages":[
                    {"role":"system","content":"Be brief"},
                    {"role":"user","content":"Read it"},
                    {"role":"assistant","content":null,"tool_calls":[{"id":"toolu_1","function":{"name":"read","arguments":"{\"path\":\"é.md\"}"}}]},
                    {"role":"tool","tool_call_id":"toolu_1","content":"hello"},
                    {"role":"user","content":"go on"}],
                    "tools":[{"type":"function","function":{"name":"read","description":"Read","parameters":{"type":"object"}}}],"tool_choice":"required"}),
                Thinking::High,
                &turns,
            );
            assert_eq!(next["messages"].as_array().unwrap().len(), 3);
            assert_eq!(next["messages"][1]["content"][0]["signature"], "SIG");
            assert_eq!(next["messages"][1]["content"][1]["input"]["path"], "é.md");
            assert_eq!(next["messages"][2]["content"][0]["type"], "tool_result");
            assert_eq!(next["messages"][2]["content"][1]["text"], "go on");
            assert_eq!(next["system"][0]["cache_control"]["type"], "ephemeral");
            assert_eq!(next["output_config"]["effort"], "high");
            assert_eq!(next["tools"][0]["input_schema"]["type"], "object");
            assert!(next.get("temperature").is_none() && next.get("tool_choice").is_none());
            let mut plain = next;
            assert!(drop_thinking(&mut plain));
            assert!(!drop_thinking(&mut plain));
        }
    }

    #[test]
    fn non_streaming_refusals_and_errors_are_plain() {
        let mut t = Transcoder::new(false, Turns::default());
        t.push(b"data: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"model\":\"c\",\"usage\":{}}}\n");
        t.push(b"data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"refusal\",\"stop_details\":{\"category\":\"cyber\"}}}\n");
        let out: Value =
            serde_json::from_slice(&t.push(b"data: {\"type\":\"message_stop\"}\n")).unwrap();
        assert_eq!(out["choices"][0]["finish_reason"], "content_filter");
        assert!(
            out["choices"][0]["message"]["content"]
                .as_str()
                .unwrap()
                .contains("declined this request (cyber)")
        );
        let mut t = Transcoder::new(true, Turns::default());
        let out = t.push(b"data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n");
        assert!(!crate::inference::response_complete(&out, true));
        assert!(String::from_utf8(out).unwrap().contains("Overloaded"));
    }

    #[test]
    fn older_models_get_no_adaptive_thinking() {
        assert!(thinking_fields("claude-haiku-4-5", Thinking::High).is_empty());
        assert!(thinking_fields("claude-sonnet-4-5-20250929", Thinking::Low).is_empty());
        for model in ["claude-opus-4-8", "claude-sonnet-5-6", "claude-haiku-5-5"] {
            assert_eq!(
                thinking_fields(model, Thinking::Off)["output_config"]["effort"],
                "low",
                "{model}"
            );
        }
    }
}
