use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use serde_json::Value;

fn tog_command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_tog"));
    command.env("TOG_INSTRUCTION_PATH", "");
    command
}

fn temporary_data_directory() -> PathBuf {
    std::env::temp_dir().join(format!("tog-command-test-{}", uuid::Uuid::now_v7()))
}

struct MockOpenAiServer {
    base_url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    server_thread: JoinHandle<()>,
}

enum MockResponse {
    Success {
        response_id: &'static str,
        assistant_text: &'static str,
    },
    SuccessWithReasoning {
        response_id: &'static str,
        detailed: &'static str,
        interesting: &'static str,
        important: &'static str,
    },
    ToolCall {
        call_id: &'static str,
        name: &'static str,
        arguments: &'static str,
    },
    Failure {
        status: &'static str,
    },
    Refusal {
        message: &'static str,
    },
    Incremental {
        first_events: &'static str,
        remaining_events: &'static str,
        continue_response: Receiver<()>,
    },
}

impl MockOpenAiServer {
    fn start(responses: Vec<MockResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
        let address = listener
            .local_addr()
            .expect("the mock server address should be available");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let thread_requests = Arc::clone(&requests);
        let server_thread = thread::spawn(move || {
            for response in responses {
                let (mut stream, _) = listener.accept().expect("the mock server should accept");
                let request = read_request(&stream);
                thread_requests
                    .lock()
                    .expect("the request list should lock")
                    .push(request);
                write_response(&mut stream, response);
            }
        });
        Self {
            base_url: format!("http://{address}/v1"),
            requests,
            server_thread,
        }
    }

    fn finish(self) -> Vec<Value> {
        self.server_thread
            .join()
            .expect("the mock server should stop cleanly");
        Arc::try_unwrap(self.requests)
            .expect("the request list should have one owner")
            .into_inner()
            .expect("the request list should unlock")
    }
}

fn read_request(stream: &TcpStream) -> Value {
    let mut reader = BufReader::new(stream.try_clone().expect("the request stream should clone"));
    let mut content_length = None;
    loop {
        let mut header_line = String::new();
        reader
            .read_line(&mut header_line)
            .expect("the request header should read");
        if header_line == "\r\n" {
            break;
        }
        if let Some(length) = header_line
            .to_ascii_lowercase()
            .strip_prefix("content-length:")
        {
            content_length = Some(
                length
                    .trim()
                    .parse::<usize>()
                    .expect("the content length should be numeric"),
            );
        }
    }
    let mut body = vec![0; content_length.expect("the request should have a body")];
    reader
        .read_exact(&mut body)
        .expect("the request body should read");
    serde_json::from_slice(&body).expect("the request body should be JSON")
}

fn write_response(stream: &mut TcpStream, response: MockResponse) {
    if let MockResponse::Incremental {
        first_events,
        remaining_events,
        continue_response,
    } = response
    {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{first_events}"
        )
        .expect("the first mock response events should write");
        stream
            .flush()
            .expect("the first mock response events should flush");
        continue_response
            .recv()
            .expect("the test should permit the response to continue");
        stream
            .write_all(remaining_events.as_bytes())
            .expect("the remaining mock response events should write");
        return;
    }

    let (status, content_type, response_body) = match response {
        MockResponse::Success {
            response_id,
            assistant_text,
        } => (
            "200 OK",
            "text/event-stream",
            format!(
                concat!(
                    "data: {{\"type\":\"response.output_text.done\",\"text\":\"{}\"}}\n\n",
                    "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"{}\"}}}}\n\n",
                    "data: [DONE]\n\n"
                ),
                assistant_text, response_id
            ),
        ),
        MockResponse::SuccessWithReasoning {
            response_id,
            detailed,
            interesting,
            important,
        } => (
            "200 OK",
            "text/event-stream",
            format!(
                concat!(
                    "data: {{\"type\":\"response.reasoning_text.done\",\"text\":\"{}\"}}\n\n",
                    "data: {{\"type\":\"response.reasoning_summary_text.done\",\"text\":\"{}\"}}\n\n",
                    "data: {{\"type\":\"response.output_text.done\",\"text\":\"{}\"}}\n\n",
                    "data: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"{}\"}}}}\n\n",
                    "data: [DONE]\n\n"
                ),
                detailed, interesting, important, response_id
            ),
        ),
        MockResponse::Failure { status } => (
            status,
            "application/json",
            "{\"error\":{\"message\":\"request rejected\"}}".to_owned(),
        ),
        MockResponse::ToolCall {
            call_id,
            name,
            arguments,
        } => (
            "200 OK",
            "text/event-stream",
            format!(
                concat!(
                    "data: {{\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"{}\",\"name\":\"{}\",\"arguments\":\"\"}}}}\n\n",
                    "data: {{\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"{}\"}}\n\n",
                    "data: {{\"type\":\"response.function_call_arguments.done\",\"item_id\":\"fc_1\",\"output_index\":0,\"arguments\":\"{}\"}}\n\n",
                    "data: {{\"type\":\"response.completed\",\"response\":{{}}}}\n\n",
                    "data: [DONE]\n\n"
                ),
                call_id, name, arguments, arguments
            ),
        ),
        MockResponse::Refusal { message } => (
            "200 OK",
            "text/event-stream",
            format!(
                concat!(
                    "data: {{\"type\":\"response.refusal.done\",\"refusal\":\"{}\"}}\n\n",
                    "data: [DONE]\n\n"
                ),
                message
            ),
        ),
        MockResponse::Incremental { .. } => unreachable!("handled before the response match"),
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
        response_body.len(),
    )
    .expect("the mock response should write");
}

fn configured_command(server: &MockOpenAiServer, data_directory: &PathBuf) -> Command {
    let mut command = tog_command();
    command
        .env("OPENAI_API_KEY", "test-key")
        .env("TOG_OPENAI_BASE_URL", &server.base_url)
        .env("TOG_DATA_DIR", data_directory)
        .env("TOG_INSTRUCTION_PATH", "");
    command
}

fn configured_new_session_command(
    server: &MockOpenAiServer,
    data_directory: &PathBuf,
    tog_arguments: &[&str],
) -> Command {
    let mut command = Command::new("setsid");
    command
        .arg(env!("CARGO_BIN_EXE_tog"))
        .args(tog_arguments)
        .env("OPENAI_API_KEY", "test-key")
        .env("TOG_OPENAI_BASE_URL", &server.base_url)
        .env("TOG_DATA_DIR", data_directory)
        .env("TOG_INSTRUCTION_PATH", "");
    command
}

struct MockOpenRouterServer {
    base_url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    server_thread: JoinHandle<()>,
}

impl MockOpenRouterServer {
    fn start(responses: Vec<&'static str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
        let address = listener
            .local_addr()
            .expect("the mock server address should be available");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let thread_requests = Arc::clone(&requests);
        let server_thread = thread::spawn(move || {
            for response_body in responses {
                let (mut stream, _) = listener.accept().expect("the mock server should accept");
                let request = read_request(&stream);
                thread_requests
                    .lock()
                    .expect("the request list should lock")
                    .push(request);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                    response_body.len(),
                )
                .expect("the mock response should write");
            }
        });
        Self {
            base_url: format!("http://{address}/api/v1"),
            requests,
            server_thread,
        }
    }

    fn finish(self) -> Vec<Value> {
        self.server_thread
            .join()
            .expect("the mock server should stop cleanly");
        Arc::try_unwrap(self.requests)
            .expect("the request list should have one owner")
            .into_inner()
            .expect("the request list should unlock")
    }
}

fn configured_openrouter_command(
    server: &MockOpenRouterServer,
    data_directory: &PathBuf,
) -> Command {
    let mut command = tog_command();
    command
        .env("OPENROUTER_API_KEY", "test-key")
        .env("TOG_OPENROUTER_BASE_URL", &server.base_url)
        .env("TOG_DATA_DIR", data_directory)
        .env("TOG_INSTRUCTION_PATH", "");
    command
}

struct MockGeminiServer {
    base_url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    server_thread: JoinHandle<()>,
}

impl MockGeminiServer {
    fn start(responses: Vec<&'static str>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("the mock server should bind");
        let address = listener
            .local_addr()
            .expect("the mock server address should be available");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let thread_requests = Arc::clone(&requests);
        let server_thread = thread::spawn(move || {
            for response_body in responses {
                let (mut stream, _) = listener.accept().expect("the mock server should accept");
                let request = read_request(&stream);
                thread_requests
                    .lock()
                    .expect("the request list should lock")
                    .push(request);
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                    response_body.len(),
                )
                .expect("the mock response should write");
            }
        });
        Self {
            base_url: format!("http://{address}"),
            requests,
            server_thread,
        }
    }

    fn finish(self) -> Vec<Value> {
        self.server_thread
            .join()
            .expect("the mock server should stop cleanly");
        Arc::try_unwrap(self.requests)
            .expect("the request list should have one owner")
            .into_inner()
            .expect("the request list should unlock")
    }
}

fn configured_gemini_command(server: &MockGeminiServer, data_directory: &PathBuf) -> Command {
    let mut command = tog_command();
    command
        .env("GEMINI_API_KEY", "test-key")
        .env("TOG_GEMINI_BASE_URL", &server.base_url)
        .env("TOG_DATA_DIR", data_directory)
        .env("TOG_INSTRUCTION_PATH", "");
    command
}

