pub(crate) mod access;
pub(crate) mod actions;
mod generation;
mod history;
mod prompt;
pub(crate) mod recycle_bin;
mod sessions;

use self::history::{Batch, BatchSummary, Item, Upload};
use self::sessions::{Session, SessionDetail};
use crate::{storage::write_atomic, AppState};
use chrono::Utc;
use reqwest::{multipart, Client, Response, StatusCode};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, time::Duration};
use tauri::State;
use tauri_plugin_dialog::DialogExt;
use tokio::sync::Mutex;
use url::Url;

const DEFAULT_URL: &str = "http://127.0.0.1:18081";
// 同一批次的编辑、上传与解析回写保持有序，网络请求期间不占用官方工作台的锁。
static HISTORY_WRITE: Mutex<()> = Mutex::const_new(());
// 桌面端同一时间只运行一个手动模型任务。取消时丢弃尚未落盘的结果。
static RUNNING: Mutex<Option<tokio_util::sync::CancellationToken>> = Mutex::const_new(None);

async fn cancellable<T>(work: impl std::future::Future<Output = T>) -> Result<T, String> {
    let token = tokio_util::sync::CancellationToken::new();
    {
        let mut running = RUNNING.lock().await;
        if running.is_some() {
            return Err("请等待当前知识处理任务结束".into());
        }
        *running = Some(token.clone());
    }
    let result = tokio::select! {
        biased;
        _ = token.cancelled() => Err("已停止处理，未写入新知识".into()),
        result = work => Ok(result),
    };
    *RUNNING.lock().await = None;
    result
}

#[tauri::command]
pub(crate) async fn weknora_cancel() {
    if let Some(token) = RUNNING.lock().await.as_ref() {
        token.cancel();
    }
}

const MAX_MARKDOWN_BYTES: usize = 256 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Connection {
    base_url: String,
    knowledge_base_id: String,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_URL.into(),
            knowledge_base_id: String::new(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SettingsView {
    base_url: String,
    knowledge_base_id: String,
    has_api_key: bool,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct KnowledgeBase {
    id: String,
    name: String,
    #[serde(rename = "type", default)]
    kind: String,
}

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Draft {
    title: String,
    markdown: String,
    kind: String,
    source_ids: Vec<String>,
}

#[derive(Deserialize)]
struct Envelope<T> {
    data: T,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Document {
    id: String,
    #[serde(default)]
    knowledge_base_id: String,
    #[serde(default)]
    parse_status: String,
}

fn config_path(state: &AppState) -> PathBuf {
    state.data_directory.join("weknora.json")
}

fn connection(state: &AppState) -> Result<Connection, String> {
    match fs::read(config_path(state)) {
        Ok(data) => serde_json::from_slice(&data).map_err(|_| "WeKnora 本机配置格式错误".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Connection::default()),
        Err(error) => Err(format!("无法读取 WeKnora 本机配置：{error}")),
    }
}

fn normalize_url(text: &str) -> Result<String, String> {
    let url = Url::parse(text.trim()).map_err(|_| "请输入有效的 WeKnora 服务地址")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("请输入不含账号、查询参数或片段的 HTTP 或 HTTPS 地址".into());
    }
    if url.scheme() == "http"
        && !matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    {
        return Err("非本机 WeKnora 地址需要使用 HTTPS".into());
    }
    Ok(url.as_str().trim_end_matches('/').into())
}

fn key(state: &AppState, base_url: &str) -> Result<Option<String>, String> {
    state
        .settings
        .lock()
        .map_err(|_| "无法读取本机密钥存储")?
        .weknora_key(base_url)
}

fn client(base_url: &str) -> Result<Client, String> {
    let mut builder = Client::builder();
    if Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .is_some_and(|host| matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]"))
    {
        builder = builder.no_proxy();
    }
    builder
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "无法创建 WeKnora 请求客户端".into())
}

fn request_error(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "连接 WeKnora 超时，请稍后重试".into()
    } else {
        "无法完成 WeKnora 请求，请检查服务地址和运行状态".into()
    }
}

async fn receive<T: serde::de::DeserializeOwned>(
    response: Response,
    allow_duplicate: bool,
) -> Result<T, String> {
    let status = response.status();
    if !status.is_success() && !(allow_duplicate && status == StatusCode::CONFLICT) {
        let cause = match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => "请检查 API Key 和目标知识库权限",
            StatusCode::NOT_FOUND => "请检查服务地址和资源是否存在",
            StatusCode::PAYLOAD_TOO_LARGE => "文件超过服务上传限制",
            _ => "请检查 WeKnora 服务和配置",
        };
        return Err(format!("WeKnora 请求失败（{}），{cause}", status.as_u16()));
    }
    response
        .json::<Envelope<T>>()
        .await
        .map(|value| value.data)
        .map_err(|_| "WeKnora 返回的数据格式异常".into())
}

