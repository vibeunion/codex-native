use super::{
    is_non_retryable_provider_error, request_headers, request_url, LlmClient, RequestTimeouts,
};
use cnx_protocol::types::{
    AgentEvent, ImageAttachment, Message, ModelConfig, ReasoningEffort, ReasoningSummaryMode,
};
use reqwest::header::AUTHORIZATION;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::JoinHandle,
};

#[derive(Clone, Copy, PartialEq)]
enum Stall {
    Headers,
    Body,
    Heartbeats,
    ErrorBodyHeartbeats,
}

struct StalledServer {
    base: String,
    closed: oneshot::Receiver<()>,
    task: JoinHandle<()>,
}

impl Drop for StalledServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl StalledServer {
    async fn start(stall: Stall) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let (closed_tx, closed) = oneshot::channel();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            read_request(&mut socket).await;
            if stall == Stall::ErrorBodyHeartbeats {
                socket
                    .write_all(b"HTTP/1.1 429 Too Many Requests\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            } else if stall != Stall::Headers {
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n").await.unwrap();
            }
            await_disconnect(&mut socket, stall).await;
            let _ = closed_tx.send(());
        });
        Self { base, closed, task }
    }
}

async fn read_request(socket: &mut TcpStream) {
    let mut request = Vec::new();
    loop {
        let mut chunk = [0; 4096];
        let count = socket.read(&mut chunk).await.unwrap();
        assert!(count > 0);
        request.extend_from_slice(&chunk[..count]);
        if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..end]).to_lowercase();
            let size: usize = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .unwrap()
                .trim()
                .parse()
                .unwrap();
            if request.len() >= end + 4 + size {
                return;
            }
        }
    }
}

