use crate::{codex, external_sessions, harness, AppState};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::SystemTime,
};

const MAX_SELECTION: usize = 20;
const MAX_HARNESS_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Session {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) source: String,
    pub(super) project: String,
    pub(super) completed_at: String,
    pub(super) turn_count: usize,
    #[serde(default)]
    pub(super) char_count: usize,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SessionDetail {
    pub(super) session: Session,
    pub(super) turns: Vec<SessionTurn>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SessionTurn {
    pub(super) user: String,
    pub(super) assistant: String,
    pub(super) completed_at: String,
}

struct Directories {
    codex: PathBuf,
    harness: PathBuf,
}

/// 手动整理独立于自动归档起点，读取目录后立即释放配置锁。
fn directories(state: &AppState) -> Result<Directories, String> {
    let settings = state.settings.lock().map_err(|_| "无法读取会话目录")?;
    let config = settings.config();
    Ok(Directories {
        codex: PathBuf::from(&config.codex_directory),
        harness: PathBuf::from(&config.harness_directory),
    })
}

/// 优先使用 Codex 中重命名过的标题，缺少索引时回退到第一条提问。
fn codex_titles(directory: &Path) -> HashMap<String, String> {
    let home = if directory.ends_with("sessions") || directory.ends_with("archived_sessions") {
        directory.parent().unwrap_or(directory)
    } else {
        directory
    };
    let mut titles = HashMap::new();
    let Ok(file) = File::open(home.join("session_index.jsonl")) else {
        return titles;
    };
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(entry) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };
        if let (Some(id), Some(title)) = (entry["id"].as_str(), entry["thread_name"].as_str()) {
            if !title.trim().is_empty() {
                titles.insert(id.to_owned(), title.trim().to_owned());
            }
        }
    }
    titles
}

/// 只从实际发现的文件建立 ID 映射，前端传入的 ID 不参与路径拼接。
fn local_files(source: &str, dirs: &Directories) -> Result<HashMap<String, PathBuf>, String> {
    let mut files = HashMap::new();
    if source == "harness" {
        if dirs.harness.is_dir() {
            for path in harness::list_sessions(&dirs.harness)? {
                // Harness 会在原目录产生新代际，换代后仍能从处理记录定位当前原文。
                if let Some(parent) = path.parent() {
                    let key = blake3::hash(parent.as_os_str().as_encoded_bytes());
                    files.insert(format!("harness:{key}"), path);
                }
            }
        }
    } else if dirs.codex.is_dir() {
        let mut paths = codex::list_rollouts(&dirs.codex)?;
        let archived = dirs.codex.join("archived_sessions");
        if dirs.codex.join("sessions").is_dir() && archived.is_dir() {
            paths.extend(codex::list_rollouts(&archived)?);
        }
        for path in paths {
            // 沿用旧版的文件名 ID，移入归档目录后也能核对原文。
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                files.entry(name.to_owned()).or_insert(path);
            }
        }
    }
    Ok(files)
}

/// 统一不同工具的完成轮次，处理跨源同名会话和数据库无序返回的情况。
fn detail(id: String, mut turns: Vec<codex::CodexTurn>) -> Option<SessionDetail> {
    turns.sort_by(|a, b| a.completed_at.cmp(&b.completed_at));
    let first = turns.first()?;
    let last = turns.last()?;
    let source = first.codex_surface.map_or_else(
        || external_sessions::client_of(&first.source_id),
        |surface| surface.source(),
    );
    let title = first
        .user_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let session = Session {
        id,
        title: title.chars().take(100).collect(),
        source: source.to_owned(),
        project: last.cwd.clone(),
        completed_at: last.completed_at.clone(),
        turn_count: turns.len(),
        // 字符统计供选择页展示，包括发言角色与换行。
        char_count: turns
            .iter()
            .map(|t| {
                t.user_text.chars().count()
                    + t.assistant_text.chars().count()
                    + "用户：\n助手：\n".chars().count()
            })
            .sum(),
    };
    let turns = turns
        .into_iter()
        .map(|turn| SessionTurn {
            user: turn.user_text,
            assistant: turn.assistant_text,
            completed_at: turn.completed_at,
        })
        .collect();
    Some(SessionDetail { session, turns })
}

struct CachedFile {
    modified: SystemTime,
    size: u64,
    thread_id: String,
    session: Option<Session>,
}

