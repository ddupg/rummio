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

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct TableName {
    /// Ordered group names. An empty array selects the root.
    namespace: Vec<String>,
    name: String,
}

#[cfg(feature = "parquet")]
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct Page {
    /// Up to three zero-based column indices.
    columns: Option<Vec<usize>>,
    offset: Option<usize>,
    /// Reuse the version returned with the first page.
    version: Option<String>,
}

#[cfg(feature = "parquet")]
impl From<Page> for rummio_core::preview::Request {
    fn from(p: Page) -> Self {
        Self {
            columns: p.columns.unwrap_or_default(),
            offset: p.offset.unwrap_or_default(),
            version: p.version,
        }
    }
}

#[cfg(feature = "parquet")]
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct FilePage {
    key: String,
    page: Page,
}

#[cfg(feature = "parquet")]
#[derive(Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
struct TablePage {
    table: TableName,
    page: Page,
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
    #[tool(description = "List registered tables under the approved account, bucket and folder.")]
    async fn list_tables(&self) -> CallToolResult {
        response(self.agent.tables().await)
    }
    #[tool(description = "Find one registered table by namespace and name.")]
    async fn describe_table(&self, Parameters(p): Parameters<TableName>) -> CallToolResult {
        response(self.agent.table(&p.namespace, &p.name).await)
    }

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

#[cfg(feature = "parquet")]
#[tool_router(router=preview_router)]
impl Server {
    #[tool(
        description = "Read up to 100 rows from a Parquet or physical Lance file. Pass an empty page object for defaults."
    )]
    async fn preview_file(&self, Parameters(p): Parameters<FilePage>) -> CallToolResult {
        response(self.agent.preview_file(p.key, p.page.into()).await)
    }
    #[tool(
        description = "Get schema, pinned version, snapshot or index details for a registered table. Reads a bounded first page."
    )]
    async fn table_schema(&self, Parameters(p): Parameters<TableName>) -> CallToolResult {
        response(
            self.agent
                .sample(&p.namespace, &p.name, Default::default())
                .await
                .map(|mut data| {
                    data.rows.clear();
                    data
                }),
        )
    }
    #[tool(
        description = "Read up to 100 table rows. Pass an empty page object initially. For later pages reuse the version from the first page."
    )]
    async fn sample_table(&self, Parameters(p): Parameters<TablePage>) -> CallToolResult {
        response(
            self.agent
                .sample(&p.table.namespace, &p.table.name, p.page.into())
                .await,
        )
    }
}

#[tool_handler(router=self.tool_router)]
impl ServerHandler for Server {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
    }
}

#[tokio::main(worker_threads = 2)]
pub async fn run() -> Result<(), &'static str> {
    let token = std::env::var("RUMMIO_GRANT").map_err(|_| "Missing Rummio launcher grant.")?;
    let client = Client::new(State::local().map_err(|_| "Could not load Rummio state.")?);
    let agent = client.agent(&token);
    drop(token);
    agent
        .location()
        .await
        .map_err(|_| "Missing, expired or revoked grant.")?;
    let tool_router = Server::tool_router();
    #[cfg(feature = "parquet")]
    let tool_router = tool_router + Server::preview_router();
    let server = Server { agent, tool_router };
    server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|_| "Failed to initialize MCP.")?
        .waiting()
        .await
        .map_err(|_| "MCP session failed.")?;
    Ok(())
}