async fn await_disconnect(socket: &mut TcpStream, stall: Stall) {
    let mut interval = tokio::time::interval(Duration::from_millis(10));
    let mut byte = [0; 1];
    loop {
        tokio::select! {
            read = socket.read(&mut byte) => {
                if read.is_err() || read.unwrap() == 0 {
                    return;
                }
            }
            _ = interval.tick(), if matches!(stall, Stall::Heartbeats | Stall::ErrorBodyHeartbeats) => {
                if socket.write_all(b": heartbeat\n\n").await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn assert_stall_is_cancelled(stall: Stall, timeouts: RequestTimeouts, expected: &str) {
    let mut server = StalledServer::start(stall).await;
    let config = ModelConfig {
        api_base: Some(server.base.clone()),
        api_key: None,
        ..Default::default()
    };
    let (tx, mut rx) = mpsc::channel(16);
    let response = tokio::time::timeout(
        Duration::from_secs(3),
        LlmClient::with_timeouts(timeouts).stream_chat(&config, &[Message::user("test")], None, tx),
    )
    .await
    .expect("client did not enforce its deadline");
    let error = response.unwrap_err();
    assert!(error.to_string().contains(expected), "{error:#}");
    let mut partial = false;
    let mut http_failure = false;
    while let Some(event) = rx.recv().await {
        assert!(!matches!(event, AgentEvent::Completed { .. }));
        match event {
            AgentEvent::TextDelta(text) => partial |= text == "partial",
            AgentEvent::Error(error) => http_failure |= error.contains("429"),
            _ => {}
        }
    }
    assert_eq!(partial, matches!(stall, Stall::Body | Stall::Heartbeats));
    assert_eq!(http_failure, stall == Stall::ErrorBodyHeartbeats);
    tokio::time::timeout(Duration::from_secs(1), &mut server.closed)
        .await
        .expect("timed-out request left the connection open")
        .unwrap();
}

#[tokio::test]
async fn response_headers_have_an_independent_deadline() {
    assert_stall_is_cancelled(
        Stall::Headers,
        RequestTimeouts {
            total: Duration::from_secs(2),
            headers: Duration::from_millis(200),
            idle: Duration::from_secs(1),
        },
        "response headers timed out",
    )
    .await;
}

#[tokio::test]
async fn stalled_body_retains_partial_output_and_closes_the_connection() {
    assert_stall_is_cancelled(
        Stall::Body,
        RequestTimeouts {
            total: Duration::from_secs(2),
            headers: Duration::from_secs(1),
            idle: Duration::from_millis(200),
        },
        "stream stalled",
    )
    .await;
}

#[tokio::test]
async fn continuous_heartbeats_cannot_extend_the_total_deadline() {
    assert_stall_is_cancelled(
        Stall::Heartbeats,
        RequestTimeouts {
            total: Duration::from_millis(500),
            headers: Duration::from_millis(200),
            idle: Duration::from_millis(200),
        },
        "deadline",
    )
    .await;
}

#[tokio::test]
async fn a_slow_error_body_cannot_replace_the_known_http_status() {
    assert_stall_is_cancelled(
        Stall::ErrorBodyHeartbeats,
        RequestTimeouts {
            total: Duration::from_millis(500),
            headers: Duration::from_millis(200),
            idle: Duration::from_millis(200),
        },
        "429",
    )
    .await;
}

#[test]
fn credential_headers_fail_closed_and_remain_sensitive() {
    const TEST_CREDENTIAL: &str = "test-only-not-a-real-credential";
    let headers = request_headers(Some(TEST_CREDENTIAL)).unwrap();
    assert!(headers[AUTHORIZATION].is_sensitive());
    assert!(!format!("{headers:?}").contains(TEST_CREDENTIAL));
    for invalid in ["", "   ", "test\ninvalid"] {
        assert!(request_headers(Some(invalid)).is_err());
    }
    assert!(!request_headers(None).unwrap().contains_key(AUTHORIZATION));
}

#[test]
fn endpoint_paths_are_normalized_and_credentials_are_rejected() {
    for (base, expected) in [
        (
            "http://localhost:1234/v1",
            "http://localhost:1234/v1/chat/completions",
        ),
        (
            "https://example.com/v1/chat/completions/",
            "https://example.com/v1/chat/completions",
        ),
        (
            "https://example.com/a%20b/",
            "https://example.com/a%20b/chat/completions",
        ),
    ] {
        assert_eq!(request_url(Some(base)).unwrap().as_str(), expected);
    }
    for base in [
        "file:///tmp/api",
        "https://user@example.com",
        "https://example.com?key=test",
        "https://example.com#fragment",
    ] {
        assert!(request_url(Some(base)).is_err());
    }
}

async fn http_response(status: &str, body: String) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        read_request(&mut socket).await;
        socket.write_all(headers.as_bytes()).await.unwrap();
        let _ = socket.write_all(body.as_bytes()).await;
        let _ = socket.shutdown().await;
    });
    (base, task)
}

#[tokio::test]
async fn provider_errors_cannot_echo_the_api_credential() {
    const TEST_CREDENTIAL: &str = "test-only-not-a-real-credential";
    for (status, body) in [
        ("401 Unauthorized", format!("Rejected credential {TEST_CREDENTIAL}")),
        ("200 OK", format!("data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":\"{TEST_CREDENTIAL}\"}}]}}}}]}}\n\ndata: [DONE]\n\n")),
    ] {
        let (base, task) = http_response(status, body).await;
        let config = ModelConfig {
            api_base: Some(base),
            api_key: Some(TEST_CREDENTIAL.into()),
            ..Default::default()
        };
        let (tx, mut rx) = mpsc::channel(16);
        let error = LlmClient::new()
            .stream_chat(&config, &[Message::user("test")], None, tx)
            .await
            .unwrap_err();
        assert!(!format!("{error:#}").contains(TEST_CREDENTIAL));
        while let Some(event) = rx.recv().await {
            assert!(!format!("{event:?}").contains(TEST_CREDENTIAL));
            assert!(!matches!(event, AgentEvent::Completed { .. }));
        }
        task.await.unwrap();
    }
}

#[tokio::test]
async fn error_response_size_is_bounded_without_losing_http_failure() {
    let (base, task) = http_response("502 Bad Gateway", "x".repeat(8 * 1024 + 1)).await;
    let config = ModelConfig {
        api_base: Some(base),
        api_key: None,
        ..Default::default()
    };
    let (tx, _) = mpsc::channel(16);
    let error = LlmClient::new()
        .with_retry_policy(super::RetryPolicy::disabled())
        .stream_chat(&config, &[Message::user("test")], None, tx)
        .await
        .unwrap_err();
    assert!(error.to_string().contains("502"));
    assert!(error.to_string().contains("8 KiB"));
    task.await.unwrap();
}

#[test]
fn api_message_encodes_multimodal_tool_images_only_when_present() {
    let plain = Message::tool_result("c1", "browser", "navigated", false);
    let plain_json = super::api_message(&plain);
    assert_eq!(plain_json["content"], "navigated");
    assert_eq!(plain_json["tool_call_id"], "c1");

    let with_img = Message::tool_result_with_images(
        "c2",
        "desktop",
        "captured",
        vec![ImageAttachment {
            mime_type: "image/png".into(),
            data_base64: "AAAA".into(),
            width: Some(1280),
            height: Some(720),
        }],
        false,
    );
    let img_json = super::api_message(&with_img);
    let parts = img_json["content"].as_array().expect("content array");
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0]["type"], "text");
    assert_eq!(parts[0]["text"], "captured");
    assert_eq!(parts[1]["type"], "image_url");
    assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,AAAA");
}

