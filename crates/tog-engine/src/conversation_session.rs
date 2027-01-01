use std::cell::Cell;
use std::collections::HashSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

use futures_util::StreamExt;

use tog_conversation::{
    Conversation, ConversationEvent, ConversationEventId, ConversationEventPayload,
    ConversationEventPersistence, ConversationId, ConversationStore, ConversationView,
    InstructionSet, ModelContinuation, ModelOutcome, ModelRequest, ModelResponse, Observation,
    ObservationSource, ToolOutcome, ToolRequest, ToolResponse, TurnEnd, TurnOutcome, TurnStart,
    User, UserContent,
};
use tog_model_driver::{ModelDriver, ModelDriverError, ModelDriverOutput, ModelRequestInput};
use tog_tool::{FailureCategory, OperationFailure, Toolset};

pub type ConversationSessionResult<T> = Result<T, Box<dyn Error>>;

pub const MAXIMUM_CONTINUATION_ROUNDS: u32 = 64;

pub enum ConversationSessionProgress {
    InvocationStarted { model: String },
    EventCompleted { event: Box<ConversationEvent> },
}

pub struct ConversationSession<Store: ConversationStore> {
    conversation_id: ConversationId,
    conversation_store: Store,
    model_driver: Box<dyn ModelDriver>,
    toolset: Box<dyn Toolset>,
    expected_head: Cell<Option<ConversationEventId>>,
}

pub trait ObservationProvider {
    fn propose(&self) -> Option<Observation>;
}

pub struct UserRequestBuilder<'session, Store: ConversationStore> {
    session: &'session ConversationSession<Store>,
    instructions: Option<InstructionSet>,
    observation_providers: Vec<Box<dyn ObservationProvider>>,
    content: Vec<UserContent>,
}

impl<Store: ConversationStore> UserRequestBuilder<'_, Store> {
    pub fn instructions(mut self, instructions: InstructionSet) -> Self {
        self.instructions = Some(instructions);
        self
    }

    pub fn observation_provider<Provider: ObservationProvider + 'static>(
        mut self,
        provider: Provider,
    ) -> Self {
        self.observation_providers.push(Box::new(provider));
        self
    }

    pub fn content(mut self, content: UserContent) -> Self {
        self.content.push(content);
        self
    }

    pub fn submit(self) -> ConversationSessionResult<ConversationEventId> {
        self.session.submit_user_request(
            self.instructions,
            self.observation_providers,
            self.content,
        )
    }
}

impl<Store: ConversationStore> ConversationSession<Store> {
    pub fn create(
        conversation_store: Store,
        model_driver: Box<dyn ModelDriver>,
        toolset: Box<dyn Toolset>,
    ) -> Self {
        Self {
            conversation_id: ConversationId::new(),
            conversation_store,
            model_driver,
            toolset,
            expected_head: Cell::new(None),
        }
    }

    pub fn open(
        conversation_id: ConversationId,
        conversation_store: Store,
        model_driver: Box<dyn ModelDriver>,
        toolset: Box<dyn Toolset>,
    ) -> ConversationSessionResult<Self> {
        let conversation = conversation_store.get(conversation_id)?;
        let expected_head = conversation.events().last().map(|event| event.id());
        Ok(Self {
            conversation_id,
            conversation_store,
            model_driver,
            toolset,
            expected_head: Cell::new(expected_head),
        })
    }

    pub fn id(&self) -> ConversationId {
        self.conversation_id
    }

