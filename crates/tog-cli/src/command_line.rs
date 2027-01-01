mod observation;
mod prompt;

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::unix_session_key::UnixSessionKey;
use observation::WorkingDirectoryProvider;
use prompt::UserPrompt;
use tog_context::environment::Environment;
use tog_conversation::{
    Asset, AssetStore, ConversationEvent, ConversationEventPayload, ConversationId,
    ConversationStore, Instruction, InstructionSet, MimeType, ModelId, TurnOutcome, UserContent,
};
use tog_driver_gemini_interactions::GeminiInteractionsModelDriver;
use tog_driver_openai::OpenAiModelDriver;
use tog_driver_openrouter_completions::OpenRouterCompletionsModelDriver;
use tog_driver_openrouter_responses::OpenRouterResponsesModelDriver;
use tog_engine::{ConversationSession, ConversationSessionProgress, ConversationSessionResult};
use tog_model_driver::ModelDriver;
use tog_session::{Session, SessionStore};
use tog_store_local::{
    ConversationEventRecord, FileAssetStore, FileConversationStore, FileSessionStore,
};
use tog_tool::Toolset;
use tog_tool_shell::ShellToolset;

#[derive(Debug, Parser)]
#[command(
    name = "tog",
    version,
    about = "Command-line access to agentic services",
    disable_help_subcommand = true,
    override_usage = "tog [:turn] [OPTIONS] <USER_PROMPT>...\n       tog :log [OPTIONS] [CONVERSATION_ID]\n       tog :conversation resume <CONVERSATION_ID>\n       tog :asset add [OPTIONS] <SOURCE_PATH>\n       tog :asset list",
    after_help = "When no command is specified, :turn is used. A turn continues the\ncurrent conversation, or creates and selects one when none is selected.\nSelect a driver with tog :turn --driver openai|openrouter-completions|openrouter-responses|gemini-interactions;\nsee tog :turn --help for all :turn options."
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
                let event_store = FileConversationStore::new(data_directory.clone())?;
                let (address_conversation, session_key) = if arguments.new {
                    (None, Some(UnixSessionKey::try_from_process()?))
                } else if let Some(conversation_id) = arguments.conversation {
                    (Some(conversation_id), None)
                } else {
                    let session_store = FileSessionStore::new(data_directory.clone())?;
                    let session_key = UnixSessionKey::try_from_process()?;
                    match session_store
                        .get(&session_key)?
                        .and_then(|session| session.current_conversation_id)
                    {
                        Some(conversation_id) => (Some(conversation_id), None),
                        None => (None, Some(session_key)),
                    }
                };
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
                let working_directory = std::env::current_dir()?;
                let instructions = load_instructions(&environment, &working_directory)?;
                let observation_provider = WorkingDirectoryProvider::try_new(working_directory)?;
                let toolset: Box<dyn Toolset> = Box::new(ShellToolset::new_toolset()?);
                let conversation_session = match address_conversation {
                    Some(conversation_id) => ConversationSession::open(
                        conversation_id,
                        event_store,
                        model_driver,
                        toolset,
                    )?,
                    None => ConversationSession::create(event_store, model_driver, toolset),
                };
                conversation_session
                    .user_request()
                    .instructions(instructions)
                    .observation_provider(observation_provider)
                    .content(UserContent::Text(user_prompt.text().to_owned()))
                    .submit()?;
                if let Some(session_key) = session_key {
                    let session_store = FileSessionStore::new(data_directory)?;
                    let session = Session::selecting(conversation_session.id());
                    session_store.save(&session_key, &session)?;
                }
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
                let event_store = FileConversationStore::new(data_directory.clone())?;
                let conversation_id = match arguments.conversation_id {
                    Some(conversation_id) => conversation_id,
                    None => {
                        let session_store = FileSessionStore::new(data_directory)?;
                        let session_key = UnixSessionKey::try_from_process()?;
                        session_store
                            .get(&session_key)?
                            .and_then(|session| session.current_conversation_id)
                            .ok_or_else(|| {
                                io::Error::new(
                                    io::ErrorKind::NotFound,
                                    "no current conversation is selected; start a turn or pass a conversation identifier",
                                )
                            })?
                    }
                };
                let events = event_store.read_log(conversation_id)?;
                let standard_output = io::stdout();
                let mut standard_output = standard_output.lock();
                if arguments.readable {
                    write_readable_conversation_log(&events, &mut standard_output)?;
                } else {
                    write_conversation_log(&events, &mut standard_output)?;
                }
                Ok(CommandOutcome::ConversationLogged)
            }
            Command::Conversation(arguments) => match arguments.command {
                ConversationCommand::Resume(resume_arguments) => {
                    let event_store = FileConversationStore::new(data_directory.clone())?;
                    event_store.get(resume_arguments.conversation_id)?;
                    let session_store = FileSessionStore::new(data_directory)?;
                    let session_key = UnixSessionKey::try_from_process()?;
                    let session = Session::selecting(resume_arguments.conversation_id);
                    session_store.save(&session_key, &session)?;
                    Ok(CommandOutcome::ConversationResumed)
                }
            },
            Command::Asset(arguments) => {
                let asset_store = FileAssetStore::new(data_directory.clone())?;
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
                        let asset = asset_store.create(
                            name,
                            mime_type,
                            Box::new(source) as Box<dyn Read>,
                        )?;
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        write_asset_metadata(&asset, &mut standard_output)?;
                        Ok(CommandOutcome::AssetAdded)
                    }
                    AssetCommand::List(_) => {
                        let assets = asset_store.list()?;
                        let standard_output = io::stdout();
                        let mut standard_output = standard_output.lock();
                        for asset in assets {
                            write_asset_metadata(&asset, &mut standard_output)?;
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
    ConversationResumed,
    AssetAdded,
    AssetsListed,
}

fn load_instructions(
    environment: &Environment,
    working_directory: &Path,
) -> ConversationSessionResult<InstructionSet> {
    let instruction_files = environment.instruction_path().load(working_directory)?;
    let instructions = instruction_files
        .into_iter()
        .map(|file| {
            let source = file.path().to_str().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "instruction file path {} is not valid UTF-8",
                        file.path().display()
                    ),
                )
            })?;
            Instruction::try_new(source.to_owned(), file.content().to_owned())
                .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })
        })
        .collect::<Result<Vec<_>, _>>()?;
    InstructionSet::try_new(instructions)
        .map_err(|error| -> Box<dyn std::error::Error> { Box::new(error) })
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

