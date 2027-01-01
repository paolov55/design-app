//! The Model Context Protocol face of the tools.

use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, DiscoverResult,
    Implementation, InitializeRequestParams, InitializeResult, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData, ServerHandler};
use serde_json::Value;

use crate::tools::{INSTRUCTIONS, Part, ToolOutput, ToolRunner, catalogue};

pub struct DesignServer<R> {
    runner: Arc<R>,
}

impl<R> DesignServer<R> {
    pub fn new(runner: Arc<R>) -> Self {
        Self { runner }
    }
}

fn tool_list() -> Vec<Tool> {
    catalogue()
        .into_iter()
        .map(|spec| {
            let schema = spec.input_schema.as_object().cloned().unwrap_or_default();
            let annotations = ToolAnnotations::with_title(spec.title)
                .read_only(spec.read_only)
                .destructive(false)
                .open_world(false);
            Tool::new(spec.name, spec.description, Arc::new(schema)).with_annotations(annotations)
        })
        .collect()
}

fn to_result(output: ToolOutput) -> CallToolResult {
    let content = output
        .parts
        .into_iter()
        .map(|part| match part {
            Part::Text { text } => ContentBlock::text(text),
            Part::Png { data } => ContentBlock::image(data, "image/png"),
        })
        .collect();
    if output.is_error {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    }
}

impl<R: ToolRunner> ServerHandler for DesignServer<R> {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "kinwell-design",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        self.runner
            .connected(request.client_info.name.clone())
            .await;
        context.peer.set_peer_info(request.clone());
        self.negotiate_initialize(&request)
    }

    /// Newer clients ask this instead of initialising.
    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        if let Some(info) = context.client_info() {
            self.runner.connected(info.name).await;
        }
        Ok(DiscoverResult::from_server_info(
            self.supported_protocol_versions().into_owned(),
            self.get_info(),
        ))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(tool_list()))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        if !catalogue().iter().any(|spec| spec.name == request.name) {
            let message = format!("unknown tool {:?}", request.name);
            return Err(ErrorData::invalid_params(message, None));
        }
        let arguments = request.arguments.map_or(Value::Null, Value::Object);
        let output = self.runner.run(&request.name, arguments).await;
        Ok(to_result(output).into())
    }
}
