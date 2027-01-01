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

use super::{
    ConversationSession, ConversationSessionProgress, MAXIMUM_CONTINUATION_ROUNDS,
    ObservationProvider,
};
use tog_conversation::{
    AssistantResponse, ConversationEvent, ConversationEventId, ConversationEventPayload,
    ConversationStore, Instruction, InstructionSet, ModelContinuation, ModelId, ModelOutcome,
    ModelResponse, ModelSource, ModelSpecificEvent, Observation, ObservationSource, ProviderId,
    ToolOutcome, ToolRequest, TurnOutcome, UserContent,
};
use tog_model_driver::{
    ModelDriver, ModelDriverError, ModelDriverOutput, ModelDriverOutputBatch, ModelInputEvent,
    ModelOutputStream, ModelRequestInput,
};
use tog_store_local::FileConversationStore;
use tog_tool::{
    FailureCategory, OperationFailure, StaticToolset, Tool, ToolDefinition, ToolName, Toolset,
};
use tog_tool_shell::ShellToolset;

fn source() -> ModelSource {
    ModelSource::new(
        ProviderId::from_str("test").expect("the provider should be valid"),
        ModelId::from_str("test-model").expect("the model should be valid"),
    )
}

fn temporary_directory() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("tog-session-test-{}", uuid::Uuid::now_v7()))
}

fn instruction_set(entries: &[(&str, &str)]) -> InstructionSet {
    InstructionSet::try_new(
        entries
            .iter()
            .map(|(source, content)| {
                Instruction::try_new((*source).to_owned(), (*content).to_owned())
                    .expect("the instruction should be valid")
            })
            .collect(),
    )
    .expect("the instruction set should be valid")
}

fn observation(source: &str, content: &str) -> Observation {
    Observation::try_new(
        ObservationSource::try_new(source.to_owned())
            .expect("the observation source should be valid"),
        content.to_owned(),
    )
    .expect("the observation should be valid")
}

#[derive(Clone)]
struct FixedObservationProvider {
    proposal: Option<Observation>,
    samples: Arc<AtomicUsize>,
}

