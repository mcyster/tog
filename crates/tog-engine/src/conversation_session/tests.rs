use std::collections::VecDeque;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::stream;
use futures_util::{FutureExt, StreamExt};
use schemars::json_schema;
use serde_json::{Value, json};

use super::{ConversationSession, ConversationSessionProgress, MAXIMUM_CONTINUATION_ROUNDS};
use tog::conversation::{
    AssistantResponse, ConversationEvent, ConversationEventId, ConversationEventPayload,
    FailureCategory, ModelContinuation, ModelId, ModelOutcome, ModelResponse, ModelSource,
    ModelSpecificEvent, OperationFailure, ProviderId, ToolOutcome, ToolRequest, TurnOutcome,
    UserContent,
};
use tog::conversation::{ToolAvailability, ToolDefinition, ToolName};
use tog::conversation_store::ConversationStore;
use tog::model_driver::{
    ModelDriver, ModelDriverError, ModelDriverOutput, ModelDriverOutputBatch, ModelOutputStream,
    TurnInput,
};
use tog_context::toolset::{DiscoveryError, ToolProvider, Toolset};
use tog_store_local::FileConversationStore;
use tog_tools::ShellToolProvider;

fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("test").expect("the provider should be valid"),
        ModelId::from_str("test-model").expect("the model should be valid"),
    )
}

fn temporary_directory() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("tog-session-test-{}", uuid::Uuid::now_v7()))
}

fn user_content(text: &str) -> Vec<UserContent> {
    vec![UserContent::Text(text.to_owned())]
}

fn assistant_response() -> ModelDriverOutput {
    ModelDriverOutput::AssistantResponse(
        AssistantResponse::new(ConversationEventId::new(), "Hello.".to_owned())
            .expect("the assistant response should be valid"),
    )
}

fn completed_response() -> ModelDriverOutput {
    ModelDriverOutput::ModelResponse(
        ModelResponse::new(
            ConversationEventId::new(),
            Vec::new(),
            ModelOutcome::Succeeded,
            ModelContinuation::Complete,
            None,
        )
        .expect("the terminal response should be valid"),
    )
}

fn continuing_response() -> ModelDriverOutput {
    ModelDriverOutput::ModelResponse(
        ModelResponse::new(
            ConversationEventId::new(),
            Vec::new(),
            ModelOutcome::Succeeded,
            ModelContinuation::Continue,
            None,
        )
        .expect("the continuing terminal response should be valid"),
    )
}

fn failed_response(failure: FailureCategory) -> ModelDriverOutput {
    ModelDriverOutput::ModelResponse(
        ModelResponse::new(
            ConversationEventId::new(),
            Vec::new(),
            ModelOutcome::Failed {
                failure: OperationFailure::try_new(failure, "the provider failed".to_owned(), None)
                    .expect("the failure should be valid"),
            },
            ModelContinuation::Complete,
            None,
        )
        .expect("the failed terminal response should be valid"),
    )
}

fn failed_continuing_response(failure: FailureCategory) -> ModelDriverOutput {
    ModelDriverOutput::ModelResponse(
        ModelResponse::new(
            ConversationEventId::new(),
            Vec::new(),
            ModelOutcome::Failed {
                failure: OperationFailure::try_new(failure, "the provider failed".to_owned(), None)
                    .expect("the failure should be valid"),
            },
            ModelContinuation::Continue,
            None,
        )
        .expect("the failed continuing response should be valid"),
    )
}

fn reasoning_event() -> ModelDriverOutput {
    ModelDriverOutput::ModelSpecificEvent(
        ModelSpecificEvent::new(
            ConversationEventId::new(),
            "reasoning".to_owned(),
            1,
            json!({}),
            Some("Thinking.".to_owned()),
        )
        .expect("the reasoning event should be valid"),
    )
}

fn tool_request(tool_name: &str, arguments: Value) -> ModelDriverOutput {
    ModelDriverOutput::ToolRequest(
        ToolRequest::try_new(
            ConversationEventId::new(),
            ToolName::try_new(tool_name.to_owned()).expect("the tool name should be valid"),
            arguments,
            None,
        )
        .expect("the tool request should be valid"),
    )
}