const GEMINI_ANSWER_STREAM: &str = concat!(
    "event: interaction.created\ndata: {\"interaction\":{\"id\":\"v1_1\",\"status\":\"in_progress\",\"model\":\"gemini-helium\"},\"event_type\":\"interaction.created\"}\n\n",
    "event: step.start\ndata: {\"index\":0,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
    "event: step.delta\ndata: {\"index\":0,\"delta\":{\"type\":\"text\",\"text\":\"Hello\"},\"event_type\":\"step.delta\"}\n\n",
    "event: step.stop\ndata: {\"index\":0,\"event_type\":\"step.stop\"}\n\n",
    "event: interaction.completed\ndata: {\"interaction\":{\"id\":\"v1_1\",\"status\":\"completed\",\"usage\":{\"total_input_tokens\":8,\"total_output_tokens\":4,\"total_tokens\":12}},\"event_type\":\"interaction.completed\"}\n\n",
    "event: done\ndata: [DONE]\n\n"
);

const OPENROUTER_CHAT_STREAM: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hello\"},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":1}}\n\n",
    "data: [DONE]\n\n"
);

const OPENROUTER_TOOL_CALL_STREAM: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"tool_calls\":[{\"index\":0,\"id\":\"call_pwd\",\"type\":\"function\",\"function\":{\"name\":\"shell_execute\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"commands\\\":\\\"pwd\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
    "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":2}}\n\n",
    "data: [DONE]\n\n"
);

const OPENROUTER_RESPONSES_ANSWER_STREAM: &str = concat!(
    "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_1\",\"output_index\":0,\"content_index\":0,\"delta\":\"Hello\"}\n\n",
    "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_answer\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"id\":\"msg_1\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"Hello\",\"annotations\":[]}]}],\"usage\":{\"input_tokens\":8,\"output_tokens\":4,\"total_tokens\":12,\"cost\":0.0003}}}\n\n",
    "data: [DONE]\n\n"
);

const OPENROUTER_RESPONSES_REASONING_TOOL_STREAM: &str = concat!(
    "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"rs_1\",\"type\":\"reasoning\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"Running pwd.\"}]}}\n\n",
    "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_pwd\",\"name\":\"shell_execute\",\"arguments\":\"\"}}\n\n",
    "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":1,\"delta\":\"{\\\"commands\\\":\\\"pwd\\\"}\"}\n\n",
    "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_tool\",\"status\":\"completed\",\"output\":[",
    "{\"type\":\"reasoning\",\"id\":\"rs_1\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"Running pwd.\"}],\"encrypted_content\":\"gAAAA-continue\"},",
    "{\"type\":\"function_call\",\"id\":\"fc_1\",\"call_id\":\"call_pwd\",\"name\":\"shell_execute\",\"arguments\":\"{\\\"commands\\\":\\\"pwd\\\"}\"}",
    "]}}\n\n",
    "data: [DONE]\n\n"
);

const OPENROUTER_RESPONSES_INTERRUPTED_STREAM: &str = concat!(
    "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_pwd\",\"name\":\"shell_execute\",\"arguments\":\"\"}}\n\n",
    "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"output_index\":0,\"delta\":\"{\\\"commands\\\":\\\"pwd\\\"}\"}\n\n",
    "data: [DONE]\n\n"
);

fn reported_conversation_id(standard_error: &[u8]) -> String {
    String::from_utf8(standard_error.to_vec())
        .expect("standard error should be UTF-8")
        .lines()
        .find_map(|line| line.strip_prefix("#> conversation "))
        .expect("standard error should identify the conversation")
        .to_owned()
}

fn persisted_events(data_directory: &Path, conversation_id: &str) -> Vec<Value> {
    let log_path = data_directory
        .join("conversations")
        .join(conversation_id)
        .join("events.log");
    let bytes = fs::read(&log_path).expect("the conversation log should be readable");
    committed_events(&bytes)
}

fn committed_events(bytes: &[u8]) -> Vec<Value> {
    let mut events = Vec::new();
    let mut pending_events = Vec::new();
    for line in String::from_utf8(bytes.to_vec())
        .expect("the conversation log should be UTF-8")
        .lines()
    {
        let value: Value = serde_json::from_str(line).expect("each log line should be JSON");
        match value["transaction"].as_str() {
            Some("begin") => pending_events.clear(),
            Some("commit") => events.append(&mut pending_events),
            Some(other) => panic!("unknown conversation log marker {other}"),
            None => pending_events.push(value),
        }
    }
    events
}

fn logged_events(standard_output: &[u8]) -> Vec<Value> {
    String::from_utf8(standard_output.to_vec())
        .expect("standard output should be UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("each log line should be JSON"))
        .collect()
}

#[test]
fn turn_persists_events_and_prints_semantic_output() {
    let server = MockOpenAiServer::start(vec![MockResponse::Success {
        response_id: "resp_first",
        assistant_text: "Hello",
    }]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["say", "hi"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Hello\n"
    );
    let standard_error =
        String::from_utf8(command_output.stderr.clone()).expect("standard error should be UTF-8");
    let conversation_id = reported_conversation_id(&command_output.stderr);
    assert!(conversation_id.starts_with("cnv_"));
    assert!(standard_error.contains("## waiting for model gpt-5.6\n"));
    assert!(conversation_id.trim_start_matches("cnv_").len() > 8);
    let events = persisted_events(&data_directory, &conversation_id);
    let event_types = events
        .iter()
        .map(|event| {
            event["type"]
                .as_str()
                .expect("each event has a type")
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        event_types,
        [
            "observation",
            "user",
            "turn_start",
            "tools",
            "model_request",
            "assistant_response",
            "model_response",
            "turn_end"
        ]
    );
    let observation = &events[0];
    assert_eq!(observation["source"], "cli.cwd");
    assert_eq!(
        observation["content"],
        fs::canonicalize(
            std::env::current_dir().expect("the test working directory should be available")
        )
        .expect("the test working directory should canonicalize")
        .to_string_lossy()
        .as_ref()
    );
    let user = &events[1];
    assert_eq!(user["schema_version"], 18);
    assert_eq!(
        user["conversation_id"]
            .as_str()
            .expect("the event should carry its conversation identifier"),
        conversation_id
    );
    assert_eq!(user["content"][0]["type"], "text");
    assert_eq!(user["content"][0]["value"], "say hi");
    let tools_event = &events[3];
    assert_eq!(tools_event["tools"][0]["name"], "shell_execute");
    assert_eq!(
        tools_event["tools"][0]["inputSchema"]["properties"]["commands"]["type"],
        "string"
    );
    assert!(tools_event["tools"][0]["outputSchema"]["type"] == "object");
    let declared_names = tools_event["tools"]
        .as_array()
        .expect("the tools event should list tools")
        .iter()
        .map(|definition| {
            definition["name"]
                .as_str()
                .expect("the tools event must record a tool name")
        })
        .collect::<Vec<_>>();
    assert_eq!(
        declared_names,
        ["shell_execute", "shell_wait", "shell_cancel", "stream_read"]
    );
    let model_request = &events[4];
    assert_eq!(model_request["source"]["provider"], "openai");
    assert_eq!(model_request["source"]["model"], "gpt-5.6");
    assert!(model_request["input_through"].is_string());
    assert_eq!(
        model_request["input_through"], events[3]["id"],
        "the model request records its boundary as the last committed event ID"
    );
    assert!(model_request["turn_id"].is_string());
    let assistant = &events[5];
    assert_eq!(assistant["content"], "Hello");
    assert!(assistant["model_request_id"].is_string());
    let model_response = &events[6];
    assert_eq!(model_response["outcome"]["type"], "succeeded");
    assert_eq!(
        model_response["continuation"]["type"], "complete",
        "a final answer records an explicit completion"
    );
    assert_eq!(
        model_response["output_event_ids"][0], events[5]["id"],
        "the terminal response seals the assistant output"
    );
    let turn_end = &events[7];
    assert_eq!(turn_end["outcome"]["type"], "succeeded");
    let requests = server.finish();
    assert_eq!(requests[0]["model"], "gpt-5.6");
    assert_eq!(requests[0]["input"][1]["content"], "say hi");
    assert!(
        requests[0]["input"][0]["content"]
            .as_str()
            .expect("the observation input should be text")
            .starts_with("[Observation] [cli.cwd]: ")
    );
    assert_eq!(requests[0]["tools"][0]["type"], "function");
    assert_eq!(requests[0]["tools"][0]["name"], "shell_execute");
    assert!(requests[0]["tools"][0]["parameters"]["properties"]["commands"].is_object());
    assert!(requests[0]["tools"][0].get("result").is_none());
    assert_eq!(requests[0]["reasoning"]["summary"], "auto");
    assert_eq!(requests[0]["stream"], true);
    assert!(requests[0].get("text").is_none());
}

#[test]
fn turn_runs_the_shell_tool_and_reports_the_result() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::ToolCall {
            call_id: "call_pwd",
            name: "shell_execute",
            arguments: "{\\\"commands\\\":\\\"pwd\\\"}",
        },
        MockResponse::Success {
            response_id: "resp_final",
            assistant_text: "The command ran.",
        },
    ]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["run pwd and describe the result"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "The command ran.\n"
    );
    let requests = server.finish();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1]["tools"][0]["name"], "shell_execute");
    let input = requests[1]["input"]
        .as_array()
        .expect("the follow-up request should contain input");
    assert!(input.iter().any(|item| {
        item["type"] == "function_call"
            && item["name"] == "shell_execute"
            && item["call_id"] == "call_pwd"
    }));
    let tool_output = input
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .expect("the follow-up request should contain the tool result");
    assert_eq!(tool_output["call_id"], "call_pwd");
    let output: Value = serde_json::from_str(
        tool_output["output"]
            .as_str()
            .expect("the tool output should be a JSON string"),
    )
    .expect("the tool output should be JSON");
    assert_eq!(output["type"], "succeeded");
    assert_eq!(output["value"]["state"]["status"], "complete");
    assert_eq!(output["value"]["state"]["exit_status"]["type"], "exited");
    assert_eq!(output["value"]["state"]["exit_status"]["code"], 0);
    let reported_directory = output["value"]["state"]["output"]
        .as_str()
        .expect("output should be a string")
        .trim();
    assert_eq!(
        fs::canonicalize(reported_directory).expect("pwd should report an existing directory"),
        fs::canonicalize(std::env::current_dir().expect("the test directory should be available"))
            .expect("the test directory should canonicalize")
    );
}