impl FixedObservationProvider {
    fn proposing(source: &str, content: &str) -> Self {
        Self {
            proposal: Some(observation(source, content)),
            samples: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn offering_nothing() -> Self {
        Self {
            proposal: None,
            samples: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl ObservationProvider for FixedObservationProvider {
    fn propose(&self) -> Option<Observation> {
        self.samples.fetch_add(1, Ordering::SeqCst);
        self.proposal.clone()
    }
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
    user_event_ids: Vec<ConversationEventId>,
    observation_sources: Vec<String>,
    assistant_seen: bool,
    model_specific_seen: bool,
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
        input: ModelRequestInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>> {
        let available_tools = input
            .tools()
            .map(|toolset_definition| {
                toolset_definition
                    .tools()
                    .iter()
                    .map(|definition| definition.name().as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let mut user_event_ids = Vec::new();
        let mut observation_sources = Vec::new();
        let mut assistant_seen = false;
        let mut model_specific_seen = false;
        let mut tool_responses = Vec::new();
        for event in input.events() {
            match event {
                ModelInputEvent::User { id, .. } => user_event_ids.push(id),
                ModelInputEvent::AssistantResponse { .. } => assistant_seen = true,
                ModelInputEvent::ModelSpecificEvent { .. } => model_specific_seen = true,
                ModelInputEvent::ToolResponse { response, .. } => {
                    tool_responses.push(response.outcome().clone())
                }
                ModelInputEvent::Observation { observation, .. } => {
                    observation_sources.push(observation.source().as_str().to_owned())
                }
                ModelInputEvent::ModelRequest { .. }
                | ModelInputEvent::ModelResponse { .. }
                | ModelInputEvent::ToolRequest { .. }
                | ModelInputEvent::ObservationRemoved { .. } => {}
            }
        }
        self.invocations
            .lock()
            .expect("the invocation list should lock")
            .push(ScriptedInvocation {
                available_tools,
                tool_responses,
                user_event_ids,
                observation_sources,
                assistant_seen,
                model_specific_seen,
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
        input: ModelRequestInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>> {
        self.0.invoke(input)
    }
}

fn shell_toolset() -> Box<dyn Toolset> {
    Box::new(ShellToolset::new_toolset().expect("the shell toolset should be valid"))
}

fn empty_toolset() -> Box<dyn Toolset> {
    Box::new(StaticToolset::try_new(Vec::new()).expect("an empty toolset should be valid"))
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
                Some("Observe execution order and overlap.".to_owned()),
                json_schema!({ "type": "object" }),
                Some(json_schema!({ "type": "object" })),
            )
            .expect("the tool definition should be valid"),
            active: Arc::new(AtomicUsize::new(0)),
            maximum_active: Arc::new(AtomicUsize::new(0)),
            executions: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl Tool for ObservingTool {
    fn definition(&self) -> &ToolDefinition {
        &self.definition
    }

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

fn observing_toolset() -> Box<dyn Toolset> {
    Box::new(
        StaticToolset::try_new(vec![Box::new(ObservingTool::new())])
            .expect("the observing toolset should be valid"),
    )
}

fn loaded_events(
    directory: &std::path::Path,
    conversation_id: tog_conversation::ConversationId,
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
        ConversationEventPayload::Instructions(_) => "instructions",
        ConversationEventPayload::Observation(_) => "observation",
        ConversationEventPayload::ObservationRemoved(_) => "observation_removed",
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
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
async fn the_session_records_the_toolset_definition() {
    let directory = temporary_directory();
    let driver = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        shell_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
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
    assert_eq!(
        tools_event
            .tools()
            .iter()
            .map(|definition| definition.name().as_str())
            .collect::<Vec<_>>(),
        ["shell_execute", "shell_wait", "shell_cancel", "stream_read"]
    );
    assert!(
        tools_event
            .tools()
            .iter()
            .all(|definition| definition.input_schema().as_value()["type"] == "object")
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
        empty_toolset(),
    );
    session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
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
        shell_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("run it".to_owned()))
        .submit()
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
    let toolset = StaticToolset::try_new(vec![Box::new(observing_tool)])
        .expect("the toolset should be valid");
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
        Box::new(toolset),
    );
    session
        .user_request()
        .content(UserContent::Text("run both".to_owned()))
        .submit()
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
    let toolset = observing_toolset();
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
        toolset,
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("keep going".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("try it".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("keep thinking".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("recover".to_owned()))
        .submit()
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
    let toolset = observing_toolset();
    let driver = Arc::new(ScriptedDriver::new(vec![vec![
        tool_request("observe", json!({ "order": "first" })),
        completed_response(),
    ]]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        toolset,
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("finish".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("loop".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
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
        empty_toolset(),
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
            .user_event_ids
            .len(),
        1,
        "the reopened session replays the committed user event"
    );
    let recorded = loaded_events(&directory.clone(), conversation_id);
    let first_invocation = first_driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    let first_user = first_invocation[0]
        .user_event_ids
        .first()
        .expect("the first session invoked with the user event");
    let second_invocation = second_driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    let replayed_user = second_invocation[0]
        .user_event_ids
        .first()
        .expect("the reopened session replayed the user event");
    assert_eq!(
        *replayed_user, *first_user,
        "the replayed event keeps its original identity"
    );
    assert!(recorded.iter().any(|event| event.id() == *first_user));
}

#[tokio::test]
async fn the_second_invocation_depends_on_the_tool_requests_it_wait_for() {
    let directory = temporary_directory();
    let toolset = observing_toolset();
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
        toolset,
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("run it".to_owned()))
        .submit()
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
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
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
        !invocations[1].model_specific_seen,
        "unpersisted events must not reach subsequent model input"
    );
    assert!(
        invocations[1].assistant_seen,
        "durable assistant output reaches subsequent model input"
    );
}

#[tokio::test]
async fn a_reopened_session_records_a_new_toolset_definition_when_the_toolset_changes() {
    let directory = temporary_directory();
    let first = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let first_session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&first))),
        observing_toolset(),
    );
    let conversation_id = first_session.id();
    first_session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
        .expect("the request should be recorded");
    first_session
        .invoke(|_| Ok(()))
        .await
        .expect("the first invocation should complete");

    let second = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let empty = empty_toolset();
    let reopened = ConversationSession::open(
        conversation_id,
        FileConversationStore::new(directory.clone()).expect("the store should reopen"),
        Box::new(SharedScriptedDriver(Arc::clone(&second))),
        empty,
    )
    .expect("the session should open");
    reopened
        .invoke(|_| Ok(()))
        .await
        .expect("the reopened invocation should complete");

    let events = loaded_events(&directory, conversation_id);
    let toolset_definitions = events
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::Tools(toolset_definition) => Some(toolset_definition.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(toolset_definitions.len(), 2);
    assert_eq!(toolset_definitions[0].tools().len(), 1);
    assert!(toolset_definitions[1].tools().is_empty());
    assert_ne!(
        toolset_definitions[0].version(),
        toolset_definitions[1].version()
    );
}

#[tokio::test]
async fn a_reopened_session_with_the_same_toolset_records_no_redundant_definition() {
    let directory = temporary_directory();
    let first = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let first_session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&first))),
        shell_toolset(),
    );
    let conversation_id = first_session.id();
    first_session
        .user_request()
        .content(UserContent::Text("hello".to_owned()))
        .submit()
        .expect("the request should be recorded");
    first_session
        .invoke(|_| Ok(()))
        .await
        .expect("the first invocation should complete");

    let second = Arc::new(ScriptedDriver::new(vec![vec![
        assistant_response(),
        completed_response(),
    ]]));
    let reopened = ConversationSession::open(
        conversation_id,
        FileConversationStore::new(directory.clone()).expect("the store should reopen"),
        Box::new(SharedScriptedDriver(Arc::clone(&second))),
        shell_toolset(),
    )
    .expect("the session should open");
    reopened
        .invoke(|_| Ok(()))
        .await
        .expect("the reopened invocation should complete");

    let events = loaded_events(&directory, conversation_id);
    let tools_events = events
        .iter()
        .filter(|event| matches!(event.payload(), ConversationEventPayload::Tools(_)))
        .count();
    assert_eq!(
        tools_events, 1,
        "a session with the same toolset version records no redundant definition"
    );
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
        input: ModelRequestInput<'invoke>,
    ) -> BoxFuture<'invoke, Result<ModelOutputStream, ModelDriverError>> {
        let model_request_id = input.model_request_id();
        let round = self.rounds.fetch_add(1, Ordering::SeqCst);
        let events: Vec<ModelInputEvent> = input.events().collect();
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
                    .filter_map(|event| match event {
                        ModelInputEvent::ToolResponse { response, .. } => {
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
async fn a_shell_execution_can_be_followed_across_invocations() {
    let directory = temporary_directory();
    let driver = ShellFollowingDriver {
        source: source(),
        rounds: Arc::new(AtomicUsize::new(0)),
    };
    let rounds = Arc::clone(&driver.rounds);
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(driver),
        shell_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .content(UserContent::Text("run and follow".to_owned()))
        .submit()
        .expect("the request should be recorded");
    session
        .invoke(|_| Ok(()))
        .await
        .expect("the tool turn should complete");

    assert_eq!(
        rounds.load(Ordering::SeqCst),
        3,
        "the session retains its toolset across model invocations"
    );
    let events = loaded_events(&directory, conversation_id);
    let tools_events = events
        .iter()
        .filter(|event| matches!(event.payload(), ConversationEventPayload::Tools(_)))
        .count();
    assert_eq!(
        tools_events, 1,
        "a retained toolset records one definition across invocations"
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

#[test]
fn a_user_request_records_changed_instructions_before_all_content() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();

    session
        .user_request()
        .instructions(instruction_set(&[
            ("first", "First."),
            ("second", "Second."),
        ]))
        .content(UserContent::Text("One".to_owned()))
        .content(UserContent::Text("Two".to_owned()))
        .submit()
        .expect("the request should be recorded");

    let events = loaded_events(&directory, conversation_id);
    assert!(matches!(
        events.as_slice(),
        [instructions, user]
            if matches!(instructions.payload(), ConversationEventPayload::Instructions(_))
                && matches!(user.payload(), ConversationEventPayload::User(user)
                    if user.content().len() == 2)
    ));
}

#[test]
fn unchanged_instructions_are_not_recorded_again() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();
    let instructions = instruction_set(&[("source", "Instructions.")]);

    for text in ["First", "Second"] {
        session
            .user_request()
            .instructions(instructions.clone())
            .content(UserContent::Text(text.to_owned()))
            .submit()
            .expect("the request should be recorded");
    }

    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.payload(), ConversationEventPayload::Instructions(_)))
            .count(),
        1
    );
}

#[test]
fn empty_instructions_clear_an_existing_set_but_are_not_recorded_initially() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();
    let empty = instruction_set(&[]);

    session
        .user_request()
        .instructions(empty.clone())
        .content(UserContent::Text("Initial".to_owned()))
        .submit()
        .expect("the initial request should be recorded");
    session
        .user_request()
        .instructions(instruction_set(&[("source", "Instructions.")]))
        .content(UserContent::Text("Loaded".to_owned()))
        .submit()
        .expect("the loaded request should be recorded");
    session
        .user_request()
        .instructions(empty)
        .content(UserContent::Text("Cleared".to_owned()))
        .submit()
        .expect("the clearing request should be recorded");

    let instruction_sets = loaded_events(&directory, conversation_id)
        .into_iter()
        .filter_map(|event| match event.payload().clone() {
            ConversationEventPayload::Instructions(instructions) => Some(instructions),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(instruction_sets.len(), 2);
    assert_eq!(instruction_sets[0].instructions().len(), 1);
    assert!(instruction_sets[1].instructions().is_empty());
}

#[test]
fn omitted_instructions_leave_the_effective_set_unchanged() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .instructions(instruction_set(&[("source", "Instructions.")]))
        .content(UserContent::Text("Loaded".to_owned()))
        .submit()
        .expect("the loaded request should be recorded");
    session
        .user_request()
        .content(UserContent::Text("Unchanged".to_owned()))
        .submit()
        .expect("the next request should be recorded");

    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.payload(), ConversationEventPayload::Instructions(_)))
            .count(),
        1
    );
}

#[test]
fn consecutive_empty_instruction_sets_record_no_instructions_event() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();

    for content in ["First", "Second"] {
        session
            .user_request()
            .instructions(instruction_set(&[]))
            .content(UserContent::Text(content.to_owned()))
            .submit()
            .expect("the request should be recorded");
    }

    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.payload(), ConversationEventPayload::User(_)))
            .count(),
        2
    );
    assert!(
        events
            .iter()
            .all(|event| !matches!(event.payload(), ConversationEventPayload::Instructions(_)))
    );
}