fn bind_outputs(
    outputs: Vec<ModelDriverOutput>,
    model_request_id: ConversationEventId,
    unpersisted_specific_events: bool,
) -> Vec<ModelDriverOutputBatch> {
    outputs
        .into_iter()
        .map(|output| match output {
            ModelDriverOutput::AssistantResponse(response) => ModelDriverOutput::AssistantResponse(
                AssistantResponse::new(model_request_id, response.content().to_owned())
                    .expect("the assistant response should be valid"),
            ),
            ModelDriverOutput::ToolRequest(request) => ModelDriverOutput::ToolRequest(
                ToolRequest::try_new(
                    model_request_id,
                    request.tool_name().clone(),
                    request.arguments().clone(),
                    request.data().cloned(),
                )
                .expect("the tool request should be valid"),
            ),
            ModelDriverOutput::ModelSpecificEvent(event) => {
                let event = if unpersisted_specific_events {
                    ModelSpecificEvent::new_unpersisted(
                        model_request_id,
                        event.provider_event_type().to_owned(),
                        event.provider_payload_version(),
                        event.payload().clone(),
                        event.message().map(str::to_owned),
                    )
                    .expect("the specific event should be valid")
                } else {
                    ModelSpecificEvent::new(
                        model_request_id,
                        event.provider_event_type().to_owned(),
                        event.provider_payload_version(),
                        event.payload().clone(),
                        event.message().map(str::to_owned),
                    )
                    .expect("the specific event should be valid")
                };
                ModelDriverOutput::ModelSpecificEvent(event)
            }
            ModelDriverOutput::ModelResponse(response) => ModelDriverOutput::ModelResponse(
                ModelResponse::new(
                    model_request_id,
                    Vec::new(),
                    response.outcome().clone(),
                    response.continuation(),
                    response.usage().cloned(),
                )
                .expect("the terminal response should be valid"),
            ),
        })
        .map(ModelDriverOutputBatch::from)
        .collect()
}

#[derive(Default)]
struct ScriptedInvocation {
    available_tools: Vec<String>,
    tool_responses: Vec<ToolOutcome>,
    events: Vec<ConversationEvent>,
}

struct ScriptedDriver {
    source: ModelSource,
    invocations: Arc<Mutex<Vec<ScriptedInvocation>>>,
    script: Mutex<VecDeque<Vec<ModelDriverOutput>>>,
    unpersisted_specific_events: bool,
}

impl ScriptedDriver {
    fn new(script: Vec<Vec<ModelDriverOutput>>) -> Self {
        Self::with_unpersisted_specific_events(script, false)
    }

    fn new_unpersisted_specific_events(script: Vec<Vec<ModelDriverOutput>>) -> Self {
        Self::with_unpersisted_specific_events(script, true)
    }

    fn with_unpersisted_specific_events(
        script: Vec<Vec<ModelDriverOutput>>,
        unpersisted_specific_events: bool,
    ) -> Self {
        Self {
            source: source(),
            invocations: Arc::new(Mutex::new(Vec::new())),
            script: Mutex::new(script.into()),
            unpersisted_specific_events,
        }
    }
}

struct SharedScriptedDriver(Arc<ScriptedDriver>);

impl ModelDriver for ScriptedDriver {
    fn source(&self) -> &ModelSource {
        &self.source
    }

