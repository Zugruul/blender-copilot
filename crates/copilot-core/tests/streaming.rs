//! Tests of the API streaming modes: the Anthropic Messages SSE events and
//! the Responses API SSE events (xAI and OpenAI), parsed from mocked SSE
//! bodies. Deltas come in order, the usage comes at the end, an error event
//! in the middle is an error, and Stop ends the stream. A local HTTP server
//! checks that the real transport reads the stream line by line and closes
//! it on Stop. No test uses the network.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use copilot_core::context::ContextSnapshot;
use copilot_core::error::CoreError;
use copilot_core::llm::{HttpReply, HttpTransport, KeySource, LlmChoice, LlmClient, Transport};
use copilot_core::protocol::{dispatch, Dispatch, Response};
use copilot_core::provider::sse::SseParser;
use copilot_core::provider::{
    anthropic::AnthropicClient, responses::ResponsesClient, ChatMessage, ChatRequest, LlmProvider,
    ProviderId, Role,
};
use copilot_core::session::Session;
use serde_json::{json, Value};

const KEY: &str = "test-key-value-123";

/// A fake transport that serves an SSE body line by line through
/// `post_stream`, with an optional pause before each line. It counts the
/// lines the reader took and the body it got.
struct SseTransport {
    status: u16,
    body: String,
    pause: Duration,
    taken: Arc<AtomicUsize>,
    sent: Arc<Mutex<String>>,
}

