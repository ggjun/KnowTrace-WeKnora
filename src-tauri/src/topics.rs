use crate::{
    storage::{CompactContext, MemoryRecord, Topic, TopicInput, TopicTask},
    AppState,
};
use tauri::State;

#[tauri::command]
pub async fn topic_list(
    repository_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<Topic>, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("请先打开记忆库")?
        .topics(repository_id.as_deref())
}
#[tauri::command]
pub async fn topic_read(id: String, state: State<'_, AppState>) -> Result<Topic, String> {
    let vault = state.vault.lock().map_err(|e| e.to_string())?;
    let vault = vault.as_ref().ok_or("请先打开记忆库")?;
    let topic = vault.topic(&id)?;
    vault.record_topic_access(&id)?;
    Ok(topic)
}
#[tauri::command]
pub async fn topic_save(input: TopicInput, state: State<'_, AppState>) -> Result<Topic, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .ok_or("请先打开记忆库")?
        .save_topic(input)
}
#[tauri::command]
pub async fn topic_member_read(
    topic_id: String,
    memory_id: String,
    state: State<'_, AppState>,
) -> Result<MemoryRecord, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("请先打开记忆库")?
        .topic_member_record(&topic_id, &memory_id)
}
#[tauri::command]
pub async fn topic_task_prepare(
    topic_id: String,
    state: State<'_, AppState>,
) -> Result<TopicTask, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .ok_or("请先打开记忆库")?
        .prepare_topic_task(&topic_id)
}

#[derive(Clone, Copy, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TopicBatchAction {
    Prepare,
    ApplyTask,
    ApplyDraft,
}

#[derive(serde::Serialize)]
pub struct TopicBatchResult {
    id: String,
    error: Option<String>,
}

#[tauri::command]
pub async fn topic_batch(
    action: TopicBatchAction,
    ids: Vec<String>,
    state: State<'_, AppState>,
) -> Result<Vec<TopicBatchResult>, String> {
    let mut vault = state.vault.lock().map_err(|e| e.to_string())?;
    let vault = vault.as_mut().ok_or("请先打开记忆库")?;
    Ok(run_topic_batch(vault, action, ids))
}

fn run_topic_batch(
    vault: &mut crate::storage::Vault,
    action: TopicBatchAction,
    ids: Vec<String>,
) -> Vec<TopicBatchResult> {
    let mut seen = std::collections::HashSet::new();
    ids.into_iter()
        .filter(|id| seen.insert(id.clone()))
        .map(|id| {
            let result = match action {
                TopicBatchAction::Prepare => vault.prepare_topic_task(&id).map(|_| ()),
                TopicBatchAction::ApplyTask => vault.apply_topic_task(&id).map(|_| ()),
                TopicBatchAction::ApplyDraft => vault.apply_topic_draft(&id).map(|_| ()),
            };
            TopicBatchResult {
                id,
                error: result.err(),
            }
        })
        .collect()
}

#[cfg(test)]
mod batch_tests {
    use super::*;
    use crate::storage::{MemoryInput, RepositoryInput, Vault};