#[test]
fn high_verbosity_prints_all_model_event_messages() {
    let server = MockOpenAiServer::start(vec![MockResponse::SuccessWithReasoning {
        response_id: "resp_verbose",
        detailed: "Detailed thought",
        interesting: "Reasoning summary",
        important: "Final answer",
    }]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["--verbosity", "high", "Explain ownership"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Final answer\n"
    );
    let standard_error =
        String::from_utf8(command_output.stderr).expect("standard error should be UTF-8");
    assert!(
        standard_error.contains("## model_specific_event reasoning: Detailed thought\n"),
        "high verbosity should describe the reasoning event: {standard_error}"
    );
    assert!(
        standard_error.contains("## model_specific_event reasoning_summary: Reasoning summary\n"),
        "high verbosity should describe the reasoning summary: {standard_error}"
    );
    let requests = server.finish();
    assert_eq!(requests.len(), 1);
}

#[test]
fn cli_output_is_incremental_and_not_duplicated() {
    let (continue_response, response_permission) = mpsc::channel();
    let server = MockOpenAiServer::start(vec![MockResponse::Incremental {
        first_events: "data: {\"type\":\"response.reasoning_text.done\",\"text\":\"Detailed thought\"}\n\n",
        remaining_events: concat!(
            "data: {\"type\":\"response.output_text.done\",\"text\":\"Final answer\"}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{}}\n\n",
            "data: [DONE]\n\n"
        ),
        continue_response: response_permission,
    }]);
    let data_directory = temporary_data_directory();
    let mut command = configured_command(&server, &data_directory);
    let mut child = command
        .args(["--verbosity", "high", "Explain ownership"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("tog should start");
    let mut standard_error = BufReader::new(
        child
            .stderr
            .take()
            .expect("tog standard error should be captured"),
    );

    loop {
        let mut line = String::new();
        standard_error
            .read_line(&mut line)
            .expect("the first semantic event should be readable");
        if line.trim_end() == "## model_specific_event reasoning: Detailed thought" {
            break;
        }
    }
    continue_response
        .send(())
        .expect("the mock response should continue");
    let mut standard_output = BufReader::new(
        child
            .stdout
            .take()
            .expect("tog standard output should be captured"),
    );
    let mut remaining_output = String::new();
    standard_output
        .read_to_string(&mut remaining_output)
        .expect("the remaining semantic events should be readable");
    let output = child.wait_with_output().expect("tog should stop");

    assert!(output.status.success());
    assert_eq!(remaining_output, "Final answer\n");
    let requests = server.finish();
    assert_eq!(requests.len(), 1);
}

#[test]
fn a_refusal_is_a_failed_terminal_response_and_fails_the_turn() {
    let server = MockOpenAiServer::start(vec![MockResponse::Refusal {
        message: "I cannot comply.",
    }]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["Question"])
        .output()
        .expect("tog should run");

    assert!(!command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        ""
    );
    let standard_error =
        String::from_utf8(command_output.stderr.clone()).expect("standard error should be UTF-8");
    assert!(
        standard_error.contains("## model_response failed complete: I cannot comply.\n"),
        "the refusal should be described on standard error: {standard_error}"
    );
    let conversation_id = reported_conversation_id(&command_output.stderr);
    let events = persisted_events(&data_directory, &conversation_id);
    let event_types = events
        .iter()
        .map(|event| event["type"].as_str().expect("each event has a type"))
        .collect::<Vec<_>>();
    assert_eq!(
        event_types,
        [
            "observation",
            "user",
            "turn_start",
            "tools",
            "model_request",
            "model_response",
            "turn_end"
        ]
    );
    let model_response = &events[5];
    assert_eq!(model_response["outcome"]["type"], "failed");
    assert_eq!(model_response["outcome"]["failure"]["category"], "refusal");
    assert_eq!(
        model_response["outcome"]["failure"]["message"],
        "I cannot comply."
    );
    assert!(model_response.get("message").is_none());
    assert!(model_response.get("severity").is_none());
    let turn_end = &events[6];
    assert_eq!(turn_end["outcome"]["type"], "failed");
    assert_eq!(server.finish().len(), 1);
}

#[test]
fn low_verbosity_prints_only_the_assistant_response() {
    let server = MockOpenAiServer::start(vec![MockResponse::SuccessWithReasoning {
        response_id: "resp_low",
        detailed: "Detailed thought",
        interesting: "Reasoning summary",
        important: "Final answer",
    }]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["--verbosity", "low", "Explain ownership"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Final answer\n"
    );
    server.finish();
}

#[test]
fn medium_verbosity_prints_auxiliary_model_messages() {
    let server = MockOpenAiServer::start(vec![MockResponse::SuccessWithReasoning {
        response_id: "resp_medium",
        detailed: "Detailed thought",
        interesting: "Reasoning summary",
        important: "Final answer",
    }]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["--verbosity", "medium", "Explain ownership"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Final answer\n"
    );
    let standard_error =
        String::from_utf8(command_output.stderr).expect("standard error should be UTF-8");
    assert!(
        standard_error.contains("## model_specific_event reasoning: Detailed thought\n"),
        "medium verbosity should describe the reasoning event: {standard_error}"
    );
    server.finish();
}

#[test]
fn reasoning_events_are_persisted_and_printed_but_not_replayed_as_assistant_messages() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::SuccessWithReasoning {
            response_id: "resp_reasoning",
            detailed: "Detailed thought",
            interesting: "Reasoning summary",
            important: "Final answer",
        },
        MockResponse::Success {
            response_id: "resp_follow_up",
            assistant_text: "Follow-up answer",
        },
    ]);
    let data_directory = temporary_data_directory();

    let first_output = configured_command(&server, &data_directory)
        .args(["--verbosity", "high", "First question"])
        .output()
        .expect("the first turn should run");

    assert!(first_output.status.success());
    assert_eq!(
        String::from_utf8(first_output.stdout).expect("standard output should be UTF-8"),
        "Final answer\n"
    );
    let first_standard_error =
        String::from_utf8(first_output.stderr.clone()).expect("standard error should be UTF-8");
    assert!(
        first_standard_error.contains("## model_specific_event reasoning: Detailed thought\n"),
        "high verbosity should describe the reasoning event: {first_standard_error}"
    );
    let conversation_id = reported_conversation_id(&first_output.stderr);
    let persisted_events = persisted_events(&data_directory, &conversation_id);
    assert_eq!(persisted_events[5]["type"], "model_specific_event");
    assert_eq!(persisted_events[5]["provider_event_type"], "reasoning");
    assert_eq!(persisted_events[5]["message"], "Detailed thought");
    assert_eq!(persisted_events[6]["type"], "model_specific_event");
    assert_eq!(
        persisted_events[6]["provider_event_type"],
        "reasoning_summary"
    );
    assert_eq!(persisted_events[6]["message"], "Reasoning summary");

    let second_output = configured_command(&server, &data_directory)
        .args([
            ":turn",
            "--conversation",
            &conversation_id,
            "Second question",
        ])
        .output()
        .expect("the second turn should run");

    assert!(second_output.status.success());
    let requests = server.finish();
    assert_eq!(requests[1]["input"].as_array().map(Vec::len), Some(4));
    assert_eq!(requests[1]["input"][1]["content"], "First question");
    assert_eq!(requests[1]["input"][2]["content"], "Final answer");
    assert_eq!(requests[1]["input"][3]["content"], "Second question");
}

#[test]
fn subsequent_turn_reconstructs_semantic_conversation() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First answer",
        },
        MockResponse::Success {
            response_id: "resp_second",
            assistant_text: "Second answer",
        },
    ]);
    let data_directory = temporary_data_directory();
    let first_output = configured_command(&server, &data_directory)
        .args([":turn", "First question"])
        .output()
        .expect("the first turn should run");
    assert!(first_output.status.success());
    let conversation_id = reported_conversation_id(&first_output.stderr);

    let second_output = configured_command(&server, &data_directory)
        .args([
            ":turn",
            "--conversation",
            &conversation_id,
            "Second question",
        ])
        .output()
        .expect("the second turn should run");

    assert!(second_output.status.success());
    assert_eq!(
        String::from_utf8(second_output.stdout).expect("standard output should be UTF-8"),
        "Second answer\n"
    );
    let requests = server.finish();
    assert!(requests[1].get("previous_response_id").is_none());
    assert_eq!(requests[1]["input"].as_array().map(Vec::len), Some(4));
    assert_eq!(requests[1]["input"][1]["content"], "First question");
    assert_eq!(requests[1]["input"][2]["content"], "First answer");
    assert_eq!(requests[1]["input"][3]["content"], "Second question");
}

