use crate::mcp::{MemoryServer, Options};
use rmcp::transport::streamable_http_server::{
    session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
};
use serde::Serialize;
use std::{net::SocketAddr, path::Path, sync::Arc};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_util::sync::CancellationToken;

const ADDRESS: &str = "127.0.0.1:37241";

fn configured_address() -> String {
    if cfg!(debug_assertions) {
        if let Some(port) = std::env::var("KNOWTRACE_DEV_MCP_PORT")
            .ok()
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|port| *port != 0)
        {
            return SocketAddr::from(([127, 0, 0, 1], port)).to_string();
        }
    }
    ADDRESS.into()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpStatus {
    running: bool,
    pub(crate) url: String,
    error: Option<String>,
}

#[derive(Default)]
pub struct HttpRuntime(pub tokio::sync::Mutex<LocalHttpServer>);

impl HttpRuntime {
    pub async fn start(&self, directory: &Path) -> Result<HttpStatus, String> {
        self.0
            .lock()
            .await
            .start(Options {
                data_dir: directory.into(),
                cwd: directory.into(),
            })
            .await
    }
}

#[derive(Default)]
pub struct LocalHttpServer {
    running: Option<RunningHttp>,
    error: Option<String>,
}

struct RunningHttp {
    address: SocketAddr,
    cancellation: CancellationToken,
    task: JoinHandle<Result<(), std::io::Error>>,
}

impl Drop for RunningHttp {
    fn drop(&mut self) {
        self.cancellation.cancel();
        self.task.abort();
    }
}

impl LocalHttpServer {
    pub async fn status(&mut self) -> Result<HttpStatus, String> {
        if self
            .running
            .as_ref()
            .is_some_and(|server| server.task.is_finished())
        {
            let mut server = self.running.take().unwrap();
            (&mut server.task)
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| format!("本地 MCP 服务已停止：{error}"))?;
        }
        Ok(HttpStatus {
            running: self.running.is_some(),
            url: format!(
                "http://{}/mcp",
                self.running
                    .as_ref()
                    .map(|server| server.address.to_string())
                    .unwrap_or_else(configured_address)
            ),
            error: self.error.clone(),
        })
    }

    pub async fn start(&mut self, options: Options) -> Result<HttpStatus, String> {
        self.start_at(&configured_address(), options).await
    }

    async fn start_at(&mut self, address: &str, options: Options) -> Result<HttpStatus, String> {
        let status = self.status().await?;
        if status.running {
            return Ok(status);
        }
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                let error = format!("无法启动本地 MCP 服务（{address}）：{error}");
                self.error = Some(error.clone());
                return Err(error);
            }
        };
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let cancellation = CancellationToken::new();
        let memory = MemoryServer::new(options);
        let service = StreamableHttpService::new(
            move || Ok(memory.clone()),
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default()
                .with_allowed_origins([format!("http://{address}")])
                .with_cancellation_token(cancellation.child_token()),
        );
        let router = axum::Router::new().nest_service("/mcp", service);
        let shutdown = cancellation.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(shutdown.cancelled_owned())
                .await
        });
        self.running = Some(RunningHttp {
            address,
            cancellation,
            task,
        });
        self.error = None;
        self.status().await
    }

    pub async fn stop(&mut self) -> Result<HttpStatus, String> {
        if let Some(mut server) = self.running.take() {
            server.cancellation.cancel();
            (&mut server.task)
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| format!("停止本地 MCP 服务失败：{error}"))?;
        }
        self.status().await
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tool_tests;