    fn invoke<'invoke>(
        &'invoke self,
        input: TurnInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>> {
        let available_tools = input
            .tools()
            .unwrap_or_default()
            .map(|tools| {
                tools
                    .tools()
                    .iter()
                    .map(|tool| tool.definition().name().as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let events = match input.events() {
            Ok(events) => events,
            Err(error) => return Box::pin(futures_util::future::ready(Err(error.into()))),
        };
        let tool_responses = events
            .iter()
            .filter_map(|event| match event.payload() {
                ConversationEventPayload::ToolResponse(response) => {
                    Some(response.outcome().clone())
                }
                _ => None,
            })
            .collect();
        let events = events.to_vec();
        self.invocations
            .lock()
            .expect("the invocation list should lock")
            .push(ScriptedInvocation {
                available_tools,
                tool_responses,
                events,
            });
        let model_request_id = input.model_request_id();
        let scripted_outputs = self
            .script
            .lock()
            .expect("the script should lock")
            .pop_front()
            .unwrap_or_default();
        let batches = bind_outputs(
            scripted_outputs,
            model_request_id,
            self.unpersisted_specific_events,
        );
        async move { Ok(stream::iter(batches.into_iter().map(Ok)).boxed()) }.boxed()
    }
}

impl ModelDriver for SharedScriptedDriver {
    fn source(&self) -> &ModelSource {
        self.0.source()
    }

    fn invoke<'invoke>(
        &'invoke self,
        input: TurnInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>> {
        self.0.invoke(input)
    }
}

fn shell_provider() -> Box<dyn ToolProvider> {
    Box::new(ShellToolProvider::new())
}

fn empty_tool_provider() -> Box<dyn ToolProvider> {
    struct EmptyToolProvider;

    impl ToolProvider for EmptyToolProvider {
        fn tools<'discovery>(
            &'discovery self,
        ) -> futures_util::future::BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
            async move { Toolset::try_new(Vec::new(), Vec::new()) }.boxed()
        }
    }

    Box::new(EmptyToolProvider)
}

#[derive(Clone)]
struct ObservingTool {
    definition: ToolDefinition,
    active: Arc<AtomicUsize>,
    maximum_active: Arc<AtomicUsize>,
    executions: Arc<Mutex<Vec<Value>>>,
}

impl ObservingTool {
    fn new() -> Self {
        Self {
            definition: ToolDefinition::try_new(
                ToolName::try_new("observe".to_owned()).expect("the tool name should be valid"),
                "Observe execution order and overlap.".to_owned(),
                json_schema!({ "type": "object" }),
                json_schema!({ "type": "object" }),
            )
            .expect("the tool definition should be valid"),
            active: Arc::new(AtomicUsize::new(0)),
            maximum_active: Arc::new(AtomicUsize::new(0)),
            executions: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl tog_context::toolset::ToolDefinition for ObservingTool {
    fn name(&self) -> &tog::conversation::ToolName {
        self.definition.name()
    }

    fn description(&self) -> &str {
        self.definition.description()
    }

    fn parameters(&self) -> &schemars::Schema {
        self.definition.parameters()
    }

    fn result(&self) -> &schemars::Schema {
        self.definition.result()
    }
}

impl tog_context::toolset::Tool for ObservingTool {
    fn execute<'execute>(
        &'execute self,
        arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.maximum_active.fetch_max(active, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.executions
                .lock()
                .expect("the execution list should lock")
                .push(arguments.clone());
            self.active.fetch_sub(1, Ordering::SeqCst);
            Ok(json!({ "observed": arguments }))
        }
        .boxed()
    }
}

struct ObservingToolProvider {
    tool: ObservingTool,
}

impl ObservingToolProvider {
    fn new() -> Self {
        Self {
            tool: ObservingTool::new(),
        }
    }
}

impl ToolProvider for ObservingToolProvider {
    fn tools<'discovery>(
        &'discovery self,
    ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
        async move { Toolset::try_new(vec![Box::new(self.tool.clone())], Vec::new()) }.boxed()
    }
}

fn loaded_events(
    directory: &std::path::Path,
    conversation_id: tog::conversation::ConversationId,
) -> Vec<ConversationEvent> {
    FileConversationStore::new(directory.to_path_buf())
        .expect("the store should reopen")
        .get(conversation_id)
        .expect("the conversation should load")
        .events()
        .to_vec()
}

fn event_type(event: &ConversationEventPayload) -> &'static str {
    match event {
        ConversationEventPayload::User(_) => "user",
        ConversationEventPayload::TurnStart(_) => "turn_start",
        ConversationEventPayload::TurnEnd(_) => "turn_end",
        ConversationEventPayload::AssistantResponse(_) => "assistant_response",
        ConversationEventPayload::ToolRequest(_) => "tool_request",
        ConversationEventPayload::ToolResponse(_) => "tool_response",
        ConversationEventPayload::ModelRequest(_) => "model_request",
        ConversationEventPayload::ModelResponse(_) => "model_response",
        ConversationEventPayload::ModelSpecificEvent(_) => "model_specific_event",
        ConversationEventPayload::Automation(_) => "automation",
        ConversationEventPayload::Context(_) => "context",
        ConversationEventPayload::Tools(_) => "tools",
    }
}

#[tokio::test]
async fn a_successful_turn_records_turn_lifecycle() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![vec![
        reasoning_event(),
        assistant_response(),
        completed_response(),
    ]]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("hello"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the invocation should complete"),
        TurnOutcome::Succeeded
    );

    assert_eq!(
        driver
            .invocations
            .lock()
            .expect("the invocation list should lock")
            .len(),
        1
    );
    let event_types = loaded_events(&directory, conversation_id)
        .iter()
        .map(|event| event_type(event.payload()))
        .collect::<Vec<_>>();
    assert!(matches!(
        event_types.as_slice(),
        [
            "user",
            "turn_start",
            "model_request",
            "model_specific_event",
            "assistant_response",
            "model_response",
            "turn_end"
        ]
    ));
}

#[tokio::test]
async fn the_session_exposes_the_discovered_toolset_as_immediate() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        shell_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("hello"))
        .expect("the request should be recorded");
    session
        .invoke(|_| Ok(()))
        .await
        .expect("the invocation should complete");

    let events = loaded_events(&directory, conversation_id);
    let tools_event = events
        .iter()
        .find_map(|event| match event.payload() {
            ConversationEventPayload::Tools(tools) => Some(tools),
            _ => None,
        })
        .expect("the tools declaration should be persisted");
    assert_eq!(tools_event.tools().len(), 4);
    assert!(
        tools_event
            .tools()
            .iter()
            .all(|tool| tool.availability() == ToolAvailability::Immediate)
    );
    assert_eq!(
        tools_event
            .tools()
            .iter()
            .map(|tool| tool.definition().name().as_str())
            .collect::<Vec<_>>(),
        ["shell_execute", "shell_wait", "shell_cancel", "stream_read"]
    );
    assert!(tools_event.version().as_str().starts_with("toolset_"));
}

#[tokio::test]
async fn a_failed_terminal_outcome_fails_the_turn() {
    let session = ConversationSession::create(
        FileConversationStore::new(temporary_directory()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(vec![vec![failed_response(
            FailureCategory::ProviderFailure,
        )]])),
        empty_tool_provider(),
    );
    session
        .add_user_request(user_content("hello"))
        .expect("the request should be recorded");

    assert!(matches!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the failed invocation should still complete"),
        TurnOutcome::Failed { .. }
    ));
}