#[test]
fn failed_user_turn_is_included_in_the_next_local_reconstruction() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First answer",
        },
        MockResponse::Failure {
            status: "500 Internal Server Error",
        },
        MockResponse::Success {
            response_id: "resp_after_failure",
            assistant_text: "Recovered answer",
        },
    ]);
    let data_directory = temporary_data_directory();
    let first_output = configured_command(&server, &data_directory)
        .args([":turn", "First question"])
        .output()
        .expect("the first turn should run");
    let conversation_id = reported_conversation_id(&first_output.stderr);
    let failed_output = configured_command(&server, &data_directory)
        .args([
            ":turn",
            "--conversation",
            &conversation_id,
            "Failed question",
        ])
        .output()
        .expect("the failed turn should run");
    assert!(!failed_output.status.success());
    assert_eq!(
        reported_conversation_id(&failed_output.stderr),
        conversation_id
    );
    let invocation_failure = persisted_events(&data_directory, &conversation_id)
        .into_iter()
        .rev()
        .find(|event| event["type"] == "model_response")
        .expect("the failed terminal model response should be persisted");
    assert_eq!(invocation_failure["outcome"]["type"], "failed");
    assert_eq!(
        invocation_failure["outcome"]["failure"]["category"],
        "provider_failure"
    );
    assert_eq!(
        invocation_failure["outcome"]["failure"]["message"],
        "The model provider failed the invocation."
    );
    assert!(!invocation_failure.to_string().contains("request rejected"));

    let recovered_output = configured_command(&server, &data_directory)
        .args([
            ":turn",
            "--conversation",
            &conversation_id,
            "Recovery question",
        ])
        .output()
        .expect("the recovery turn should run");

    assert!(recovered_output.status.success());
    let requests = server.finish();
    assert!(requests[2].get("previous_response_id").is_none());
    assert_eq!(requests[2]["input"].as_array().map(Vec::len), Some(5));
    assert_eq!(requests[2]["input"][3]["content"], "Failed question");
}

#[test]
fn authentication_failure_exits_unsuccessfully() {
    let server = MockOpenAiServer::start(vec![MockResponse::Failure {
        status: "401 Unauthorized",
    }]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["Question"])
        .output()
        .expect("tog should run");

    assert!(!command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        ""
    );
    assert!(String::from_utf8(command_output.stderr)
        .expect("standard error should be UTF-8")
        .contains("## model_response failed complete: The model provider could not authenticate the invocation.\n"));
    assert_eq!(server.finish().len(), 1);
}

#[test]
fn openrouter_selected_by_driver_flag_uses_chat_completions() {
    let server = MockOpenRouterServer::start(vec![OPENROUTER_CHAT_STREAM]);
    let data_directory = temporary_data_directory();

    let command_output = configured_openrouter_command(&server, &data_directory)
        .args(["--driver", "openrouter-completions", "say", "hi"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Hello\n"
    );
    let standard_error =
        String::from_utf8(command_output.stderr.clone()).expect("standard error should be UTF-8");
    assert!(standard_error.contains("## waiting for model openrouter/auto\n"));
    let conversation_id = reported_conversation_id(&command_output.stderr);
    let events = persisted_events(&data_directory, &conversation_id);
    let model_request = &events[4];
    assert_eq!(model_request["source"]["provider"], "openrouter");
    assert_eq!(model_request["source"]["model"], "openrouter/auto");
    let requests = server.finish();
    assert_eq!(requests[0]["model"], "openrouter/auto");
    assert_eq!(requests[0]["stream"], true);
    assert_eq!(requests[0]["messages"][0]["role"], "user");
    assert!(
        requests[0]["messages"][0]["content"]
            .as_str()
            .expect("the observation message should be text")
            .starts_with("[Observation] [cli.cwd]: ")
    );
    assert_eq!(requests[0]["messages"][1]["role"], "user");
    assert_eq!(requests[0]["messages"][1]["content"], "say hi");
}

#[test]
fn openrouter_defaults_to_openai_driver() {
    let server = MockOpenAiServer::start(vec![MockResponse::Success {
        response_id: "resp_default",
        assistant_text: "Hello",
    }]);
    let data_directory = temporary_data_directory();

    let command_output = configured_command(&server, &data_directory)
        .args(["say", "hi"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    let requests = server.finish();
    assert_eq!(requests[0]["model"], "gpt-5.6");
}

#[test]
fn openrouter_responses_defaults_to_deepseek_flash() {
    let server = MockOpenRouterServer::start(vec![OPENROUTER_RESPONSES_ANSWER_STREAM]);
    let data_directory = temporary_data_directory();

    let command_output = configured_openrouter_command(&server, &data_directory)
        .args(["--driver", "openrouter-responses", "say", "hi"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    let standard_error =
        String::from_utf8(command_output.stderr).expect("standard error should be UTF-8");
    assert!(standard_error.contains("## waiting for model deepseek/deepseek-v4.1-flash\n"));
    let requests = server.finish();
    assert_eq!(requests[0]["model"], "deepseek/deepseek-v4.1-flash");
}

#[test]
fn gemini_interactions_defaults_to_gemini_helium_and_streams_an_answer() {
    let server = MockGeminiServer::start(vec![GEMINI_ANSWER_STREAM]);
    let data_directory = temporary_data_directory();

    let command_output = configured_gemini_command(&server, &data_directory)
        .args(["--driver", "gemini-interactions", "say", "hi"])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Hello\n"
    );
    let standard_error =
        String::from_utf8(command_output.stderr.clone()).expect("standard error should be UTF-8");
    assert!(standard_error.contains("## waiting for model gemini-helium\n"));
    let conversation_id = reported_conversation_id(&command_output.stderr);
    let events = persisted_events(&data_directory, &conversation_id);
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "model_specific_event"),
        "the partial content must not be persisted"
    );
    let model_request = events
        .iter()
        .find(|event| event["type"] == "model_request")
        .expect("the model request should be persisted");
    assert_eq!(model_request["source"]["provider"], "gemini");
    assert_eq!(model_request["source"]["model"], "gemini-helium");
    let assistant = events
        .iter()
        .find(|event| event["type"] == "assistant_response")
        .expect("the completed assistant output should be persisted");
    assert_eq!(assistant["content"], "Hello");
    let model_response = events
        .iter()
        .find(|event| event["type"] == "model_response")
        .expect("the terminal model response should be persisted");
    assert_eq!(model_response["usage"]["input_tokens"], 8);
    assert_eq!(model_response["usage"]["output_tokens"], 4);
    assert_eq!(model_response["usage"]["total_tokens"], 12);
    let requests = server.finish();
    assert_eq!(requests[0]["model"], "gemini-helium");
    assert_eq!(requests[0]["stream"], true);
    assert_eq!(requests[0]["store"], false);
    assert_eq!(requests[0]["input"][0]["type"], "user_input");
    assert!(
        requests[0]["input"][0]["content"][0]["text"]
            .as_str()
            .expect("the observation input should be text")
            .starts_with("[Observation] [cli.cwd]: ")
    );
    assert_eq!(requests[0]["input"][1]["type"], "user_input");
    assert_eq!(requests[0]["input"][1]["content"][0]["text"], "say hi");
}

#[test]
fn openrouter_stream_emits_partial_content_events_at_medium_verbosity() {
    let server = MockOpenRouterServer::start(vec![OPENROUTER_CHAT_STREAM]);
    let data_directory = temporary_data_directory();

    let command_output = configured_openrouter_command(&server, &data_directory)
        .args([
            "--driver",
            "openrouter-completions",
            "--verbosity",
            "medium",
            "say",
            "hi",
        ])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Hello\n"
    );
    let standard_error =
        String::from_utf8(command_output.stderr.clone()).expect("standard error should be UTF-8");
    assert!(standard_error.contains("## model_specific_event content_delta: Hello\n"));
    let conversation_id = reported_conversation_id(&command_output.stderr);
    let events = persisted_events(&data_directory, &conversation_id);
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "model_specific_event"),
        "the partial content must not be persisted"
    );
    let assistant = events
        .iter()
        .find(|event| event["type"] == "assistant_response")
        .expect("the completed assistant output should be persisted");
    assert_eq!(assistant["content"], "Hello");
    server.finish();
}