#[tokio::test]
async fn responses_api_streams_text_reasoning_and_tool_calls() {
    let sse = concat!(
        "event: response.reasoning_summary_text.delta\n",
        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"thinking...\"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello \"}\n\n",
        "event: response.output_text.delta\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"world\"}\n\n",
        "event: response.output_item.added\n",
        "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_abc\",\"name\":\"read_file\"}}\n\n",
        "event: response.function_call_arguments.delta\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"{\\\"path\\\":\\\"a.rs\\\"}\"}\n\n",
        "event: response.completed\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"total_tokens\":42}}}\n\n",
    );
    let (base, task) = http_response("200 OK", sse.to_string()).await;
    let config = ModelConfig {
        provider: "openai-responses".into(),
        model: "gpt-5.3-codex".into(),
        api_base: Some(base),
        api_key: Some("sk-resp-test".into()),
        temperature: 0.2,
        max_tokens: Some(1024),
    };
    let (tx, mut rx) = mpsc::channel(16);
    let msg = LlmClient::new()
        .with_extra_headers(vec![("chatgpt-account-id".into(), "acct-test".into())])
        .stream_chat(
            &config,
            &[Message::system("sys"), Message::user("hi")],
            None,
            tx,
        )
        .await
        .unwrap();
    assert_eq!(msg.content, "Hello world");
    assert_eq!(msg.reasoning.as_deref(), Some("thinking..."));
    let calls = msg.tool_calls.unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, "call_abc");
    assert_eq!(calls[0].name, "read_file");
    assert_eq!(calls[0].arguments["path"], "a.rs");

    let mut got_completed = false;
    while let Some(ev) = rx.recv().await {
        if let AgentEvent::Completed { total_tokens } = ev {
            assert_eq!(total_tokens, Some(42));
            got_completed = true;
        }
    }
    assert!(got_completed);
    task.await.unwrap();
}

#[tokio::test]
async fn fetch_models_parses_and_sorts_openai_models_list() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut raw = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&buf[..n]);
            if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let req = String::from_utf8_lossy(&raw);
        assert!(req.starts_with("GET /v1/models "));
        let body =
            r#"{"object":"list","data":[{"id":"gpt-5.4"},{"id":"gpt-4o"},{"id":"gpt-5.4"}]}"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        socket.write_all(resp.as_bytes()).await.unwrap();
        let _ = socket.shutdown().await;
    });
    let models = LlmClient::new()
        .fetch_models(&base, Some("sk-models"))
        .await
        .unwrap();
    assert_eq!(models, vec!["gpt-4o", "gpt-5.4"]);
    task.await.unwrap();
}

#[test]
fn parse_fetched_model_info_extracts_vision_metadata() {
    let openrouter_vision = serde_json::json!({
        "id": "anthropic/claude-sonnet-4",
        "context_length": 200000,
        "architecture": {
            "modality": "text+image->text",
            "input_modalities": ["text", "image"]
        }
    });
    let info1 = super::parse_fetched_model_info(&openrouter_vision).unwrap();
    assert_eq!(info1.id, "anthropic/claude-sonnet-4");
    assert_eq!(info1.supports_vision, Some(true));
    assert_eq!(info1.context_window, Some(200_000));

    let text_only = serde_json::json!({
        "id": "deepseek/deepseek-chat",
        "architecture": { "modality": "text->text" }
    });
    let info2 = super::parse_fetched_model_info(&text_only).unwrap();
    assert_eq!(info2.supports_vision, Some(false));

    let capabilities_flag = serde_json::json!({
        "id": "custom-vision",
        "capabilities": { "vision": true }
    });
    assert_eq!(
        super::parse_fetched_model_info(&capabilities_flag)
            .unwrap()
            .supports_vision,
        Some(true)
    );

    let bare = serde_json::json!({ "id": "gpt-4o" });
    assert_eq!(
        super::parse_fetched_model_info(&bare)
            .unwrap()
            .supports_vision,
        None
    );
}

