//! The in-app prompt box: the person's own API key, the same tools as the MCP server.

use anthropic::Client;
use anthropic::types::beta::messages::{
    BetaBase64ImageSourceMediaType, BetaCacheControlEphemeral, BetaContentBlock, BetaEffortLevel,
    BetaFallbacksParam, BetaImageBlockParam, BetaMessageParam, BetaOutputConfig, BetaStopReason,
    BetaTextBlockParam, BetaTool, BetaToolInputSchema, BetaToolResultBlockParam,
    BetaToolResultBlockParamContent, BetaToolResultBlockParamContentItem, BetaToolUseBlock,
    MessageCreateParams,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use tandem_i18n::{noop, tr, trf};

use crate::tools::{INSTRUCTIONS, Part, ToolOutput, ToolRunner, catalogue};

pub const DEFAULT_MODEL: &str = "claude-opus-5-6";
/// Offered in the settings menu, best first.
pub const MODELS: [(&str, &str); 3] = [
    ("claude-opus-5-6", noop("Claude Opus 5.6 (best results)")),
    (
        "claude-sonnet-5-6",
        noop("Claude Sonnet 5.6 (faster, cheaper)"),
    ),
    ("claude-haiku-5-5", noop("Claude Haiku 5.5 (cheapest)")),
];

const MAX_TOKENS: i64 = 16_000;
const MAX_TURNS: usize = 20;

#[derive(Clone, Debug)]
pub struct PromptSettings {
    pub model: String,
    pub effort: Effort,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Effort {
    Low,
    #[default]
    Medium,
    High,
}

impl Default for PromptSettings {
    fn default() -> Self {
        Self {
            model: DEFAULT_MODEL.into(),
            effort: Effort::default(),
        }
    }
}

/// Progress, for showing under the prompt box.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PromptEvent {
    Waiting,
    /// A tool is about to run; the text is for people.
    Working(String),
    Said(String),
}

#[derive(Debug, thiserror::Error)]
pub enum PromptError {
    #[error("{}", tr("The API key was not accepted. Check it in Settings."))]
    BadKey,
    #[error(
        "{}",
        tr("This API key may not use this model. Choose another model in Settings.")
    )]
    NotAllowed,
    #[error(
        "{}",
        tr("This model is not available. Choose another model in Settings.")
    )]
    NoModel,
    #[error(
        "{}",
        tr("The account of this API key is out of credit. Add credit in the Claude Console.")
    )]
    NoCredit,
    #[error(
        "{}",
        tr("Too many requests for this API key just now. Wait a minute, then send it again.")
    )]
    RateLimited,
    #[error(
        "{}",
        tr("The AI service is busy or has a fault. Wait a moment, then send it again.")
    )]
    Busy,
    #[error(
        "{}",
        tr(
            "Could not connect to the AI service. Check the internet connection, then send it again."
        )
    )]
    Offline,
    #[error("{}", tr("The AI service took too long to answer. Send it again."))]
    TooSlow,
    #[error(
        "{}",
        tr("This conversation is too long for the model. Start a new conversation.")
    )]
    TooLong,
    #[error("{}", tr("The request was declined by the model's safety checks."))]
    Declined,
    #[error("{}", tr("The reply was cut off. Try a smaller request."))]
    CutOff,
    #[error(
        "{}",
        trf!(
            "The assistant did not finish in {steps} steps. What it changed so far is kept.",
            steps = MAX_TURNS
        )
    )]
    TooManySteps,
    #[error("{}", trf!("Could not reach the AI service: {error}", error = .0))]
    Service(String),
}

/// A conversation about the open design. Follow-up prompts remember earlier ones.
pub struct PromptSession {
    client: Client,
    params: MessageCreateParams,
}

fn start(settings: &PromptSettings) -> MessageCreateParams {
    let effort = match settings.effort {
        Effort::Low => BetaEffortLevel::Low,
        Effort::Medium => BetaEffortLevel::Medium,
        Effort::High => BetaEffortLevel::High,
    };
    let no_messages: [BetaMessageParam; 0] = [];
    let mut params = MessageCreateParams::new(settings.model.as_str(), no_messages, MAX_TOKENS)
        .system(INSTRUCTIONS)
        .output_config(BetaOutputConfig::new().effort(effort))
        .cache_control(BetaCacheControlEphemeral::new());
    for spec in catalogue() {
        let schema = BetaToolInputSchema::try_from(spec.input_schema)
            .expect("tool schemas are JSON objects");
        params = params.add_tool(BetaTool::new(spec.name, schema).description(spec.description));
    }
    // A declined request is retried by the service on another model. Haiku has no such path.
    if !settings.model.contains("haiku") {
        params = params
            .add_beta("server-side-fallback-2026-07-01")
            .fallbacks(BetaFallbacksParam::Default);
    }
    params
}

impl PromptSession {
    pub fn new(api_key: &str, settings: &PromptSettings) -> Result<Self, PromptError> {
        let client = Client::new(api_key).map_err(|e| PromptError::Service(e.to_string()))?;
        Ok(Self::with_client(client, settings))
    }

    /// For tests, with a mock client.
    pub fn with_client(client: Client, settings: &PromptSettings) -> Self {
        Self {
            client,
            params: start(settings),
        }
    }

