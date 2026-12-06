//! Tests for the LLM providers: xAI, Anthropic and OpenAI behind one trait.
//!
//! No test uses the network: a fake transport records each request and
//! returns a canned reply. Key values are fixed test strings; tests check
//! that a key is sent in the right header and never appears in a body, an
//! error text or a Debug string.

use std::sync::{Arc, Mutex};

use copilot_core::accounting::{cost_usd, price_for, TokenCounts};
use copilot_core::context::ContextSnapshot;
use copilot_core::error::CoreError;
use copilot_core::llm::{HttpReply, KeySource, LlmChoice, LlmClient, Transport};
use copilot_core::memory::Turn;
use copilot_core::provider::{
    anthropic::AnthropicClient, responses::ResponsesClient, ChatMessage, ChatRequest, LlmProvider,
    ProviderId, Role,
};
use serde_json::Value;

const KEY: &str = "test-key-value-123";

#[derive(Debug, Default)]
struct Seen {
    url: String,
    headers: Vec<(String, String)>,
    body: String,
    calls: usize,
}

struct FakeTransport {
    seen: Arc<Mutex<Seen>>,
    reply: Result<HttpReply, CoreError>,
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
        seen.headers = headers
            .iter()
            .map(|(n, v)| (n.to_string(), v.clone()))
            .collect();
        seen.body = body.to_string();
        seen.calls += 1;
        self.reply.clone()
    }
}

fn fake(reply: Result<HttpReply, CoreError>) -> (Arc<dyn Transport>, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let transport = FakeTransport {
        seen: Arc::clone(&seen),
        reply,
    };
    (Arc::new(transport), seen)
}

fn ok(body: &str) -> Result<HttpReply, CoreError> {
    Ok(HttpReply {
        status: 200,
        body: body.to_string(),
    })
}

fn status(code: u16) -> Result<HttpReply, CoreError> {
    Ok(HttpReply {
        status: code,
        body: "{}".to_string(),
    })
}

fn key() -> KeySource {
    KeySource::Fixed(Some(KEY.to_string()))
}

fn request(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.to_string(),
        system: "SYSTEM".to_string(),
        messages: vec![
            ChatMessage {
                role: Role::User,
                content: "first question".to_string(),
            },
            ChatMessage {
                role: Role::Assistant,
                content: "first answer".to_string(),
            },
            ChatMessage {
                role: Role::User,
                content: "second question".to_string(),
            },
        ],
    }
}

fn header<'a>(seen: &'a Seen, name: &str) -> Option<&'a str> {
    seen.headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

const RESPONSES_REPLY: &str = r#"{"output":[{"type":"reasoning"},{"type":"message","content":[
    {"type":"output_text","text":"Press E.\n{\"highlight\":{\"kind\":\"key\",\"keys\":[\"E\"]}}"}]}],
    "usage":{"input_tokens":1000,"output_tokens":200,
    "input_tokens_details":{"cached_tokens":400},"output_tokens_details":{"reasoning_tokens":50}}}"#;

const ANTHROPIC_REPLY: &str = r#"{"id":"msg_1","type":"message","role":"assistant",
    "content":[{"type":"thinking","thinking":""},{"type":"text","text":"Press E."}],
    "stop_reason":"end_turn","usage":{"input_tokens":600,"output_tokens":200,
    "cache_read_input_tokens":400,"cache_creation_input_tokens":0}}"#;

// -- Provider ids ----------------------------------------------------------------