#[test]
fn a_new_conversation_records_a_proposed_observation_before_the_user_message() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();

    session
        .user_request()
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/work"))
        .content(UserContent::Text("hello".to_owned()))
        .submit()
        .expect("the request should be recorded");

    let events = loaded_events(&directory, conversation_id);
    assert!(matches!(
        events.as_slice(),
        [observation_event, user]
            if matches!(observation_event.payload(), ConversationEventPayload::Observation(recorded)
                if recorded.source().as_str() == "cli.cwd" && recorded.content() == "/work")
                && matches!(user.payload(), ConversationEventPayload::User(_))
    ));
}

#[test]
fn a_second_request_in_the_same_directory_records_no_observation() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();

    for text in ["First", "Second"] {
        session
            .user_request()
            .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/work"))
            .content(UserContent::Text(text.to_owned()))
            .submit()
            .expect("the request should be recorded");
    }

    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.payload(), ConversationEventPayload::Observation(_)))
            .count(),
        1
    );
}

#[test]
fn leaving_and_returning_to_the_same_directory_records_no_new_observation() {
    let directory = temporary_directory();
    let first_session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = first_session.id();
    first_session
        .user_request()
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/work"))
        .content(UserContent::Text("First".to_owned()))
        .submit()
        .expect("the first request should be recorded");

    let reopened = ConversationSession::open(
        conversation_id,
        FileConversationStore::new(directory.clone()).expect("the store should reopen"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    )
    .expect("the session should open");
    reopened
        .user_request()
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/work"))
        .content(UserContent::Text("Second".to_owned()))
        .submit()
        .expect("the returned request should be recorded");

    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.payload(), ConversationEventPayload::Observation(_)))
            .count(),
        1,
        "reconciliation must compare against the durable conversation, not the fresh process"
    );
}

