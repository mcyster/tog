use std::collections::HashSet;
use std::error::Error;
use std::fmt::{Display, Formatter};

use futures_util::StreamExt;

use tog::conversation::{
    Conversation, ConversationEvent, ConversationEventId, ConversationEventPayload,
    ConversationEventPersistence, ConversationHistory, ConversationId, FailureCategory,
    ModelContinuation, ModelOutcome, ModelRequest, ModelResponse, OperationFailure, ToolOutcome,
    ToolResponse, TurnEnd, TurnOutcome, TurnStart, User, UserContent, latest_tools,
};
use tog::conversation_event_store::ConversationEventStore;
use tog::model_driver::{ModelDriver, ModelDriverError, ModelDriverOutput, TurnInput};
use tog_context::toolset::{ToolRegistry, Toolset};

pub type ConversationSessionResult<T> = Result<T, Box<dyn Error>>;

pub const MAXIMUM_CONTINUATION_ROUNDS: u32 = 64;

pub enum ConversationSessionProgress {
    InvocationStarted { model: String },
    EventCompleted { event: Box<ConversationEvent> },
}

pub struct ConversationSession<Store: ConversationEventStore> {
    conversation_id: ConversationId,
    event_store: Store,
    model_driver: Box<dyn ModelDriver>,
    tool_registry: ToolRegistry,
}

impl<Store: ConversationEventStore> ConversationSession<Store> {
    pub fn create(
        event_store: Store,
        model_driver: Box<dyn ModelDriver>,
        tool_registry: ToolRegistry,
    ) -> Self {
        Self {
            conversation_id: ConversationId::new(),
            event_store,
            model_driver,
            tool_registry,
        }
    }

    pub fn open(
        conversation_id: ConversationId,
        event_store: Store,
        model_driver: Box<dyn ModelDriver>,
        tool_registry: ToolRegistry,
    ) -> ConversationSessionResult<Self> {
        ConversationHistory::from_events(event_store.load(conversation_id)?)?;
        Ok(Self {
            conversation_id,
            event_store,
            model_driver,
            tool_registry,
        })
    }

    pub fn id(&self) -> ConversationId {
        self.conversation_id
    }

    pub fn add_user_request(
        &self,
        content: Vec<UserContent>,
    ) -> ConversationSessionResult<ConversationEventId> {
        let user = User::new(content).map_err(Box::new)?;
        let records = self.event_store.append(
            self.conversation_id,
            vec![self.complete_event(ConversationEventPayload::User(user))],
        )?;
        Ok(records[0].event().id())
    }

