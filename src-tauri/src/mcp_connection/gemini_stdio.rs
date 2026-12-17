use rmcp::transport::{
    async_rw::AsyncRwTransport, stdio, streamable_http_client::StreamableHttpClientTransportConfig,
    StreamableHttpClientTransport, Transport,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn launch_command(executable: &Path, endpoint: &str) -> Result<String, String> {
    let url = url::Url::parse(endpoint).map_err(|error| error.to_string())?;
    let port = url.port().ok_or("无法读取知迹的 MCP 端口")?;
    let executable = executable.to_str().ok_or("无法读取知迹的启动路径")?;
    let quoted = executable.replace('\'', "'\\''");
    Ok(format!("'{quoted}' --gemini-mcp {port}"))
}

pub fn export_launcher(folder: &Path) -> Result<PathBuf, String> {
    if !folder.is_absolute() || !folder.is_dir() {
        return Err("请选择 Gemini 已连接的文件夹".into());
    }
    let path = folder.join("knowtrace-gemini-mcp");
    let executable = std::env::current_exe().map_err(|error| error.to_string())?;
    let mut source = fs::File::open(executable).map_err(|error| error.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(folder).map_err(|error| error.to_string())?;
    io::copy(&mut source, &mut file).map_err(|error| error.to_string())?;
    file.as_file()
        .set_permissions(
            source
                .metadata()
                .map_err(|error| error.to_string())?
                .permissions(),
        )
        .map_err(|error| error.to_string())?;
    file.persist_noclobber(&path).map_err(|error| {
        if error.error.kind() == io::ErrorKind::AlreadyExists {
            "文件夹已有 knowtrace-gemini-mcp，请选择另一个文件夹".into()
        } else {
            format!("无法导出 Gemini 启动程序：{}", error.error)
        }
    })?;
    Ok(path)
}

pub fn run(port: u16) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(async {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|error| error.to_string())?;
        let mut http = StreamableHttpClientTransport::with_client(
            client,
            StreamableHttpClientTransportConfig::with_uri(format!("http://127.0.0.1:{port}/mcp")),
        );
        let (input, output) = stdio();
        let mut gemini = AsyncRwTransport::new_server(input, output);
        loop {
            tokio::select! {
                message = gemini.receive() => match message {
                    Some(message) => http.send(message).await.map_err(|error| error.to_string())?,
                    None => break,
                },
                message = http.receive() => match message {
                    Some(message) => gemini.send(message).await.map_err(|error| error.to_string())?,
                    None => return Err("无法连接知迹本机 MCP 服务，请确认知迹正在运行".into()),
                }
            }
        }
        http.close().await.map_err(|error| error.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_the_application_path_and_uses_the_active_port() {
        assert_eq!(
            launch_command(
                Path::new("/Applications/KnowTrace Dev.app/Contents/MacOS/knowtrace"),
                "http://127.0.0.1:38241/mcp"
            )
            .unwrap(),
            "'/Applications/KnowTrace Dev.app/Contents/MacOS/knowtrace' --gemini-mcp 38241"
        );
        assert_eq!(
            launch_command(
                Path::new("/Developer's Apps/KnowTrace"),
                "http://127.0.0.1:37241/mcp"
            )
            .unwrap(),
            "'/Developer'\\''s Apps/KnowTrace' --gemini-mcp 37241"
        );
    }
}