#[test]
fn moving_between_directories_with_identical_instructions_records_only_the_observation_change() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();
    let instructions = instruction_set(&[("source", "Same.")]);

    session
        .user_request()
        .instructions(instructions.clone())
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/first"))
        .content(UserContent::Text("First".to_owned()))
        .submit()
        .expect("the first request should be recorded");
    session
        .user_request()
        .instructions(instructions)
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/second"))
        .content(UserContent::Text("Second".to_owned()))
        .submit()
        .expect("the second request should be recorded");

    let recorded = loaded_events(&directory, conversation_id);
    assert_eq!(
        recorded
            .iter()
            .map(|event| event_type(event.payload()))
            .collect::<Vec<_>>(),
        ["instructions", "observation", "user", "observation", "user"]
    );
    let observation_contents = recorded
        .iter()
        .filter_map(|event| match event.payload() {
            ConversationEventPayload::Observation(observation) => Some(observation.content()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(observation_contents, ["/first", "/second"]);
}

#[test]
fn observations_are_recorded_in_provider_order() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();

    session
        .user_request()
        .observation_provider(FixedObservationProvider::proposing("first", "1"))
        .observation_provider(FixedObservationProvider::proposing("second", "2"))
        .content(UserContent::Text("hello".to_owned()))
        .submit()
        .expect("the request should be recorded");

    let events = loaded_events(&directory, conversation_id);
    assert!(matches!(
        events.as_slice(),
        [first_event, second_event, user]
            if matches!(first_event.payload(), ConversationEventPayload::Observation(recorded)
                if recorded.source().as_str() == "first" && recorded.content() == "1")
                && matches!(second_event.payload(), ConversationEventPayload::Observation(recorded)
                    if recorded.source().as_str() == "second" && recorded.content() == "2")
                && matches!(user.payload(), ConversationEventPayload::User(_))
    ));
}

#[test]
fn duplicate_observation_sources_are_rejected_without_changing_the_conversation() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();

    session
        .user_request()
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/work"))
        .content(UserContent::Text("First".to_owned()))
        .submit()
        .expect("the first request should be recorded");
    let event_count = loaded_events(&directory, conversation_id).len();

    let error = session
        .user_request()
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/work"))
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/elsewhere"))
        .content(UserContent::Text("Second".to_owned()))
        .submit()
        .expect_err("duplicate observation sources must be rejected");

    assert_eq!(
        error.to_string(),
        "observation providers repeat the source cli.cwd within one request"
    );
    assert_eq!(
        loaded_events(&directory, conversation_id).len(),
        event_count
    );
}