fn write_asset_metadata(asset: &Asset, output: &mut impl Write) -> io::Result<()> {
    let value = serde_json::json!({
        "id": asset.id().to_string(),
        "name": asset.name(),
        "mime_type": asset.mime_type().as_str(),
        "byte_size": asset.byte_size(),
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
        about = "Dump the current conversation or a named conversation as JSON Lines or a readable summary",
        override_usage = "tog :log [OPTIONS] [CONVERSATION_ID]"
    )]
    Log(LogArguments),

    #[command(
        name = ":conversation",
        about = "Manage which conversation the current session continues",
        override_usage = "tog :conversation resume <CONVERSATION_ID>"
    )]
    Conversation(ConversationArguments),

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
struct LogArguments {
    /// Conversation to dump; defaults to the current session selection.
    #[arg(value_name = "CONVERSATION_ID")]
    conversation_id: Option<ConversationId>,

    /// Print a concise summary of each event instead of JSON Lines.
    #[arg(long)]
    readable: bool,
}

#[derive(Debug, Args)]
struct ConversationArguments {
    #[command(subcommand)]
    command: ConversationCommand,
}

#[derive(Debug, Subcommand)]
enum ConversationCommand {
    #[command(
        about = "Make an existing conversation the current selection",
        override_usage = "tog :conversation resume <CONVERSATION_ID>"
    )]
    Resume(ConversationResumeArguments),
}

#[derive(Debug, Args)]
struct ConversationResumeArguments {
    /// Conversation to select as the current conversation.
    #[arg(value_name = "CONVERSATION_ID")]
    conversation_id: ConversationId,
}

#[derive(Debug, Args)]
struct TurnArguments {
    /// Start a new conversation and make it the current selection.
    #[arg(long, conflicts_with = "conversation")]
    new: bool,

    /// Continue a named conversation for this turn without changing the current selection.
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