fn credential(state: &AppState, url: &str, input: Option<String>) -> Result<String, String> {
    let input = input
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    match input {
        Some(value) => Ok(value),
        None => key(state, url)?.ok_or_else(|| "请填写此 WeKnora 地址对应的 API Key".into()),
    }
}

fn verify_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 128
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
    {
        return Err("WeKnora 资源 ID 无效".into());
    }
    Ok(())
}

async fn list_bases(base_url: &str, api_key: &str) -> Result<Vec<KnowledgeBase>, String> {
    let reply = client(base_url)?
        .get(format!("{base_url}/api/v1/knowledge-bases"))
        .header("X-API-Key", api_key)
        .send()
        .await
        .map_err(request_error)?;
    let bases: Vec<KnowledgeBase> = receive(reply, false).await?;
    Ok(bases
        .into_iter()
        .filter(|base| base.kind.is_empty() || base.kind == "document")
        .collect())
}

#[tauri::command]
/// 读取 WeKnora 连接信息，密钥仅用于本机后端请求。
pub(crate) fn weknora_settings(state: State<'_, AppState>) -> Result<SettingsView, String> {
    let current = connection(&state)?;
    let has_api_key = key(&state, &current.base_url)?.is_some();
    Ok(SettingsView {
        base_url: current.base_url,
        knowledge_base_id: current.knowledge_base_id,
        has_api_key,
    })
}

