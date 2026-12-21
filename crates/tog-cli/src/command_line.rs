mod prompt;

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clap::{Args, Parser, Subcommand, ValueEnum};

use prompt::UserPrompt;
use tog::asset_store::{AssetMetadata, AssetStore, MimeType};
use tog::conversation::{
    ConversationEvent, ConversationEventPayload, ConversationId, ModelId, TurnOutcome, UserContent,
};
use tog::conversation_event_store::{
    ConversationEventRecord, ConversationEventStore, ConversationStoreLoadError,
    ConversationSummary,
};
use tog::model_driver::ModelDriver;
use tog_context::environment::Environment;
use tog_context::session::{Session, SessionKey, SessionStore, UnixSessionKey, get_or_create};
use tog_context::toolset::ToolRegistry;
use tog_driver_gemini_interactions::GeminiInteractionsModelDriver;
use tog_driver_openai::OpenAiModelDriver;
use tog_driver_openrouter_completions::OpenRouterCompletionsModelDriver;
use tog_driver_openrouter_responses::OpenRouterResponsesModelDriver;
use tog_engine::{ConversationSession, ConversationSessionProgress, ConversationSessionResult};
use tog_store_local::{FileAssetStore, FileEventStore, FileSessionStore};
use tog_tools::ShellTools;

#[derive(Debug, Parser)]
#[command(
    name = "tog",
    version,
    about = "Command-line access to agentic services",
    disable_help_subcommand = true,
    override_usage = "tog [:turn] [OPTIONS] <USER_PROMPT>...\n       tog :log [OPTIONS] [CONVERSATION_ID]\n       tog :conversation <current|list|use|new> [ARGS]\n       tog :session <current|adopt> [ARGS]\n       tog :asset add [OPTIONS] <SOURCE_PATH>\n       tog :asset list",
    after_help = "When no command is specified, :turn is used. Repeated invocations in the same terminal continue the current conversation; `tog :conversation current` reports it, `tog :conversation use` changes it, and `tog :turn --conversation ID` overrides it for one turn. Select a driver with tog :turn --driver openai|openrouter-completions|openrouter-responses|gemini-interactions; see tog :turn --help for all :turn options."
)]
pub(crate) struct CommandLine {
    #[command(subcommand)]
    command: Command,
}

impl CommandLine {
    pub(crate) fn parse_with_default_command() -> Self {
        let mut arguments: Vec<OsString> = std::env::args_os().collect();
        let first_argument = arguments.get(1).and_then(|argument| argument.to_str());
        let has_command_or_root_option = first_argument.is_some_and(|argument| {
            argument.starts_with(':') || matches!(argument, "--help" | "-h" | "--version" | "-V")
        });
        if !has_command_or_root_option {
            arguments.insert(1, OsString::from(":turn"));
        }
        Self::parse_from(arguments)
    }