#[tokio::test]
async fn a_stream_that_ends_without_a_terminal_response_fails_the_turn_explicitly() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(vec![vec![assistant_response()]])),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("hello"))
        .expect("the request should be recorded");

    assert!(matches!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the incomplete stream should fail the turn"),
        TurnOutcome::Failed { .. }
    ));

    let events = loaded_events(&directory, conversation_id);
    let model_responses = events
        .iter()
        .filter(|event| matches!(event.payload(), ConversationEventPayload::ModelResponse(_)))
        .count();
    assert_eq!(
        model_responses, 1,
        "the engine records one terminal response"
    );
    assert!(matches!(
        events.last().map(|event| event.payload()),
        Some(ConversationEventPayload::TurnEnd(turn_end))
            if matches!(turn_end.outcome(), TurnOutcome::Failed { .. })
    ));
}

#[tokio::test]
async fn a_terminal_response_followed_by_more_output_is_a_contract_error() {
    let driver = Arc::new(ScriptedDriver::new(vec![vec![
        completed_response(),
        assistant_response(),
    ]]));
    let session = ConversationSession::create(
        FileConversationStore::new(temporary_directory()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        empty_tool_provider(),
    );
    session
        .add_user_request(user_content("hello"))
        .expect("the request should be recorded");

    let error = session
        .invoke(|_| Ok(()))
        .await
        .expect_err("output after the terminal response should be rejected");
    assert!(error.to_string().contains("after the terminal"));
}

#[tokio::test]
async fn a_shell_request_executes_and_its_response_reaches_the_next_invocation() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![
            tool_request("shell_execute", json!({ "commands": "printf hello" })),
            continuing_response(),
        ],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        shell_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("run it"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the tool turn should complete"),
        TurnOutcome::Succeeded
    );

    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert_eq!(invocations.len(), 2);
    assert_eq!(
        invocations[1].available_tools,
        ["shell_execute", "shell_wait", "shell_cancel", "stream_read"]
    );
    assert!(invocations[1].tool_responses.iter().any(|outcome| matches!(
        outcome,
        ToolOutcome::Succeeded { value } if value["state"]["output"] == "hello"
            && value["state"]["status"] == "complete"
            && value["state"]["exit_status"]["code"] == 0
    )));
    drop(invocations);
    let events = loaded_events(&directory, conversation_id);
    assert!(events.iter().any(|event| matches!(
        event.payload(),
        ConversationEventPayload::ToolResponse(response)
            if matches!(response.outcome(), ToolOutcome::Succeeded { value } if value["state"]["output"] == "hello")
    )));
}

#[tokio::test]
async fn multiple_requests_execute_sequentially_in_request_order() {
    let directory = temporary_directory();
    let observing_tool = ObservingTool::new();
    let maximum_active = Arc::clone(&observing_tool.maximum_active);
    let executions = Arc::clone(&observing_tool.executions);
    let tool_provider = Box::new(ObservingToolProvider {
        tool: observing_tool,
    });
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![
            tool_request("observe", json!({ "order": "first" })),
            tool_request("observe", json!({ "order": "second" })),
            continuing_response(),
        ],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        tool_provider,
    );
    session
        .add_user_request(user_content("run both"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the tool turn should complete"),
        TurnOutcome::Succeeded
    );

    assert_eq!(
        maximum_active.load(Ordering::SeqCst),
        1,
        "tool executions must not overlap"
    );
    assert_eq!(
        *executions.lock().expect("the execution list should lock"),
        [json!({ "order": "first" }), json!({ "order": "second" })]
    );
    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert_eq!(invocations.len(), 2);
    assert_eq!(invocations[1].tool_responses.len(), 2);
}

#[tokio::test]
async fn assistant_text_with_tool_requests_does_not_complete_the_turn() {
    let directory = temporary_directory();
    let tool_provider = Box::new(ObservingToolProvider::new());
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![
            assistant_response(),
            tool_request("observe", json!({ "order": "first" })),
            continuing_response(),
        ],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        tool_provider,
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("keep going"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the tool turn should complete"),
        TurnOutcome::Succeeded
    );

    assert_eq!(
        driver
            .invocations
            .lock()
            .expect("the invocation list should lock")
            .len(),
        2,
        "the driver must be invoked again after the tool response"
    );
    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| { matches!(event.payload(), ConversationEventPayload::TurnEnd(_)) })
            .count(),
        1,
        "the turn must complete exactly once"
    );
}