impl Transport for SseTransport {
    fn post_json(
        &self,
        _url: &str,
        _headers: &[(&'static str, String)],
        body: &str,
    ) -> Result<HttpReply, CoreError> {
        *self.sent.lock().unwrap() = body.to_string();
        Ok(HttpReply {
            status: self.status,
            body: self.body.clone(),
        })
    }

    fn post_stream(
        &self,
        _url: &str,
        _headers: &[(&'static str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str) -> bool,
    ) -> Result<HttpReply, CoreError> {
        *self.sent.lock().unwrap() = body.to_string();
        if !(200..300).contains(&self.status) {
            return Ok(HttpReply {
                status: self.status,
                body: self.body.clone(),
            });
        }
        for line in self.body.lines() {
            thread::sleep(self.pause);
            self.taken.fetch_add(1, Ordering::SeqCst);
            if !on_line(line) {
                break;
            }
        }
        Ok(HttpReply {
            status: self.status,
            body: String::new(),
        })
    }
}

struct Fake {
    transport: Arc<dyn Transport>,
    taken: Arc<AtomicUsize>,
    sent: Arc<Mutex<String>>,
}

fn fake(status: u16, body: &str, pause_ms: u64) -> Fake {
    let taken = Arc::new(AtomicUsize::new(0));
    let sent = Arc::new(Mutex::new(String::new()));
    let transport = SseTransport {
        status,
        body: body.to_string(),
        pause: Duration::from_millis(pause_ms),
        taken: Arc::clone(&taken),
        sent: Arc::clone(&sent),
    };
    Fake {
        transport: Arc::new(transport),
        taken,
        sent,
    }
}

fn key() -> KeySource {
    KeySource::Fixed(Some(KEY.to_string()))
}

fn request(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.to_string(),
        system: "You are a tutor.".to_string(),
        messages: vec![ChatMessage {
            role: Role::User,
            content: "how do I bevel?".to_string(),
        }],
    }
}

/// An SSE body from (event, data) pairs.
fn sse(events: &[(&str, Value)]) -> String {
    events
        .iter()
        .map(|(event, data)| format!("event: {event}\ndata: {data}\n\n"))
        .collect()
}

fn anthropic_events(texts: &[&str]) -> Vec<(&'static str, Value)> {
    let mut events = vec![
        (
            "message_start",
            json!({"type": "message_start", "message": {"id": "m1", "model": "claude-haiku-5-5",
                   "usage": {"input_tokens": 100, "cache_read_input_tokens": 20,
                             "cache_creation_input_tokens": 5, "output_tokens": 1}}}),
        ),
        (
            "content_block_start",
            json!({"type": "content_block_start", "index": 0,
                   "content_block": {"type": "thinking", "thinking": ""}}),
        ),
        (
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 0,
                   "delta": {"type": "thinking_delta", "thinking": "THINKING"}}),
        ),
        ("ping", json!({"type": "ping"})),
        (
            "content_block_start",
            json!({"type": "content_block_start", "index": 1,
                   "content_block": {"type": "text", "text": ""}}),
        ),
    ];
    for text in texts {
        events.push((
            "content_block_delta",
            json!({"type": "content_block_delta", "index": 1,
                   "delta": {"type": "text_delta", "text": text}}),
        ));
    }
    events
}

fn anthropic_end() -> Vec<(&'static str, Value)> {
    vec![
        (
            "content_block_stop",
            json!({"type": "content_block_stop", "index": 1}),
        ),
        (
            "message_delta",
            json!({"type": "message_delta", "delta": {"stop_reason": "end_turn"},
                   "usage": {"output_tokens": 42}}),
        ),
        ("message_stop", json!({"type": "message_stop"})),
    ]
}

fn responses_events(texts: &[&str]) -> Vec<(&'static str, Value)> {
    let mut events = vec![(
        "response.created",
        json!({"type": "response.created", "response": {"id": "r1", "status": "in_progress"}}),
    )];
    for text in texts {
        events.push((
            "response.output_text.delta",
            json!({"type": "response.output_text.delta", "item_id": "i1", "output_index": 0,
                   "content_index": 0, "delta": text}),
        ));
    }
    events
}

fn responses_end(text: &str) -> Vec<(&'static str, Value)> {
    vec![(
        "response.completed",
        json!({"type": "response.completed", "response": {"id": "r1", "status": "completed",
               "output": [{"type": "message", "content": [{"type": "output_text", "text": text}]}],
               "usage": {"input_tokens": 120, "input_tokens_details": {"cached_tokens": 30},
                         "output_tokens": 40, "output_tokens_details": {"reasoning_tokens": 8}}}}),
    )]
}

fn collect(
    client: &dyn LlmProvider,
    model: &str,
    stop_after: Option<usize>,
) -> (
    Result<copilot_core::provider::StreamReply, CoreError>,
    Vec<String>,
) {
    let stop = AtomicBool::new(false);
    let mut deltas = Vec::new();
    let result = client.stream(
        &request(model),
        &mut |d: &str| {
            deltas.push(d.to_string());
            if stop_after == Some(deltas.len()) {
                stop.store(true, Ordering::SeqCst);
            }
        },
        &stop,
    );
    (result, deltas)
}

// -- SSE parser -----------------------------------------------------------------

#[test]
fn the_sse_parser_joins_data_lines_and_skips_comments() {
    let mut parser = SseParser::default();
    let mut events = Vec::new();
    for line in [
        ": a comment",
        "event: message_start",
        "data: {\"a\":",
        "data: 1}",
        "",
        "data: no event name",
        "",
        "data: [DONE]",
        "",
    ] {
        events.extend(parser.push(line));
    }
    assert_eq!(events.len(), 3, "{events:?}");
    assert_eq!(events[0].event, "message_start");
    assert_eq!(events[0].data, "{\"a\":\n1}");
    assert_eq!(events[1].event, "");
    assert_eq!(events[1].data, "no event name");
    assert_eq!(events[2].data, "[DONE]");
}

// -- Anthropic ------------------------------------------------------------------

#[test]
fn anthropic_streams_text_deltas_in_order_with_the_usage_at_the_end() {
    let mut events = anthropic_events(&["Press ", "Ctrl+B. ", "Drag."]);
    events.extend(anthropic_end());
    let f = fake(200, &sse(&events), 0);
    let client = AnthropicClient::new(Arc::clone(&f.transport), key());
    let (result, deltas) = collect(&client, "claude-haiku-5-5", None);
    let reply = result.unwrap();
    assert_eq!(deltas, ["Press ", "Ctrl+B. ", "Drag."], "no thinking text");
    assert_eq!(reply.reply.text, "Press Ctrl+B. Drag.");
    assert!(!reply.stopped);
    assert_eq!(reply.reply.tokens.input, 125);
    assert_eq!(reply.reply.tokens.cached_input, 20);
    assert_eq!(reply.reply.tokens.output, 42);
    let body: Value = serde_json::from_str(&f.sent.lock().unwrap()).unwrap();
    assert_eq!(body["stream"], true);
    assert!(!f.sent.lock().unwrap().contains(KEY));
}

#[test]
fn an_anthropic_error_event_mid_stream_is_an_error() {
    let mut events = anthropic_events(&["Press "]);
    events.push((
        "error",
        json!({"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}),
    ));
    let f = fake(200, &sse(&events), 0);
    let client = AnthropicClient::new(f.transport, key());
    let (result, deltas) = collect(&client, "claude-haiku-5-5", None);
    assert_eq!(deltas, ["Press "]);
    match result {
        Err(CoreError::BadReply(text)) => assert!(text.contains("overloaded_error"), "{text}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_anthropic_refusal_or_a_cut_stream_is_an_error() {
    let mut events = anthropic_events(&["Press "]);
    events.push((
        "message_delta",
        json!({"type": "message_delta", "delta": {"stop_reason": "refusal"},
               "usage": {"output_tokens": 3}}),
    ));
    events.push(("message_stop", json!({"type": "message_stop"})));
    let f = fake(200, &sse(&events), 0);
    let client = AnthropicClient::new(f.transport, key());
    assert!(matches!(
        collect(&client, "claude-haiku-5-5", None).0,
        Err(CoreError::BadReply(_))
    ));
    // No message_stop: the connection ended in the middle.
    let f = fake(200, &sse(&anthropic_events(&["Press "])), 0);
    let client = AnthropicClient::new(f.transport, key());
    match collect(&client, "claude-haiku-5-5", None).0 {
        Err(CoreError::BadReply(text)) => assert!(text.contains("ended early"), "{text}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_anthropic_http_error_streams_nothing() {
    let f = fake(529, r#"{"type":"error"}"#, 0);
    let client = AnthropicClient::new(f.transport, key());
    let (result, deltas) = collect(&client, "claude-haiku-5-5", None);
    assert!(deltas.is_empty());
    assert_eq!(
        result.unwrap_err(),
        CoreError::Http {
            provider: ProviderId::Anthropic,
            status: 529
        }
    );
}

#[test]
fn stop_ends_an_anthropic_stream_and_keeps_the_text_so_far() {
    let mut events = anthropic_events(&["Press ", "Ctrl+B. ", "Drag.", "More.", "Even more."]);
    events.extend(anthropic_end());
    let body = sse(&events);
    let total = body.lines().count();
    let f = fake(200, &body, 0);
    let client = AnthropicClient::new(f.transport, key());
    let (result, deltas) = collect(&client, "claude-haiku-5-5", Some(2));
    let reply = result.unwrap();
    assert!(reply.stopped);
    assert_eq!(deltas, ["Press ", "Ctrl+B. "]);
    assert_eq!(reply.reply.text, "Press Ctrl+B. ");
    assert!(
        f.taken.load(Ordering::SeqCst) < total,
        "the stream was closed"
    );
}

// -- Responses (xAI and OpenAI) -------------------------------------------------

#[test]
fn xai_and_openai_stream_output_text_deltas_with_the_usage_at_the_end() {
    for (provider, model) in [
        (ProviderId::Xai, "grok-4.3"),
        (ProviderId::OpenAi, "gpt-6-luna"),
    ] {
        let mut events = responses_events(&["Press ", "Ctrl+B."]);
        events.extend(responses_end("Press Ctrl+B."));
        let f = fake(200, &sse(&events), 0);
        let client = match provider {
            ProviderId::Xai => ResponsesClient::xai(Arc::clone(&f.transport), key()),
            _ => ResponsesClient::openai(Arc::clone(&f.transport), key()),
        };
        let (result, deltas) = collect(&client, model, None);
        let reply = result.unwrap();
        assert_eq!(deltas, ["Press ", "Ctrl+B."], "{provider}");
        assert_eq!(reply.reply.text, "Press Ctrl+B.");
        assert_eq!(reply.reply.tokens.input, 120);
        assert_eq!(reply.reply.tokens.cached_input, 30);
        assert_eq!(reply.reply.tokens.output, 40);
        assert_eq!(reply.reply.tokens.reasoning, 8);
        let body: Value = serde_json::from_str(&f.sent.lock().unwrap()).unwrap();
        assert_eq!(body["stream"], true, "{provider}");
        assert_eq!(body["store"], false, "{provider}");
    }
}

#[test]
fn a_responses_failure_or_error_event_mid_stream_is_an_error() {
    let failed = (
        "response.failed",
        json!({"type": "response.failed", "response": {"id": "r1", "status": "failed",
               "error": {"code": "server_error", "message": "boom"}}}),
    );
    let error = (
        "error",
        json!({"type": "error", "code": "rate_limit_exceeded", "message": "slow down"}),
    );
    for (event, code) in [(failed, "server_error"), (error, "rate_limit_exceeded")] {
        let mut events = responses_events(&["Press "]);
        events.push(event);
        let f = fake(200, &sse(&events), 0);
        let client = ResponsesClient::openai(f.transport, key());
        let (result, deltas) = collect(&client, "gpt-6-luna", None);
        assert_eq!(deltas, ["Press "]);
        match result {
            Err(CoreError::BadReply(text)) => assert!(text.contains(code), "{text}"),
            other => panic!("{other:?}"),
        }
    }
    // No response.completed: the connection ended in the middle.
    let f = fake(200, &sse(&responses_events(&["Press "])), 0);
    let client = ResponsesClient::xai(f.transport, key());
    assert!(matches!(
        collect(&client, "grok-4.3", None).0,
        Err(CoreError::BadReply(_))
    ));
}

#[test]
fn stop_ends_a_responses_stream() {
    let mut events = responses_events(&["One. ", "Two. ", "Three. ", "Four."]);
    events.extend(responses_end("One. Two. Three. Four."));
    let body = sse(&events);
    let total = body.lines().count();
    let f = fake(200, &body, 0);
    let client = ResponsesClient::xai(f.transport, key());
    let (result, deltas) = collect(&client, "grok-4.3", Some(1));
    let reply = result.unwrap();
    assert!(reply.stopped);
    assert_eq!(deltas, ["One. "]);
    assert_eq!(reply.reply.text, "One. ");
    assert!(f.taken.load(Ordering::SeqCst) < total);
}

// -- The facade -----------------------------------------------------------------

#[test]
fn ask_stream_gives_the_answer_its_cost_and_the_time_to_the_first_delta() {
    let mut events =
        responses_events(&["Press Ctrl+B.\n", "{\"highlight\": {\"kind\": \"none\"}}"]);
    events.extend(responses_end(
        "Press Ctrl+B.\n{\"highlight\": {\"kind\": \"none\"}}",
    ));
    let f = fake(200, &sse(&events), 20);
    let llm = LlmClient::with_transport(f.transport, key());
    let choice = LlmChoice::new(Some("xai"), Some("grok-4.3")).unwrap();
    let mut deltas = String::new();
    let stop = AtomicBool::new(false);
    let started = Instant::now();
    let streamed = llm
        .ask_stream(
            &choice,
            "how do I bevel?",
            &ContextSnapshot::default(),
            &[],
            &mut |d: &str| deltas.push_str(d),
            &stop,
        )
        .unwrap();
    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(streamed.answer.text, "Press Ctrl+B.");
    assert!(
        deltas.contains("highlight"),
        "raw deltas; the core filters them"
    );
    assert!(streamed.answer.cost_usd.is_some());
    let ttft = streamed.ttft_ms.unwrap();
    assert!(ttft > 0.0 && ttft < total_ms, "{ttft} of {total_ms}");
    assert!(!streamed.stopped);
}

// -- The real transport against a local server ------------------------------------

/// A one-shot HTTP/1.1 server: it sends the status line, the headers and
/// `lines` (one write each, `pause` apart), then keeps the connection open
/// for `hold`. Returns its URL and a receiver that gets the request body.
fn serve_once(
    lines: Vec<String>,
    pause: Duration,
    hold: Duration,
) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/stream", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0usize;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = v.trim().parse().unwrap();
            }
            if line == "\r\n" || line.is_empty() {
                break;
            }
        }
        let mut body = vec![0u8; length];
        std::io::Read::read_exact(&mut reader, &mut body).unwrap();
        let _ = tx.send(String::from_utf8_lossy(&body).to_string());
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\
                    Transfer-Encoding: chunked\r\n\r\n";
        if stream.write_all(head.as_bytes()).is_err() {
            return;
        }
        for line in lines {
            let chunk = format!("{line}\n");
            let framed = format!("{:x}\r\n{chunk}\r\n", chunk.len());
            if stream.write_all(framed.as_bytes()).is_err() {
                return;
            }
            let _ = stream.flush();
            thread::sleep(pause);
        }
        thread::sleep(hold);
        let _ = stream.write_all(b"0\r\n\r\n");
    });
    (url, rx)
}

#[test]
fn the_http_transport_reads_the_stream_line_by_line() {
    let lines: Vec<String> = ["event: a", "data: 1", "", "event: b", "data: 2", ""]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (url, body) = serve_once(lines, Duration::from_millis(150), Duration::ZERO);
    let transport = HttpTransport::new();
    let started = Instant::now();
    let mut seen: Vec<(String, f64)> = Vec::new();
    let reply = transport
        .post_stream(
            &url,
            &[("x-test", "v".to_string())],
            "{\"q\":1}",
            &mut |line| {
                seen.push((line.to_string(), started.elapsed().as_secs_f64()));
                true
            },
        )
        .unwrap();
    assert_eq!(reply.status, 200);
    assert_eq!(body.recv().unwrap(), "{\"q\":1}");
    let texts: Vec<&str> = seen.iter().map(|(l, _)| l.as_str()).collect();
    assert_eq!(
        texts,
        ["event: a", "data: 1", "", "event: b", "data: 2", ""]
    );
    // The first line came before the server sent the rest.
    assert!(seen[0].1 < seen[5].1 - 0.3, "{seen:?}");
}

#[test]
fn the_http_transport_closes_the_stream_on_stop() {
    let lines: Vec<String> = ["data: 1", "", "data: 2", ""]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (url, _body) = serve_once(lines, Duration::from_millis(20), Duration::from_secs(10));
    let transport = HttpTransport::new();
    let started = Instant::now();
    let mut count = 0;
    transport
        .post_stream(&url, &[], "{}", &mut |_| {
            count += 1;
            count < 2
        })
        .unwrap();
    assert_eq!(count, 2);
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "{:?}",
        started.elapsed()
    );
}

// -- The session --------------------------------------------------------------------

fn api_session() -> Session {
    Session::new(key()).with_cli_env(copilot_core::backend::cli::CliEnv::none())
}

fn ask_line(id: u64) -> String {
    json!({"type": "ask", "id": id, "v": 2, "question": "zzq what is a good first project",
           "context": {}, "llm": {"provider": "openai", "model": "gpt-6-luna",
                                  "access": "api"}})
    .to_string()
}

fn to_value(r: Response) -> Value {
    serde_json::to_value(r).unwrap()
}

#[test]
fn an_api_ask_streams_answer_deltas_then_the_answer() {
    let mut events = responses_events(&[
        "Make a donut. ",
        "It teaches the basics.\n",
        "{\"highlight\": {\"kind\": \"none\"}}",
    ]);
    events.extend(responses_end(
        "Make a donut. It teaches the basics.\n{\"highlight\": {\"kind\": \"none\"}}",
    ));
    let f = fake(200, &sse(&events), 0);
    let llm = LlmClient::with_transport(f.transport, key());
    let s = api_session();
    let Dispatch::Llm(job) = dispatch(&s, &ask_line(7)) else {
        panic!("expected an LLM job");
    };
    let mut lines = Vec::new();
    s.run_llm(job, &llm, &mut |r| lines.push(to_value(r)));
    let deltas: Vec<&Value> = lines
        .iter()
        .filter(|l| l["type"] == "answer_delta")
        .collect();
    assert!(deltas.len() >= 2, "{lines:?}");
    assert!(deltas
        .iter()
        .all(|d| d["id"] == 7 && d["session"].is_string()));
    let streamed: String = deltas.iter().map(|d| d["text"].as_str().unwrap()).collect();
    assert_eq!(streamed, "Make a donut. It teaches the basics.\n");
    let answer = lines.last().unwrap();
    assert_eq!(answer["type"], "answer");
    assert_eq!(answer["source"], "llm");
    assert_eq!(answer["text"], "Make a donut. It teaches the basics.");
    assert_eq!(answer["usage"]["access"], "api");
    assert_eq!(answer["usage"]["input_tokens"], 120);
    let ttft = answer["usage"]["ttft_ms"].as_f64().unwrap();
    assert!(ttft <= answer["usage"]["latency_ms"].as_f64().unwrap());
}

#[test]
fn stop_ends_a_streaming_api_ask_and_keeps_the_partial_text() {
    let texts: Vec<String> = (0..40).map(|i| format!("Part {i}. ")).collect();
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let mut events = responses_events(&refs);
    events.extend(responses_end(&texts.concat()));
    let f = fake(200, &sse(&events), 15);
    let llm = Arc::new(LlmClient::with_transport(f.transport, key()));
    let s = Arc::new(api_session());
    let Dispatch::Llm(job) = dispatch(&s, &ask_line(9)) else {
        panic!("expected an LLM job");
    };
    let (tx, rx) = mpsc::channel();
    let worker = {
        let s = Arc::clone(&s);
        let llm = Arc::clone(&llm);
        thread::spawn(move || s.run_llm(job, &llm, &mut |r| tx.send(to_value(r)).unwrap()))
    };
    let first = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(first["type"], "answer_delta");
    let stop = dispatch(&s, r#"{"type":"stop","id":20,"ask":9}"#);
    let Dispatch::Reply(stopping) = stop else {
        panic!("{stop:?}");
    };
    assert_eq!(to_value(stopping)["found"], true);
    let answer = loop {
        let line = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        if line["type"] == "answer" {
            break line;
        }
    };
    worker.join().unwrap();
    assert_eq!(answer["stopped"], true, "{answer}");
    assert!(
        answer["text"].as_str().unwrap().starts_with("Part 0."),
        "{answer}"
    );
    assert!(
        !answer["text"].as_str().unwrap().contains("Part 39"),
        "{answer}"
    );
    assert!(f.taken.load(Ordering::SeqCst) < 40);
    let sessions = to_value(match dispatch(&s, r#"{"type":"session_list","id":21}"#) {
        Dispatch::Reply(r) => r,
        other => panic!("{other:?}"),
    });
    assert_eq!(
        sessions["sessions"][0]["turns"], 1,
        "the stopped turn is stored"
    );
}

#[test]
fn stop_reaches_an_api_ask_before_its_worker_starts() {
    let mut events = responses_events(&["One. ", "Two."]);
    events.extend(responses_end("One. Two."));
    let f = fake(200, &sse(&events), 0);
    let llm = LlmClient::with_transport(f.transport, key());
    let s = api_session();
    let Dispatch::Llm(job) = dispatch(&s, &ask_line(5)) else {
        panic!("expected an LLM job");
    };
    let stop = dispatch(&s, r#"{"type":"stop","id":6,"ask":5}"#);
    let Dispatch::Reply(stopping) = stop else {
        panic!("{stop:?}");
    };
    assert_eq!(to_value(stopping)["found"], true);
    let mut lines = Vec::new();
    s.run_llm(job, &llm, &mut |r| lines.push(to_value(r)));
    let answer = lines.last().unwrap();
    assert_eq!(answer["stopped"], true, "{answer}");
    assert!(
        !lines.iter().any(|l| l["type"] == "answer_delta"),
        "{lines:?}"
    );
}