#[test]
fn openrouter_responses_driver_streams_an_answer_and_records_usage_and_cost() {
    let server = MockOpenRouterServer::start(vec![OPENROUTER_RESPONSES_ANSWER_STREAM]);
    let data_directory = temporary_data_directory();

    let command_output = configured_openrouter_command(&server, &data_directory)
        .args([
            "--driver",
            "openrouter-responses",
            "--model",
            "openai/gpt-5.6",
            "--verbosity",
            "high",
            "say",
            "hi",
        ])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Hello\n"
    );
    let standard_error =
        String::from_utf8(command_output.stderr.clone()).expect("standard error should be UTF-8");
    assert!(standard_error.contains("## waiting for model openai/gpt-5.6\n"));
    assert!(
        standard_error.contains("## model_specific_event content_delta: Hello\n"),
        "the streamed progress must reach live subscribers"
    );
    let conversation_id = reported_conversation_id(&command_output.stderr);
    let events = persisted_events(&data_directory, &conversation_id);
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "model_specific_event"),
        "the progress events must not be persisted"
    );
    let model_response = events
        .iter()
        .find(|event| event["type"] == "model_response")
        .expect("the terminal model response should be persisted");
    assert_eq!(model_response["usage"]["input_tokens"], 8);
    assert_eq!(model_response["usage"]["output_tokens"], 4);
    assert_eq!(model_response["usage"]["total_tokens"], 12);
    assert_eq!(model_response["usage"]["cost_usd"], 0.0003);
    let requests = server.finish();
    assert_eq!(requests[0]["model"], "openai/gpt-5.6");
    assert_eq!(requests[0]["stream"], true);
    assert_eq!(requests[0]["reasoning"]["summary"], "auto");
    assert!(
        requests[0].get("store").is_none(),
        "the stateless Responses API must not be asked to store the response"
    );
    assert_eq!(requests[0]["input"][0]["type"], "message");
    assert!(
        requests[0]["input"][0]["content"][0]["text"]
            .as_str()
            .expect("the observation input should be text")
            .starts_with("[Observation] [cli.cwd]: ")
    );
    assert_eq!(requests[0]["input"][1]["type"], "message");
    assert_eq!(requests[0]["input"][1]["content"][0]["text"], "say hi");
}

#[test]
fn openrouter_responses_tool_round_replays_reasoning_and_outputs_into_the_next_request() {
    let server = MockOpenRouterServer::start(vec![
        OPENROUTER_RESPONSES_REASONING_TOOL_STREAM,
        OPENROUTER_RESPONSES_ANSWER_STREAM,
        OPENROUTER_RESPONSES_ANSWER_STREAM,
    ]);
    let data_directory = temporary_data_directory();

    let command_output = configured_openrouter_command(&server, &data_directory)
        .args([
            "--driver",
            "openrouter-responses",
            "--model",
            "openai/gpt-5.6",
            "run pwd",
        ])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Hello\n"
    );
    let conversation_id = reported_conversation_id(&command_output.stderr);

    let restarted_output = tog_command()
        .env("OPENROUTER_API_KEY", "test-key")
        .env("TOG_OPENROUTER_BASE_URL", &server.base_url)
        .env("TOG_DATA_DIR", &data_directory)
        .args([
            "--conversation",
            &conversation_id,
            "--driver",
            "openrouter-responses",
            "--model",
            "openai/gpt-5.6",
            "continue",
        ])
        .output()
        .expect("the reopened session should run");
    assert!(restarted_output.status.success());

    let requests = server.finish();
    assert_eq!(requests.len(), 3, "tool round, continuation, then restart");
    let continuation_input = requests[1]["input"]
        .as_array()
        .expect("the follow-up request should carry input items");
    assert_eq!(
        continuation_input
            .iter()
            .map(|item| {
                item["type"]
                    .as_str()
                    .expect("the provider input item must carry a type")
            })
            .collect::<Vec<_>>(),
        [
            "message",
            "message",
            "reasoning",
            "function_call",
            "function_call_output"
        ],
        "reasoning is replayed before the completed call and its result"
    );
    let reasoned = continuation_input
        .iter()
        .find(|item| item["type"] == "reasoning")
        .expect("the follow-up request should replay the reasoning item");
    assert_eq!(reasoned["id"], "rs_1");
    assert_eq!(reasoned["encrypted_content"], "gAAAA-continue");
    let function_call = continuation_input
        .iter()
        .find(|item| item["type"] == "function_call")
        .expect("the follow-up request should replay the function call");
    assert_eq!(function_call["call_id"], "call_pwd");
    let function_output = continuation_input
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .expect("the follow-up request should replay the tool result");
    assert_eq!(function_output["call_id"], "call_pwd");

    let restarted_input = requests[2]["input"]
        .as_array()
        .expect("the restart request should carry input items");
    assert_eq!(
        restarted_input
            .iter()
            .map(|item| {
                item["type"]
                    .as_str()
                    .expect("the provider input item must carry a type")
            })
            .collect::<Vec<_>>(),
        [
            "message",
            "message",
            "reasoning",
            "function_call",
            "function_call_output",
            "message",
            "message"
        ],
        "a restarted session rebuilds the full history, then appends the new request"
    );
    assert_eq!(
        restarted_input
            .last()
            .expect("the restarted input should end with the new request")["content"][0]["text"],
        "continue"
    );
}

#[test]
fn interrupted_responses_stream_fails_without_persisting_outputs_or_executing_tools() {
    let server = MockOpenRouterServer::start(vec![OPENROUTER_RESPONSES_INTERRUPTED_STREAM]);
    let data_directory = temporary_data_directory();

    let command_output = configured_openrouter_command(&server, &data_directory)
        .args(["--driver", "openrouter-responses", "run pwd"])
        .output()
        .expect("tog should run");

    assert!(!command_output.status.success());
    let standard_error =
        String::from_utf8(command_output.stderr.clone()).expect("standard error should be UTF-8");
    assert!(standard_error.contains("## waiting for model deepseek/deepseek-v4.1-flash\n"));
    let conversation_id = reported_conversation_id(&command_output.stderr);
    let events = persisted_events(&data_directory, &conversation_id);
    assert!(
        !events.iter().any(|event| event["type"] == "tool_request"),
        "a partial tool request must not be persisted"
    );
    assert!(
        !events.iter().any(|event| event["type"] == "tool_response"),
        "no tool may execute before its request is persisted"
    );
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "assistant_response"),
        "no durable answer may be reconstructed from streamed progress"
    );
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "model_response" && event["outcome"]["type"] == "failed"),
        "an interrupted stream must record a failed model response"
    );
    server.finish();
}

#[test]
fn openrouter_tool_round_returns_the_result_to_the_model() {
    let server =
        MockOpenRouterServer::start(vec![OPENROUTER_TOOL_CALL_STREAM, OPENROUTER_CHAT_STREAM]);
    let data_directory = temporary_data_directory();

    let command_output = configured_openrouter_command(&server, &data_directory)
        .args([
            "--driver",
            "openrouter-completions",
            "run pwd and describe it",
        ])
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    assert_eq!(
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8"),
        "Hello\n"
    );
    let requests = server.finish();
    assert_eq!(requests.len(), 2);
    let messages = requests[1]["messages"]
        .as_array()
        .expect("the follow-up request should contain messages");
    let tool_call = messages
        .iter()
        .find(|message| message["role"] == "assistant")
        .expect("the follow-up request should contain the assistant tool call");
    assert_eq!(tool_call["tool_calls"][0]["id"], "call_pwd");
    assert_eq!(
        tool_call["tool_calls"][0]["function"]["name"],
        "shell_execute"
    );
    let tool_message = messages
        .iter()
        .find(|message| message["role"] == "tool")
        .expect("the follow-up request should contain the tool result");
    assert_eq!(tool_message["tool_call_id"], "call_pwd");
    let output: Value = serde_json::from_str(
        tool_message["content"]
            .as_str()
            .expect("the tool content should be a JSON string"),
    )
    .expect("the tool content should be JSON");
    assert_eq!(output["type"], "succeeded");
}

#[test]
fn turn_rejects_a_missing_user_prompt() {
    let command_output = tog_command().output().expect("tog should run");

    assert!(!command_output.status.success());
    let standard_error =
        String::from_utf8(command_output.stderr).expect("standard error should be UTF-8");
    assert!(standard_error.contains("required"));
    assert!(standard_error.contains("Usage: tog [:turn] [OPTIONS] <USER_PROMPT>..."));
}

#[test]
fn help_lists_the_colon_prefixed_turn_command() {
    let command_output = tog_command()
        .arg("--help")
        .output()
        .expect("tog should run");

    assert!(command_output.status.success());
    let standard_output =
        String::from_utf8(command_output.stdout).expect("standard output should be UTF-8");
    assert!(standard_output.contains(":turn"));
    assert!(!standard_output.contains("\n  help"));
}

#[test]
fn log_dumps_the_conversation_log_as_json_lines() {
    let server = MockOpenAiServer::start(vec![MockResponse::Success {
        response_id: "resp_log",
        assistant_text: "Hello",
    }]);
    let data_directory = temporary_data_directory();
    let turn_output = configured_command(&server, &data_directory)
        .args(["say", "hi"])
        .output()
        .expect("the turn should run");
    assert!(turn_output.status.success());
    let conversation_id = reported_conversation_id(&turn_output.stderr);

    let log_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":log", &conversation_id])
        .output()
        .expect("the log command should run");

    assert!(log_output.status.success());
    let standard_output =
        String::from_utf8(log_output.stdout.clone()).expect("standard output should be UTF-8");
    assert!(standard_output.ends_with('\n'));
    assert_eq!(
        logged_events(&log_output.stdout),
        persisted_events(&data_directory, &conversation_id)
    );
    server.finish();
}