#[test]
fn reasoning_effort_and_user_images_encode_in_chat_and_responses_bodies() {
    let config = ModelConfig {
        provider: "openai".into(),
        model: "gpt-5.4".into(),
        api_base: None,
        api_key: None,
        temperature: 0.2,
        max_tokens: None,
    };
    let user_msg = Message::user_with_attachments(
        "explain screenshot",
        Vec::new(),
        Vec::new(),
        vec![ImageAttachment {
            mime_type: "image/jpeg".into(),
            data_base64: "BBBB".into(),
            width: Some(800),
            height: Some(600),
        }],
    );

    let chat_default = super::request_body(
        &config,
        std::slice::from_ref(&user_msg),
        None,
        ReasoningEffort::Default,
    )
    .unwrap();
    assert!(chat_default.get("reasoning_effort").is_none());
    let chat_parts = chat_default["messages"][0]["content"]
        .as_array()
        .expect("chat user multimodal parts");
    assert_eq!(chat_parts[0]["type"], "text");
    assert_eq!(chat_parts[1]["type"], "image_url");
    assert_eq!(
        chat_parts[1]["image_url"]["url"],
        "data:image/jpeg;base64,BBBB"
    );

    let chat_xhigh = super::request_body(
        &config,
        std::slice::from_ref(&user_msg),
        None,
        ReasoningEffort::XHigh,
    )
    .unwrap();
    assert_eq!(chat_xhigh["reasoning_effort"], "xhigh");

    let resp_high = super::responses::responses_request_body(
        &config,
        &[user_msg],
        None,
        ReasoningEffort::High,
        ReasoningSummaryMode::Auto,
        true,
    )
    .unwrap();
    assert_eq!(resp_high["reasoning"]["effort"], "high");
    assert_eq!(resp_high["tools"][0]["type"], "web_search_preview");
    let resp_parts = resp_high["input"][0]["content"]
        .as_array()
        .expect("responses user multimodal parts");
    assert_eq!(resp_parts[0]["type"], "input_text");
    assert_eq!(resp_parts[1]["type"], "input_image");
    assert_eq!(resp_parts[1]["image_url"], "data:image/jpeg;base64,BBBB");
}

#[test]
fn sse_streams_handle_split_crlf_and_chunked_lines_across_events() {
    let mut chat = super::stream::ResponseStream::default();
    chat.push(b"\xef\xbb\xbfdata: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\r")
        .unwrap();
    chat.push(b"\n\r").unwrap();
    chat.push(
        b"\ndata: {\"choices\":[{\"delta\":{\"content\":\"lo\"},\"finish_reason\":\"stop\"}]}\r\n",
    )
    .unwrap();
    chat.push(b"\r\ndata: [DONE]\r\n\r\n").unwrap();
    let (msg, _) = chat.finish().unwrap();
    assert_eq!(msg.content, "Hello");

    let mut resp = super::responses::ResponsesStream::default();
    resp.push(b"event: response.output_text.delta\r").unwrap();
    resp.push(b"\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"Hi\"}\r\n\r")
        .unwrap();
    resp.push(b"\nevent: response.completed\r\ndata: {\"type\":\"response.completed\"}\r\n\r\n")
        .unwrap();
    let (rmsg, _) = resp.finish().unwrap();
    assert_eq!(rmsg.content, "Hi");
}

#[test]
fn retry_after_huge_float_does_not_panic_and_anthropic_caches_messages() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("retry-after", "1e300".parse().unwrap());
    let delay = super::parse_retry_after(&headers, std::time::Duration::from_secs(30)).unwrap();
    assert_eq!(delay, std::time::Duration::from_secs(30));

    let config = cnx_protocol::ModelConfig {
        provider: "anthropic".into(),
        model: "claude-sonnet-4-20250514".into(),
        ..cnx_protocol::ModelConfig::default()
    };
    let msgs = vec![
        cnx_protocol::Message::user("first"),
        cnx_protocol::Message::assistant("reply"),
        cnx_protocol::Message::user("second"),
    ];
    let body = super::anthropic::anthropic_request_body(
        &config,
        &msgs,
        None,
        super::ReasoningEffort::Default,
        true,
    )
    .unwrap();
    let arr = body["messages"].as_array().unwrap();
    assert_eq!(arr[0]["content"][0]["cache_control"]["type"], "ephemeral");
}

