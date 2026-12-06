//! Tests for the LLM facade with the xAI provider, with a fake transport (no
//! network). The other providers are in `providers.rs`.

use std::sync::{Arc, Mutex};

use copilot_core::context::{ContextSnapshot, Mode};
use copilot_core::error::CoreError;
use copilot_core::highlight::Highlight;
use copilot_core::llm::{
    parse_reply, split_highlight, HttpReply, KeySource, LlmAnswer, LlmChoice, LlmClient, Transport,
    XAI_RESPONSES_URL,
};
use copilot_core::memory::Turn;
use copilot_core::provider::ProviderId;

#[derive(Default)]
struct Seen {
    url: String,
    key: String,
    body: String,
    calls: usize,
}

struct FakeTransport {
    reply: Result<HttpReply, CoreError>,
    seen: Arc<Mutex<Seen>>,
}

impl Transport for FakeTransport {
    fn post_json(
        &self,
        url: &str,
        headers: &[(&'static str, String)],
        body: &str,
    ) -> Result<HttpReply, CoreError> {
        let mut seen = self.seen.lock().unwrap();
        seen.url = url.to_string();
        seen.key = headers
            .iter()
            .find(|(name, _)| *name == "Authorization")
            .and_then(|(_, value)| value.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_string();
        seen.body = body.to_string();
        seen.calls += 1;
        self.reply.clone()
    }
}

const OK_BODY: &str = r#"{
  "id": "resp_1",
  "output": [
    {"type": "reasoning", "encrypted_content": "xyz"},
    {"type": "message", "role": "assistant", "content": [
      {"type": "output_text", "text": "Open the Properties editor.\nClick the wrench tab.\n{\"highlight\": {\"kind\": \"properties_tab\", \"tab\": \"MODIFIER\"}}"}
    ]}
  ],
  "usage": {
    "input_tokens": 1000,
    "input_tokens_details": {"cached_tokens": 0},
    "output_tokens": 250,
    "output_tokens_details": {"reasoning_tokens": 40}
  }
}"#;

fn make_client(
    reply: Result<HttpReply, CoreError>,
    key: Option<&str>,
) -> (LlmClient, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let transport = FakeTransport {
        reply,
        seen: Arc::clone(&seen),
    };
    let client = LlmClient::with_transport(
        Arc::new(transport),
        KeySource::Fixed(key.map(str::to_string)),
    );
    (client, seen)
}

fn xai() -> LlmChoice {
    LlmChoice {
        provider: ProviderId::Xai,
        model: "grok-4.3".to_string(),
    }
}

/// Asks xAI (grok-4.3) without history.
fn ask(
    client: &LlmClient,
    question: &str,
    context: &ContextSnapshot,
) -> Result<LlmAnswer, CoreError> {
    client.ask(&xai(), question, context, &[])
}

fn ok(body: &str) -> Result<HttpReply, CoreError> {
    Ok(HttpReply {
        status: 200,
        body: body.to_string(),
    })
}

fn snapshot() -> ContextSnapshot {
    ContextSnapshot {
        mode: Mode::Object,
        selected_count: 1,
        ..ContextSnapshot::default()
    }
}

#[test]
fn missing_key_gives_the_plan_message_and_no_call() {
    let (client, seen) = make_client(ok(OK_BODY), None);
    let err = ask(&client, "what is a modifier?", &snapshot()).unwrap_err();
    assert_eq!(err, CoreError::MissingApiKey(ProviderId::Xai));
    assert_eq!(err.code(), "missing_key");
    assert!(err
        .to_string()
        .contains("set XAI_API_KEY to enable open questions. Shortcut answers still work."));
    assert_eq!(seen.lock().unwrap().calls, 0);

    let (client, _) = client_with_empty_key();
    assert_eq!(
        ask(&client, "q", &snapshot()).unwrap_err(),
        CoreError::MissingApiKey(ProviderId::Xai)
    );
}

fn client_with_empty_key() -> (LlmClient, Arc<Mutex<Seen>>) {
    make_client(ok(OK_BODY), Some(""))
}

#[test]
fn request_goes_to_the_responses_api_with_store_false() {
    let (client, seen) = make_client(ok(OK_BODY), Some("secret-key-123"));
    ask(&client, "what is a modifier?", &snapshot()).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.url, XAI_RESPONSES_URL);
    assert_eq!(XAI_RESPONSES_URL, "https://api.x.ai/v1/responses");
    assert_eq!(seen.key, "secret-key-123");
    let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
    assert_eq!(body["model"], "grok-4.3");
    assert_eq!(body["store"], false);
    let input = body["input"].as_array().unwrap();
    assert_eq!(input[0]["role"], "system");
    assert_eq!(input[1]["role"], "user");
    let user = input[1]["content"].as_str().unwrap();
    assert!(user.contains("what is a modifier?"));
    assert!(user.contains("\"mode\":\"OBJECT\""), "{user}");
    // The key never goes into the body.
    assert!(!seen.body.contains("secret-key-123"));
}

#[test]
fn reply_is_parsed_into_text_highlight_and_usage() {
    let (client, _) = make_client(ok(OK_BODY), Some("k"));
    let answer = ask(&client, "q", &snapshot()).unwrap();
    assert_eq!(
        answer.text,
        "Open the Properties editor.\nClick the wrench tab."
    );
    assert_eq!(
        answer.highlight,
        Highlight::PropertiesTab {
            tab: "MODIFIER".into()
        }
    );
    assert_eq!(answer.tokens.input, 1000);
    assert_eq!(answer.tokens.output, 250);
    assert_eq!(answer.tokens.reasoning, 40);
    assert_eq!(answer.model, "grok-4.3");
    let cost = answer.cost_usd.unwrap();
    assert!((cost - 0.001_875).abs() < 1e-9, "{cost}");
}

#[test]
fn http_errors_map_to_plan_messages() {
    for (status, text) in [
        (401, "xAI (Grok) API error 401: check XAI_API_KEY"),
        (429, "xAI (Grok) API error 429: rate limit, wait and retry"),
        (503, "xAI (Grok) API error 503: service error"),
    ] {
        let reply = Ok(HttpReply {
            status,
            body: "{}".into(),
        });
        let (client, _) = make_client(reply, Some("k"));
        let err = ask(&client, "q", &snapshot()).unwrap_err();
        assert_eq!(
            err,
            CoreError::Http {
                provider: ProviderId::Xai,
                status
            }
        );
        assert_eq!(err.code(), "http");
        assert_eq!(err.to_string(), text);
    }
}

#[test]
fn transport_errors_pass_through() {
    let (client, _) = make_client(Err(CoreError::Timeout), Some("k"));
    let err = ask(&client, "q", &snapshot()).unwrap_err();
    assert_eq!(err.code(), "timeout");
    assert_eq!(
        err.to_string(),
        "Timeout after 20 s: the LLM provider did not answer. Shortcut answers still work."
    );
    let (client, _) = make_client(Err(CoreError::Network("dns".into())), Some("k"));
    let err = ask(&client, "q", &snapshot()).unwrap_err();
    assert_eq!(err.code(), "network");
    assert!(err
        .to_string()
        .starts_with("No network: cannot reach the LLM provider"));
}

#[test]
fn a_reply_without_text_is_a_bad_reply() {
    let err = parse_reply(r#"{"output": []}"#, "grok-4.3").unwrap_err();
    assert_eq!(err.code(), "bad_reply");
    let err = parse_reply("not json", "grok-4.3").unwrap_err();
    assert_eq!(err.code(), "bad_reply");
}

#[test]
fn a_reply_without_highlight_line_keeps_the_text() {
    let body =
        r#"{"output_text": "Just press E.", "usage": {"input_tokens": 1, "output_tokens": 2}}"#;
    let answer = parse_reply(body, "grok-4.3").unwrap();
    assert_eq!(answer.text, "Just press E.");
    assert_eq!(answer.highlight, Highlight::None);
}

#[test]
fn split_highlight_handles_fences_and_bad_lines() {
    let (text, h) = split_highlight(
        "Press E.\n```json\n{\"highlight\": {\"kind\": \"key\", \"keys\": [\"E\"]}}\n```",
    );
    assert_eq!(text, "Press E.");
    assert_eq!(
        h,
        Highlight::Key {
            keys: vec!["E".into()]
        }
    );
    let (text, h) = split_highlight("Press E.\n{\"highlight\": {\"kind\": \"spaceship\"}}");
    // Protocol 2: a line with an unknown kind is removed; the highlight is none.
    assert_eq!(text, "Press E.");
    assert_eq!(h, Highlight::None);
}

#[test]
fn debug_output_never_shows_the_key() {
    let (client, _) = make_client(ok(OK_BODY), Some("secret-key-123"));
    let shown = format!("{client:?}");
    assert!(!shown.contains("secret-key-123"), "{shown}");
    assert!(shown.contains("redacted"), "{shown}");
}

#[test]
fn history_goes_before_the_question_in_order() {
    let (client, seen) = make_client(ok(OK_BODY), Some("secret-key-123"));
    let history = vec![
        Turn {
            question: "first q".into(),
            answer: "first a".into(),
        },
        Turn {
            question: "second q".into(),
            answer: "second a".into(),
        },
    ];
    let mut context = snapshot();
    context.op_seq = 77;
    client.ask(&xai(), "and then?", &context, &history).unwrap();
    let seen = seen.lock().unwrap();
    let body: serde_json::Value = serde_json::from_str(&seen.body).unwrap();
    let input = body["input"].as_array().unwrap();
    let roles: Vec<&str> = input.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(
        roles,
        ["system", "user", "assistant", "user", "assistant", "user"]
    );
    assert_eq!(input[1]["content"], "first q");
    assert_eq!(input[2]["content"], "first a");
    assert_eq!(input[3]["content"], "second q");
    assert_eq!(input[4]["content"], "second a");
    let last = input[5]["content"].as_str().unwrap();
    assert!(last.contains("and then?"));
    assert!(last.contains("Context:"));
    // The LLM gets the compact snapshot: no op_seq.
    assert!(!last.contains("op_seq"), "{last}");
    assert_eq!(body["store"], false);
    assert!(!seen.body.contains("secret-key-123"));
}

#[test]
fn has_key_reads_presence_only() {
    assert!(KeySource::Fixed(Some("k".into())).has_key(ProviderId::Xai));
    assert!(!KeySource::Fixed(Some("  ".into())).has_key(ProviderId::Xai));
    assert!(!KeySource::Fixed(None).has_key(ProviderId::Anthropic));
}

#[test]
fn region_highlights_parse_with_and_without_keys() {
    let (text, h) = split_highlight(
        "Use the toolbar.\n{\"highlight\": {\"kind\": \"region\", \"area_type\": \"VIEW_3D\", \"region_type\": \"TOOLS\", \"keys\": [\"E\"]}}",
    );
    assert_eq!(text, "Use the toolbar.");
    assert_eq!(
        h,
        Highlight::Region {
            area_type: "VIEW_3D".into(),
            region_type: "TOOLS".into(),
            keys: vec!["E".into()],
        }
    );
    let (_, h) = split_highlight(
        "x\n{\"highlight\": {\"kind\": \"region\", \"area_type\": \"VIEW_3D\", \"region_type\": \"HEADER\"}}",
    );
    assert_eq!(
        h,
        Highlight::Region {
            area_type: "VIEW_3D".into(),
            region_type: "HEADER".into(),
            keys: vec![],
        }
    );
    let (_, h) = split_highlight("x\n{\"highlight\": {\"kind\": \"hover_area\"}}");
    assert_eq!(h, Highlight::HoverArea);
}

#[test]
fn a_bad_region_type_or_an_unknown_kind_gives_none() {
    let (text, h) = split_highlight(
        "Look here.\n{\"highlight\": {\"kind\": \"region\", \"area_type\": \"VIEW_3D\", \"region_type\": \"BOGUS\"}}",
    );
    assert_eq!(text, "Look here.");
    assert_eq!(h, Highlight::None);
    let (text, h) = split_highlight("Look here.\n{\"highlight\": {\"kind\": \"sparkle\"}}");
    assert_eq!(text, "Look here.");
    assert_eq!(h, Highlight::None);
}

#[test]
fn the_missing_key_text_tells_windows_users_how_to_set_it() {
    let text = CoreError::MissingApiKey(ProviderId::Xai).to_string();
    assert!(
        text.starts_with(
            "No API key for xAI (Grok): set XAI_API_KEY to enable open questions. Shortcut \
             answers still work."
        ),
        "{text}"
    );
    assert!(
        text.contains("On Windows: setx XAI_API_KEY \"<key>\", then restart Blender."),
        "{text}"
    );
}

#[test]
fn the_system_prompt_names_the_new_highlight_kinds_and_steps() {
    let body = copilot_core::llm::build_request_body("m", "q", &snapshot(), &[]).unwrap();
    for needle in ["\\\"kind\\\":\\\"region\\\"", "hover_area", "\\\"steps\\\""] {
        assert!(body.contains(needle), "missing {needle}");
    }
}

#[test]
fn a_blank_turn_never_becomes_an_empty_provider_message() {
    let history = vec![
        Turn {
            question: "  ".into(),
            answer: "an answer".into(),
        },
        Turn {
            question: "q".into(),
            answer: "".into(),
        },
        Turn {
            question: "kept q".into(),
            answer: "kept a".into(),
        },
    ];
    let request = copilot_core::llm::chat_request("grok-4.3", "now?", &snapshot(), &history);
    assert!(
        request
            .messages
            .iter()
            .all(|m| !m.content.trim().is_empty()),
        "{:?}",
        request
            .messages
            .iter()
            .map(|m| &m.content)
            .collect::<Vec<_>>()
    );
    assert_eq!(request.messages.len(), 3);
    assert_eq!(request.messages[0].content, "kept q");
}
