//! 只有空间所有者可以调整受限密钥的知识库范围。前端只接收一次性操作标识。
use super::{
    client, connection, credential, normalize_url, receive, request_error, verify_id, AppState,
    KnowledgeBase,
};
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use tauri::State;
use tokio::sync::Mutex;
use uuid::Uuid;

#[derive(Deserialize)]
struct Workspace {
    id: u64,
    name: String,
}
#[derive(Deserialize)]
struct Membership {
    tenant_id: u64,
    role: String,
}
#[derive(Deserialize)]
struct Login {
    token: String,
    active_tenant: Workspace,
    memberships: Vec<Membership>,
}

#[derive(Deserialize, PartialEq)]
struct Key {
    id: u64,
    name: String,
    api_key: String,
    full_access: bool,
    knowledge_base_ids: Option<Vec<String>>,
    capabilities: Option<Vec<String>>,
    expires_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct OwnedBase {
    tenant_id: u64,
    #[serde(flatten)]
    base: KnowledgeBase,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Scope {
    ticket: Uuid,
    workspace: String,
    name: String,
    bases: Vec<KnowledgeBase>,
    selected: Vec<String>,
    capabilities: Vec<String>,
}

struct Access {
    ticket: Uuid,
    expires: Instant,
    url: String,
    login: Login,
    key: Key,
}

static ACCESS: Mutex<Option<Access>> = Mutex::const_new(None);
const TTL: Duration = Duration::from_secs(300);

async fn read_scope(
    http: &Client,
    url: &str,
    login: &Login,
    secret: &str,
) -> Result<(Key, Vec<KnowledgeBase>), String> {
    let tenant = login.active_tenant.id;
    if login.token.is_empty()
        || !login
            .memberships
            .iter()
            .any(|m| m.tenant_id == tenant && m.role == "owner")
    {
        return Err("请使用当前空间的所有者账号登录".into());
    }
    let keys = http
        .get(format!("{url}/api/v1/tenants/{tenant}/api-keys"))
        .bearer_auth(&login.token)
        .send()
        .await
        .map_err(request_error)?;
    let keys: Vec<Key> = receive(keys, false).await?;
    let key = keys
        .into_iter()
        .find(|k| !secret.is_empty() && k.api_key == secret)
        .ok_or("该空间中未匹配到知迹已保存的密钥，请核对账号和连接")?;
    if key.full_access || key.capabilities.as_ref().is_none_or(Vec::is_empty) {
        return Err("知迹仅管理已限定能力的密钥，请在 WeKnora 网页管理此密钥".into());
    }
    let bases = http
        .get(format!("{url}/api/v1/knowledge-bases"))
        .bearer_auth(&login.token)
        .send()
        .await
        .map_err(request_error)?;
    let bases: Vec<OwnedBase> = receive(bases, false).await?;
    let bases = bases
        .into_iter()
        .filter(|b| b.tenant_id == tenant)
        .map(|b| b.base)
        .collect();
    Ok((key, bases))
}

async fn inspect(
    url: String,
    secret: &str,
    email: &str,
    password: &str,
) -> Result<(Access, Scope), String> {
    let http = client(&url)?;
    let response = http
        .post(format!("{url}/api/v1/auth/login"))
        .json(&json!({"email":email.trim(),"password":password}))
        .send()
        .await
        .map_err(request_error)?;
    if !response.status().is_success() {
        return Err("所有者登录失败，请检查服务地址、邮箱和密码".into());
    }
    let login: Login = response
        .json()
        .await
        .map_err(|_| "未获得空间会话，请检查账号、服务版本及登录方式")?;
    let (key, bases) = read_scope(&http, &url, &login, secret).await?;
    let ticket = Uuid::new_v4();
    let view = Scope {
        ticket,
        name: key.name.clone(),
        workspace: login.active_tenant.name.clone(),
        selected: key.knowledge_base_ids.clone().unwrap_or_default(),
        capabilities: key.capabilities.clone().unwrap_or_default(),
        bases: bases.into_iter().filter(|b| b.kind == "document").collect(),
    };
    Ok((
        Access {
            ticket,
            expires: Instant::now() + TTL,
            url,
            login,
            key,
        },
        view,
    ))
}

#[tauri::command]
pub(crate) async fn weknora_scope(
    state: State<'_, AppState>,
    base_url: String,
    email: String,
    password: String,
) -> Result<Scope, String> {
    let url = normalize_url(&connection(&state)?.base_url)?;
    if url != base_url {
        return Err("连接已变更，请重新打开设置".into());
    }
    let secret = credential(&state, &url, None)?;
    let (access, view) = inspect(url, &secret, &email, &password).await?;
    let ticket = access.ticket;
    *ACCESS.lock().await = Some(access);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(TTL).await;
        weknora_discard_scope(ticket).await;
    });
    Ok(view)
}

