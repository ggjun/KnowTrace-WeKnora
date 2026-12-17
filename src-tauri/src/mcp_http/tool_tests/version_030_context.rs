use super::*;
use crate::{
    config::{ServiceInput, SettingsStore, UpdateSettings},
    model_api::{ConclusionChange, ExtractedMemory},
    storage::{
        ArchiveSource, ConclusionState, MemoryStateChange, Priority, ReconcileSelection, TopicInput,
    },
};

fn init_git_repo(cwd: &Path, remote: &str) {
    fs::create_dir_all(cwd).unwrap();
    assert!(Command::new("git")
        .arg("init")
        .arg(cwd)
        .output()
        .unwrap()
        .status
        .success());
    assert!(Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(["remote", "add", "origin", remote])
        .output()
        .unwrap()
        .status
        .success());
}

#[tokio::test]
async fn http_compact_context_filters_states_prioritizes_relevant_core_and_guards_stale_topics() {
    let root = fixture();
    let data_dir = root.path().join("app-config");
    let vault_root = root.path().join("vault");
    let cwd = root.path().join("repo");
    let remote = "git@github.com:aimemory-test/context-030.git";
    init_git_repo(&cwd, remote);

    let mut settings = SettingsStore::load(&data_dir, root.path().join("codex")).unwrap();
    settings
        .update(UpdateSettings {
            chat: ServiceInput {
                provider: None,
                base_url: "http://127.0.0.1:9/v1".into(),
                model: "unused".into(),
                api_key: None,
                reasoning_effort: crate::config::ReasoningEffort::Auto,
            },
            embedding: ServiceInput {
                provider: None,
                base_url: "http://127.0.0.1:9/v1".into(),
                model: "unused".into(),
                api_key: None,
                reasoning_effort: crate::config::ReasoningEffort::Auto,
            },
            codex_directory: root.path().join("codex").display().to_string(),
            harness_directory: root.path().join("harness").display().to_string(),
            chat_backend: "api".into(),
            codex_cli_path: String::new(),
            codex_cli_model: String::new(),
            minimax_cli: Default::default(),
            gemini_cli: Default::default(),
            antigravity_cli: Default::default(),
            repository_mode: "git".into(),
            repository_roots: Vec::new(),
            archive_sources: vec!["codex".into()],
            archive_enabled: false,
            run_in_background: false,
            generation_timeout_seconds: 300,
        })
        .unwrap();

    let mut vault = Vault::open(&vault_root).unwrap();
    let repo = vault
        .add_repository(RepositoryInput {
            name: "context-030".into(),
            remote: remote.into(),
        })
        .unwrap();
    let source = ArchiveSource {
        completed_at: Some("2026-12-03T10:00:00Z".into()),
        client: None,
        source_id: "codex:http-ctx:1".into(),
        session_id: "http-ctx".into(),
        turn_id: "1".into(),
        input_truncated: false,
        message_role: Some("user".into()),
    };

    let relevant_normal = vault
        .save(MemoryInput {
            id: None,
            repository_id: repo.id.clone(),
            title: "前端轮询策略".into(),
            kind: "技术决策".into(),
            tags: vec![],
            markdown: "## 结论\n\nHTTP_NORMAL_CURRENT_POLL：默认采用两秒轮询并支持退避。\n\n## 原文依据\n\n> 两秒轮询。\n".into(),
            related_ids: vec![],
            revision: None,
            source: None,
        })
        .unwrap();

    let relevant_core = vault
        .save(MemoryInput {
            id: None,
            repository_id: repo.id.clone(),
            title: "核心轮询规范".into(),
            kind: "规范".into(),
            tags: vec![],
            markdown: "## 结论\n\nHTTP_CORE_CURRENT_POLL：禁止无上限高频轮询，达到终态立即停止。\n\n## 原文依据\n\n> 终态立即停止。\n".into(),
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
            title: "数据库连接池规范".into(),
            kind: "规范".into(),
            tags: vec![],
            markdown: "## 结论\n\nUNRELATED_CORE_DB_POOL：连接池最大 20。\n".into(),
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
            title: "废弃轮询草稿".into(),
            kind: "决策".into(),
            tags: vec![],
            markdown: "## 结论\n\nHTTP_FORGOTTEN_POLL\n".into(),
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
            "MEM-http-superseded",
            MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "旧版轮询方案".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown:
                    "## 结论\n\nHTTP_SUPERSEDED_POLL\n\n## 原文依据\n\n> HTTP_SUPERSEDED_POLL\n"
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
            current_id: relevant_normal.summary.id.clone(),
            previous_revision: superseded.revision.clone(),
            current_revision: relevant_normal.revision.clone(),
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
            "MEM-http-withdrawn",
            MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "已撤销轮询方案".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\n\n初始轮询。\n\n## 原文依据\n\n> 初始轮询。\n".into(),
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
                summary: "HTTP_WITHDRAWN_POLL".into(),
                evidence: "初始轮询。".into(),
                conclusion_change: Some(ConclusionChange::Withdrawn),
                ..Default::default()
            },
            &ArchiveSource {
                source_id: "codex:http-ctx:2".into(),
                turn_id: "2".into(),
                ..source
            },
            None,
        )
        .unwrap();

    let client = Client::start(&data_dir, &vault_root, &cwd).await;

    // 1. No topics yet + includeHistorical=true: compact_context still filters to valid current memories only,
    // excludes unrelated Core, and matches UI build_topic_context.
    let no_topic_resp = client
        .call(
            "search_memories",
            json!({
                "query": "轮询",
                "mode": "keyword",
                "includeHistorical": true,
                "compactContext": true,
                "maxChars": 2000
            }),
        )
        .await;
    assert_eq!(no_topic_resp["isError"], false);
    let no_topic_ctx = &no_topic_resp["structuredContent"]["context"];
    let no_topic_text = no_topic_ctx["text"].as_str().unwrap();
    assert!(no_topic_text.contains(&relevant_core.summary.id));
    assert!(no_topic_text.contains(&relevant_normal.summary.id));
    assert!(!no_topic_text.contains(&unrelated_core.summary.id));
    assert!(!no_topic_text.contains("HTTP_FORGOTTEN_POLL"));
    assert!(!no_topic_text.contains("HTTP_SUPERSEDED_POLL"));
    assert!(!no_topic_text.contains("HTTP_WITHDRAWN_POLL"));
    assert!(no_topic_resp["structuredContent"]["topics"]
        .as_array()
        .unwrap()
        .is_empty());
    let ui_no_topic = crate::topics::build_topic_context(&vault, &repo.id, "轮询", 2000).unwrap();
    assert_eq!(no_topic_text, ui_no_topic.text);

    // 2. Tight budget prioritizes task-relevant Core over Normal and preserves full IDs without truncation.
    let core_line_len = format!(
        "[{}] {}：{}",
        relevant_core.summary.id, relevant_core.summary.title, relevant_core.summary.summary
    )
    .chars()
    .count();
    let tight_budget = core_line_len + 4;
    let tight_resp = client
        .call(
            "search_memories",
            json!({
                "query": "轮询",
                "mode": "keyword",
                "compactContext": true,
                "maxChars": tight_budget
            }),
        )
        .await;
    assert_eq!(tight_resp["isError"], false);
    let tight_ctx = &tight_resp["structuredContent"]["context"];
    let tight_text = tight_ctx["text"].as_str().unwrap();
    assert!(tight_text.chars().count() <= tight_budget);
    assert!(tight_text.contains(&relevant_core.summary.id));
    assert!(!tight_text.contains(&relevant_normal.summary.id));
    assert_eq!(tight_ctx["truncated"], true);
    assert_eq!(tight_ctx["maxChars"], tight_budget);
    assert_eq!(
        tight_ctx["estimatedTokens"],
        (tight_text.chars().count() + 2) / 3
    );

    // Extremely small budget (below shortest line) returns empty text rather than truncating an ID.
    let tiny_resp = client
        .call(
            "search_memories",
            json!({
                "query": "轮询",
                "mode": "keyword",
                "compactContext": true,
                "maxChars": 10
            }),
        )
        .await;
    let tiny_ctx = &tiny_resp["structuredContent"]["context"];
    assert_eq!(tiny_ctx["text"].as_str().unwrap(), "");
    assert_eq!(tiny_ctx["truncated"], true);
    assert_eq!(tiny_ctx["estimatedTokens"], 0);
    drop(client);

    // 3. Add a topic on disk (via Vault), make it stale by updating member memory, and restart MCP client
    // to verify stale topic body is never injected into compact_context while index entry is present.
    let topic = vault
        .save_topic(TopicInput {
            id: None,
            repository_id: repo.id.clone(),
            title: "轮询架构主题".into(),
            content: "STALE_TOPIC_BODY_SECRET".into(),
            memory_ids: vec![relevant_normal.summary.id.clone()],
            revision: None,
        })
        .unwrap();
    vault
        .save(MemoryInput {
            id: Some(relevant_normal.summary.id.clone()),
            repository_id: repo.id.clone(),
            title: "前端轮询策略".into(),
            kind: "技术决策".into(),
            tags: vec![],
            markdown: "## 结论\n\nHTTP_NORMAL_UPDATED_POLL：改为事件驱动加兜底。\n".into(),
            related_ids: vec![],
            revision: Some(relevant_normal.revision),
            source: None,
        })
        .unwrap();

    let client = Client::start(&data_dir, &vault_root, &cwd).await;
    let stale_resp = client
        .call(
            "search_memories",
            json!({
                "query": "轮询",
                "mode": "keyword",
                "compact_context": true,
                "max_chars": 2000
            }),
        )
        .await;
    assert_eq!(stale_resp["isError"], false);
    let stale_text = stale_resp["structuredContent"]["context"]["text"]
        .as_str()
        .unwrap();
    assert!(stale_text.contains("HTTP_NORMAL_UPDATED_POLL"));
    assert!(stale_text.contains(&topic.id));
    assert!(stale_text.contains("主题待更新"));
    assert!(!stale_text.contains("STALE_TOPIC_BODY_SECRET"));
    assert_eq!(stale_text.matches(&topic.id).count(), 1);
    assert_eq!(stale_text.matches(&relevant_core.summary.id).count(), 1);
    for line in stale_text.lines() {
        assert!(line.starts_with('[') && line.contains(']'));
    }

    let ui_stale = crate::topics::build_topic_context(&vault, &repo.id, "轮询", 2000).unwrap();
    assert_eq!(stale_text, ui_stale.text);

    // Query matching stale topic title directly still emits only the stale index entry (no stale body).
    let title_resp = client
        .call(
            "search_memories",
            json!({
                "query": "轮询架构主题",
                "mode": "keyword",
                "compactContext": true,
                "maxChars": 2000
            }),
        )
        .await;
    assert_eq!(title_resp["isError"], false);
    let title_text = title_resp["structuredContent"]["context"]["text"]
        .as_str()
        .unwrap();
    assert!(title_text.contains(&topic.id));
    assert!(title_text.contains("主题待更新"));
    assert!(!title_text.contains("STALE_TOPIC_BODY_SECRET"));
    let ui_title =
        crate::topics::build_topic_context(&vault, &repo.id, "轮询架构主题", 2000).unwrap();
    assert_eq!(title_text, ui_title.text);

    // Explicit read_memory on stale topic still reads historical content with warning prefix.
    let topic_read = client.call("read_memory", json!({ "id": topic.id })).await;
    assert_eq!(topic_read["isError"], false);
    assert!(topic_read["structuredContent"]["markdown"]
        .as_str()
        .unwrap()
        .contains("STALE_TOPIC_BODY_SECRET"));
}