/// 仅缓存文件摘要。查看原文和生成时始终重新读取选中的文件。
fn local_detail(
    id: String,
    path: &Path,
    titles: &HashMap<String, String>,
    summary_only: bool,
) -> Result<Option<SessionDetail>, String> {
    static CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedFile>>> = LazyLock::new(Mutex::default);
    let info = path.metadata().map_err(|e| e.to_string())?;
    let modified = info.modified().map_err(|e| e.to_string())?;
    if summary_only {
        let cache = CACHE.lock().map_err(|_| "会话摘要缓存不可用")?;
        if let Some(entry) = cache
            .get(path)
            .filter(|e| e.size == info.len() && e.modified == modified)
        {
            return Ok(entry.session.clone().map(|mut session| {
                if let Some(title) = titles.get(&entry.thread_id) {
                    session.title = title.clone();
                }
                SessionDetail {
                    session,
                    turns: Vec::new(),
                }
            }));
        }
    }
    let turns = if id.starts_with("harness:") {
        if info.len() > MAX_HARNESS_BYTES {
            return Err("Harness 单个会话文件超过 64 MB".into());
        }
        harness::read_turns(path, &harness::Cursor::default(), "1970-01-01T00:00:00Z")?.turns
    } else {
        codex::read_conversation(path)?
    };
    let thread_id = turns
        .first()
        .map(|turn| turn.session_id.clone())
        .unwrap_or_default();
    let mut item = detail(id, turns);
    if summary_only {
        let mut cache = CACHE.lock().map_err(|_| "会话摘要缓存不可用")?;
        cache.insert(
            path.to_owned(),
            CachedFile {
                modified,
                size: info.len(),
                thread_id: thread_id.clone(),
                session: item.as_ref().map(|entry| entry.session.clone()),
            },
        );
        if let Some(entry) = &mut item {
            entry.turns = Vec::new();
        }
    }
    if let (Some(entry), Some(title)) = (&mut item, titles.get(&thread_id)) {
        entry.session.title = title.clone();
    }
    Ok(item)
}

/// 列表只保留摘要。详情按选定来源读取，禁止用缺失或部分会话继续生成。
fn collect(dirs: &Directories, selected: Option<&[String]>) -> Result<Vec<SessionDetail>, String> {
    let mut items = Vec::new();
    let mut warnings = Vec::new();
    let wanted = |id: &String| selected.is_none_or(|ids| ids.contains(id));
    for source in ["codex", "harness"]
        .into_iter()
        .chain(external_sessions::SOURCES.map(|s| s.0))
    {
        if selected.is_some_and(|ids| {
            !ids.iter()
                .any(|id| external_sessions::client_of(id) == source)
        }) {
            continue;
        }
        if matches!(source, "codex" | "harness") {
            let files = match local_files(source, dirs) {
                Ok(files) => files,
                Err(error) => {
                    warnings.push(error);
                    continue;
                }
            };
            let titles = if source == "codex" {
                codex_titles(&dirs.codex)
            } else {
                HashMap::new()
            };
            for (id, path) in files {
                if !wanted(&id) {
                    continue;
                }
                match local_detail(id, &path, &titles, selected.is_none()) {
                    Ok(Some(item)) => items.push(item),
                    Ok(None) => {}
                    Err(error) => warnings.push(error),
                }
            }
            continue;
        }
        let start = DateTime::UNIX_EPOCH;
        let turns = match external_sessions::read(source, start, start, Utc::now()) {
            Ok(turns) => turns,
            Err(error) => {
                warnings.push(format!(
                    "{}：{error}",
                    external_sessions::label_for_client(source)
                ));
                continue;
            }
        };
        let mut groups = HashMap::<String, Vec<codex::CodexTurn>>::new();
        for turn in turns {
            if wanted(&turn.session_id) {
                groups
                    .entry(turn.session_id.clone())
                    .or_default()
                    .push(turn);
            }
        }
        for (id, turns) in groups {
            if let Some(mut entry) = detail(id, turns) {
                if selected.is_none() {
                    entry.turns = Vec::new();
                }
                items.push(entry);
            }
        }
    }
    if !warnings.is_empty() && (items.is_empty() || selected.is_some()) {
        return Err(format!("读取会话失败：{}", warnings.join("；")));
    }
    if let Some(ids) = selected {
        if items.len() != ids.len() {
            return Err("所选会话已变化或原文不可用，请刷新列表后重选".into());
        }
        items.sort_by_key(|entry| ids.iter().position(|id| id == &entry.session.id));
    } else {
        items.sort_by(|a, b| {
            b.session
                .completed_at
                .cmp(&a.session.completed_at)
                .then_with(|| a.session.id.cmp(&b.session.id))
        });
    }
    Ok(items)
}