#[tauri::command]
pub(crate) async fn weknora_discard_scope(ticket: Uuid) {
    let mut current = ACCESS.lock().await;
    if current.as_ref().is_some_and(|a| a.ticket == ticket) {
        *current = None;
    }
}

/// 重新核对空间、实际密钥、能力和原授权快照，防止覆盖其他管理员的并发修改。
async fn apply(access: Access, ids: Vec<String>) -> Result<(), String> {
    let Access {
        url, login, key, ..
    } = access;
    let http = client(&url)?;
    let (current, bases) = read_scope(&http, &url, &login, &key.api_key).await?;
    if current != key {
        return Err("密钥或授权已被修改，请重新读取后确认".into());
    }
    if ids.is_empty() || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        return Err("请至少选择一个文档知识库，且不能重复".into());
    }
    let old = key.knowledge_base_ids.as_deref().unwrap_or_default();
    for id in &ids {
        verify_id(id)?;
        if !bases
            .iter()
            .any(|base| base.id == *id && (base.kind == "document" || old.contains(id)))
        {
            return Err("知识库已不可用，请刷新后重新确认".into());
        }
    }
    if bases
        .iter()
        .any(|b| b.kind != "document" && old.contains(&b.id) && !ids.contains(&b.id))
    {
        return Err("不能在知迹移除非文档库的权限".into());
    }
    let tenant = login.active_tenant.id;
    let body = json!({"name":key.name,"full_access":false,"knowledge_base_ids":ids,"capabilities":key.capabilities,
        "expires_at_unix":key.expires_at.map(|dt|dt.timestamp())});
    let response = http
        .put(format!("{url}/api/v1/tenants/{tenant}/api-keys/{}", key.id))
        .bearer_auth(&login.token)
        .json(&body)
        .send()
        .await
        .map_err(request_error)?;
    let updated: Key = receive(response, false).await?;
    let actual = updated.knowledge_base_ids.as_deref().unwrap_or_default();
    if updated.id != key.id
        || updated.full_access
        || updated.capabilities != key.capabilities
        || actual.len() != ids.len()
        || ids.iter().any(|id| !actual.contains(id))
    {
        return Err("授权回执与所选范围不一致，请在 WeKnora 核对".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn weknora_apply_scope(
    state: State<'_, AppState>,
    ticket: Uuid,
    ids: Vec<String>,
) -> Result<(), String> {
    let access = {
        let mut current = ACCESS.lock().await;
        if !current
            .as_ref()
            .is_some_and(|a| a.ticket == ticket && Instant::now() < a.expires)
        {
            return Err("授权会话已失效，请重新登录".into());
        }
        current.take().unwrap()
    };
    let url = normalize_url(&connection(&state)?.base_url)?;
    if url != access.url || credential(&state, &url, None)? != access.key.api_key {
        return Err("连接配置已变化，请重新打开设置".into());
    }
    apply(access, ids).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Bytes,
        routing::{get, post, put},
        Router,
    };
    #[tokio::test]
    async fn restricted_authorization_preserves_key_and_expiry() {
        let server=Router::new()
          .route("/api/v1/auth/login",post(||async {json!({"token":"session","active_tenant":{"id":7,"name":"空间"},"memberships":[{"tenant_id":7,"role":"owner"}]}).to_string()}))
          .route("/api/v1/tenants/7/api-keys",get(|| async {json!({"data":[{"id":2,"name":"测试","api_key":"test-only","full_access":false,"knowledge_base_ids":["a"],"capabilities":["retrieve","ingest"],"expires_at":"2030-01-01T00:00:00Z"}]}).to_string()}))
          .route("/api/v1/knowledge-bases",get(|| async {json!({"data":[{"tenant_id":7,"id":"a","name":"甲","type":"document"},{"tenant_id":7,"id":"b","name":"乙","type":"document"},{"tenant_id":8,"id":"c","name":"丙","type":"document"}]}).to_string()}))
          .route("/api/v1/tenants/7/api-keys/2",put(|bytes:Bytes|async move {
              let body:serde_json::Value = serde_json::from_slice(&bytes).unwrap();
              assert_eq!(body,json!({"name":"测试","full_access":false,"knowledge_base_ids":["b"],"capabilities":["retrieve","ingest"],"expires_at_unix":1893456000}));
              json!({"data":{"id":2,"name":"测试","api_key":"test-only","full_access":false,"knowledge_base_ids":["b"],"capabilities":["retrieve","ingest"]}}).to_string()
          }));
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", socket.local_addr().unwrap());
        let task = tokio::spawn(async move { axum::serve(socket, server).await.unwrap() });
        let (access, view) = inspect(url.clone(), "test-only", "a", "b").await.unwrap();
        assert_eq!(view.bases.len(), 2);
        assert!(!serde_json::to_string(&view).unwrap().contains("test-only"));
        assert!(apply(access, vec!["c".into()]).await.is_err());
        let (access, _) = inspect(url, "test-only", "a", "b").await.unwrap();
        apply(access, vec!["b".into()]).await.unwrap();
        task.abort();
    }
}