    #[test]
    fn batches_apply_valid_updates_around_a_conflicting_item() {
        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "batch".into(),
                remote: "https://github.com/example/batch".into(),
            })
            .unwrap();
        let memory = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "来源".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\n原始结论".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        let input = |title: &str| TopicInput {
            id: None,
            repository_id: repo.id.clone(),
            title: title.into(),
            content: "旧结论".into(),
            memory_ids: vec![memory.summary.id.clone()],
            revision: None,
        };
        let topics: Vec<_> = ["主题一", "主题二", "主题三"]
            .into_iter()
            .map(|title| vault.save_topic(input(title)).unwrap())
            .collect();
        let mut ids: Vec<_> = topics.iter().map(|topic| topic.id.clone()).collect();
        ids.push(ids[0].clone());
        let prepared = run_topic_batch(&mut vault, TopicBatchAction::Prepare, ids);
        assert_eq!(prepared.len(), 3);
        assert!(prepared.iter().all(|item| item.error.is_none()));

        let snapshot = vault.topic_tasks(Some(&repo.id)).unwrap();
        let task_ids: Vec<_> = topics
            .iter()
            .map(|topic| {
                snapshot
                    .iter()
                    .find(|task| task.topic_id == topic.id)
                    .unwrap()
                    .id
                    .clone()
            })
            .collect();
        for id in &task_ids {
            vault.claim_topic_task(id, "minimax", false).unwrap();
            vault
                .submit_topic_task(id, "minimax", "核对后的结论")
                .unwrap();
        }
        vault
            .save_topic(TopicInput {
                id: Some(topics[1].id.clone()),
                revision: Some(topics[1].revision),
                content: "用户另行更新".into(),
                ..input("主题二")
            })
            .unwrap();

        let result = run_topic_batch(&mut vault, TopicBatchAction::ApplyTask, task_ids.clone());
        assert!(result[0].error.is_none());
        assert!(result[1].error.as_deref().unwrap().contains("变更"));
        assert!(result[2].error.is_none());
        assert_eq!(vault.topic_task(&task_ids[1]).unwrap().status, "conflict");
        assert_eq!(vault.topic(&topics[1].id).unwrap().content, "用户另行更新");
        assert_eq!(vault.topic(&topics[2].id).unwrap().content, "核对后的结论");
    }
}
#[tauri::command]
pub async fn topic_task_list(
    repository_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<TopicTask>, String> {
    let tasks = state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("请先打开记忆库")?
        .topic_tasks(repository_id.as_deref())?;
    let mut seen = std::collections::HashSet::new();
    Ok(tasks
        .into_iter()
        .filter(|task| seen.insert(task.topic_id.clone()))
        .collect())
}
#[tauri::command]
pub async fn topic_task_claim(
    id: String,
    claimant: String,
    release: bool,
    state: State<'_, AppState>,
) -> Result<TopicTask, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .ok_or("请先打开记忆库")?
        .claim_topic_task(&id, &claimant, release)
}
#[tauri::command]
pub async fn topic_task_submit(
    id: String,
    claimant: String,
    proposal: String,
    state: State<'_, AppState>,
) -> Result<TopicTask, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .ok_or("请先打开记忆库")?
        .submit_topic_task(&id, &claimant, &proposal)
}
#[tauri::command]
pub async fn topic_task_apply(id: String, state: State<'_, AppState>) -> Result<Topic, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .ok_or("请先打开记忆库")?
        .apply_topic_task(&id)
}
pub fn build_topic_context(
    vault: &crate::storage::Vault,
    repository_id: &str,
    query: &str,
    max_chars: usize,
) -> Result<CompactContext, String> {
    let query = query.trim();
    let memories = vault.search_in(
        Some(repository_id),
        query,
        Some(crate::storage::MemoryScope::Current),
    )?;
    vault.compact_context_for_query(repository_id, query, &memories, max_chars)
}