#[test]
fn cross_endpoint_suffixes_normalize_and_assistant_reasoning_content_roundtrips() {
    assert_eq!(
        request_url(Some("https://gateway.example.com/v1/chat/completions"))
            .unwrap()
            .as_str(),
        "https://gateway.example.com/v1/chat/completions"
    );
    assert_eq!(
        request_url(Some("https://gateway.example.com/v1/responses"))
            .unwrap()
            .as_str(),
        "https://gateway.example.com/v1/chat/completions"
    );
    assert_eq!(
        super::responses::responses_request_url(Some("https://api.openai.com/v1/chat/completions"))
            .unwrap()
            .as_str(),
        "https://api.openai.com/v1/responses"
    );
    assert_eq!(
        super::anthropic::anthropic_request_url(Some(
            "https://api.anthropic.com/v1/chat/completions"
        ))
        .unwrap()
        .as_str(),
        "https://api.anthropic.com/v1/messages"
    );

    let mut assistant = Message::assistant("");
    assistant.reasoning = Some("analyzing workspace".into());
    assistant.tool_calls = Some(vec![cnx_protocol::types::ToolCall {
        id: "call_1".into(),
        name: "write_file".into(),
        arguments: serde_json::json!({"path": "a.txt", "content": "ok"}),
    }]);
    let encoded = super::api_message(&assistant);
    assert_eq!(encoded["reasoning_content"], "analyzing workspace");
    assert_eq!(encoded["tool_calls"][0]["function"]["name"], "write_file");
}

#[test]
fn default_effort_enables_auto_reasoning_summary_and_extracts_completed_item_fallback() {
    let reasoning_cfg = ModelConfig {
        provider: "openai-responses".into(),
        model: "gpt-5.4".into(),
        ..Default::default()
    };
    let body_default = super::responses::responses_request_body(
        &reasoning_cfg,
        &[Message::user("analyze")],
        None,
        ReasoningEffort::Default,
        ReasoningSummaryMode::Auto,
        false,
    )
    .unwrap();
    assert_eq!(body_default["reasoning"]["summary"], "auto");
    assert!(body_default["reasoning"].get("effort").is_none());

    let body_detailed = super::responses::responses_request_body(
        &reasoning_cfg,
        &[Message::user("analyze")],
        None,
        ReasoningEffort::Medium,
        ReasoningSummaryMode::Detailed,
        false,
    )
    .unwrap();
    assert_eq!(body_detailed["reasoning"]["effort"], "medium");
    assert_eq!(body_detailed["reasoning"]["summary"], "detailed");

    let body_none = super::responses::responses_request_body(
        &reasoning_cfg,
        &[Message::user("analyze")],
        None,
        ReasoningEffort::Medium,
        ReasoningSummaryMode::None,
        false,
    )
    .unwrap();
    assert_eq!(body_none["reasoning"]["effort"], "medium");
    assert!(body_none["reasoning"].get("summary").is_none());

    let non_reasoning_cfg = ModelConfig {
        provider: "openai-responses".into(),
        model: "gpt-4o".into(),
        ..Default::default()
    };
    let body_gpt4o = super::responses::responses_request_body(
        &non_reasoning_cfg,
        &[Message::user("hi")],
        None,
        ReasoningEffort::Default,
        ReasoningSummaryMode::Auto,
        false,
    )
    .unwrap();
    assert!(body_gpt4o.get("reasoning").is_none());

    let mut stream = super::responses::ResponsesStream::default();
    stream
        .push(concat!(
            "event: response.output_item.done\n",
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"reasoning\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"Checked edge cases\"}]}}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Done.\"}\n\n",
            "event: response.completed\n",
            "data: {\"type\":\"response.completed\"}\n\n"
        ).as_bytes())
        .unwrap();
    let events = stream.take_events();
    assert!(events
        .iter()
        .any(|e| matches!(e, AgentEvent::Thought(t) if t == "Checked edge cases")));
    let (msg, _) = stream.finish().unwrap();
    assert_eq!(msg.reasoning.as_deref(), Some("Checked edge cases"));
    assert_eq!(msg.content, "Done.");
}