    pub(crate) async fn execute(self) -> ConversationSessionResult<CommandOutcome> {
        let environment = Environment::try_from_process()?;
        let data_directory = environment.data_directory().to_path_buf();
        match self.command {
            Command::Turn(arguments) => {
                let user_prompt: UserPrompt = arguments.user_prompt_words.join(" ").parse()?;
                let verbosity = arguments.verbosity;
                let event_store = FileEventStore::new(data_directory.clone())?;
                let resolved = ResolvedTerminal::try_from_process(&data_directory)?;
                let model = match arguments.model {
                    Some(model) => model,
                    None => match arguments.driver {
                        Driver::OpenAi => ModelId::from_str(DEFAULT_OPENAI_MODEL)
                            .expect("the OpenAI default model should be valid"),
                        Driver::OpenRouterCompletions => {
                            ModelId::from_str(DEFAULT_OPENROUTER_MODEL)
                                .expect("the OpenRouter default model should be valid")
                        }
                        Driver::OpenRouterResponses => {
                            ModelId::from_str(DEFAULT_OPENROUTER_RESPONSES_MODEL)
                                .expect("the OpenRouter Responses default model should be valid")
                        }
                        Driver::GeminiInteractions => {
                            ModelId::from_str(DEFAULT_GEMINI_INTERACTIONS_MODEL)
                                .expect("the Gemini Interactions default model should be valid")
                        }
                    },
                };
                let model_driver: Box<dyn ModelDriver> = match arguments.driver {
                    Driver::OpenAi => Box::new(OpenAiModelDriver::from_environment(model)?),
                    Driver::OpenRouterCompletions => {
                        Box::new(OpenRouterCompletionsModelDriver::from_environment(model)?)
                    }
                    Driver::OpenRouterResponses => {
                        Box::new(OpenRouterResponsesModelDriver::from_environment(model)?)
                    }
                    Driver::GeminiInteractions => {
                        Box::new(GeminiInteractionsModelDriver::from_environment(model)?)
                    }
                };
                let mut tool_registry = ToolRegistry::default();
                ShellTools::register(&mut tool_registry);
                let override_conversation = arguments.conversation;
                let selected_conversation =
                    override_conversation.or(resolved.session.current_conversation());
                let conversation_session = match selected_conversation {
                    Some(conversation_id) => open_selected_conversation(
                        conversation_id,
                        override_conversation.is_some(),
                        event_store,
                        model_driver,
                        tool_registry,
                    )?,
                    None => ConversationSession::create(event_store, model_driver, tool_registry),
                };
                conversation_session
                    .add_user_request(vec![UserContent::Text(user_prompt.text().to_owned())])?;
                if override_conversation.is_none()
                    && resolved.session.current_conversation().is_none()
                {
                    resolved
                        .session_store
                        .edit(resolved.session.id())
                        .current_conversation(conversation_session.id())
                        .save()?;
                }
                eprintln!("#> session {}", resolved.session.id());
                eprintln!("#> conversation {}", conversation_session.id());
                let outcome = conversation_session
                    .invoke(|progress| {
                        match progress {
                            ConversationSessionProgress::InvocationStarted { model } => {
                                eprintln!("## waiting for model {model}");
                            }
                            ConversationSessionProgress::EventCompleted { event } => {
                                render_event(&event, verbosity)?;
                            }
                        }
                        Ok(())
                    })
                    .await?;
                Ok(CommandOutcome::Turn(outcome))
            }
            Command::Log(arguments) => {
                let event_store = FileEventStore::new(data_directory.clone())?;
                let conversation_id = match arguments.conversation_id {
                    Some(conversation_id) => conversation_id,
                    None => {
                        let resolved = ResolvedTerminal::try_from_process(&data_directory)?;
                        resolved.session.current_conversation().ok_or_else(|| {
                            io::Error::new(
                                io::ErrorKind::NotFound,
                                "no conversation is selected in this session; run a turn or use `tog :conversation use` to select one",
                            )
                        })?
                    }
                };
                let events = event_store.load(conversation_id)?;
                let standard_output = io::stdout();
                let mut standard_output = standard_output.lock();
                if arguments.readable {
                    write_readable_conversation_log(&events, &mut standard_output)?;
                } else {
                    write_conversation_log(&events, &mut standard_output)?;
                }
                Ok(CommandOutcome::ConversationLogged)
            }
            Command::Conversation(arguments) => {
                let event_store = FileEventStore::new(data_directory.clone())?;
                let resolved = ResolvedTerminal::try_from_process(&data_directory)?;
                match arguments.command {
                    ConversationCommand::Current(_) => {
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        match resolved.session.current_conversation() {
                            Some(conversation_id) => {
                                writeln!(standard_output, "{conversation_id}")?
                            }
                            None => writeln!(standard_output, "no conversation selected")?,
                        }
                        Ok(CommandOutcome::ConversationSelectionReported)
                    }
                    ConversationCommand::List(_) => {
                        let summaries = event_store.conversation_summaries()?;
                        let current = resolved.session.current_conversation();
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        for summary in summaries {
                            write_conversation_summary(&summary, current, &mut standard_output)?;
                        }
                        Ok(CommandOutcome::ConversationListed)
                    }
                    ConversationCommand::Use(arguments) => {
                        require_conversation(&event_store, arguments.conversation_id)?;
                        resolved
                            .session_store
                            .edit(resolved.session.id())
                            .current_conversation(arguments.conversation_id)
                            .save()?;
                        Ok(CommandOutcome::ConversationSelectionUpdated)
                    }
                    ConversationCommand::New(_) => {
                        resolved
                            .session_store
                            .edit(resolved.session.id())
                            .clear_current_conversation()
                            .save()?;
                        Ok(CommandOutcome::ConversationSelectionCleared)
                    }
                }
            }
            Command::Session(arguments) => {
                let resolved = ResolvedTerminal::try_from_process(&data_directory)?;
                match arguments.command {
                    SessionCommand::Current(_) => {
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        writeln!(standard_output, "{}", resolved.session.id())?;
                        Ok(CommandOutcome::SessionReported)
                    }
                    SessionCommand::Adopt(arguments) => {
                        resolved
                            .session_store
                            .adopt(&resolved.session_key, arguments.session_id)?;
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        writeln!(standard_output, "{}", arguments.session_id)?;
                        Ok(CommandOutcome::SessionAdopted)
                    }
                }
            }
            Command::Asset(arguments) => {
                let asset_store = FileAssetStore::new(data_directory)?;
                match arguments.command {
                    AssetCommand::Add(add_arguments) => {
                        let name = match add_arguments.name {
                            Some(name) => name,
                            None => default_asset_name(&add_arguments.source_path)?,
                        };
                        let mime_type = match add_arguments.mime_type {
                            Some(mime_type) => mime_type,
                            None => inferred_mime_type(&add_arguments.source_path)?,
                        };
                        let source = std::fs::File::open(&add_arguments.source_path)?;
                        let asset_id =
                            asset_store.add(name, mime_type, Box::new(source) as Box<dyn Read>)?;
                        let metadata = asset_store.metadata(asset_id)?;
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        write_asset_metadata(&metadata, &mut standard_output)?;
                        Ok(CommandOutcome::AssetAdded)
                    }
                    AssetCommand::List(_) => {
                        let metadatas = asset_store.list()?;
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        for metadata in metadatas {
                            write_asset_metadata(&metadata, &mut standard_output)?;
                        }
                        Ok(CommandOutcome::AssetsListed)
                    }
                }
            }
        }
    }
}