#[tauri::command]
pub async fn topic_context(
    repository_id: String,
    query: String,
    max_chars: usize,
    state: State<'_, AppState>,
) -> Result<CompactContext, String> {
    let vault = state.vault.lock().map_err(|e| e.to_string())?;
    let vault = vault.as_ref().ok_or("请先打开记忆库")?;
    build_topic_context(vault, &repository_id, &query, max_chars)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimArguments {
    pub id: String,
    pub claimant: String,
    pub session_id: Option<String>,
    pub turn_id: Option<String>,
    #[serde(default)]
    pub release: bool,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubmitArguments {
    pub id: String,
    pub claimant: String,
    pub proposal: String,
}

pub fn claim_memory_task(
    vault: &mut crate::storage::Vault,
    args: ClaimArguments,
) -> Result<serde_json::Value, String> {
    if args.session_id.is_some() != args.turn_id.is_some() {
        return Err("sessionId 和 turnId 必须同时提供".into());
    }
    let task = if !args.release {
        if let (Some(session_id), Some(turn_id)) = (&args.session_id, &args.turn_id) {
            vault.claim_topic_task_for_turn(&args.id, &args.claimant, session_id, turn_id)?
        } else {
            vault.claim_topic_task(&args.id, &args.claimant, false)?
        }
    } else {
        vault.claim_topic_task(&args.id, &args.claimant, true)?
    };
    if args.release {
        return Ok(serde_json::json!({"task": task}));
    }
    let receipt = vault.issue_topic_claim_receipt(&task.id)?;
    let topic = vault.topic(&task.topic_id)?;
    Ok(serde_json::json!({"task": task, "topic": topic, "claimReceipt": receipt}))
}

pub fn submit_memory_task(
    vault: &mut crate::storage::Vault,
    args: SubmitArguments,
) -> Result<serde_json::Value, String> {
    let task = vault.submit_topic_task(&args.id, &args.claimant, &args.proposal)?;
    serde_json::to_value(task).map_err(|e| e.to_string())
}

pub fn topic_sections(
    vault: &crate::storage::Vault,
    id: &str,
) -> Result<serde_json::Value, String> {
    let topic = vault.topic(id)?;
    Ok(
        serde_json::json!({"id":topic.id,"title":topic.title,"stale":topic.stale,"sections":[{"id":"conclusion","title":"结论"},{"id":"members","title":"来源事项"}]}),
    )
}

pub fn read_topic(
    vault: &crate::storage::Vault,
    request: crate::mcp::ReadMemoryRequest,
) -> Result<serde_json::Value, String> {
    let topic = vault.topic(&request.id)?;
    vault.record_topic_access(&request.id)?;
    if matches!(request.mode, crate::mcp::ReadMode::Evidence) {
        return Err("请通过来源事项 ID 查询原文依据".into());
    }
    let section = request.section.as_deref().unwrap_or("结论");
    let members = topic
        .members
        .iter()
        .map(|m| {
            format!(
                "- [{}] {}{}",
                m.memory_id,
                m.title.as_deref().unwrap_or("来源不可定位"),
                if m.changed { "（已变更）" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let conclusion = format!(
        "{}{}",
        if topic.stale {
            "来源已变更，以下为历史结论：\n\n"
        } else {
            ""
        },
        topic.content
    );
    let markdown = if matches!(request.mode, crate::mcp::ReadMode::Full) {
        format!("## 结论\n\n{}\n\n## 来源事项\n\n{}", conclusion, members)
    } else if section == "来源事项" || section == "members" {
        members
    } else if section == "结论" || section == "conclusion" {
        conclusion
    } else {
        return Err("未找到主题章节".into());
    };
    Ok(
        serde_json::json!({"id":topic.id,"title":topic.title,"repository":topic.repository_id,"mode":request.mode,"section":section,"markdown":markdown,"stale":topic.stale,"relatedIds":topic.members.iter().map(|m| &m.memory_id).collect::<Vec<_>>() }),
    )
}

#[tauri::command]
pub async fn topic_draft_list(
    repository_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<Vec<crate::storage::TopicDraft>, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_ref()
        .ok_or("请先打开记忆库")?
        .topic_drafts(repository_id.as_deref())
}

#[tauri::command]
pub async fn topic_draft_apply(id: String, state: State<'_, AppState>) -> Result<Topic, String> {
    state
        .vault
        .lock()
        .map_err(|e| e.to_string())?
        .as_mut()
        .ok_or("请先打开记忆库")?
        .apply_topic_draft(&id)
}

pub fn propose_topic(
    vault: &mut crate::storage::Vault,
    input: crate::storage::TopicDraftInput,
) -> Result<serde_json::Value, String> {
    serde_json::to_value(vault.propose_topic_draft(input)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::build_topic_context;
    use crate::{
        model_api::{ConclusionChange, ExtractedMemory},
        storage::{
            ArchiveSource, ConclusionState, MemoryInput, MemoryStateChange, Priority,
            ReconcileSelection, RepositoryInput, TopicInput, Vault,
        },
    };

    #[test]
    fn ui_topic_context_filters_states_prioritizes_relevant_core_and_guards_stale_topics() {
        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "ui-context".into(),
                remote: "https://github.com/example/ui-context".into(),
            })
            .unwrap();
        let source = ArchiveSource {
            completed_at: Some("2026-12-03T10:00:00Z".into()),
            client: None,
            source_id: "codex:ui:1".into(),
            session_id: "ui".into(),
            turn_id: "1".into(),
            input_truncated: false,
            message_role: Some("user".into()),
        };

        let normal = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "轮询策略".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\nNORMAL_POLL_CURRENT".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        let relevant_core = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "项目轮询核心约定".into(),
                kind: "规范".into(),
                tags: vec![],
                markdown: "## 结论\nCORE_POLL_CURRENT".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        let relevant_core = vault
            .change_state(
                &relevant_core.summary.id,
                &relevant_core.revision,
                MemoryStateChange::SetPriority {
                    priority: Priority::Core,
                },
            )
            .unwrap();
        let unrelated_core = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "数据库迁移规范".into(),
                kind: "规范".into(),
                tags: vec![],
                markdown: "## 结论\nUNRELATED_CORE_DB".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        let unrelated_core = vault
            .change_state(
                &unrelated_core.summary.id,
                &unrelated_core.revision,
                MemoryStateChange::SetPriority {
                    priority: Priority::Core,
                },
            )
            .unwrap();

        let forgotten = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "已遗忘轮询".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\nUI_FORGOTTEN_POLL".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        vault
            .change_state(
                &forgotten.summary.id,
                &forgotten.revision,
                MemoryStateChange::Forget,
            )
            .unwrap();

        let superseded = vault
            .save_archive(
                "MEM-ui-sup",
                MemoryInput {
                    id: None,
                    repository_id: repo.id.clone(),
                    title: "旧轮询方案".into(),
                    kind: "决策".into(),
                    tags: vec![],
                    markdown:
                        "## 结论\nUI_SUPERSEDED_POLL。\n\n## 原文依据\n> UI_SUPERSEDED_POLL。\n"
                            .into(),
                    related_ids: vec![],
                    revision: None,
                    source: None,
                },
                &source,
                &[],
                None,
            )
            .unwrap();
        vault
            .apply_reconciliation(&[ReconcileSelection {
                previous_id: superseded.summary.id.clone(),
                current_id: normal.summary.id.clone(),
                previous_revision: superseded.revision.clone(),
                current_revision: normal.revision.clone(),
            }])
            .unwrap();
        assert_eq!(
            vault
                .read(&superseded.summary.id)
                .unwrap()
                .summary
                .state
                .conclusion_state,
            ConclusionState::Superseded
        );

        let withdrawn = vault
            .save_archive(
                "MEM-ui-withdrawn",
                MemoryInput {
                    id: None,
                    repository_id: repo.id.clone(),
                    title: "已撤销轮询".into(),
                    kind: "决策".into(),
                    tags: vec![],
                    markdown: "## 结论\n初始。\n\n## 原文依据\n> 初始。\n".into(),
                    related_ids: vec![],
                    revision: None,
                    source: None,
                },
                &source,
                &[],
                None,
            )
            .unwrap();
        vault
            .extend_archive(
                &withdrawn.summary.id,
                &repo.id,
                &ExtractedMemory {
                    summary: "UI_WITHDRAWN_POLL".into(),
                    evidence: "初始。".into(),
                    conclusion_change: Some(ConclusionChange::Withdrawn),
                    ..Default::default()
                },
                &ArchiveSource {
                    source_id: "codex:ui:2".into(),
                    turn_id: "2".into(),
                    ..source
                },
                None,
            )
            .unwrap();

        // No topics yet: works with current memories only and ignores unrelated Core.
        let no_topics = build_topic_context(&vault, &repo.id, "轮询", 2000).unwrap();
        assert!(no_topics.text.contains("CORE_POLL_CURRENT"));
        assert!(no_topics.text.contains("NORMAL_POLL_CURRENT"));
        assert!(!no_topics.text.contains("UNRELATED_CORE_DB"));
        assert!(!no_topics.text.contains("UI_FORGOTTEN_POLL"));
        assert!(!no_topics.text.contains("UI_SUPERSEDED_POLL"));
        assert!(!no_topics.text.contains("UI_WITHDRAWN_POLL"));

        // Tight budget keeps relevant Core ahead of Normal.
        let core_line_len = format!(
            "[{}] {}：{}",
            relevant_core.summary.id, relevant_core.summary.title, relevant_core.summary.summary
        )
        .chars()
        .count();
        let tight = build_topic_context(&vault, &repo.id, "轮询", core_line_len + 2).unwrap();
        assert!(tight.text.contains(&relevant_core.summary.id));
        assert!(!tight.text.contains(&normal.summary.id));
        assert!(tight.truncated);

        // Empty query includes Core conventions first, still bounded by max_chars.
        let empty_query = build_topic_context(&vault, &repo.id, "", 2000).unwrap();
        let core_pos = empty_query.text.find(&relevant_core.summary.id).unwrap();
        let unrelated_core_pos = empty_query.text.find(&unrelated_core.summary.id).unwrap();
        let normal_pos = empty_query.text.find(&normal.summary.id).unwrap();
        assert!(core_pos < normal_pos && unrelated_core_pos < normal_pos);

        // Create topic and make it stale by updating member memory; stale body must never inject.
        let topic = vault
            .save_topic(TopicInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "轮询主题".into(),
                content: "STALE_TOPIC_BODY_MUST_NOT_APPEAR".into(),
                memory_ids: vec![normal.summary.id.clone()],
                revision: None,
            })
            .unwrap();
        vault
            .save(MemoryInput {
                id: Some(normal.summary.id.clone()),
                repository_id: repo.id.clone(),
                title: "轮询策略".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\nUPDATED_POLL_CURRENT".into(),
                related_ids: vec![],
                revision: Some(normal.revision),
                source: None,
            })
            .unwrap();

        let with_stale = build_topic_context(&vault, &repo.id, "轮询", 2000).unwrap();
        assert!(with_stale.text.contains("UPDATED_POLL_CURRENT"));
        assert!(with_stale.text.contains(&topic.id));
        assert!(with_stale.text.contains("主题待更新"));
        assert!(!with_stale.text.contains("STALE_TOPIC_BODY_MUST_NOT_APPEAR"));

        for budget in 0..140 {
            let sliced = build_topic_context(&vault, &repo.id, "轮询", budget).unwrap();
            assert!(sliced.text.chars().count() <= budget);
            for line in sliced.text.lines() {
                assert!(line.starts_with('[') && line.contains(']'));
            }
        }
    }
}