#[tokio::test]
async fn a_tool_execution_problem_is_returned_to_the_model_without_failing_the_turn() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![
            tool_request("missing", json!({ "command": "pwd" })),
            continuing_response(),
        ],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("try it"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the tool problem should not fail the turn"),
        TurnOutcome::Succeeded
    );

    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert!(invocations[1].tool_responses.iter().any(|outcome| matches!(
        outcome,
        ToolOutcome::Failed { failure }
            if failure.category() == FailureCategory::UnknownTool
                && failure.message() == "unknown tool: missing"
                && failure.details().is_none()
    )));
    drop(invocations);
    let events = loaded_events(&directory, conversation_id);
    let tool_request = events
        .iter()
        .find_map(|event| match event.payload() {
            ConversationEventPayload::ToolRequest(request) => Some((event.id(), request.clone())),
            _ => None,
        })
        .expect("the tool request should be persisted");
    let tool_response = events
        .iter()
        .find_map(|event| match event.payload() {
            ConversationEventPayload::ToolResponse(response) => Some(response.clone()),
            _ => None,
        })
        .expect("the tool response should be persisted");
    assert_eq!(
        tool_response.tool_request_id(),
        tool_request.0,
        "the problem response must stay correlated to its request"
    );
}

#[tokio::test]
async fn a_continue_without_tool_requests_invokes_the_model_again() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![continuing_response()],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("keep thinking"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the continuing turn should complete"),
        TurnOutcome::Succeeded
    );

    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert_eq!(
        invocations.len(),
        2,
        "a continuation without tool requests still invokes the model again"
    );
    assert!(
        invocations[1].tool_responses.is_empty(),
        "no tools were requested to execute"
    );
    drop(invocations);
    let events = loaded_events(&directory, conversation_id);
    assert!(
        events
            .iter()
            .all(|event| !matches!(event.payload(), ConversationEventPayload::ToolResponse(_))),
        "no tool responses are recorded without tool requests"
    );
    assert!(matches!(
        events.last().map(|event| event.payload()),
        Some(ConversationEventPayload::TurnEnd(turn_end))
            if matches!(turn_end.outcome(), TurnOutcome::Succeeded)
    ));
}

#[tokio::test]
async fn a_failed_attempt_can_request_continuation_and_the_turn_still_succeeds() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![failed_continuing_response(FailureCategory::ProviderFailure)],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("recover"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the recovering turn should complete"),
        TurnOutcome::Succeeded
    );

    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert_eq!(
        invocations.len(),
        2,
        "a failed continuation still invokes the model again"
    );
    drop(invocations);
    let events = loaded_events(&directory, conversation_id);
    let model_responses = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ModelResponse(response) => {
                Some((response.outcome().clone(), response.continuation()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        model_responses
            .iter()
            .map(|(_, continuation)| *continuation)
            .collect::<Vec<_>>(),
        vec![ModelContinuation::Continue, ModelContinuation::Complete,],
        "the failed round records a continuation and the turn ends complete"
    );
    assert!(matches!(model_responses[0].0, ModelOutcome::Failed { .. }));
    assert!(matches!(model_responses[1].0, ModelOutcome::Succeeded));
    assert!(matches!(
        events.last().map(|event| event.payload()),
        Some(ConversationEventPayload::TurnEnd(turn_end))
            if matches!(turn_end.outcome(), TurnOutcome::Succeeded)
    ));
}

#[tokio::test]
async fn a_complete_response_answers_unexecuted_tool_requests_with_durable_failures() {
    let directory = temporary_directory();
    let tool_provider = Box::new(ObservingToolProvider::new());
    let driver = Arc::new(ScriptedDriver::new(vec![vec![
        tool_request("observe", json!({ "order": "first" })),
        completed_response(),
    ]]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        tool_provider,
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("finish"))
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the completed turn should end"),
        TurnOutcome::Succeeded
    );

    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert_eq!(
        invocations.len(),
        1,
        "the completing response does not invoke the model again"
    );
    drop(invocations);
    let events = loaded_events(&directory, conversation_id);
    let model_response = events
        .iter()
        .find_map(|event| match event.payload() {
            ConversationEventPayload::ModelResponse(response) => Some(response),
            _ => None,
        })
        .expect("the terminal model response should be recorded");
    assert!(
        matches!(model_response.outcome(), ModelOutcome::Succeeded)
            && model_response.continuation() == ModelContinuation::Complete,
        "the driver's completing response is preserved"
    );
    let tool_responses = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ToolResponse(response) => Some(response),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        tool_responses.len(),
        1,
        "every unexecuted tool request receives a durable explanation"
    );
    assert!(matches!(
        tool_responses[0].outcome(),
        ToolOutcome::Failed { failure }
            if failure.category() == FailureCategory::ExecutionFailed
                && failure.message()
                    == "The tool was not executed because the model response completed the turn."
    ));
    assert!(matches!(
        events.last().map(|event| event.payload()),
        Some(ConversationEventPayload::TurnEnd(turn_end))
            if matches!(turn_end.outcome(), TurnOutcome::Succeeded)
    ));
}