#[test]
fn provider_ids_name_their_env_var_default_model_and_models() {
    let table = [
        (ProviderId::Xai, "xai", "XAI_API_KEY", "grok-4.3"),
        (
            ProviderId::Anthropic,
            "anthropic",
            "ANTHROPIC_API_KEY",
            "claude-haiku-5-5",
        ),
        (ProviderId::OpenAi, "openai", "OPENAI_API_KEY", "gpt-6-luna"),
    ];
    assert_eq!(ProviderId::ALL.len(), 3);
    for (id, name, env, model) in table {
        assert_eq!(id.as_str(), name);
        assert_eq!(ProviderId::parse(name), Some(id));
        assert_eq!(id.env_var(), env);
        assert_eq!(id.default_model(), model);
        assert!(id.models().contains(&model), "{name}");
        for m in id.models() {
            assert!(price_for(id, m).is_some(), "{name} {m} has no price");
        }
    }
    assert_eq!(ProviderId::parse("gemini"), None);
    assert!(ProviderId::Anthropic
        .models()
        .contains(&"claude-sonnet-5-5"));
    assert!(ProviderId::Anthropic.models().contains(&"claude-opus-5-5"));
}

// -- xAI and OpenAI (Responses API) ----------------------------------------------

#[test]
fn xai_and_openai_post_a_responses_request_with_store_false() {
    for (client_of, url, model) in [
        (
            ResponsesClient::xai as fn(Arc<dyn Transport>, KeySource) -> ResponsesClient,
            "https://api.x.ai/v1/responses",
            "grok-4.3",
        ),
        (
            ResponsesClient::openai,
            "https://api.openai.com/v1/responses",
            "gpt-6-luna",
        ),
    ] {
        let (transport, seen) = fake(ok(RESPONSES_REPLY));
        let client = client_of(transport, key());
        client.complete(&request(model)).unwrap();
        let seen = seen.lock().unwrap();
        assert_eq!(seen.url, url);
        let auth = header(&seen, "Authorization").expect("no Authorization header");
        assert!(auth.starts_with("Bearer ") && auth.len() > 7);
        let body: Value = serde_json::from_str(&seen.body).unwrap();
        assert_eq!(body["model"], model);
        assert_eq!(body["store"], false);
        let roles: Vec<&str> = body["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(body["input"][0]["content"], "SYSTEM");
        assert!(!seen.body.contains(KEY), "the key is in the body");
    }
}

#[test]
fn a_responses_reply_gives_text_and_token_counts() {
    let (transport, _seen) = fake(ok(RESPONSES_REPLY));
    let reply = ResponsesClient::openai(transport, key())
        .complete(&request("gpt-6-luna"))
        .unwrap();
    assert!(reply.text.starts_with("Press E."));
    assert_eq!(
        reply.tokens,
        TokenCounts {
            input: 1000,
            cached_input: 400,
            output: 200,
            reasoning: 50,
        }
    );
}

// -- Anthropic (Messages API) ----------------------------------------------------

#[test]
fn anthropic_posts_a_messages_request_with_a_top_level_system_field() {
    let (transport, seen) = fake(ok(ANTHROPIC_REPLY));
    let client = AnthropicClient::new(transport, key());
    client.complete(&request("claude-haiku-5-5")).unwrap();
    let seen = seen.lock().unwrap();
    assert_eq!(seen.url, "https://api.anthropic.com/v1/messages");
    assert!(header(&seen, "x-api-key").is_some_and(|v| !v.is_empty()));
    assert_eq!(header(&seen, "anthropic-version"), Some("2026-10-21"));
    assert_eq!(header(&seen, "Authorization"), None);
    let body: Value = serde_json::from_str(&seen.body).unwrap();
    assert_eq!(body["model"], "claude-haiku-5-5");
    assert_eq!(body["system"], "SYSTEM");
    assert!(body["max_tokens"].as_u64().unwrap() >= 1024);
    assert_eq!(body["output_config"]["effort"], "low");
    let roles: Vec<&str> = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "user"], "no system message");
    for removed in ["temperature", "top_p", "top_k", "thinking"] {
        assert!(body.get(removed).is_none(), "{removed} must not be sent");
    }
    assert!(!seen.body.contains(KEY));
}