#[tauri::command]
/// 测试连接并返回密钥可见的文档知识库。
pub(crate) async fn weknora_bases(
    base_url: String,
    api_key: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<KnowledgeBase>, String> {
    let base_url = normalize_url(&base_url)?;
    let api_key = credential(&state, &base_url, api_key)?;
    list_bases(&base_url, &api_key).await
}

#[tauri::command]
/// 验证知识库可见后保存连接，密钥沿用知迹的本机加密存储。
pub(crate) async fn weknora_save(
    base_url: String,
    api_key: Option<String>,
    knowledge_base_id: String,
    state: State<'_, AppState>,
) -> Result<SettingsView, String> {
    let base_url = normalize_url(&base_url)?;
    let api_key = credential(&state, &base_url, api_key)?;
    let bases = list_bases(&base_url, &api_key).await?;
    if !knowledge_base_id.is_empty() && !bases.iter().any(|base| base.id == knowledge_base_id) {
        return Err("当前 API Key 无法访问选定的文档知识库".into());
    }
    state
        .settings
        .lock()
        .map_err(|_| "无法访问本机密钥存储")?
        .save_weknora_key(&base_url, &api_key)?;
    let current = Connection {
        base_url,
        knowledge_base_id,
    };
    let content = serde_json::to_vec_pretty(&current).map_err(|_| "无法生成 WeKnora 本机配置")?;
    write_atomic(&config_path(&state), &content)?;
    weknora_settings(state)
}

/// 读取本机可用的已完成会话，不依赖自动归档开关。
#[tauri::command]
pub(crate) async fn weknora_sessions(state: State<'_, AppState>) -> Result<Vec<Session>, String> {
    sessions::list(&state).await
}

/// 仅按本机采集器识别的 ID 回看来源，不接收任意文件路径。
#[tauri::command]
pub(crate) async fn weknora_session(
    id: String,
    state: State<'_, AppState>,
) -> Result<SessionDetail, String> {
    sessions::read(&state, vec![id])
        .await?
        .pop()
        .ok_or_else(|| "没有找到原始会话".into())
}

#[tauri::command]
pub(crate) fn weknora_generation_prompt(
    state: State<'_, AppState>,
) -> Result<prompt::PromptView, String> {
    prompt::load(&state.data_directory)
}

#[tauri::command]
pub(crate) fn weknora_save_generation_prompt(
    template: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    prompt::save(&state.data_directory, &template)
}

#[tauri::command]
pub(crate) async fn weknora_improve_generation_prompt(
    template: String,
    idea: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let service = generation::chat_service(&state)?;
    let timeout = generation::model_timeout(&state)?;
    cancellable(prompt::improve(&service, &template, &idea, timeout)).await?
}

/// 手动生成一批知识。转换记录保存来源索引和结果，不另存完整的原始会话。
#[tauri::command]
pub(crate) async fn weknora_generate(
    ids: Vec<String>,
    single: bool,
    progress: tauri::ipc::Channel<String>,
    state: State<'_, AppState>,
) -> Result<Batch, String> {
    let (mut batch, outcome) = cancellable(async {
        let sources = sessions::read(&state, ids).await?;
        let batch = Batch::new(
            sources
                .iter()
                .map(|detail| detail.session.clone())
                .collect(),
        );
        let service = generation::chat_service(&state)?;
        let timeout = generation::model_timeout(&state)?;
        let prompt = prompt::load(&state.data_directory)?;
        let outcome = generation::organize(
            &service,
            &sources,
            single,
            prompt.template(),
            timeout,
            |stage| {
                let _ = progress.send(stage);
            },
        )
        .await;
        Ok::<_, String>((batch, outcome))
    })
    .await??;
    match outcome {
        Ok(drafts) => {
            batch.items = drafts
                .into_iter()
                .map(|draft| Item {
                    draft,
                    upload: None,
                })
                .collect();
        }
        Err(error) => batch.error = Some(error),
    }
    batch.save(&state.data_directory)?;
    Ok(batch)
}

/// 列表只传回标题和状态，正文留在本机直到用户打开对应批次。
#[tauri::command]
pub(crate) async fn weknora_history(
    state: State<'_, AppState>,
) -> Result<Vec<BatchSummary>, String> {
    let root = state.data_directory.clone();
    tauri::async_runtime::spawn_blocking(move || history::list(&root))
        .await
        .map_err(|_| "读取转换记录的任务中断")?
}

#[tauri::command]
pub(crate) fn weknora_batch(id: String, state: State<'_, AppState>) -> Result<Batch, String> {
    Batch::load(&state.data_directory, &id)
}

fn validate_body(title: &str, markdown: &str) -> Result<(), String> {
    if title.trim().is_empty() || markdown.trim().is_empty() {
        return Err("请填写知识标题和正文".into());
    }
    if markdown.len() > MAX_MARKDOWN_BYTES {
        return Err("Markdown 正文超过 256 KB".into());
    }
    Ok(())
}

/// 编辑仅限尚未入库的资料，保留模型标注的来源和类型。
#[tauri::command]
pub(crate) async fn weknora_edit(
    id: String,
    index: usize,
    title: String,
    markdown: String,
    state: State<'_, AppState>,
) -> Result<Batch, String> {
    validate_body(&title, &markdown)?;
    let _guard = HISTORY_WRITE.lock().await;
    let mut batch = Batch::load(&state.data_directory, &id)?;
    let item = batch.editable(index)?;
    item.draft.title = title.trim().into();
    item.draft.markdown = markdown;
    item.upload = None;
    batch.save(&state.data_directory)?;
    Ok(batch)
}

/// 通过系统保存面板导出当前核对过的完整 Markdown。
#[tauri::command]
pub(crate) async fn weknora_export(
    id: String,
    index: usize,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    let batch = Batch::load(&state.data_directory, &id)?;
    let draft = &batch.items.get(index).ok_or("找不到要导出的知识")?.draft;
    let Some(file) = app
        .dialog()
        .file()
        .set_title("导出 Markdown")
        .set_file_name(filename(&draft.title))
        .add_filter("Markdown", &["md"])
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = file.into_path().map_err(|_| "请选择本机文件")?;
    write_atomic(&path, draft.markdown.as_bytes())?;
    Ok(true)
}

fn filename(title: &str) -> String {
    let clean: String = title
        .trim()
        .chars()
        .take(80)
        .map(|ch| {
            if ch.is_control() || "/\\:*?\"<>|".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let name = clean.trim_matches('.');
    format!(
        "{}.md",
        if name.is_empty() {
            "会话整理"
        } else {
            name
        }
    )
}

/// 用户在确认面板中选择的目标必须仍属于当前服务的可访问文档库。
async fn upload_file(
    base_url: &str,
    api_key: &str,
    knowledge_base_id: &str,
    draft: &Draft,
) -> Result<Document, String> {
    verify_id(knowledge_base_id)?;
    let part = multipart::Part::text(draft.markdown.clone())
        .file_name(filename(&draft.title))
        .mime_str("text/markdown")
        .map_err(|_| "无法构造 Markdown 上传文件")?;
    let response = client(base_url)?
        .post(format!(
            "{base_url}/api/v1/knowledge-bases/{knowledge_base_id}/knowledge/file"
        ))
        .header("X-API-Key", api_key)
        .multipart(multipart::Form::new().part("file", part))
        .send()
        .await
        .map_err(request_error)?;
    // WeKnora 遇到重复文件会返回 409 和已有文档，保留其真实 ID。
    let document: Document = receive(response, true).await?;
    verify_id(&document.id)?;
    if !document.knowledge_base_id.is_empty() && document.knowledge_base_id != knowledge_base_id {
        return Err("WeKnora 返回的文档与目标库不一致，请在知识库中核对".into());
    }
    Ok(document)
}

/// 每份资料独立写入并保存回执。目标库只对这次操作生效。
#[tauri::command]
pub(crate) async fn weknora_push(
    id: String,
    index: usize,
    draft: Draft,
    base_url: String,
    knowledge_base_id: String,
    state: State<'_, AppState>,
) -> Result<Batch, String> {
    validate_body(&draft.title, &draft.markdown)?;
    verify_id(&knowledge_base_id)?;
    let _guard = HISTORY_WRITE.lock().await;
    let root = &state.data_directory;
    let mut batch = Batch::load(root, &id)?;
    if batch.editable(index)?.draft != draft {
        return Err("知识已经变更，请重新打开转换记录核对".into());
    }
    let current = connection(&state)?;
    if normalize_url(&current.base_url)? != base_url {
        return Err("WeKnora 服务已更换，请刷新知识库后重新确认".into());
    }
    let api_key = credential(&state, &base_url, None)?;
    let target = list_bases(&base_url, &api_key)
        .await?
        .into_iter()
        .find(|base| base.id == knowledge_base_id)
        .ok_or("目标知识库已不可用，请刷新后重新选择")?;
    let mut upload = Upload {
        base_url,
        knowledge_base_id,
        name: target.name,
        attempted_at: Utc::now().to_rfc3339(),
        document: None,
        error: None,
    };
    match upload_file(
        &upload.base_url,
        &api_key,
        &upload.knowledge_base_id,
        &draft,
    )
    .await
    {
        Ok(document) => upload.document = Some(document),
        Err(error) => upload.error = Some(error),
    }
    batch.items[index].upload = Some(upload);
    batch
        .save(root)
        .map_err(|error| format!("已发起推送，但转换记录未能保存，请先在知识库核对。{error}"))?;
    Ok(batch)
}

/// 按当时的服务和文档 ID 查询，切换默认库不会改变历史记录。
#[tauri::command]
pub(crate) async fn weknora_status(
    id: String,
    index: usize,
    state: State<'_, AppState>,
) -> Result<Batch, String> {
    let _guard = HISTORY_WRITE.lock().await;
    let mut batch = Batch::load(&state.data_directory, &id)?;
    let upload = batch
        .items
        .get_mut(index)
        .and_then(|item| item.upload.as_mut())
        .ok_or("尚未推送")?;
    let previous = upload.document.as_ref().ok_or("没有可查询的文档回执")?;
    verify_id(&previous.id)?;
    let base_url = normalize_url(&upload.base_url)?;
    let api_key = credential(&state, &base_url, None)?;
    let response = client(&base_url)?
        .get(format!("{base_url}/api/v1/knowledge/{}", previous.id))
        .header("X-API-Key", api_key)
        .send()
        .await
        .map_err(request_error)?;
    let document: Document = receive(response, false).await?;
    if previous.id != document.id {
        return Err("WeKnora 返回的文档与转换记录不一致".into());
    }
    upload.document = Some(document);
    batch.save(&state.data_directory)?;
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Bytes,
        routing::{get, post},
        Router,
    };
    use serde_json::json;

    #[tokio::test]
    async fn cancel_drops_pending_model_task() {
        let task = tokio::spawn(cancellable(std::future::pending::<()>()));
        while RUNNING.lock().await.is_none() {
            tokio::task::yield_now().await;
        }
        weknora_cancel().await;
        assert!(task.await.unwrap().is_err());
        assert_eq!(cancellable(async { 42 }).await.unwrap(), 42);
    }

    // 用本机临时 HTTP 服务验证手选库的上传路径、文件内容和重试回执。
    #[tokio::test]
    async fn selected_library_and_markdown_reach_the_same_request() {
        let server = Router::new()
            .route(
                "/api/v1/knowledge-bases",
                get(|| async {
                    json!({"data":[
                        {"id":"default","name":"默认库","type":"document"},
                        {"id":"manual","name":"手选库","type":"document"},
                        {"id":"qa","name":"问答","type":"faq"}
                    ]})
                    .to_string()
                }),
            )
            .route(
                "/api/v1/knowledge-bases/manual/knowledge/file",
                post(|body: Bytes| async move {
                    assert!(String::from_utf8_lossy(&body).contains("# 已核对的正文"));
                    (StatusCode::CONFLICT, json!({"code":"duplicate_file","data":{
                    "id":"existing-document","knowledge_base_id":"manual","parse_status":"completed"
                }}).to_string())
                }),
            );
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", socket.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(socket, server).await.unwrap() });
        let libraries = list_bases(&url, "fixture").await.unwrap();
        assert_eq!(libraries.len(), 2);
        let draft = Draft {
            title: "资料".into(),
            markdown: "# 已核对的正文".into(),
            kind: "笔记".into(),
            source_ids: vec!["a".into()],
        };
        let result = upload_file(&url, "fixture", &libraries[1].id, &draft)
            .await
            .unwrap();
        assert_eq!(result.id, "existing-document");
        assert_eq!(result.knowledge_base_id, "manual");
        task.abort();
    }
}
