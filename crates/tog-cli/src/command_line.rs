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
use tog::conversation_store::ConversationStore;
use tog::model_driver::ModelDriver;
use tog_context::environment::Environment;
use tog_context::toolset::ToolRegistry;
use tog_driver_gemini_interactions::GeminiInteractionsModelDriver;
use tog_driver_openai::OpenAiModelDriver;
use tog_driver_openrouter_completions::OpenRouterCompletionsModelDriver;
use tog_driver_openrouter_responses::OpenRouterResponsesModelDriver;
use tog_engine::{ConversationSession, ConversationSessionProgress, ConversationSessionResult};
use tog_store_local::{ConversationEventRecord, FileAssetStore, FileConversationStore};
use tog_tools::ShellTools;

#[derive(Debug, Parser)]
#[command(
    name = "tog",
    version,
    about = "Command-line access to agentic services",
    disable_help_subcommand = true,
    override_usage = "tog [:turn] [OPTIONS] <USER_PROMPT>...\n       tog :log [OPTIONS] [CONVERSATION_ID]\n       tog :asset add [OPTIONS] <SOURCE_PATH>\n       tog :asset list",
    after_help = "When no command is specified, :turn is used. Select a driver with\ntog :turn --driver openai|openrouter-completions|openrouter-responses|gemini-interactions;\nsee tog :turn --help for all :turn options."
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
        match self.command {
            Command::Turn(arguments) => {
                let user_prompt: UserPrompt = arguments.user_prompt_words.join(" ").parse()?;
                let verbosity = arguments.verbosity;
                let event_store =
                    FileConversationStore::new(environment.data_directory().to_path_buf())?;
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
                let conversation_session = match arguments.conversation {
                    Some(conversation_id) => ConversationSession::open(
                        conversation_id,
                        event_store,
                        model_driver,
                        tool_registry,
                    )?,
                    None => ConversationSession::create(event_store, model_driver, tool_registry),
                };
                conversation_session
                    .add_user_request(vec![UserContent::Text(user_prompt.text().to_owned())])?;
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
                let event_store =
                    FileConversationStore::new(environment.data_directory().to_path_buf())?;
                let conversation_id = match arguments.conversation_id {
                    Some(conversation_id) => conversation_id,
                    None => event_store.latest_id()?.ok_or_else(|| {
                        io::Error::new(io::ErrorKind::NotFound, "no conversations found")
                    })?,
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
            Command::Asset(arguments) => {
                let asset_store = FileAssetStore::new(environment.data_directory().to_path_buf())?;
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
    AssetAdded,
    AssetsListed,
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
    /// Conversation to dump; defaults to the most recently active conversation.
    #[arg(value_name = "CONVERSATION_ID")]
    conversation_id: Option<ConversationId>,

    /// Print a concise summary of each event instead of JSON Lines.
    #[arg(long)]
    readable: bool,
}

#[derive(Debug, Args)]
struct TurnArguments {
    /// Conversation to continue; starts a new conversation when omitted.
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