#[test]
fn anthropic_sonnet_and_opus_ask_for_the_server_side_fallback() {
    for (model, fallback) in [
        ("claude-sonnet-5-5", true),
        ("claude-opus-5-5", true),
        ("claude-haiku-5-5", false),
    ] {
        let (transport, seen) = fake(ok(ANTHROPIC_REPLY));
        AnthropicClient::new(transport, key())
            .complete(&request(model))
            .unwrap();
        let seen = seen.lock().unwrap();
        let body: Value = serde_json::from_str(&seen.body).unwrap();
        assert_eq!(body.get("fallbacks").is_some(), fallback, "{model}");
        assert_eq!(
            header(&seen, "anthropic-beta") == Some("server-side-fallback-2026-07-01"),
            fallback,
            "{model}"
        );
    }
}

#[test]
fn an_anthropic_reply_gives_text_and_counts_cache_reads_as_input() {
    let (transport, _seen) = fake(ok(ANTHROPIC_REPLY));
    let reply = AnthropicClient::new(transport, key())
        .complete(&request("claude-haiku-5-5"))
        .unwrap();
    assert_eq!(reply.text, "Press E.");
    assert_eq!(
        reply.tokens,
        TokenCounts {
            input: 1000,
            cached_input: 400,
            output: 200,
            reasoning: 0,
        }
    );
}

#[test]
fn an_anthropic_refusal_is_a_bad_reply() {
    let body =
        r#"{"content":[],"stop_reason":"refusal","usage":{"input_tokens":5,"output_tokens":0}}"#;
    let (transport, _seen) = fake(ok(body));
    let err = AnthropicClient::new(transport, key())
        .complete(&request("claude-haiku-5-5"))
        .unwrap_err();
    assert!(
        matches!(err, CoreError::BadReply(ref d) if d.contains("declined")),
        "{err:?}"
    );
}

// -- Errors shared by all clients ------------------------------------------------

fn all_clients(reply: Result<HttpReply, CoreError>, keys: KeySource) -> Vec<Box<dyn LlmProvider>> {
    let (t1, _) = fake(reply.clone());
    let (t2, _) = fake(reply.clone());
    let (t3, _) = fake(reply);
    vec![
        Box::new(ResponsesClient::xai(t1, keys.clone())),
        Box::new(AnthropicClient::new(t2, keys.clone())),
        Box::new(ResponsesClient::openai(t3, keys)),
    ]
}

#[test]
fn http_errors_timeouts_and_bad_json_map_to_core_errors_for_every_provider() {
    for code in [401, 429, 503] {
        for client in all_clients(status(code), key()) {
            let id = client.id();
            let err = client.complete(&request(id.default_model())).unwrap_err();
            assert_eq!(
                err,
                CoreError::Http {
                    provider: id,
                    status: code
                }
            );
            assert!(err.to_string().starts_with(id.label()), "{err}");
            if code == 401 {
                assert!(err.to_string().contains(id.env_var()), "{err}");
            }
        }
    }
    for client in all_clients(Err(CoreError::Timeout), key()) {
        let model = client.id().default_model();
        assert_eq!(
            client.complete(&request(model)).unwrap_err(),
            CoreError::Timeout
        );
    }
    for client in all_clients(ok("not json"), key()) {
        let model = client.id().default_model();
        let err = client.complete(&request(model)).unwrap_err();
        assert!(
            matches!(err, CoreError::BadReply(_)),
            "{:?}: {err:?}",
            client.id()
        );
    }
}

#[test]
fn a_missing_key_names_the_provider_and_its_env_var_and_sends_nothing() {
    for client in all_clients(ok("{}"), KeySource::Fixed(None)) {
        let id = client.id();
        let err = client.complete(&request(id.default_model())).unwrap_err();
        assert_eq!(err, CoreError::MissingApiKey(id));
        let text = err.to_string();
        assert!(text.contains(id.label()), "{text}");
        assert!(text.contains(id.env_var()), "{text}");
        assert!(text.contains(&format!("setx {}", id.env_var())), "{text}");
        assert!(text.contains("Shortcut answers still work"), "{text}");
        assert_eq!(err.code(), "missing_key");
    }
}