/// 扫描所有可用的本机会话来源，日期筛选由前端按本地时区执行。
pub(super) async fn list(state: &AppState) -> Result<Vec<Session>, String> {
    let dirs = directories(state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let items = collect(&dirs, None)?;
        Ok(items.into_iter().map(|entry| entry.session).collect())
    })
    .await
    .map_err(|_| "读取会话列表的任务中断")?
}

/// 核对原文和模型生成共享入口，保留勾选顺序以匹配资料引用的来源。
pub(super) async fn read(state: &AppState, ids: Vec<String>) -> Result<Vec<SessionDetail>, String> {
    if ids.is_empty() || ids.len() > MAX_SELECTION {
        return Err(format!("每次请选择 1 至 {MAX_SELECTION} 个会话"));
    }
    if ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        return Err("所选会话重复，请重新选择".into());
    }
    let dirs = directories(state)?;
    tauri::async_runtime::spawn_blocking(move || collect(&dirs, Some(&ids)))
        .await
        .map_err(|_| "读取会话原文的任务中断")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "显式指定本机配置目录后调用已接入的云端模型"]
    async fn cloud_model_generates_from_local_project_sessions() {
        let root =
            std::env::var_os("KNOWTRACE_TEST_SETTINGS_DIR").expect("请指定本机知迹的配置目录");
        let settings =
            crate::config::SettingsStore::load(Path::new(&root), codex::default_codex_directory())
                .unwrap();
        let service = settings
            .credentials(crate::config::ServiceKind::Chat)
            .unwrap();
        let url = url::Url::parse(&service.base_url).unwrap();
        assert!(
            matches!(url.scheme(), "https" | "http")
                && !matches!(
                    url.host_str(),
                    None | Some("localhost" | "127.0.0.1" | "[::1]")
                ),
            "本验收使用已接入的云端模型"
        );
        let dirs = Directories {
            codex: PathBuf::from(&settings.config().codex_directory),
            harness: PathBuf::from(&settings.config().harness_directory),
        };
        let selected_ids = [
            "rollout-2026-12-15T12-43-28-01a27803-3de3-77c0-87ac-d678a95612be.jsonl",
            "rollout-2026-12-15T14-30-15-01a27532-3d9d-7231-9107-d4db9b188d5a_01a27865-0239-75a1-aee9-87b14923107c.jsonl",
            "rollout-2026-12-14T23-35-56-01a27532-3d9d-7231-9107-d4db9b188d5a.jsonl",
            "rollout-2026-12-15T14-52-37-01a27532-3d9d-7231-9107-d4db9b188d5a_01a27879-7bc5-7de3-bd0a-26e9c6d2afbe.jsonl",
        ];
        let selected_ids = selected_ids.map(str::to_owned);
        let selected = collect(&dirs, Some(&selected_ids)).unwrap();
        assert_eq!(selected.len(), selected_ids.len());
        for item in &selected {
            println!(
                "读取本机对话 {} · {} 轮 · {} 字符",
                item.session.id, item.session.turn_count, item.session.char_count
            );
        }
        let timeout = std::time::Duration::from_secs(settings.config().generation_timeout_seconds);
        let template = crate::weknora::prompt::DEFAULT;
        let drafts = crate::weknora::generation::organize(
            &service,
            &selected,
            false,
            template,
            timeout,
            |stage| println!("{stage}"),
        )
        .await
        .unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0].source_ids.len(), selected.len());
        let markdown = &drafts[0].markdown;
        if let Some(path) = std::env::var_os("KNOWTRACE_TEST_DRAFT_PATH") {
            std::fs::write(path, markdown).unwrap();
        }
        println!(
            "云端模型 {} · 标题 {} · {} 字符 · {} 个 H2",
            service.model,
            drafts[0].title,
            markdown.chars().count(),
            markdown.matches("\n## ").count()
        );
        for topic in ["回收站", "合并", "WeKnora"] {
            assert!(markdown.contains(topic), "资料遗漏主题 {topic}");
        }
        assert!(markdown.contains("〔来源 "));
        assert!(markdown.chars().count() > 1000);
        assert!(markdown.contains("〔来源 "));
        assert!(!markdown.contains("/Users/"));

        let optimized = crate::weknora::prompt::improve(
            &service,
            template,
            "增加要求：操作指南在有材料支持时补充回退方法及验证步骤。",
            timeout,
        )
        .await
        .unwrap();
        assert!(
            optimized.contains("回退")
                && optimized.contains("验证")
                && optimized.contains("WeKnora")
        );
        println!("模板优化返回 {} 字符", optimized.chars().count());

        let revised = crate::weknora::generation::optimize(
            &service,
            &drafts[0],
            "聚焦资料生成流程，只保留提示词模板、模型调用、超时和验证相关内容，并补充排查顺序。",
            timeout,
            &|stage| println!("{stage}"),
        )
        .await
        .unwrap();
        assert!(revised.markdown.contains("提示词") || revised.markdown.contains("模型"));
        assert!(!revised.markdown.is_empty());
        println!(
            "AI 优化返回 {} 字符 · 标题 {}",
            revised.markdown.chars().count(),
            revised.title
        );
    }
    use serde_json::json;
    use std::fs;

    fn rollout(thread: &str, role: &str) -> String {
        let events = [
            json!({"type":"session_meta","payload":{"id":thread,"cwd":"/项目/样例","thread_source":role,"originator":"Codex Desktop"}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"1"}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"原始问题"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"过程说明"}]}}),
            json!({"timestamp":"2026-12-01T03:00:00Z","type":"event_msg","payload":{"type":"task_complete","turn_id":"1","last_agent_message":"最终结果"}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"2"}}),
            json!({"type":"event_msg","payload":{"type":"user_message","message":"尚未完成"}}),
        ];
        events.iter().map(|event| format!("{event}\n")).collect()
    }

    #[test]
    fn summaries_do_not_leak_chat_and_only_finished_root_turns_are_read() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rollout-1.jsonl");
        fs::write(&path, rollout("1", "user")).unwrap();
        let mut titles = HashMap::from([("1".to_owned(), "新标题".to_owned())]);
        let item = local_detail("test".into(), &path, &titles, true)
            .unwrap()
            .unwrap();
        assert!(item.turns.is_empty());
        assert_eq!(item.session.title, "新标题");
        assert_eq!(item.session.source, "codex-app");
        assert_eq!(item.session.project, "/项目/样例");
        assert_eq!(item.session.turn_count, 1);
        titles.clear();
        let cached = local_detail("test".into(), &path, &titles, true)
            .unwrap()
            .unwrap();
        assert_eq!(cached.session.title, "原始问题");
        let original = local_detail("test".into(), &path, &titles, false)
            .unwrap()
            .unwrap();
        assert_eq!(original.turns.len(), 1);
        assert_eq!(original.turns[0].assistant, "最终结果");
        fs::write(&path, rollout("1", "subagent")).unwrap();
        assert!(local_detail("test".into(), &path, &titles, true)
            .unwrap()
            .is_none());
    }

    #[test]
    fn read_older_archived_files_in_selection_order_and_reject_missing_sources() {
        let temp = tempfile::tempdir().unwrap();
        let dirs = Directories {
            codex: temp.path().to_owned(),
            harness: temp.path().join("harness"),
        };
        let active = dirs.codex.join("sessions");
        let archived = dirs.codex.join("archived_sessions");
        fs::create_dir_all(&archived).unwrap();
        fs::create_dir_all(&active).unwrap();
        fs::write(archived.join("rollout-0.jsonl"), rollout("0", "user")).unwrap();
        for n in 1..=52 {
            fs::write(
                active.join(format!("rollout-{n}.jsonl")),
                rollout(&n.to_string(), "user"),
            )
            .unwrap();
        }
        let mut ids = vec!["rollout-52.jsonl".into(), "rollout-0.jsonl".into()];
        let result = collect(&dirs, Some(&ids)).unwrap();
        assert_eq!(result[0].session.id, ids[0]);
        assert_eq!(result[1].session.id, ids[1]);
        ids.push("../rollout-1.jsonl".into());
        assert!(collect(&dirs, Some(&ids)).is_err());
    }
}