#[tokio::test]
async fn reaching_the_continuation_limit_is_reported_explicitly() {
    let directory = temporary_directory();
    let script = (0..MAXIMUM_CONTINUATION_ROUNDS)
        .map(|round| {
            vec![
                tool_request("missing", json!({ "round": round })),
                continuing_response(),
            ]
        })
        .collect();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(script)),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("loop"))
        .expect("the request should be recorded");

    let error = session
        .invoke(|_| Ok(()))
        .await
        .expect_err("the continuation limit should be reported");
    assert_eq!(
        error.to_string(),
        format!("the continuation limit of {MAXIMUM_CONTINUATION_ROUNDS} rounds was reached")
    );
    let events = loaded_events(&directory, conversation_id);
    assert!(matches!(
        events.last().map(|event| event.payload()),
        Some(ConversationEventPayload::TurnEnd(turn_end))
            if matches!(turn_end.outcome(), TurnOutcome::Failed { .. })
    ));
}

#[tokio::test]
async fn reopening_a_conversation_continues_without_new_input() {
    let directory = temporary_directory();
    let first_driver = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&first_driver))),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("hello"))
        .expect("the request should be recorded");
    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the first invocation should complete"),
        TurnOutcome::Succeeded
    );

    let second_driver = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let reopened = ConversationSession::open(
        conversation_id,
        FileConversationStore::new(directory.clone()).expect("the store should reopen"),
        Box::new(SharedScriptedDriver(Arc::clone(&second_driver))),
        empty_tool_provider(),
    )
    .expect("the session should open");
    assert_eq!(reopened.id(), conversation_id);
    assert_eq!(
        reopened
            .invoke(|_| Ok(()))
            .await
            .expect("an invocation without new input should complete"),
        TurnOutcome::Succeeded
    );
    assert_eq!(
        second_driver
            .invocations
            .lock()
            .expect("the invocation list should lock")[0]
            .events
            .iter()
            .filter(|event| { matches!(event.payload(), ConversationEventPayload::User(_)) })
            .count(),
        1,
        "the reopened session replays the committed user event"
    );
    let recorded = loaded_events(&directory.clone(), conversation_id);
    let first_invocation = first_driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    let first_user = first_invocation[0]
        .events
        .iter()
        .find(|event| matches!(event.payload(), ConversationEventPayload::User(_)))
        .expect("the first session invoked with the user event");
    let second_invocation = second_driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    let replayed_user = second_invocation[0]
        .events
        .iter()
        .find(|event| matches!(event.payload(), ConversationEventPayload::User(_)))
        .expect("the reopened session replayed the user event");
    assert_eq!(
        replayed_user.id(),
        first_user.id(),
        "the replayed event keeps its original identity"
    );
    assert!(recorded.iter().any(|event| event.id() == first_user.id()));
}

#[tokio::test]
async fn the_second_invocation_depends_on_the_tool_requests_it_wait_for() {
    let directory = temporary_directory();
    let tool_provider = Box::new(ObservingToolProvider::new());
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![
            tool_request("observe", json!({ "order": "first" })),
            continuing_response(),
        ],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        tool_provider,
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("run it"))
        .expect("the request should be recorded");
    session
        .invoke(|_| Ok(()))
        .await
        .expect("the tool turn should complete");

    let events = loaded_events(&directory, conversation_id);
    let tool_request_id = events
        .iter()
        .find_map(|event| match event.payload() {
            ConversationEventPayload::ToolRequest(_) => Some(event.id()),
            _ => None,
        })
        .expect("the tool request should be recorded");
    let second_model_request = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ModelRequest(request) => Some(request.clone()),
            _ => None,
        })
        .next_back()
        .expect("the second model request should be recorded");
    assert_eq!(second_model_request.depends_on(), &[tool_request_id]);
}

#[tokio::test]
async fn unpersisted_events_reach_live_subscribers_without_entering_history() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new_unpersisted_specific_events(vec![
        vec![
            reasoning_event(),
            assistant_response(),
            continuing_response(),
        ],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        empty_tool_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("hello"))
        .expect("the request should be recorded");

    let mut live_events = Vec::new();
    assert_eq!(
        session
            .invoke(|progress| {
                if let ConversationSessionProgress::EventCompleted { event } = progress {
                    live_events.push(*event);
                }
                Ok(())
            })
            .await
            .expect("the invocation should complete"),
        TurnOutcome::Succeeded
    );

    assert!(
        live_events.iter().any(|event| matches!(
            event.payload(),
            ConversationEventPayload::ModelSpecificEvent(specific)
                if specific.provider_event_type() == "reasoning"
        )),
        "the unpersisted event must reach live subscribers"
    );

    let recorded = loaded_events(&directory, conversation_id);
    assert!(
        !recorded.iter().any(|event| matches!(
            event.payload(),
            ConversationEventPayload::ModelSpecificEvent(_)
        )),
        "the unpersisted event must not be stored"
    );
    let recorded_ids = recorded.iter().map(|event| event.id()).collect::<Vec<_>>();
    for response in recorded.iter().filter_map(|event| match event.payload() {
        ConversationEventPayload::ModelResponse(response) => Some(response),
        _ => None,
    }) {
        for output_id in response.output_event_ids() {
            assert!(
                recorded_ids.contains(output_id),
                "every model response output must remain in durable history"
            );
        }
    }
    assert!(
        recorded.iter().any(|event| matches!(
            event.payload(),
            ConversationEventPayload::AssistantResponse(_)
        )),
        "the durable assistant output remains in history"
    );
    assert!(matches!(
        recorded.last().map(|event| event.payload()),
        Some(ConversationEventPayload::TurnEnd(turn_end))
            if matches!(turn_end.outcome(), TurnOutcome::Succeeded)
    ));

    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert_eq!(
        invocations.len(),
        2,
        "the continuing response invokes the model again"
    );
    assert!(
        invocations[1].events.iter().all(|event| !matches!(
            event.payload(),
            ConversationEventPayload::ModelSpecificEvent(_)
        )),
        "unpersisted events must not reach subsequent model input"
    );
    assert!(
        invocations[1].events.iter().any(|event| matches!(
            event.payload(),
            ConversationEventPayload::AssistantResponse(_)
        )),
        "durable assistant output reaches subsequent model input"
    );
}