pub(crate) enum CommandOutcome {
    Turn(TurnOutcome),
    ConversationLogged,
    ConversationSelectionReported,
    ConversationListed,
    ConversationSelectionUpdated,
    ConversationSelectionCleared,
    SessionReported,
    SessionAdopted,
    AssetAdded,
    AssetsListed,
}

struct ResolvedTerminal {
    session_key: SessionKey,
    session: Session,
    session_store: FileSessionStore,
}

impl ResolvedTerminal {
    fn try_from_process(data_directory: &Path) -> ConversationSessionResult<Self> {
        let session_key = SessionKey::UnixSession(UnixSessionKey::try_from_process()?);
        let session_store = FileSessionStore::new(data_directory.to_path_buf())?;
        let session = get_or_create(&session_store, &session_key)?;
        Ok(Self {
            session_key,
            session,
            session_store,
        })
    }
}

fn open_selected_conversation(
    conversation_id: ConversationId,
    was_overridden: bool,
    event_store: FileEventStore,
    model_driver: Box<dyn ModelDriver>,
    tool_registry: ToolRegistry,
) -> ConversationSessionResult<ConversationSession<FileEventStore>> {
    match ConversationSession::open(conversation_id, event_store, model_driver, tool_registry) {
        Ok(conversation_session) => Ok(conversation_session),
        Err(error)
            if matches!(
                error.downcast_ref::<ConversationStoreLoadError>(),
                Some(ConversationStoreLoadError::NotFound(_))
            ) =>
        {
            let message = if was_overridden {
                format!("conversation {conversation_id} was not found")
            } else {
                format!(
                    "the selected conversation {conversation_id} was not found; select one with `tog :conversation use` or clear it with `tog :conversation new`"
                )
            };
            Err(Box::new(io::Error::new(io::ErrorKind::NotFound, message)))
        }
        Err(error) => Err(error),
    }
}

fn require_conversation(
    event_store: &FileEventStore,
    conversation_id: ConversationId,
) -> ConversationSessionResult<()> {
    match event_store.load(conversation_id) {
        Ok(_) => Ok(()),
        Err(ConversationStoreLoadError::NotFound(_)) => Err(Box::new(io::Error::new(
            io::ErrorKind::NotFound,
            format!("conversation {conversation_id} was not found"),
        ))),
        Err(error) => Err(Box::new(error)),
    }
}

fn write_conversation_log(
    events: &[ConversationEventRecord],
    output: &mut impl Write,
) -> io::Result<()> {
    for event in events {
        serde_json::to_writer(&mut *output, event).map_err(io::Error::other)?;
        output.write_all(b"\n")?;
    }
    output.flush()
}