#[test]
fn chat_stream_splits_inline_think_tags_across_arbitrary_chunks_and_sets_sse_headers() {
    let mut chat = super::stream::ResponseStream::default();
    for chunk in [
        "data: {\"choices\":[{\"delta\":{\"content\":\"  <th\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"ink>\\nstep 1\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\" + step 2</thi\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"nk>\\n\\nFinal answer\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    ] {
        chat.push(chunk.as_bytes()).unwrap();
    }
    let events = chat.take_events();
    let thoughts: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Thought(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    let texts: String = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::TextDelta(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(thoughts, "step 1 + step 2");
    assert_eq!(texts, "Final answer");
    let (msg, _) = chat.finish().unwrap();
    assert_eq!(msg.reasoning.as_deref(), Some("step 1 + step 2"));
    assert_eq!(msg.content, "Final answer");

    let cfg = ModelConfig {
        api_key: Some("sk-test".into()),
        ..Default::default()
    };
    let msgs = [Message::user("hi")];
    let ctx = super::ChatRequestContext {
        config: &cfg,
        messages: &msgs,
        tools: None,
        reasoning_effort: ReasoningEffort::Default,
        reasoning_summary: ReasoningSummaryMode::Auto,
        web_search_enabled: false,
        prompt_cache_retention: None,
        prompt_cache_key: None,
        service_tier: None,
        output_schema: None,
        extra_headers: &[],
    };
    let hdrs = super::resolve_wire_provider(&cfg)
        .build_headers(&ctx)
        .unwrap();
    assert_eq!(hdrs.get("accept").unwrap(), "text/event-stream");
    assert_eq!(hdrs.get("cache-control").unwrap(), "no-cache");
    assert_eq!(hdrs.get("x-accel-buffering").unwrap(), "no");
}

#[test]
fn non_retryable_provider_error_classifier_fast_fails_hard_billing_and_missing_models() {
    assert!(is_non_retryable_provider_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        r#"{"error":{"code":"billing_hard_limit_reached","message":"Monthly spend limit reached"}}"#,
    ));
    assert!(is_non_retryable_provider_error(
        reqwest::StatusCode::NOT_FOUND,
        r#"{"error":{"code":"model_not_found","message":"The model `gpt-nonexistent` does not exist"}}"#,
    ));
    assert!(!is_non_retryable_provider_error(
        reqwest::StatusCode::TOO_MANY_REQUESTS,
        "HTTP 429: Rate limit reached for TPM (tokens per min)",
    ));
}

async fn read_http_headers(socket: &mut TcpStream) -> String {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = socket.read(&mut buf).await.unwrap();
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if raw.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&raw).into_owned()
}

#[tokio::test]
async fn fetch_models_for_wire_api_supports_anthropic_with_bearer_relay_fallback() {
    use cnx_protocol::types::WireApi;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut s1, _) = listener.accept().await.unwrap();
        let req1 = read_http_headers(&mut s1).await.to_ascii_lowercase();
        assert!(req1.starts_with("get /v1/models "));
        assert!(req1.contains("x-api-key: sk-relay-ant"));
        assert!(req1.contains("anthropic-version:"));
        let err_body = r#"{"error":"use bearer token on relay"}"#;
        let resp1 = format!(
            "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            err_body.len(),
            err_body
        );
        s1.write_all(resp1.as_bytes()).await.unwrap();
        let _ = s1.shutdown().await;

        let (mut s2, _) = listener.accept().await.unwrap();
        let req2 = read_http_headers(&mut s2).await.to_ascii_lowercase();
        assert!(req2.contains("authorization: bearer sk-relay-ant"));
        let ok_body = r#"{"data":[{"id":"claude-sonnet-4-5","display_name":"Claude Sonnet 4.5","type":"model"}]}"#;
        let resp2 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            ok_body.len(),
            ok_body
        );
        s2.write_all(resp2.as_bytes()).await.unwrap();
        let _ = s2.shutdown().await;
    });

    let models = LlmClient::new()
        .fetch_models_for_wire_api(&base, Some("sk-relay-ant"), WireApi::AnthropicMessages)
        .await
        .unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "claude-sonnet-4-5");
    assert_eq!(models[0].display_name.as_deref(), Some("Claude Sonnet 4.5"));
    task.await.unwrap();
}