#[test]
fn log_accepts_an_explicit_conversation_identifier() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First answer",
        },
        MockResponse::Success {
            response_id: "resp_second",
            assistant_text: "Second answer",
        },
    ]);
    let data_directory = temporary_data_directory();
    let first_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    let first_conversation_id = reported_conversation_id(&first_output.stderr);
    configured_command(&server, &data_directory)
        .args(["Second question"])
        .output()
        .expect("the second turn should run");

    let explicit_log = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":log", &first_conversation_id])
        .output()
        .expect("the log command should run");
    assert!(explicit_log.status.success());
    assert_eq!(
        logged_events(&explicit_log.stdout),
        persisted_events(&data_directory, &first_conversation_id)
    );
    server.finish();
}

#[test]
fn log_readable_mode_prints_concise_event_summaries() {
    let server = MockOpenAiServer::start(vec![MockResponse::Success {
        response_id: "resp_readable",
        assistant_text: "Hello",
    }]);
    let data_directory = temporary_data_directory();
    let turn_output = configured_command(&server, &data_directory)
        .args(["say", "hi"])
        .output()
        .expect("the turn should run");
    assert!(turn_output.status.success());
    let conversation_id = reported_conversation_id(&turn_output.stderr);

    let log_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":log", "--readable", &conversation_id])
        .output()
        .expect("the log command should run");

    assert!(log_output.status.success());
    let standard_output =
        String::from_utf8(log_output.stdout.clone()).expect("standard output should be UTF-8");
    let first_line = standard_output
        .lines()
        .next()
        .expect("the readable log should open with a conversation header");
    assert_eq!(first_line, format!("# conversation {conversation_id}"));
    assert!(
        standard_output.contains("## user say hi"),
        "the readable log should summarize the user message: {standard_output}"
    );
    assert!(
        standard_output.contains("## assistant_response Hello"),
        "the readable log should summarize the assistant message: {standard_output}"
    );
    server.finish();
}

#[test]
fn log_without_a_selection_reports_no_current_conversation() {
    let data_directory = temporary_data_directory();

    let command_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .arg(":log")
        .output()
        .expect("the log command should run");

    assert!(!command_output.status.success());
    let standard_error =
        String::from_utf8(command_output.stderr).expect("standard error should be UTF-8");
    assert!(
        standard_error.contains("no current conversation is selected"),
        "a log without a selection should report it: {standard_error}"
    );
}

fn temporary_source_file(file_name: &str, bytes: &[u8]) -> PathBuf {
    let directory = temporary_data_directory().join("sources");
    std::fs::create_dir_all(&directory).expect("the source directory should be created");
    let path = directory.join(file_name);
    std::fs::write(&path, bytes).expect("the source file should be written");
    path
}

fn source_path_text(source_path: &Path) -> String {
    source_path.to_string_lossy().into_owned()
}

fn added_asset_line(stdout: &[u8]) -> Value {
    let standard_output =
        String::from_utf8(stdout.to_vec()).expect("standard output should be UTF-8");
    serde_json::from_str(standard_output.trim()).expect("the added asset line should be JSON")
}

fn listed_assets(stdout: &[u8]) -> Vec<Value> {
    String::from_utf8(stdout.to_vec())
        .expect("standard output should be UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("each asset line should be JSON"))
        .collect()
}

#[test]
fn asset_add_stores_a_file_with_defaults() {
    let data_directory = temporary_data_directory();
    let source_path = temporary_source_file(
        "screenshot.png",
        &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
    );
    let source_bytes = std::fs::read(&source_path).expect("the source file should be readable");

    let command_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "add", &source_path_text(&source_path)])
        .output()
        .expect("the asset add command should run");

    assert!(command_output.status.success());
    let asset_line = added_asset_line(&command_output.stdout);
    let asset_id = asset_line["id"]
        .as_str()
        .expect("the asset id should be reported")
        .to_owned();

    assert!(asset_id.starts_with("ast_"));
    assert_eq!(asset_line["name"], "screenshot.png");
    assert_eq!(asset_line["mime_type"], "image/png");
    assert_eq!(asset_line["byte_size"], source_bytes.len() as u64);
    assert!(
        data_directory
            .join("assets")
            .join(&asset_id)
            .join("content")
            .exists()
    );
}

#[test]
fn asset_add_accepts_name_and_mime_type_overrides() {
    let data_directory = temporary_data_directory();
    let source_path = temporary_source_file("mystery.bin", b"some bytes");

    let command_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([
            ":asset",
            "add",
            "--name",
            "custom-name.bin",
            "--mime-type",
            "application/x-custom",
            &source_path_text(&source_path),
        ])
        .output()
        .expect("the asset add command should run");

    assert!(command_output.status.success());
    let asset_line = added_asset_line(&command_output.stdout);
    assert_eq!(asset_line["name"], "custom-name.bin");
    assert_eq!(asset_line["mime_type"], "application/x-custom");
    assert_eq!(asset_line["byte_size"], b"some bytes".len() as u64);
}

#[test]
fn asset_add_falls_back_to_octet_stream_for_unknown_content() {
    let data_directory = temporary_data_directory();
    let source_path = temporary_source_file("notes.txt", b"plain text");

    let command_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "add", &source_path_text(&source_path)])
        .output()
        .expect("the asset add command should run");

    assert!(command_output.status.success());
    assert_eq!(
        added_asset_line(&command_output.stdout)["mime_type"],
        "application/octet-stream"
    );
}

#[test]
fn asset_list_reports_added_assets_as_json_lines() {
    let data_directory = temporary_data_directory();
    let first_source = temporary_source_file("first.txt", b"first");
    let second_source = temporary_source_file("second.txt", b"second");

    tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "add", &source_path_text(&first_source)])
        .output()
        .expect("the first asset should be added");
    tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "add", &source_path_text(&second_source)])
        .output()
        .expect("the second asset should be added");

    let list_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "list"])
        .output()
        .expect("the asset list command should run");

    assert!(list_output.status.success());
    let assets = listed_assets(&list_output.stdout);
    assert_eq!(assets.len(), 2);
    let mut names = assets
        .iter()
        .map(|asset| {
            asset["name"]
                .as_str()
                .expect("each asset name should be a string")
        })
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(names, ["first.txt", "second.txt"]);
}

#[test]
fn stored_assets_remain_available_when_the_source_changes_or_disappears() {
    let data_directory = temporary_data_directory();
    let source_path = temporary_source_file("mutable.txt", b"original");

    tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "add", &source_path_text(&source_path)])
        .output()
        .expect("the asset should be added");
    std::fs::remove_file(&source_path).expect("the source file should be removed");

    let list_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "list"])
        .output()
        .expect("the asset list command should run");

    assert!(list_output.status.success());
    let assets = listed_assets(&list_output.stdout);
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0]["name"], "mutable.txt");
    assert_eq!(assets[0]["byte_size"], b"original".len() as u64);
    let asset_id = assets[0]["id"]
        .as_str()
        .expect("the asset id should be reported")
        .to_owned();
    let stored_content = std::fs::read(
        data_directory
            .join("assets")
            .join(&asset_id)
            .join("content"),
    )
    .expect("the stored content should still exist");
    assert_eq!(stored_content, b"original");
}

#[test]
fn asset_add_reports_a_missing_source_file() {
    let data_directory = temporary_data_directory();
    let missing_path = temporary_data_directory().join("missing.txt");

    let command_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":asset", "add", &source_path_text(&missing_path)])
        .output()
        .expect("the asset add command should run");

    assert!(!command_output.status.success());
    let standard_error =
        String::from_utf8(command_output.stderr).expect("standard error should be UTF-8");
    assert!(standard_error.contains("Error:"));
}

#[test]
fn a_plain_turn_continues_the_current_conversation() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First answer",
        },
        MockResponse::Success {
            response_id: "resp_second",
            assistant_text: "Second answer",
        },
    ]);
    let data_directory = temporary_data_directory();

    let first_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    assert!(first_output.status.success());
    let first_conversation_id = reported_conversation_id(&first_output.stderr);

    let second_output = configured_command(&server, &data_directory)
        .args(["Second question"])
        .output()
        .expect("the second turn should run");
    assert!(second_output.status.success());
    let second_conversation_id = reported_conversation_id(&second_output.stderr);

    assert_eq!(
        second_conversation_id, first_conversation_id,
        "successive invocations in one shell should continue the same conversation"
    );
    let events = persisted_events(&data_directory, &first_conversation_id);
    let user_messages = events
        .iter()
        .filter(|event| event["type"] == "user")
        .map(|event| {
            event["content"][0]["value"]
                .as_str()
                .expect("the user message should be text")
        })
        .collect::<Vec<_>>();
    assert_eq!(user_messages, ["First question", "Second question"]);
    let requests = server.finish();
    assert_eq!(requests[1]["input"].as_array().map(Vec::len), Some(4));
    assert_eq!(requests[1]["input"][3]["content"], "Second question");
}