fn write_readable_conversation_log(
    events: &[ConversationEventRecord],
    output: &mut impl Write,
) -> io::Result<()> {
    if let Some(conversation_id) = events
        .first()
        .map(|record| record.event().conversation_id())
    {
        writeln!(output, "# conversation {conversation_id}")?;
    }
    for record in events {
        writeln!(output, "## {}", record.event().payload().describe())?;
    }
    output.flush()
}

fn write_conversation_summary(
    summary: &ConversationSummary,
    current: Option<ConversationId>,
    output: &mut impl Write,
) -> io::Result<()> {
    let marker = if Some(summary.conversation_id()) == current {
        " (current)"
    } else {
        ""
    };
    let excerpt = prompt_excerpt(summary.first_user_text());
    if excerpt.is_empty() {
        writeln!(output, "{}{}", summary.conversation_id(), marker)
    } else {
        writeln!(
            output,
            "{}{} {}",
            summary.conversation_id(),
            marker,
            excerpt
        )
    }
}

fn prompt_excerpt(text: &str) -> String {
    const MAXIMUM_EXCERPT_CHARACTERS: usize = 60;
    let excerpt: String = text.chars().take(MAXIMUM_EXCERPT_CHARACTERS).collect();
    if excerpt.chars().count() < text.chars().count() {
        format!("{excerpt}…")
    } else {
        excerpt
    }
}

fn render_event(event: &ConversationEvent, verbosity: Verbosity) -> io::Result<()> {
    match event.payload() {
        ConversationEventPayload::AssistantResponse(response) => {
            let mut standard_output = io::stdout().lock();
            writeln!(standard_output, "{}", response.content())?;
            standard_output.flush()
        }
        ConversationEventPayload::ModelSpecificEvent(_)
            if !verbosity.shows_auxiliary_messages() =>
        {
            Ok(())
        }
        payload => {
            let mut standard_error = io::stderr().lock();
            writeln!(standard_error, "## {}", payload.describe())?;
            standard_error.flush()
        }
    }
}

fn write_asset_metadata(metadata: &AssetMetadata, output: &mut impl Write) -> io::Result<()> {
    let value = serde_json::json!({
        "id": metadata.id().to_string(),
        "name": metadata.name(),
        "mime_type": metadata.mime_type().as_str(),
        "byte_size": metadata.byte_size(),
    });
    serde_json::to_writer(&mut *output, &value).map_err(io::Error::other)?;
    output.write_all(b"\n")?;
    output.flush()
}

fn default_asset_name(source_path: &Path) -> io::Result<String> {
    let Some(file_name) = source_path.file_name() else {
        return Err(io::Error::other("the source path has no file name"));
    };
    let Some(file_name_text) = file_name.to_str() else {
        return Err(io::Error::other("the source file name is not valid UTF-8"));
    };
    Ok(file_name_text.to_owned())
}

fn inferred_mime_type(source_path: &Path) -> io::Result<MimeType> {
    let inferred = infer::get_from_path(source_path)?;
    match inferred {
        Some(kind) => MimeType::from_str(kind.mime_type()).map_err(io::Error::other),
        None => MimeType::from_str("application/octet-stream").map_err(io::Error::other),
    }
}

#[derive(Debug, Subcommand)]
enum Command {
    #[command(
        name = ":turn",
        override_usage = "tog [:turn] [OPTIONS] <USER_PROMPT>..."
    )]
    Turn(TurnArguments),

    #[command(
        name = ":log",
        about = "Dump a conversation log as JSON Lines or a readable summary",
        override_usage = "tog :log [OPTIONS] [CONVERSATION_ID]"
    )]
    Log(LogArguments),

    #[command(
        name = ":conversation",
        about = "Inspect and change this session's conversation selection",
        override_usage = "tog :conversation <current|list|use|new>"
    )]
    Conversation(ConversationArguments),

    #[command(
        name = ":session",
        about = "Inspect or adopt the session behind this terminal",
        override_usage = "tog :session <current|adopt>"
    )]
    Session(SessionArguments),

    #[command(
        name = ":asset",
        about = "Manage immutable stored assets",
        override_usage = "tog :asset add [OPTIONS] <SOURCE_PATH>\n       tog :asset list"
    )]
    Asset(AssetArguments),
}

#[derive(Debug, Args)]
struct AssetArguments {
    #[command(subcommand)]
    command: AssetCommand,
}