    pub fn user_request(&self) -> UserRequestBuilder<'_, Store> {
        UserRequestBuilder {
            session: self,
            instructions: None,
            observation_providers: Vec::new(),
            content: Vec::new(),
        }
    }

    fn submit_user_request(
        &self,
        instructions: Option<InstructionSet>,
        observation_providers: Vec<Box<dyn ObservationProvider>>,
        content: Vec<UserContent>,
    ) -> ConversationSessionResult<ConversationEventId> {
        let user = User::new(content).map_err(Box::new)?;
        let proposals = sample_observations(&observation_providers)?;
        let needs_conversation =
            self.expected_head.get().is_some() && (instructions.is_some() || !proposals.is_empty());
        let conversation = if needs_conversation {
            Some(self.load()?)
        } else {
            None
        };
        let view = conversation.as_deref().map(ConversationView::latest);
        let mut events = Vec::new();
        if let Some(instructions) = instructions {
            let should_record = match view.as_ref() {
                Some(view) => match view.instructions() {
                    Some(effective_instructions) => effective_instructions != &instructions,
                    None => !instructions.instructions().is_empty(),
                },
                None => !instructions.instructions().is_empty(),
            };
            if should_record {
                events.push(
                    self.complete_event(ConversationEventPayload::Instructions(instructions)),
                );
            }
        }
        for proposed in proposals {
            let should_record = match view.as_ref() {
                Some(view) => view.observation(proposed.source()) != Some(&proposed),
                None => true,
            };
            if should_record {
                events.push(self.complete_event(ConversationEventPayload::Observation(proposed)));
            }
        }
        let user_event = self.complete_event(ConversationEventPayload::User(user));
        let user_event_id = user_event.id();
        events.push(user_event);
        self.append(events)?;
        Ok(user_event_id)
    }

    pub async fn invoke(
        &self,
        mut report_progress: impl FnMut(ConversationSessionProgress) -> ConversationSessionResult<()>,
    ) -> ConversationSessionResult<TurnOutcome> {
        let conversation = self.load()?;
        let trigger_user_id = pending_user_id(conversation.as_ref());
        let input_through = self.head()?;
        let turn_event = self.complete_event(ConversationEventPayload::TurnStart(TurnStart::new(
            trigger_user_id,
            input_through,
        )));
        let turn_id = turn_event.id();
        self.append(vec![turn_event])?;

        let mut depends_on = Vec::new();
        let mut continuation_rounds = 0_u32;

        loop {
            let toolset_definition = self.toolset.definition();
            let conversation = self.load()?;
            let should_emit_tools = match ConversationView::latest(conversation.as_ref()).tools() {
                None => !toolset_definition.tools().is_empty(),
                Some(effective) => effective.version() != toolset_definition.version(),
            };
            if should_emit_tools {
                self.append(vec![self.complete_event(ConversationEventPayload::Tools(
                    toolset_definition.clone(),
                ))])?;
            }
            let input_through = self.head()?;
            let source = self.model_driver.source().clone();
            let request_event = self.complete_event(ConversationEventPayload::ModelRequest(
                ModelRequest::new(
                    turn_id,
                    source.clone(),
                    input_through,
                    std::mem::take(&mut depends_on),
                    None,
                    None,
                )
                .map_err(Box::new)?,
            ));
            let model_request_id = request_event.id();
            self.append(vec![request_event])?;
            let conversation = self.load()?;
            let model_request_input =
                ModelRequestInput::new(conversation.as_ref(), model_request_id)
                    .map_err(Box::new)?;
            report_progress(ConversationSessionProgress::InvocationStarted {
                model: source.model().as_str().to_owned(),
            })?;

            let mut output_stream = self.model_driver.invoke(model_request_input).await?;
            let mut outputs_for_request = Vec::new();
            let mut tool_requests = Vec::new();
            let mut terminal_response: Option<ModelResponse> = None;

            while let Some(output_batch) = output_stream.next().await {
                let output_batch = output_batch?;
                if terminal_response.is_some() {
                    return Err(Box::new(ModelDriverError::OutputAfterTerminalResponse {
                        model_request_id,
                    }));
                }
                let mut outputs = output_batch.into_outputs();
                if outputs.iter().any(|output| output.is_terminal_response()) {
                    if outputs.len() != 1 {
                        return Err(Box::new(ModelDriverError::TerminalResponseNotAlone {
                            model_request_id,
                        }));
                    }
                    let ModelDriverOutput::ModelResponse(driver_response) = outputs.remove(0)
                    else {
                        unreachable!("the terminal response output was just identified");
                    };
                    self.ensure_request_reference(&driver_response, model_request_id)?;
                    let response = ModelResponse::new(
                        model_request_id,
                        std::mem::take(&mut outputs_for_request),
                        driver_response.outcome().clone(),
                        driver_response.continuation(),
                        driver_response.usage().cloned(),
                    )
                    .map_err(Box::new)?;
                    let response_event = self
                        .complete_event(ConversationEventPayload::ModelResponse(response.clone()));
                    self.append(vec![response_event.clone()])?;
                    report_progress(ConversationSessionProgress::EventCompleted {
                        event: Box::new(response_event),
                    })?;
                    terminal_response = Some(response);
                    continue;
                }

                let mut events = Vec::new();
                for output in outputs {
                    match output {
                        ModelDriverOutput::AssistantResponse(response) => {
                            self.ensure_request_reference(&response, model_request_id)?;
                            events.push(self.complete_event(
                                ConversationEventPayload::AssistantResponse(response),
                            ));
                        }
                        ModelDriverOutput::ToolRequest(request) => {
                            self.ensure_request_reference(&request, model_request_id)?;
                            events.push(
                                self.complete_event(ConversationEventPayload::ToolRequest(request)),
                            );
                        }
                        ModelDriverOutput::ModelSpecificEvent(event) => {
                            self.ensure_request_reference(&event, model_request_id)?;
                            events.push(self.complete_event(
                                ConversationEventPayload::ModelSpecificEvent(event),
                            ));
                        }
                        ModelDriverOutput::ModelResponse(_) => {
                            unreachable!("terminal responses are handled as the sole batch output")
                        }
                    }
                }
                let durable_events = events
                    .iter()
                    .filter(|event| event.persistence() == ConversationEventPersistence::Durable)
                    .cloned()
                    .collect::<Vec<_>>();
                if !durable_events.is_empty() {
                    self.append(durable_events)?;
                }
                for event in events {
                    match event.payload() {
                        ConversationEventPayload::AssistantResponse(_) => {
                            outputs_for_request.push(event.id());
                        }
                        ConversationEventPayload::ToolRequest(request) => {
                            outputs_for_request.push(event.id());
                            tool_requests.push((event.id(), request.clone()));
                        }
                        ConversationEventPayload::ModelSpecificEvent(_) => {}
                        _ => {}
                    }
                    report_progress(ConversationSessionProgress::EventCompleted {
                        event: Box::new(event),
                    })?;
                }
            }

            let terminal_response = match terminal_response {
                Some(response) => response,
                None => {
                    let failure = OperationFailure::try_new(
                        FailureCategory::StreamInterrupted,
                        "The model response stream ended without a terminal model response."
                            .to_owned(),
                        None,
                    )
                    .map_err(Box::new)?;
                    let response = ModelResponse::new(
                        model_request_id,
                        std::mem::take(&mut outputs_for_request),
                        ModelOutcome::Failed { failure },
                        ModelContinuation::Complete,
                        None,
                    )
                    .map_err(Box::new)?;
                    let response_event = self
                        .complete_event(ConversationEventPayload::ModelResponse(response.clone()));
                    self.append(vec![response_event.clone()])?;
                    report_progress(ConversationSessionProgress::EventCompleted {
                        event: Box::new(response_event),
                    })?;
                    response
                }
            };

            let continues = matches!(
                terminal_response.continuation(),
                ModelContinuation::Continue
            );
            if !continues {
                if !tool_requests.is_empty() {
                    let tool_failure = OperationFailure::try_new(
                        FailureCategory::ExecutionFailed,
                        "The tool was not executed because the model response completed the turn."
                            .to_owned(),
                        None,
                    )
                    .map_err(Box::new)?;
                    for (tool_request_id, _) in &tool_requests {
                        self.append(vec![self.complete_event(
                            ConversationEventPayload::ToolResponse(ToolResponse::new(
                                *tool_request_id,
                                ToolOutcome::Failed {
                                    failure: tool_failure.clone(),
                                },
                            )),
                        )])?;
                    }
                }
                let outcome = match terminal_response.outcome() {
                    ModelOutcome::Succeeded => TurnOutcome::Succeeded,
                    ModelOutcome::Failed { failure } => TurnOutcome::Failed {
                        failure: failure.clone(),
                    },
                };
                self.record_turn_end(turn_id, outcome.clone())?;
                return Ok(outcome);
            }

            for (tool_request_id, request) in &tool_requests {
                let outcome = resolve_tool_request(self.toolset.as_ref(), request).await;
                self.append(vec![self.complete_event(
                    ConversationEventPayload::ToolResponse(ToolResponse::new(
                        *tool_request_id,
                        outcome,
                    )),
                )])?;
            }
            depends_on = tool_requests.iter().map(|(id, _)| *id).collect();
            continuation_rounds += 1;
            if continuation_rounds >= MAXIMUM_CONTINUATION_ROUNDS {
                let failure = OperationFailure::try_new(
                    FailureCategory::ExecutionFailed,
                    format!(
                        "the continuation limit of {MAXIMUM_CONTINUATION_ROUNDS} rounds was reached"
                    ),
                    None,
                )
                .map_err(Box::new)?;
                let outcome = TurnOutcome::Failed { failure };
                self.record_turn_end(turn_id, outcome.clone())?;
                return Err(Box::new(
                    ConversationSessionError::ContinuationLimitReached {
                        limit: MAXIMUM_CONTINUATION_ROUNDS,
                    },
                ));
            }
        }
    }

    fn load(&self) -> ConversationSessionResult<Box<dyn Conversation>> {
        Ok(self.conversation_store.get(self.conversation_id)?)
    }

    fn head(&self) -> ConversationSessionResult<ConversationEventId> {
        self.expected_head.get().ok_or_else(|| -> Box<dyn Error> {
            Box::new(ConversationSessionError::NoCommittedEvents)
        })
    }

    fn append(&self, events: Vec<ConversationEvent>) -> ConversationSessionResult<()> {
        let after = self.expected_head.get();
        self.conversation_store
            .append(self.conversation_id, after, events.clone())?;
        if let Some(last) = events.last() {
            self.expected_head.set(Some(last.id()));
        }
        Ok(())
    }

    fn complete_event(&self, content: ConversationEventPayload) -> ConversationEvent {
        ConversationEvent::new(self.conversation_id, content)
    }

    fn record_turn_end(
        &self,
        turn_id: ConversationEventId,
        outcome: TurnOutcome,
    ) -> ConversationSessionResult<()> {
        self.append(vec![self.complete_event(
            ConversationEventPayload::TurnEnd(TurnEnd::new(turn_id, outcome).map_err(Box::new)?),
        )])?;
        Ok(())
    }

    fn ensure_request_reference<T: tog_conversation::ModelEvent>(
        &self,
        model_event: &T,
        model_request_id: ConversationEventId,
    ) -> Result<(), Box<dyn Error>> {
        let found = model_event.model_request_id();
        if found != model_request_id {
            return Err(Box::new(
                ModelDriverError::UnexpectedModelRequestReference {
                    expected: model_request_id,
                    found,
                },
            ));
        }
        Ok(())
    }
}