#[derive(Clone)]
struct BoundTool {
    binding: usize,
    definition: ToolDefinition,
}

impl BoundTool {
    fn new(binding: usize) -> Self {
        Self {
            binding,
            definition: ToolDefinition::try_new(
                ToolName::try_new("bound_tool".to_owned()).expect("the tool name should be valid"),
                "Report the binding captured at discovery.".to_owned(),
                json_schema!({ "type": "object" }),
                json_schema!({ "type": "object" }),
            )
            .expect("the tool definition should be valid"),
        }
    }
}

impl tog_context::toolset::ToolDefinition for BoundTool {
    fn name(&self) -> &tog::conversation::ToolName {
        self.definition.name()
    }

    fn description(&self) -> &str {
        self.definition.description()
    }

    fn parameters(&self) -> &schemars::Schema {
        self.definition.parameters()
    }

    fn result(&self) -> &schemars::Schema {
        self.definition.result()
    }
}

impl tog_context::toolset::Tool for BoundTool {
    fn execute<'execute>(
        &'execute self,
        _arguments: Value,
    ) -> BoxFuture<'execute, Result<Value, OperationFailure>> {
        async move { Ok(json!({ "binding": self.binding })) }.boxed()
    }
}

struct BindingToolProvider {
    discoveries: Arc<AtomicUsize>,
}

impl ToolProvider for BindingToolProvider {
    fn tools<'discovery>(
        &'discovery self,
    ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
        let binding = self.discoveries.fetch_add(1, Ordering::SeqCst) + 1;
        async move { Toolset::try_new(vec![Box::new(BoundTool::new(binding))], Vec::new()) }.boxed()
    }
}

#[tokio::test]
async fn a_binding_change_between_invocations_uses_each_invocations_own_toolset() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![tool_request("bound_tool", json!({})), continuing_response()],
        vec![tool_request("bound_tool", json!({})), continuing_response()],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        Box::new(BindingToolProvider {
            discoveries: Arc::new(AtomicUsize::new(0)),
        }),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("bind each call"))
        .expect("the request should be recorded");
    session
        .invoke(|_| Ok(()))
        .await
        .expect("the tool turn should complete");

    let events = loaded_events(&directory, conversation_id);
    let tools_events = events
        .iter()
        .filter(|event| matches!(event.payload(), ConversationEventPayload::Tools(_)))
        .count();
    assert_eq!(
        tools_events, 1,
        "a binding change without a definition change records no redundant tools event"
    );
    let bindings = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ToolResponse(response) => match response.outcome() {
                ToolOutcome::Succeeded { value } => value["binding"].as_u64(),
                ToolOutcome::Failed { .. } => None,
            },
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        bindings,
        [1, 2],
        "each invocation resolves its requests against its own discovered binding"
    );
}

struct ShrinkingToolProvider {
    discoveries: Arc<AtomicUsize>,
}

impl ToolProvider for ShrinkingToolProvider {
    fn tools<'discovery>(
        &'discovery self,
    ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
        let first_discovery = self.discoveries.fetch_add(1, Ordering::SeqCst) == 0;
        async move {
            if first_discovery {
                Toolset::try_new(vec![Box::new(BoundTool::new(0))], Vec::new())
            } else {
                Toolset::try_new(Vec::new(), Vec::new())
            }
        }
        .boxed()
    }
}

#[tokio::test]
async fn removing_the_last_tool_records_an_empty_declaration() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![tool_request("bound_tool", json!({})), continuing_response()],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        Box::new(ShrinkingToolProvider {
            discoveries: Arc::new(AtomicUsize::new(0)),
        }),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("track the tools"))
        .expect("the request should be recorded");
    session
        .invoke(|_| Ok(()))
        .await
        .expect("the tool turn should complete");

    let events = loaded_events(&directory, conversation_id);
    let tools_events = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::Tools(tools) => Some(tools.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(tools_events.len(), 2);
    assert_eq!(tools_events[0].tools().len(), 1);
    assert!(tools_events[1].tools().is_empty());
    assert_ne!(tools_events[0].version(), tools_events[1].version());
}