#[test]
fn debug_strings_never_show_a_key() {
    for client in all_clients(ok("{}"), key()) {
        let debug = format!("{client:?}");
        assert!(!debug.contains(KEY), "{debug}");
    }
    assert!(!format!("{:?}", key()).contains(KEY));
    let (transport, _) = fake(ok("{}"));
    let llm = LlmClient::with_transport(transport, key());
    assert!(!format!("{llm:?}").contains(KEY));
}

// -- Prices and the facade -------------------------------------------------------

#[test]
fn usage_gives_the_cost_per_provider_and_model() {
    let tokens = TokenCounts {
        input: 1_000_000,
        cached_input: 0,
        output: 1_000_000,
        reasoning: 0,
    };
    let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
    assert!(close(
        cost_usd(ProviderId::Xai, "grok-4.3", &tokens).unwrap(),
        1.25 + 2.50
    ));
    assert!(close(
        cost_usd(ProviderId::Anthropic, "claude-haiku-5-5", &tokens).unwrap(),
        0.10 + 0.50
    ));
    assert!(close(
        cost_usd(ProviderId::Anthropic, "claude-sonnet-5-5", &tokens).unwrap(),
        2.0 + 10.0
    ));
    assert!(close(
        cost_usd(ProviderId::OpenAi, "gpt-6-luna", &tokens).unwrap(),
        0.10 + 0.50
    ));
    assert_eq!(cost_usd(ProviderId::OpenAi, "grok-4.3", &tokens), None);
    let cached = TokenCounts {
        cached_input: 1_000_000,
        output: 0,
        ..tokens
    };
    assert!(close(
        cost_usd(ProviderId::OpenAi, "gpt-6-luna", &cached).unwrap(),
        0.01
    ));
}

#[test]
fn the_facade_asks_the_chosen_provider_with_the_system_prompt_history_and_context() {
    let (transport, seen) = fake(ok(ANTHROPIC_REPLY));
    let llm = LlmClient::with_transport(transport, key());
    let history = [Turn {
        question: "how do I bevel".to_string(),
        answer: "Ctrl+B".to_string(),
    }];
    let choice = LlmChoice {
        provider: ProviderId::Anthropic,
        model: "claude-haiku-5-5".to_string(),
    };
    let answer = llm
        .ask(&choice, "why?", &ContextSnapshot::default(), &history)
        .unwrap();
    assert_eq!(answer.provider, ProviderId::Anthropic);
    assert_eq!(answer.model, "claude-haiku-5-5");
    assert!(answer.cost_usd.unwrap() > 0.0);
    let seen = seen.lock().unwrap();
    assert_eq!(seen.url, "https://api.anthropic.com/v1/messages");
    let body: Value = serde_json::from_str(&seen.body).unwrap();
    assert!(body["system"].as_str().unwrap().contains("Blender"));
    assert_eq!(body["messages"][0]["content"], "how do I bevel");
    assert_eq!(body["messages"][1]["content"], "Ctrl+B");
    let last = body["messages"][2]["content"].as_str().unwrap();
    assert!(
        last.starts_with("Context: ") && last.ends_with("Question: why?"),
        "{last}"
    );
}

#[test]
fn llm_choice_reads_the_provider_and_model_with_defaults() {
    let anthropic = LlmChoice::new(Some("anthropic"), None).unwrap();
    assert_eq!(anthropic.model, "claude-haiku-5-5");
    let opus = LlmChoice::new(Some("anthropic"), Some("claude-opus-5-5")).unwrap();
    assert_eq!(opus.model, "claude-opus-5-5");
    assert!(LlmChoice::new(Some("gemini"), None).is_err());
    assert!(LlmChoice::new(Some("openai"), Some("")).unwrap().model == "gpt-6-luna");
    assert!(LlmChoice::new(Some("openai"), Some(&"x".repeat(65))).is_err());
}
