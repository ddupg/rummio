use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig},
    schemars, tool, tool_handler, tool_router,
};
use rummio_core::{Client, State, agent::Agent};
use serde::{Deserialize, Serialize};

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct List {
    /// Full folder prefix inside the authorized location, ending with a slash.
    prefix: String,
    /// Opaque continuation from the last page of this prefix.
    cursor: Option<String>,
    /// Number of entries, from 1 to 100.
    limit: Option<usize>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Stat {
    /// Exact object key, including the authorized prefix.
    key: String,
}

#[derive(Clone)]
struct Server {
    agent: Agent,
    tool_router: ToolRouter<Self>,
}

fn response(result: Result<impl Serialize, rummio_core::Error>) -> CallToolResult {
    match result {
        Ok(data) => match serde_json::to_string(&data) {
            Ok(json) if json.len() <= 512 * 1024 => {
                CallToolResult::success(vec![ContentBlock::text(json)])
            }
            _ => CallToolResult::error(vec![ContentBlock::text(
                "Result too large. Request fewer rows.",
            )]),
        },
        Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
    }
}

#[tool_router]
impl Server {
    #[tool(description = "List authorized read-only locations for this launcher.")]
    async fn list_locations(&self) -> CallToolResult {
        response(self.agent.location().await.map(|location| vec![location]))
    }
    #[tool(
        description = "List a folder within the authorized prefix. Only one cursor can be active per session."
    )]
    async fn list_objects(&self, Parameters(p): Parameters<List>) -> CallToolResult {
        response(
            self.agent
                .list(p.prefix, p.cursor, p.limit.unwrap_or(40))
                .await,
        )
    }
    #[tool(description = "Read object metadata without downloading the object.")]
    async fn object_properties(&self, Parameters(p): Parameters<Stat>) -> CallToolResult {
        response(self.agent.stat(p.key).await)
    }
}

#[tool_handler(router=self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<(), &'static str> {
    let token = std::env::var("RUMMIO_GRANT").map_err(|_| "Missing Rummio launcher grant.")?;
    let client = Client::new(State::local().map_err(|_| "Could not load Rummio state.")?);
    let agent = client.agent(&token);
    drop(token);
    agent
        .location()
        .await
        .map_err(|_| "Missing, expired or revoked grant.")?;
    let server = Server {
        agent,
        tool_router: Server::tool_router(),
    };
    server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|_| "Failed to initialize MCP.")?
        .waiting()
        .await
        .map_err(|_| "MCP session failed.")?;
    Ok(())
}