fn duplicate_name_provider() -> Box<dyn ToolProvider> {
    struct DuplicateNameProvider;

    impl ToolProvider for DuplicateNameProvider {
        fn tools<'discovery>(
            &'discovery self,
        ) -> BoxFuture<'discovery, Result<Toolset, DiscoveryError>> {
            async move {
                Toolset::try_new(
                    vec![Box::new(BoundTool::new(0)), Box::new(BoundTool::new(1))],
                    Vec::new(),
                )
            }
            .boxed()
        }
    }

    Box::new(DuplicateNameProvider)
}

#[tokio::test]
async fn a_discovery_failure_is_propagated_before_offering_tools() {
    let session = ConversationSession::create(
        FileConversationStore::new(temporary_directory()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        duplicate_name_provider(),
    );
    session
        .add_user_request(user_content("discover"))
        .expect("the request should be recorded");

    let error = session
        .invoke(|_| Ok(()))
        .await
        .expect_err("the discovery failure should surface");
    assert!(error.to_string().contains("duplicate tool name"));
}

struct ShellFollowingDriver {
    source: ModelSource,
    rounds: Arc<AtomicUsize>,
}

impl ModelDriver for ShellFollowingDriver {
    fn source(&self) -> &ModelSource {
        &self.source
    }

    fn invoke<'invoke>(
        &'invoke self,
        input: TurnInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>> {
        let model_request_id = input.model_request_id();
        let round = self.rounds.fetch_add(1, Ordering::SeqCst);
        let events = match input.events() {
            Ok(events) => events.to_vec(),
            Err(error) => {
                return Box::pin(futures_util::future::ready(Err(error.into())));
            }
        };
        let outputs = match round {
            0 => vec![
                tool_request(
                    "shell_execute",
                    json!({
                        "commands": "sleep 0.1; printf hello; sleep 30",
                        "wait_time_seconds": 0
                    }),
                ),
                continuing_response(),
            ],
            1 => {
                let execution_id = events
                    .iter()
                    .filter_map(|event| match event.payload() {
                        ConversationEventPayload::ToolResponse(response) => {
                            match response.outcome() {
                                ToolOutcome::Succeeded { value } => {
                                    value["execution_id"].as_str().map(str::to_owned)
                                }
                                ToolOutcome::Failed { .. } => None,
                            }
                        }
                        _ => None,
                    })
                    .next()
                    .expect("the first invocation should execute the shell");
                vec![
                    tool_request(
                        "shell_wait",
                        json!({
                            "execution_id": execution_id,
                            "offset": 0,
                            "wait_time_seconds": 2
                        }),
                    ),
                    continuing_response(),
                ]
            }
            _ => vec![assistant_response(), completed_response()],
        };
        let batches = bind_outputs(outputs, model_request_id, false);
        async move { Ok(stream::iter(batches.into_iter().map(Ok)).boxed()) }.boxed()
    }
}

#[tokio::test]
async fn a_shell_execution_can_be_followed_across_discoveries() {
    let directory = temporary_directory();
    let driver = ShellFollowingDriver {
        source: source(),
        rounds: Arc::new(AtomicUsize::new(0)),
    };
    let rounds = Arc::clone(&driver.rounds);
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(driver),
        shell_provider(),
    );
    let conversation_id = session.id();
    session
        .add_user_request(user_content("run and follow"))
        .expect("the request should be recorded");
    session
        .invoke(|_| Ok(()))
        .await
        .expect("the tool turn should complete");

    assert_eq!(
        rounds.load(Ordering::SeqCst),
        3,
        "the session discovers per invocation"
    );
    let events = loaded_events(&directory, conversation_id);
    let tools_events = events
        .iter()
        .filter(|event| matches!(event.payload(), ConversationEventPayload::Tools(_)))
        .count();
    assert_eq!(
        tools_events, 1,
        "stable definitions produce one tools declaration across discoveries"
    );
    let tool_responses = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ToolResponse(response) => Some(response),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(tool_responses.len(), 2, "both shell calls record responses");
    assert!(
        matches!(
            tool_responses[1].outcome(),
            ToolOutcome::Succeeded { value }
                if value["status"] == "running"
                    && value["output"] == "hello"
                    && value["next_offset"] == 5
        ),
        "unexpected shell_wait outcome: {:?}",
        tool_responses[1].outcome()
    );
    let tool_request_ids = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::ToolRequest(request) => Some(request.tool_name().as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        tool_request_ids,
        ["shell_execute", "shell_wait"],
        "the recorded requests match the followed calls"
    );
    assert!(
        events
            .iter()
            .filter_map(|event| match event.payload() {
                ConversationEventPayload::ToolResponse(response) => Some(response.outcome()),
                _ => None,
            })
            .all(|outcome| matches!(outcome, ToolOutcome::Succeeded { .. })),
        "each followed call records a correlated success response"
    );
}