#[test]
fn separate_shells_have_independent_conversations() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_one",
            assistant_text: "One",
        },
        MockResponse::Success {
            response_id: "resp_two",
            assistant_text: "Two",
        },
    ]);
    let data_directory = temporary_data_directory();

    let first_output = configured_new_session_command(&server, &data_directory, &["First shell"])
        .output()
        .expect("the first shell should run");
    assert!(first_output.status.success());
    let first_conversation_id = reported_conversation_id(&first_output.stderr);

    let second_output = configured_new_session_command(&server, &data_directory, &["Second shell"])
        .output()
        .expect("the second shell should run");
    assert!(second_output.status.success());
    let second_conversation_id = reported_conversation_id(&second_output.stderr);

    assert_ne!(
        second_conversation_id, first_conversation_id,
        "separate shells should start independent conversations"
    );
    assert_eq!(
        persisted_events(&data_directory, &first_conversation_id).len(),
        8
    );
    assert_eq!(
        persisted_events(&data_directory, &second_conversation_id).len(),
        8
    );
    server.finish();
}

#[test]
fn changing_directories_preserves_the_current_conversation() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First answer",
        },
        MockResponse::Success {
            response_id: "resp_second",
            assistant_text: "Second answer",
        },
    ]);
    let data_directory = temporary_data_directory();
    let other_directory = temporary_data_directory();
    std::fs::create_dir_all(&other_directory).expect("the other directory should be created");

    let first_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    assert!(first_output.status.success());
    let conversation_id = reported_conversation_id(&first_output.stderr);

    let mut second_command = configured_command(&server, &data_directory);
    second_command
        .current_dir(&other_directory)
        .args(["Second question"]);
    let second_output = second_command.output().expect("the second turn should run");
    assert!(second_output.status.success());
    assert_eq!(
        reported_conversation_id(&second_output.stderr),
        conversation_id,
        "changing directories should preserve the current conversation"
    );
    server.finish();
}

#[test]
fn a_new_turn_selects_a_fresh_conversation() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First",
        },
        MockResponse::Success {
            response_id: "resp_new",
            assistant_text: "New",
        },
        MockResponse::Success {
            response_id: "resp_third",
            assistant_text: "Third",
        },
    ]);
    let data_directory = temporary_data_directory();

    configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    let new_output = configured_command(&server, &data_directory)
        .args([":turn", "--new", "Fresh start"])
        .output()
        .expect("the new turn should run");
    assert!(new_output.status.success());
    let new_conversation_id = reported_conversation_id(&new_output.stderr);

    let follow_up_output = configured_command(&server, &data_directory)
        .args(["Follow-up"])
        .output()
        .expect("the follow-up turn should run");
    assert!(follow_up_output.status.success());
    assert_eq!(
        reported_conversation_id(&follow_up_output.stderr),
        new_conversation_id,
        "a new turn should become the current conversation"
    );
    server.finish();
}

#[test]
fn an_explicit_conversation_turn_does_not_change_selection() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_one",
            assistant_text: "One",
        },
        MockResponse::Success {
            response_id: "resp_two",
            assistant_text: "Two",
        },
        MockResponse::Success {
            response_id: "resp_explicit",
            assistant_text: "Explicit",
        },
        MockResponse::Success {
            response_id: "resp_after",
            assistant_text: "After",
        },
    ]);
    let data_directory = temporary_data_directory();

    let first_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    let first_conversation_id = reported_conversation_id(&first_output.stderr);
    let second_output = configured_command(&server, &data_directory)
        .args([":turn", "--new", "Fresh start"])
        .output()
        .expect("the second turn should run");
    let second_conversation_id = reported_conversation_id(&second_output.stderr);

    let explicit_output = configured_command(&server, &data_directory)
        .args([
            ":turn",
            "--conversation",
            &first_conversation_id,
            "Explicit question",
        ])
        .output()
        .expect("the explicit turn should run");
    assert!(explicit_output.status.success());
    assert_eq!(
        reported_conversation_id(&explicit_output.stderr),
        first_conversation_id
    );

    let default_output = configured_command(&server, &data_directory)
        .args(["Continue"])
        .output()
        .expect("the default turn should run");
    assert!(default_output.status.success());
    assert_eq!(
        reported_conversation_id(&default_output.stderr),
        second_conversation_id,
        "an explicit conversation turn must not change the current selection"
    );
    server.finish();
}

#[test]
fn conversation_resume_makes_an_existing_conversation_current() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_one",
            assistant_text: "One",
        },
        MockResponse::Success {
            response_id: "resp_two",
            assistant_text: "Two",
        },
        MockResponse::Success {
            response_id: "resp_three",
            assistant_text: "Three",
        },
    ]);
    let data_directory = temporary_data_directory();

    let first_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    let first_conversation_id = reported_conversation_id(&first_output.stderr);
    configured_command(&server, &data_directory)
        .args([":turn", "--new", "Fresh start"])
        .output()
        .expect("the second turn should run");

    let resume_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":conversation", "resume", &first_conversation_id])
        .output()
        .expect("the resume command should run");
    assert!(resume_output.status.success());

    let resumed_output = configured_command(&server, &data_directory)
        .args(["Back to it"])
        .output()
        .expect("the resumed turn should run");
    assert!(resumed_output.status.success());
    assert_eq!(
        reported_conversation_id(&resumed_output.stderr),
        first_conversation_id,
        "resuming should make the conversation current"
    );
    server.finish();
}

#[test]
fn an_explicit_conversation_turn_does_not_require_session_state() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First",
        },
        MockResponse::Success {
            response_id: "resp_explicit",
            assistant_text: "Explicit",
        },
    ]);
    let data_directory = temporary_data_directory();

    let first_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    let conversation_id = reported_conversation_id(&first_output.stderr);
    std::fs::remove_dir_all(data_directory.join("sessions"))
        .expect("the sessions directory should be removed");

    let explicit_output = configured_command(&server, &data_directory)
        .args([
            ":turn",
            "--conversation",
            &conversation_id,
            "Explicit question",
        ])
        .output()
        .expect("the explicit turn should run");
    assert!(explicit_output.status.success());
    assert_eq!(
        reported_conversation_id(&explicit_output.stderr),
        conversation_id,
        "an explicit conversation turn must work without any session state"
    );
    server.finish();
}

#[test]
fn log_without_an_identifier_dumps_the_current_conversation() {
    let server = MockOpenAiServer::start(vec![MockResponse::Success {
        response_id: "resp_log",
        assistant_text: "Hello",
    }]);
    let data_directory = temporary_data_directory();

    let turn_output = configured_command(&server, &data_directory)
        .args(["say", "hi"])
        .output()
        .expect("the turn should run");
    assert!(turn_output.status.success());
    let conversation_id = reported_conversation_id(&turn_output.stderr);

    let log_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .arg(":log")
        .output()
        .expect("the log command should run");
    assert!(log_output.status.success());
    assert_eq!(
        logged_events(&log_output.stdout),
        persisted_events(&data_directory, &conversation_id)
    );
    server.finish();
}

#[test]
fn conversation_resume_reports_a_missing_conversation() {
    let data_directory = temporary_data_directory();
    let missing_id = format!("cnv_{}", uuid::Uuid::now_v7().simple());

    let command_output = tog_command()
        .env("TOG_DATA_DIR", &data_directory)
        .args([":conversation", "resume", &missing_id])
        .output()
        .expect("the resume command should run");

    assert!(!command_output.status.success());
    let standard_error =
        String::from_utf8(command_output.stderr).expect("standard error should be UTF-8");
    assert!(
        standard_error.contains(&missing_id),
        "a missing conversation should be reported explicitly: {standard_error}"
    );
}

#[test]
fn a_turn_continuing_a_missing_conversation_reports_it() {
    let server = MockOpenAiServer::start(vec![MockResponse::Success {
        response_id: "resp_first",
        assistant_text: "First",
    }]);
    let data_directory = temporary_data_directory();

    let turn_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    let conversation_id = reported_conversation_id(&turn_output.stderr);
    std::fs::remove_dir_all(data_directory.join("conversations").join(&conversation_id))
        .expect("the conversation directory should be removed");

    let continued_output = configured_command(&server, &data_directory)
        .args(["Continue"])
        .output()
        .expect("the continued turn should run");
    assert!(!continued_output.status.success());
    let standard_error =
        String::from_utf8(continued_output.stderr).expect("standard error should be UTF-8");
    assert!(
        standard_error.contains(&conversation_id),
        "a missing current conversation should be reported: {standard_error}"
    );
    server.finish();
}

fn instruction_events(data_directory: &Path, conversation_id: &str) -> Vec<Value> {
    persisted_events(data_directory, conversation_id)
        .into_iter()
        .filter(|event| event["type"] == "instructions")
        .collect()
}