    pub async fn invoke(
        &self,
        mut report_progress: impl FnMut(ConversationSessionProgress) -> ConversationSessionResult<()>,
    ) -> ConversationSessionResult<TurnOutcome> {
        let conversation = self.load()?;
        let trigger_user_id = pending_user_id(&conversation);
        let input_through = last_position(&conversation);
        let turn_records = self.event_store.append(
            self.conversation_id,
            vec![
                self.complete_event(ConversationEventPayload::TurnStart(TurnStart::new(
                    trigger_user_id,
                    input_through,
                ))),
            ],
        )?;
        let turn_id = turn_records[0].event().id();

        let mut depends_on = Vec::new();
        let mut continuation_rounds = 0_u32;

        loop {
            let desired_tools = Toolset::immediate(self.tool_registry.definitions()).into_tools();
            let conversation = self.load()?;
            let should_emit_tools = match latest_tools(conversation.events()) {
                None => !desired_tools.tools().is_empty(),
                Some(effective) => effective != &desired_tools,
            };
            if should_emit_tools {
                self.event_store.append(
                    self.conversation_id,
                    vec![self.complete_event(ConversationEventPayload::Tools(desired_tools))],
                )?;
            }
            let conversation = self.load()?;
            let input_through = last_position(&conversation);
            let source = self.model_driver.source().clone();
            let request_records = self.event_store.append(
                self.conversation_id,
                vec![
                    self.complete_event(ConversationEventPayload::ModelRequest(
                        ModelRequest::new(
                            turn_id,
                            source.clone(),
                            input_through,
                            std::mem::take(&mut depends_on),
                            None,
                            None,
                        )
                        .map_err(Box::new)?,
                    )),
                ],
            )?;
            let model_request_id = request_records[0].event().id();
            let turn_input = TurnInput::new(&conversation, model_request_id, input_through);
            report_progress(ConversationSessionProgress::InvocationStarted {
                model: source.model().as_str().to_owned(),
            })?;

            let mut output_stream = self.model_driver.invoke(turn_input).await?;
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
                    let records = self.event_store.append(
                        self.conversation_id,
                        vec![self.complete_event(ConversationEventPayload::ModelResponse(
                            response.clone(),
                        ))],
                    )?;
                    report_progress(ConversationSessionProgress::EventCompleted {
                        event: Box::new(records[0].event().clone()),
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
                    self.event_store
                        .append(self.conversation_id, durable_events)?;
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
                    let records = self.event_store.append(
                        self.conversation_id,
                        vec![self.complete_event(ConversationEventPayload::ModelResponse(
                            response.clone(),
                        ))],
                    )?;
                    report_progress(ConversationSessionProgress::EventCompleted {
                        event: Box::new(records[0].event().clone()),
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
                        self.event_store.append(
                            self.conversation_id,
                            vec![self.complete_event(ConversationEventPayload::ToolResponse(
                                ToolResponse::new(
                                    *tool_request_id,
                                    ToolOutcome::Failed {
                                        failure: tool_failure.clone(),
                                    },
                                ),
                            ))],
                        )?;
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
                let outcome = self.tool_registry.execute(request).await;
                self.event_store.append(
                    self.conversation_id,
                    vec![self.complete_event(ConversationEventPayload::ToolResponse(
                        ToolResponse::new(*tool_request_id, outcome),
                    ))],
                )?;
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

    fn load(&self) -> ConversationSessionResult<ConversationHistory> {
        Ok(ConversationHistory::from_events(
            self.event_store.load(self.conversation_id)?,
        )?)
    }

    fn complete_event(&self, content: ConversationEventPayload) -> ConversationEvent {
        ConversationEvent::new(self.conversation_id, content)
    }

    fn record_turn_end(
        &self,
        turn_id: ConversationEventId,
        outcome: TurnOutcome,
    ) -> ConversationSessionResult<()> {
        self.event_store.append(
            self.conversation_id,
            vec![self.complete_event(ConversationEventPayload::TurnEnd(
                TurnEnd::new(turn_id, outcome).map_err(Box::new)?,
            ))],
        )?;
        Ok(())
    }

    fn ensure_request_reference<T: tog::conversation::ModelEvent>(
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

fn pending_user_id(conversation: &ConversationHistory) -> Option<ConversationEventId> {
    let mut referenced_user_ids = HashSet::new();
    for event in conversation.events() {
        if let ConversationEventPayload::TurnStart(turn_start) = event.event().payload()
            && let Some(user_id) = turn_start.user_id()
        {
            referenced_user_ids.insert(user_id);
        }
    }
    conversation
        .events()
        .iter()
        .find_map(|event| match event.event().payload() {
            ConversationEventPayload::User(_)
                if !referenced_user_ids.contains(&event.event().id()) =>
            {
                Some(event.event().id())
            }
            _ => None,
        })
}

fn last_position(conversation: &ConversationHistory) -> u64 {
    conversation
        .events()
        .last()
        .map(|event| event.position())
        .expect("a loaded conversation contains at least one event")
}

#[derive(Debug, Eq, PartialEq)]
pub enum ConversationSessionError {
    ContinuationLimitReached { limit: u32 },
}

impl Display for ConversationSessionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ContinuationLimitReached { limit } => write!(
                formatter,
                "the continuation limit of {limit} rounds was reached"
            ),
        }
    }
}

impl Error for ConversationSessionError {}
#[cfg(test)]
mod tests;