fn sample_observations(
    observation_providers: &[Box<dyn ObservationProvider>],
) -> ConversationSessionResult<Vec<Observation>> {
    let mut proposals = Vec::new();
    let mut proposed_sources = HashSet::new();
    for provider in observation_providers {
        let Some(proposed) = provider.propose() else {
            continue;
        };
        let source = proposed.source().clone();
        if !proposed_sources.insert(source.clone()) {
            return Err(Box::new(
                ConversationSessionError::DuplicateObservationSource { source },
            ));
        }
        proposals.push(proposed);
    }
    Ok(proposals)
}

fn pending_user_id(conversation: &dyn Conversation) -> Option<ConversationEventId> {
    let mut referenced_user_ids = HashSet::new();
    for event in conversation.events() {
        if let ConversationEventPayload::TurnStart(turn_start) = event.payload()
            && let Some(user_id) = turn_start.user_id()
        {
            referenced_user_ids.insert(user_id);
        }
    }
    conversation
        .events()
        .iter()
        .find_map(|event| match event.payload() {
            ConversationEventPayload::User(_) if !referenced_user_ids.contains(&event.id()) => {
                Some(event.id())
            }
            _ => None,
        })
}

async fn resolve_tool_request(toolset: &dyn Toolset, request: &ToolRequest) -> ToolOutcome {
    let Some(tool) = toolset.get(request.tool_name()) else {
        let failure = OperationFailure::try_new(
            FailureCategory::UnknownTool,
            format!("unknown tool: {}", request.tool_name()),
            None,
        )
        .expect("the unknown-tool failure should be valid");
        return ToolOutcome::Failed { failure };
    };
    match tool.execute(request.arguments().clone()).await {
        Ok(value) => ToolOutcome::Succeeded { value },
        Err(failure) => ToolOutcome::Failed { failure },
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum ConversationSessionError {
    ContinuationLimitReached { limit: u32 },
    DuplicateObservationSource { source: ObservationSource },
    NoCommittedEvents,
}

impl Display for ConversationSessionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ContinuationLimitReached { limit } => write!(
                formatter,
                "the continuation limit of {limit} rounds was reached"
            ),
            Self::DuplicateObservationSource { source } => write!(
                formatter,
                "observation providers repeat the source {source} within one request"
            ),
            Self::NoCommittedEvents => {
                write!(formatter, "the conversation has no committed events")
            }
        }
    }
}

impl Error for ConversationSessionError {}
#[cfg(test)]
mod tests;