#[test]
fn cli_turns_reconcile_loaded_instruction_changes() {
    let server = MockOpenAiServer::start(
        (0..7)
            .map(|_| MockResponse::Success {
                response_id: "resp_instructions",
                assistant_text: "Done",
            })
            .collect(),
    );
    let data_directory = temporary_data_directory();
    let working_directory = temporary_data_directory();
    fs::create_dir_all(&working_directory).expect("the working directory should be created");
    let first_path = working_directory.join("first.md");
    let second_path = working_directory.join("second.md");
    fs::write(&first_path, "First.").expect("the first instructions should be writable");
    fs::write(&second_path, "Second.").expect("the second instructions should be writable");
    let initial_path =
        std::env::join_paths(["first.md", "second.md"]).expect("the instruction path should join");

    let first_output = configured_command(&server, &data_directory)
        .current_dir(&working_directory)
        .env("TOG_INSTRUCTION_PATH", &initial_path)
        .arg("Initial")
        .output()
        .expect("the initial turn should run");
    assert!(first_output.status.success());
    let conversation_id = reported_conversation_id(&first_output.stderr);
    let initial_events = persisted_events(&data_directory, &conversation_id);
    assert_eq!(initial_events[0]["type"], "instructions");
    assert_eq!(initial_events[1]["type"], "observation");
    assert_eq!(initial_events[2]["type"], "user");

    let run_turn = |prompt: &str, path: &std::ffi::OsStr| {
        configured_command(&server, &data_directory)
            .current_dir(&working_directory)
            .env("TOG_INSTRUCTION_PATH", path)
            .args([":turn", "--conversation", &conversation_id, prompt])
            .output()
            .expect("the subsequent turn should run")
    };

    assert!(run_turn("Unchanged", &initial_path).status.success());
    assert_eq!(
        instruction_events(&data_directory, &conversation_id).len(),
        1
    );

    fs::write(&first_path, "First revised.").expect("the first instructions should change");
    assert!(run_turn("Modified", &initial_path).status.success());
    assert_eq!(
        instruction_events(&data_directory, &conversation_id).len(),
        2
    );

    fs::write(&second_path, "  \n\t").expect("the second instructions should become empty");
    assert!(run_turn("Emptied", &initial_path).status.success());
    assert_eq!(
        instruction_events(&data_directory, &conversation_id).len(),
        3
    );

    fs::write(&second_path, "Second.").expect("the second instructions should return");
    assert!(run_turn("Restored", &initial_path).status.success());
    let restored_events = instruction_events(&data_directory, &conversation_id);
    assert_eq!(restored_events.len(), 4);
    assert_eq!(
        restored_events[3]["instructions"].as_array().map(Vec::len),
        Some(2)
    );

    let reversed_path = std::env::join_paths(["second.md", "first.md"])
        .expect("the reversed instruction path should join");
    assert!(run_turn("Reordered", &reversed_path).status.success());
    let events = instruction_events(&data_directory, &conversation_id);
    assert_eq!(events.len(), 5);
    assert_eq!(
        events[4]["instructions"][0]["source"],
        fs::canonicalize(&second_path)
            .expect("the path should canonicalize")
            .to_string_lossy()
            .as_ref()
    );

    fs::remove_file(&first_path).expect("the first instructions should be removable");
    fs::remove_file(&second_path).expect("the second instructions should be removable");
    assert!(run_turn("Cleared", &reversed_path).status.success());
    let events = instruction_events(&data_directory, &conversation_id);
    assert_eq!(events.len(), 6);
    assert_eq!(events[5]["instructions"].as_array().map(Vec::len), Some(0));
    server.finish();
}

#[test]
fn changing_working_directories_changes_instructions_in_the_same_conversation() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first_directory",
            assistant_text: "First",
        },
        MockResponse::Success {
            response_id: "resp_second_directory",
            assistant_text: "Second",
        },
    ]);
    let data_directory = temporary_data_directory();
    let first_directory = temporary_data_directory();
    let second_directory = temporary_data_directory();
    fs::create_dir_all(&first_directory).expect("the first directory should be created");
    fs::create_dir_all(&second_directory).expect("the second directory should be created");
    fs::write(first_directory.join("AGENTS.md"), "First directory.")
        .expect("the first instructions should be writable");
    fs::write(second_directory.join("AGENTS.md"), "Second directory.")
        .expect("the second instructions should be writable");

    let first_output = configured_command(&server, &data_directory)
        .current_dir(&first_directory)
        .env("TOG_INSTRUCTION_PATH", "AGENTS.md")
        .arg("First")
        .output()
        .expect("the first turn should run");
    assert!(first_output.status.success());
    let conversation_id = reported_conversation_id(&first_output.stderr);
    let second_output = configured_command(&server, &data_directory)
        .current_dir(&second_directory)
        .env("TOG_INSTRUCTION_PATH", "AGENTS.md")
        .args([":turn", "--conversation", &conversation_id, "Second"])
        .output()
        .expect("the second turn should run");
    assert!(second_output.status.success());

    let events = instruction_events(&data_directory, &conversation_id);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["instructions"][0]["content"], "First directory.");
    assert_eq!(events[1]["instructions"][0]["content"], "Second directory.");
    server.finish();
}

#[test]
fn subsequent_turns_in_the_same_directory_record_no_new_observation() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first",
            assistant_text: "First answer",
        },
        MockResponse::Success {
            response_id: "resp_second",
            assistant_text: "Second answer",
        },
    ]);
    let data_directory = temporary_data_directory();

    let first_output = configured_command(&server, &data_directory)
        .args(["First question"])
        .output()
        .expect("the first turn should run");
    assert!(first_output.status.success());
    let conversation_id = reported_conversation_id(&first_output.stderr);

    let second_output = configured_command(&server, &data_directory)
        .args(["Second question"])
        .output()
        .expect("the second turn should run");
    assert!(second_output.status.success());
    assert_eq!(
        reported_conversation_id(&second_output.stderr),
        conversation_id
    );

    let events = persisted_events(&data_directory, &conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| event["type"] == "observation")
            .count(),
        1,
        "a fresh process in the same directory must not re-record the observation"
    );
    server.finish();
}

#[test]
fn changing_directories_records_a_changed_observation_with_identical_instructions() {
    let server = MockOpenAiServer::start(vec![
        MockResponse::Success {
            response_id: "resp_first_directory",
            assistant_text: "First",
        },
        MockResponse::Success {
            response_id: "resp_second_directory",
            assistant_text: "Second",
        },
    ]);
    let data_directory = temporary_data_directory();
    fs::create_dir_all(&data_directory).expect("the data directory should be created");
    let first_directory = temporary_data_directory();
    let second_directory = temporary_data_directory();
    fs::create_dir_all(&first_directory).expect("the first directory should be created");
    fs::create_dir_all(&second_directory).expect("the second directory should be created");
    let shared_instructions = data_directory.join("shared.md");
    fs::write(&shared_instructions, "Shared instructions.")
        .expect("the shared instructions should be writable");

    let first_output = configured_command(&server, &data_directory)
        .current_dir(&first_directory)
        .env("TOG_INSTRUCTION_PATH", &shared_instructions)
        .arg("First")
        .output()
        .expect("the first turn should run");
    assert!(first_output.status.success());
    let conversation_id = reported_conversation_id(&first_output.stderr);
    let second_output = configured_command(&server, &data_directory)
        .current_dir(&second_directory)
        .env("TOG_INSTRUCTION_PATH", &shared_instructions)
        .args([":turn", "--conversation", &conversation_id, "Second"])
        .output()
        .expect("the second turn should run");
    assert!(second_output.status.success());

    let events = persisted_events(&data_directory, &conversation_id);
    let observation_events = events
        .iter()
        .filter(|event| event["type"] == "observation")
        .collect::<Vec<_>>();
    assert_eq!(
        observation_events.len(),
        2,
        "moving to a new directory records the changed observation"
    );
    let canonical_directory = |directory: &Path| {
        fs::canonicalize(directory)
            .expect("the directory should canonicalize")
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(
        observation_events[0]["content"],
        canonical_directory(&first_directory)
    );
    assert_eq!(
        observation_events[1]["content"],
        canonical_directory(&second_directory)
    );
    assert_eq!(
        instruction_events(&data_directory, &conversation_id).len(),
        1,
        "identical instructions across directories record no replacement"
    );
    server.finish();
}

#[test]
fn a_loading_failure_preserves_the_previous_instructions_and_records_no_request() {
    let server = MockOpenAiServer::start(vec![MockResponse::Success {
        response_id: "resp_valid_instructions",
        assistant_text: "Done",
    }]);
    let data_directory = temporary_data_directory();
    let working_directory = temporary_data_directory();
    fs::create_dir_all(&working_directory).expect("the working directory should be created");
    fs::write(working_directory.join("first.md"), "Valid.")
        .expect("the valid instructions should be writable");
    let instruction_path =
        std::env::join_paths(["first.md", "second.md"]).expect("the instruction path should join");

    let first_output = configured_command(&server, &data_directory)
        .current_dir(&working_directory)
        .env("TOG_INSTRUCTION_PATH", &instruction_path)
        .arg("First")
        .output()
        .expect("the first turn should run");
    assert!(first_output.status.success());
    let conversation_id = reported_conversation_id(&first_output.stderr);
    let event_count = persisted_events(&data_directory, &conversation_id).len();
    fs::write(working_directory.join("second.md"), [0xff])
        .expect("the invalid instructions should be writable");

    let failed_output = configured_command(&server, &data_directory)
        .current_dir(&working_directory)
        .env("TOG_INSTRUCTION_PATH", &instruction_path)
        .args([":turn", "--conversation", &conversation_id, "Second"])
        .output()
        .expect("the failed turn should run");

    assert!(!failed_output.status.success());
    assert!(
        String::from_utf8(failed_output.stderr)
            .expect("standard error should be UTF-8")
            .contains("second.md could not be loaded")
    );
    assert_eq!(
        persisted_events(&data_directory, &conversation_id).len(),
        event_count
    );
    server.finish();
}