#[derive(Debug, Subcommand)]
enum AssetCommand {
    #[command(
        about = "Store a file as an immutable asset",
        override_usage = "tog :asset add [OPTIONS] <SOURCE_PATH>"
    )]
    Add(AssetAddArguments),

    #[command(about = "List stored assets as JSON Lines")]
    List(AssetListArguments),
}

#[derive(Debug, Args)]
struct AssetAddArguments {
    /// Path of the file to store.
    #[arg(value_name = "SOURCE_PATH")]
    source_path: PathBuf,

    /// Name to store the asset under; defaults to the source file name.
    #[arg(long, value_name = "NAME")]
    name: Option<String>,

    /// MIME type of the asset; inferred from content when omitted.
    #[arg(long, value_name = "MIME_TYPE")]
    mime_type: Option<MimeType>,
}

#[derive(Debug, Args)]
struct AssetListArguments {}

#[derive(Debug, Args)]
struct ConversationArguments {
    #[command(subcommand)]
    command: ConversationCommand,
}

#[derive(Debug, Subcommand)]
enum ConversationCommand {
    #[command(about = "Report the conversation selected in this session")]
    Current(ConversationCurrentArguments),

    #[command(about = "List recent conversations across sessions, newest first")]
    List(ConversationListArguments),

    #[command(about = "Select a conversation for this session")]
    Use(ConversationUseArguments),

    #[command(about = "Clear this session's conversation selection")]
    New(ConversationNewArguments),
}

#[derive(Debug, Args)]
struct ConversationCurrentArguments {}

#[derive(Debug, Args)]
struct ConversationListArguments {}

#[derive(Debug, Args)]
struct ConversationUseArguments {
    /// Conversation to select.
    #[arg(value_name = "CONVERSATION_ID")]
    conversation_id: ConversationId,
}

#[derive(Debug, Args)]
struct ConversationNewArguments {}

#[derive(Debug, Args)]
struct SessionArguments {
    #[command(subcommand)]
    command: SessionCommand,
}

#[derive(Debug, Subcommand)]
enum SessionCommand {
    #[command(about = "Report the session behind this terminal")]
    Current(SessionCurrentArguments),

    #[command(about = "Adopt an existing session for this terminal")]
    Adopt(SessionAdoptArguments),
}

#[derive(Debug, Args)]
struct SessionCurrentArguments {}

#[derive(Debug, Args)]
struct SessionAdoptArguments {
    /// Session to adopt.
    #[arg(value_name = "SESSION_ID")]
    session_id: tog_context::session::SessionId,
}

#[derive(Debug, Args)]
struct LogArguments {
    /// Conversation to dump; defaults to the session's selected conversation.
    #[arg(value_name = "CONVERSATION_ID")]
    conversation_id: Option<ConversationId>,

    /// Print a concise summary of each event instead of JSON Lines.
    #[arg(long)]
    readable: bool,
}

#[derive(Debug, Args)]
struct TurnArguments {
    /// Conversation to continue; overrides the session's selection for one turn.
    #[arg(long)]
    conversation: Option<ConversationId>,

    /// Model driver to use: openai, openrouter-completions, openrouter-responses, or gemini-interactions.
    #[arg(long, value_enum, default_value = "openai")]
    driver: Driver,

    /// Model to use; defaults per driver.
    #[arg(long)]
    model: Option<ModelId>,

    /// How much model-event detail to print.
    #[arg(long, value_enum, default_value = "low")]
    verbosity: Verbosity,

    #[arg(value_name = "USER_PROMPT", num_args = 1.., required = true)]
    user_prompt_words: Vec<String>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
#[allow(clippy::enum_variant_names)]
enum Driver {
    #[value(name = "openai")]
    OpenAi,
    #[value(name = "openrouter-completions")]
    OpenRouterCompletions,
    #[value(name = "openrouter-responses")]
    OpenRouterResponses,
    #[value(name = "gemini-interactions")]
    GeminiInteractions,
}

const DEFAULT_OPENAI_MODEL: &str = "gpt-5.6";
const DEFAULT_OPENROUTER_MODEL: &str = "openrouter/auto";
const DEFAULT_OPENROUTER_RESPONSES_MODEL: &str = "deepseek/deepseek-v4.1-flash";
const DEFAULT_GEMINI_INTERACTIONS_MODEL: &str = "gemini-helium";

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Verbosity {
    Low,
    Medium,
    High,
}

impl Verbosity {
    fn shows_auxiliary_messages(self) -> bool {
        !matches!(self, Self::Low)
    }
}