#[tokio::test]
async fn fetch_models_for_wire_api_parses_gemini_models_and_skips_embeddings() {
    use cnx_protocol::types::WireApi;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1beta", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut s1, _) = listener.accept().await.unwrap();
        let req = read_http_headers(&mut s1).await.to_ascii_lowercase();
        assert!(req.starts_with("get /v1beta/models?pagesize=100 "));
        assert!(req.contains("x-goog-api-key: gk-gemini-secret"));
        let body = r#"{
            "models": [
                {
                    "name": "models/gemini-2.5-pro",
                    "displayName": "Gemini 2.5 Pro",
                    "inputTokenLimit": 1048576,
                    "outputTokenLimit": 65536,
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/text-embedding-004",
                    "displayName": "Text Embedding 004",
                    "supportedGenerationMethods": ["embedContent"]
                }
            ]
        }"#;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        s1.write_all(resp.as_bytes()).await.unwrap();
        let _ = s1.shutdown().await;
    });

    let models = LlmClient::new()
        .fetch_models_for_wire_api(&base, Some("gk-gemini-secret"), WireApi::GeminiNative)
        .await
        .unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "gemini-2.5-pro");
    assert_eq!(models[0].display_name.as_deref(), Some("Gemini 2.5 Pro"));
    assert_eq!(models[0].context_window, Some(1_048_576));
    assert_eq!(models[0].max_output_tokens, Some(65_536));
    task.await.unwrap();
}

#[tokio::test]
async fn fetch_models_for_wire_api_falls_back_to_ollama_api_tags_on_404() {
    use cnx_protocol::types::WireApi;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let (mut s1, _) = listener.accept().await.unwrap();
        let req1 = read_http_headers(&mut s1).await;
        assert!(req1.starts_with("GET /v1/models "));
        s1.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
        )
        .await
        .unwrap();
        let _ = s1.shutdown().await;

        let (mut s2, _) = listener.accept().await.unwrap();
        let req2 = read_http_headers(&mut s2).await;
        assert!(req2.starts_with("GET /api/tags "));
        let body = r#"{"models":[{"name":"qwen2.5-coder:32b","model":"qwen2.5-coder:32b","details":{"family":"qwen2"}}]}"#;
        let resp2 = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        s2.write_all(resp2.as_bytes()).await.unwrap();
        let _ = s2.shutdown().await;
    });

    let models = LlmClient::new()
        .fetch_models_for_wire_api(&base, None, WireApi::ChatCompletions)
        .await
        .unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "qwen2.5-coder:32b");
    assert_eq!(models[0].owned_by.as_deref(), Some("qwen2"));
    task.await.unwrap();
}

#[tokio::test]
async fn probe_model_connectivity_verifies_success_and_classifies_redacted_errors() {
    use super::ModelProbeErrorKind;
    use cnx_protocol::types::WireApi;

    let (ok_base, ok_task) = http_response(
        "200 OK",
        "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"
            .to_string(),
    )
    .await;
    let ok_res = LlmClient::new()
        .probe_model_connectivity(
            &ok_base,
            Some("sk-good"),
            WireApi::ChatCompletions,
            "gpt-4o",
        )
        .await;
    assert!(ok_res.ok, "expected probe ok: {ok_res:?}");
    assert_eq!(ok_res.status_code, Some(200));
    assert!(ok_res.error_kind.is_none());
    ok_task.await.unwrap();

    const SECRET: &str = "sk-top-secret-probe-key";
    let (auth_base, auth_task) = http_response(
        "401 Unauthorized",
        format!(r#"{{"error":{{"code":"invalid_api_key","message":"Bad key {SECRET}"}}}}"#),
    )
    .await;
    let auth_res = LlmClient::new()
        .probe_model_connectivity(&auth_base, Some(SECRET), WireApi::ChatCompletions, "gpt-4o")
        .await;
    assert!(!auth_res.ok);
    assert_eq!(auth_res.error_kind, Some(ModelProbeErrorKind::AuthFailed));
    assert!(!auth_res.message.contains(SECRET));
    auth_task.await.unwrap();

    let (nf_base, nf_task) = http_response(
        "404 Not Found",
        r#"{"error":{"code":"model_not_found","message":"The model `missing-v9` does not exist"}}"#
            .to_string(),
    )
    .await;
    let nf_res = LlmClient::new()
        .probe_model_connectivity(
            &nf_base,
            Some("sk-ok"),
            WireApi::ChatCompletions,
            "missing-v9",
        )
        .await;
    assert!(!nf_res.ok);
    assert_eq!(nf_res.error_kind, Some(ModelProbeErrorKind::ModelNotFound));
    nf_task.await.unwrap();
}