    /// Carries out one prompt. Dropping the returned future cancels it; edits already made
    /// stay and can be undone. A failed or cancelled prompt leaves the conversation as it was.
    pub async fn send<R: ToolRunner>(
        &mut self,
        prompt: &str,
        runner: &R,
        mut on_event: impl FnMut(PromptEvent),
    ) -> Result<(), PromptError> {
        let mut params = self
            .params
            .clone()
            .add_message(BetaMessageParam::user(prompt.to_owned()));

        for _ in 0..MAX_TURNS {
            on_event(PromptEvent::Waiting);
            let mut reply = self
                .client
                .beta()
                .messages()
                .create(&params)
                .await
                .map_err(service_error)?;

            // After a fallback, the declined model's thinking and calls are not sent back.
            if let Some(at) = reply.content.iter().rposition(|b| b.kind() == "fallback") {
                let mut index = 0;
                reply.content.retain(|block| {
                    let drop = index < at
                        && matches!(block.kind(), "thinking" | "redacted_thinking" | "tool_use");
                    index += 1;
                    !drop
                });
            }
            reply.content.retain(
                |block| !matches!(block, BetaContentBlock::Text(text) if text.text.is_empty()),
            );
            for block in &reply.content {
                if let BetaContentBlock::Text(text) = block {
                    on_event(PromptEvent::Said(text.text.clone()));
                }
            }

            match reply.stop_reason {
                Some(BetaStopReason::ToolUse) => {
                    let calls: Vec<BetaToolUseBlock> = reply.tool_uses().cloned().collect();
                    let mut results = Vec::with_capacity(calls.len());
                    // One at a time: a later call may depend on an earlier edit.
                    for call in &calls {
                        on_event(PromptEvent::Working(describe(call)));
                        let output = runner.run(&call.name, call.input.clone()).await;
                        results.push(tool_result(call, output));
                    }
                    params = params
                        .add_message(reply)
                        .add_message(BetaMessageParam::user(results));
                }
                Some(BetaStopReason::PauseTurn) => params = params.add_message(reply),
                Some(BetaStopReason::Refusal) => return Err(PromptError::Declined),
                Some(BetaStopReason::MaxTokens) => return Err(PromptError::CutOff),
                _ => {
                    self.params = params.add_message(reply);
                    return Ok(());
                }
            }
        }
        Err(PromptError::TooManySteps)
    }
}

/// What went wrong, in words the person can act on.
fn service_error(error: anthropic::CallError) -> PromptError {
    use anthropic::{ApiErrorKind as Kind, CallError};
    match &error {
        CallError::Api(api) => {
            let says = |part| api.message().is_some_and(|m| m.contains(part));
            match api.kind() {
                Kind::Authentication => PromptError::BadKey,
                Kind::PermissionDenied => PromptError::NotAllowed,
                Kind::NotFound => PromptError::NoModel,
                Kind::PaymentRequired => PromptError::NoCredit,
                Kind::BadRequest if says("credit balance") => PromptError::NoCredit,
                Kind::ContentTooLarge => PromptError::TooLong,
                Kind::BadRequest if says("prompt is too long") => PromptError::TooLong,
                Kind::RateLimit => PromptError::RateLimited,
                Kind::InternalServerError | Kind::ServiceUnavailable | Kind::Overloaded => {
                    PromptError::Busy
                }
                Kind::RequestTimeout | Kind::GatewayTimeout => PromptError::TooSlow,
                _ => PromptError::Service(error.to_string()),
            }
        }
        CallError::Connection(_) => PromptError::Offline,
        CallError::Timeout(_) => PromptError::TooSlow,
        _ => PromptError::Service(error.to_string()),
    }
}

fn describe(call: &BetaToolUseBlock) -> String {
    match call.name.as_str() {
        "get_design" => tr("Reading the design").into(),
        "render_design" => tr("Looking at the result").into(),
        "undo_ai_edit" => tr("Undoing").into(),
        "redo_ai_edit" => tr("Redoing").into(),
        "list_app_commands" => tr("Checking what the app can do").into(),
        "get_layer" => tr("Reading a layer").into(),
        "view_picture" => tr("Looking at a picture").into(),
        "export_design" | "make_versions" => tr("Exporting").into(),
        "list_templates" => tr("Looking at the templates").into(),
        "start_from_template" => tr("Starting from a template").into(),
        _ => call
            .input
            .get("summary")
            .and_then(|s| s.as_str())
            .map_or_else(|| tr("Editing").into(), str::to_owned),
    }
}

fn tool_result(call: &BetaToolUseBlock, output: ToolOutput) -> BetaToolResultBlockParam {
    let blocks: Vec<_> = output
        .parts
        .into_iter()
        .map(|part| match part {
            Part::Text { text } => {
                BetaToolResultBlockParamContentItem::Text(BetaTextBlockParam::new(text))
            }
            Part::Png { data } => {
                BetaToolResultBlockParamContentItem::Image(BetaImageBlockParam::from_bytes(
                    BASE64.decode(data).unwrap_or_default(),
                    BetaBase64ImageSourceMediaType::Png,
                ))
            }
        })
        .collect();
    let result = BetaToolResultBlockParam::new(&call.id)
        .content(BetaToolResultBlockParamContent::Blocks(blocks));
    if output.is_error {
        result.is_error(true)
    } else {
        result
    }
}