#[test]
fn an_observation_provider_that_offers_nothing_leaves_the_previous_observation_alone() {
    let directory = temporary_directory();
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(ScriptedDriver::new(Vec::new())),
        empty_toolset(),
    );
    let conversation_id = session.id();

    session
        .user_request()
        .observation_provider(FixedObservationProvider::proposing("cli.cwd", "/work"))
        .content(UserContent::Text("First".to_owned()))
        .submit()
        .expect("the first request should be recorded");
    session
        .user_request()
        .observation_provider(FixedObservationProvider::offering_nothing())
        .content(UserContent::Text("Second".to_owned()))
        .submit()
        .expect("the second request should be recorded");

    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.payload(), ConversationEventPayload::Observation(_)))
            .count(),
        1
    );
}

#[tokio::test]
async fn a_second_model_request_in_one_turn_does_not_resample_the_providers() {
    let directory = temporary_directory();
    let provider = FixedObservationProvider::proposing("cli.cwd", "/work");
    let samples = Arc::clone(&provider.samples);
    let driver = Arc::new(ScriptedDriver::new(vec![
        vec![continuing_response()],
        vec![assistant_response(), completed_response()],
    ]));
    let session = ConversationSession::create(
        FileConversationStore::new(directory.clone()).expect("the store should be created"),
        Box::new(SharedScriptedDriver(Arc::clone(&driver))),
        empty_toolset(),
    );
    let conversation_id = session.id();
    session
        .user_request()
        .observation_provider(provider)
        .content(UserContent::Text("hello".to_owned()))
        .submit()
        .expect("the request should be recorded");

    assert_eq!(
        session
            .invoke(|_| Ok(()))
            .await
            .expect("the continuing turn should complete"),
        TurnOutcome::Succeeded
    );

    assert_eq!(samples.load(Ordering::SeqCst), 1);
    let invocations = driver
        .invocations
        .lock()
        .expect("the invocation list should lock");
    assert_eq!(invocations.len(), 2);
    for invocation in invocations.iter() {
        assert_eq!(invocation.observation_sources, ["cli.cwd"]);
    }
    drop(invocations);
    let events = loaded_events(&directory, conversation_id);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.payload(), ConversationEventPayload::Observation(_)))
            .count(),
        1
    );
}
