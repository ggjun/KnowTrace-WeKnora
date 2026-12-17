use super::*;

#[test]
fn refreshing_duplicate_ids_preserves_indexed_path_and_both_files() {
    let root = fixture();
    let primary = root.path().join("z-current.md");
    let duplicate = root.path().join("a-copy.md");
    let active = "---\nid: ARC-duplicate\n---\n## 结论\n\n当前内容。\n";
    let other = "---\nid: ARC-duplicate\n---\n## 结论\n\n另一份内容。\n";
    fs::write(&primary, active).unwrap();
    let mut vault = Vault::open(root.path()).unwrap();
    fs::write(&duplicate, other).unwrap();

    for _ in 0..2 {
        vault.refresh().unwrap();
        assert_eq!(vault.workspace().unwrap().warnings.len(), 1);
        assert_eq!(
            vault.read("ARC-duplicate").unwrap().current_conclusion,
            "当前内容。"
        );
        assert_eq!(fs::read_to_string(&primary).unwrap(), active);
        assert_eq!(fs::read_to_string(&duplicate).unwrap(), other);
    }
}

#[tokio::test]
async fn upgrading_and_rebuilding_preserves_state_and_mcp_hides_forgotten_content() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "memory-state");
    let id = "ARC-priority-state";
    let path = root
        .path()
        .canonicalize()
        .unwrap()
        .join(&repo.id)
        .join("legacy.md");
    let legacy = format!("---\nid: {id}\ntitle: 任务进度约定\nconclusion_owner: manual\n---\n## 结论\n\n原有结论。\n");
    fs::write(&path, &legacy).unwrap();
    vault.refresh().unwrap();
    vault
        .db
        .execute_batch("ALTER TABLE memories DROP COLUMN memory_state; PRAGMA user_version=1;")
        .unwrap();
    drop(vault);

    let mut vault = Vault::open(root.path()).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), legacy);
    let record = vault.read(id).unwrap();
    assert_eq!(record.conclusion_owner, "manual");
    assert!(record.summary.state.conclusion_as_of.is_none());
    assert_eq!(record.summary.state.priority, Priority::Normal);
    let revised = legacy.replace(
        "conclusion_owner: manual",
        "conclusion_owner: manual\npriority: important",
    );
    fs::write(&path, revised).unwrap();
    vault.refresh().unwrap();
    let record = vault.read(id).unwrap();
    assert_eq!(record.summary.state.priority, Priority::Important);
    assert_eq!(record.summary.state.priority_owner, Owner::Manual);
    assert!(record.summary.state.conclusion_as_of.is_none());
    let locked = vault
        .change_state(
            id,
            &record.revision,
            MemoryStateChange::SetPriority {
                priority: Priority::Core,
            },
        )
        .unwrap();
    assert!(vault
        .change_state(id, &record.revision, MemoryStateChange::Forget)
        .is_err());

    crate::pipeline::Pipeline::open(root.path()).unwrap();
    let engine = crate::search::SearchEngine::open(root.path()).unwrap();
    let request = || crate::search::SearchRequest {
        query: "任务进度".into(),
        mode: crate::search::SearchMode::Keyword,
        ..Default::default()
    };
    let exact = || crate::search::SearchRequest {
        query: id.into(),
        mode: crate::search::SearchMode::Id,
        ..Default::default()
    };
    let offline = || panic!("offline search cannot call credentials");
    assert_eq!(
        engine
            .search_with(request(), None, offline)
            .await
            .unwrap()
            .results
            .len(),
        1
    );
    let forgotten = vault
        .change_state(id, &locked.revision, MemoryStateChange::Forget)
        .unwrap();
    assert!(vault.graph().unwrap().nodes.is_empty());
    assert!(vault
        .search_in(None, "", Some(MemoryScope::Current))
        .unwrap()
        .is_empty());
    assert_eq!(
        vault
            .search_in(None, "", Some(MemoryScope::Forgotten))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(vault.memory_package().unwrap().memories.len(), 1);
    assert!(engine
        .search_with(request(), None, offline)
        .await
        .unwrap()
        .results
        .is_empty());
    assert!(engine
        .search_with(exact(), None, offline)
        .await
        .unwrap()
        .results
        .is_empty());
    assert!(engine
        .search_with(
            crate::search::SearchRequest {
                group_of: Some(id.into()),
                ..Default::default()
            },
            None,
            offline
        )
        .await
        .is_err());
    assert!(crate::mcp::list_sections(&vault, id)
        .unwrap_err()
        .contains("已遗忘"));
    assert!(crate::mcp::read_memory(
        &vault,
        crate::mcp::ReadMemoryRequest {
            id: id.into(),
            mode: crate::mcp::ReadMode::Full,
            section: None,
            source_id: None,
        }
    )
    .unwrap_err()
    .contains("已遗忘"));

    let restored = vault
        .change_state(
            id,
            &forgotten.revision,
            MemoryStateChange::Restore { priority: None },
        )
        .unwrap();
    assert_eq!(restored.summary.state.priority, Priority::Core);
    let forgotten = vault
        .change_state(id, &restored.revision, MemoryStateChange::Forget)
        .unwrap();
    vault
        .change_state(
            id,
            &forgotten.revision,
            MemoryStateChange::Restore {
                priority: Some(Priority::Important),
            },
        )
        .unwrap();
    vault.rebuild().unwrap();
    drop(vault);
    let vault = Vault::open(root.path()).unwrap();
    let record = vault.read(id).unwrap();
    assert!(!record.summary.state.forgotten());
    assert_eq!(record.summary.state.retention_owner, Owner::Manual);
    assert_eq!(record.summary.state.priority, Priority::Important);
    assert_eq!(record.summary.state.priority_owner, Owner::Manual);
    assert_eq!(record.current_conclusion, "原有结论。");
    assert!(record.summary.state.conclusion_as_of.is_none());
    assert_eq!(
        engine
            .search_with(request(), None, offline)
            .await
            .unwrap()
            .results
            .len(),
        1
    );
}

#[tokio::test]
async fn archive_priority_is_locked_but_evidence_and_conclusion_can_change() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "archive-state");
    let id = "ARC-archive-state";
    let source = |n| ArchiveSource {
        completed_at: Some(format!("2026-12-01T00:00:0{n}Z")),
        client: None,
        source_id: format!("source-{n}"),
        session_id: format!("session-{n}"),
        turn_id: format!("turn-{n}"),
        input_truncated: false,
        message_role: Some("user".into()),
    };
    let mut update = ExtractedMemory {
        priority: Some(ArchivePriority::Important),
        priority_reason: Some("取消后停止轮询".into()),
        ..Default::default()
    };
    let first = vault
        .save_archive(
            id,
            new_memory(
                &repo,
                "进度轮询",
                "## 结论\n\n采用轮询。\n\n## 原文依据\n\n> 采用轮询。\n",
            ),
            &source(1),
            &[],
            Some(&update),
        )
        .unwrap();
    assert_eq!(first.summary.state.priority, Priority::Important);
    assert_eq!(first.summary.state.conclusion_as_of, source(1).completed_at);
    vault
        .change_state(
            id,
            &first.revision,
            MemoryStateChange::SetPriority {
                priority: Priority::Core,
            },
        )
        .unwrap();
    update.priority = Some(ArchivePriority::Reference);
    update.summary = "讨论是否换成推送。".into();
    update.evidence = update.summary.clone();
    update.conclusion_change = Some(ConclusionChange::NeedsReview);
    let review = vault
        .extend_archive(id, &repo.id, &update, &source(2), None)
        .unwrap();
    assert_eq!(review.current_conclusion, first.current_conclusion);
    assert_eq!(review.suggestions.len(), 1);
    assert_eq!(
        review.summary.state.conclusion_as_of,
        source(1).completed_at
    );
    update.summary = "已撤销轮询决定。".into();
    update.evidence = update.summary.clone();
    update.conclusion_change = Some(ConclusionChange::Withdrawn);
    let withdrawn = vault
        .extend_archive(id, &repo.id, &update, &source(3), None)
        .unwrap();
    assert_eq!(withdrawn.summary.state.priority, Priority::Core);
    assert_eq!(
        withdrawn.summary.state.conclusion_state,
        ConclusionState::Withdrawn
    );
    assert_eq!(
        withdrawn.summary.state.conclusion_as_of,
        source(3).completed_at
    );
    assert_eq!(withdrawn.evidence_sources.len(), 3);
    assert!(withdrawn.markdown.contains(&first.current_conclusion));
    crate::pipeline::Pipeline::open(root.path()).unwrap();
    let engine = crate::search::SearchEngine::open(root.path()).unwrap();
    let request = |include_historical| crate::search::SearchRequest {
        query: "进度轮询".into(),
        mode: crate::search::SearchMode::Keyword,
        include_historical,
        ..Default::default()
    };
    let offline = || panic!("offline search cannot call credentials");
    assert!(engine
        .search_with(request(false), None, offline)
        .await
        .unwrap()
        .results
        .is_empty());
    assert_eq!(
        engine
            .search_with(request(true), None, offline)
            .await
            .unwrap()
            .results
            .len(),
        1
    );
}

#[test]
fn usage_detail_finds_each_archived_memory_once_by_session() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "usage-project");
    let source = ArchiveSource {
        completed_at: None,
        client: None,
        source_id: "codex:usage-session:turn-1".into(),
        session_id: "usage-session".into(),
        turn_id: "turn-1".into(),
        input_truncated: false,
        message_role: None,
    };
    let input = || new_memory(&repo, "用量来源", "## 结论\n可按会话找到归档。\n");
    vault
        .save_archive("ARC-usage-source", input(), &source, &[], None)
        .unwrap();
    let followup = ArchiveSource {
        completed_at: None,
        client: None,
        source_id: "codex:usage-session:turn-2".into(),
        turn_id: "turn-2".into(),
        ..source
    };
    vault
        .save_archive("ARC-usage-source", input(), &followup, &[], None)
        .unwrap();
    let found = vault.memories_for_session("usage-session").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "ARC-usage-source");
    assert!(vault
        .memories_for_session("other-session")
        .unwrap()
        .is_empty());
}

#[test]
fn repository_name_edit_keeps_identity_and_delete_removes_links_after_rebuild() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let frontend = add_repository(&mut vault, "frontend");
    let backend = add_repository(&mut vault, "backend");
    let first = vault
        .save(new_memory(&frontend, "前端轮询", "前端展示状态。"))
        .unwrap();
    let mut input = new_memory(&backend, "任务接口", "后端返回状态。");
    input.related_ids.push(first.summary.id.clone());
    let second = vault.save(input).unwrap();
    let original = fs::read(&first.summary.path).unwrap();
    assert!(vault
        .update_repository(
            &frontend.id,
            RepositoryInput {
                name: "  ".into(),
                remote: frontend.remote.clone()
            }
        )
        .is_err());
    assert_eq!(fs::read(&first.summary.path).unwrap(), original);
    vault
        .update_repository(
            &frontend.id,
            RepositoryInput {
                name: "  前端仓库  ".into(),
                remote: frontend.remote.clone(),
            },
        )
        .unwrap();
    let renamed = vault
        .workspace()
        .unwrap()
        .repositories
        .into_iter()
        .find(|r| r.id == frontend.id)
        .unwrap();
    assert_eq!(renamed.name, "前端仓库");
    assert_eq!(renamed.remote, frontend.remote);
    assert_eq!(renamed.memory_count, 1);
    assert!(fs::read_to_string(&first.summary.path)
        .unwrap()
        .contains("repository_name: 前端仓库"));
    assert_eq!(
        vault.read(&first.summary.id).unwrap().related_ids,
        vec![second.summary.id.clone()]
    );
    vault.rebuild().unwrap();
    let moved_backend = root.path().join(&frontend.id).join("backend-note.md");
    fs::rename(&second.summary.path, &moved_backend).unwrap();
    fs::write(
        root.path().join(&frontend.id).join("invalid.md"),
        "---\ninvalid: [\n---\n",
    )
    .unwrap();
    vault.refresh().unwrap();
    assert_eq!(vault.workspace().unwrap().warnings.len(), 1);
    vault.delete_repository(&frontend.id).unwrap();
    assert!(vault.workspace().unwrap().warnings.is_empty());
    assert!(!Path::new(&first.summary.path).exists());
    assert!(moved_backend.is_file());
    assert!(vault
        .read(&second.summary.id)
        .unwrap()
        .related_ids
        .is_empty());
    assert!(vault.graph().unwrap().edges.is_empty());
    let trash = fs::read_dir(root.path().join(".aimemory/trash"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(trash
        .join("memories")
        .join(&frontend.id)
        .join(format!("{}.md", first.summary.id))
        .is_file());
    assert!(fs::read_to_string(trash.join("repository.json"))
        .unwrap()
        .contains("前端仓库"));
    drop(vault);
    let mut vault = Vault::open(root.path()).unwrap();
    vault.rebuild().unwrap();
    assert_eq!(vault.workspace().unwrap().repositories.len(), 1);
    assert_eq!(vault.search(None, "").unwrap().len(), 1);
    assert!(vault
        .read(&second.summary.id)
        .unwrap()
        .outgoing_related_ids
        .is_empty());
    assert!(vault.delete_repository("missing").is_err());
}

#[test]
fn update_log_tracks_real_changes_and_plain_markdown_summary_ignores_the_log() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "update-log");
    let first = vault
        .save(new_memory(&repo, "更新日志", "手工结论。\n"))
        .unwrap();
    assert!(first.markdown.contains("## 更新日志"));
    assert!(first.markdown.contains("创建记忆"));
    assert_eq!(first.summary.summary, "手工结论。");
    let unchanged = vault.save(edit_memory(first)).unwrap();
    assert_eq!(unchanged.markdown.matches("创建记忆").count(), 1);
    let mut edit = edit_memory(unchanged);
    edit.tags.push("新标签".into());
    let edited = vault.save(edit).unwrap();
    assert!(edited.markdown.contains("人工编辑 · 标签"));
    assert_eq!(edited.summary.summary, "手工结论。");
    let raw = fs::read_to_string(&edited.summary.path)
        .unwrap()
        .replace("手工结论。", "手工结论已修订。");
    fs::write(&edited.summary.path, raw).unwrap();
    vault.refresh().unwrap();
    let observed = vault.read(&edited.summary.id).unwrap();
    assert!(observed.markdown.contains("文件更新"));
    assert_eq!(observed.summary.summary, "手工结论已修订。");
    vault.refresh().unwrap();
    assert_eq!(
        vault.read(&edited.summary.id).unwrap().revision,
        observed.revision
    );
}

#[test]
fn repository_remote_edit_preserves_memories_files_and_rebuilds() {
    let root = fixture();
    let project = fixture();
    for args in [
        vec!["init", "--quiet"],
        vec![
            "remote",
            "add",
            "origin",
            "https://github.com/aimemory-demo/before.git",
        ],
    ] {
        assert!(crate::git::command()
            .arg("-C")
            .arg(project.path())
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    let design = project.path().join("screen.svg");
    fs::write(&design, "<svg>first</svg>").unwrap();
    let mut vault = Vault::open(root.path()).unwrap();
    let previous = add_repository(&mut vault, "before");
    let other = add_repository(&mut vault, "other");
    let subfolder = project.path().join("src");
    fs::create_dir(&subfolder).unwrap();
    assert!(vault
        .link_repository_checkout(&other.id, subfolder.to_str().unwrap())
        .is_err());
    let linked = vault
        .link_repository_checkout(&previous.id, subfolder.to_str().unwrap())
        .unwrap();
    let checkout_root = project.path().canonicalize().unwrap();
    assert_eq!(linked.root.as_deref(), checkout_root.to_str());
    vault.refresh().unwrap();
    assert_eq!(
        vault.repositories[&previous.id].root.as_deref(),
        checkout_root.to_str()
    );
    let record = vault
        .save(new_memory(&previous, "设计依据", "## 结论\n保留设计。\n"))
        .unwrap();
    let record = vault
        .change_file(
            &record.summary.id,
            &record.revision,
            FileChange::Add {
                path: design.clone(),
            },
        )
        .unwrap();
    let file_id = record.attachments[0].file_id.clone();
    let backup = record.attachments[0].backup_path.clone().unwrap();
    let original_path = record.summary.path.clone();
    let mut related = new_memory(&other, "关联说明", "跨仓库关联。");
    related.related_ids.push(record.summary.id.clone());
    let related = vault.save(related).unwrap();
    vault
        .change_state(
            &record.summary.id,
            &record.revision,
            MemoryStateChange::Forget,
        )
        .unwrap();
    let original = fs::read(&original_path).unwrap();
    for remote in ["not-a-git-remote", other.remote.as_str(), ""] {
        assert!(vault
            .update_repository(
                &previous.id,
                RepositoryInput {
                    name: "新的名称".into(),
                    remote: remote.into()
                }
            )
            .is_err());
        assert_eq!(fs::read(&original_path).unwrap(), original);
        assert_eq!(vault.repositories[&previous.id].remote, previous.remote);
    }
    let updated = vault
        .update_repository(
            &previous.id,
            RepositoryInput {
                name: "  设计仓库  ".into(),
                remote: "git@github.com:aimemory-demo/after.git".into(),
            },
        )
        .unwrap();
    assert!(updated.root.is_none());
    assert_eq!(
        updated.id,
        repository_id("https://github.com/aimemory-demo/after")
    );
    assert_eq!(updated.name, "设计仓库");
    assert!(!vault.repositories.contains_key(&previous.id));
    assert_eq!(vault.repositories.len(), 2);
    let edited = vault.read(&record.summary.id).unwrap();
    assert_eq!(edited.summary.repository_id, updated.id);
    assert_eq!(edited.summary.path, original_path);
    assert!(edited.summary.state.forgotten());
    assert_eq!(edited.related_ids, vec![related.summary.id]);
    assert_eq!(edited.attachments[0].backup_path.as_ref(), Some(&backup));
    assert_eq!(fs::read(&backup).unwrap(), b"<svg>first</svg>");
    assert_eq!(vault.manifest(&file_id).unwrap().repository_id, updated.id);
    let unchanged = fs::read(&original_path).unwrap();
    vault
        .update_repository(
            &updated.id,
            RepositoryInput {
                name: updated.name.clone(),
                remote: "https://github.com/aimemory-demo/after.git/".into(),
            },
        )
        .unwrap();
    assert_eq!(fs::read(&original_path).unwrap(), unchanged);
    assert_eq!(
        vault
            .add_repository(RepositoryInput {
                name: "自动归档".into(),
                remote: updated.remote.clone()
            })
            .unwrap()
            .id,
        updated.id
    );
    drop(vault);
    let mut vault = Vault::open(root.path()).unwrap();
    vault.rebuild().unwrap();
    assert_eq!(vault.workspace().unwrap().repositories.len(), 2);
    assert_eq!(vault.search(Some(&updated.id), "").unwrap().len(), 1);
    assert!(vault
        .read(&record.summary.id)
        .unwrap()
        .summary
        .state
        .forgotten());
    assert!(crate::git::command()
        .arg("-C")
        .arg(project.path())
        .args(["remote", "set-url", "origin", &updated.remote])
        .status()
        .unwrap()
        .success());
    fs::write(&design, "<svg>second</svg>").unwrap();
    let next = vault
        .save(new_memory(&updated, "后续设计", "新一轮设计。"))
        .unwrap();
    let next = vault
        .change_file(
            &next.summary.id,
            &next.revision,
            FileChange::Add { path: design },
        )
        .unwrap();
    assert_eq!(
        next.attachments[0].file_id, file_id,
        "editing the Git remote must keep subsequent snapshots in the existing file history"
    );
    assert_eq!(vault.manifest(&file_id).unwrap().versions.len(), 2);
    assert_eq!(vault.list_files().unwrap().len(), 1);
}

#[test]
fn external_conclusion_adoption_and_source_quotes_survive_reopen() {
    use crate::model_api::{ArchiveOp, ExtractedMemory};
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "revision-flow");
    let source = |id: &str| ArchiveSource {
        completed_at: None,
        client: None,
        source_id: format!("source:{id}"),
        session_id: format!("session:{id}"),
        turn_id: id.into(),
        input_truncated: false,
        message_role: Some("user".into()),
    };
    let first = vault
        .save_archive(
            "ARC-revision-flow",
            new_memory(
                &repo,
                "导出进度",
                "## 结论\n\n采用 SSE。\n\n## 原文依据\n\n> 首轮确认 SSE。\n",
            ),
            &source("1"),
            &[],
            None,
        )
        .unwrap();
    assert_eq!(first.conclusion_owner, "auto");
    let raw = fs::read_to_string(&first.summary.path)
        .unwrap()
        .replace("采用 SSE。", "采用两秒轮询。");
    fs::write(&first.summary.path, raw).unwrap();
    vault.refresh().unwrap();
    let edited = vault.read(&first.summary.id).unwrap();
    assert_eq!(edited.conclusion_owner, "manual");
    assert_eq!(edited.summary.summary, "采用两秒轮询。");
    assert!(edited.markdown.contains("变更记录"));
    vault.refresh().unwrap();
    assert_eq!(
        vault.read(&first.summary.id).unwrap().revision,
        edited.revision
    );
    let change = ExtractedMemory {
        op: Some(ArchiveOp::Update),
        target_id: Some(first.summary.id.clone()),
        title: "导出进度".into(),
        kind: "技术决策".into(),
        summary: "终态停止两秒轮询。".into(),
        details: String::new(),
        evidence: "终态时停止。\n\n离开页面也停止。\n".into(),
        tags: Vec::new(),
        ..Default::default()
    };
    let next = vault
        .extend_archive(&first.summary.id, &repo.id, &change, &source("2"), None)
        .unwrap();
    assert_eq!(next.summary.summary, edited.summary.summary);
    assert_eq!(next.evidence_sources.len(), 2);
    assert_eq!(
        next.evidence_sources[1].quote.as_deref(),
        Some(change.evidence.as_str())
    );
    assert!(vault
        .adopt_suggestion(&first.summary.id, "source:2", &edited.revision)
        .unwrap_err()
        .contains("已更新"));
    let adopted = vault
        .adopt_suggestion(&first.summary.id, "source:2", &next.revision)
        .unwrap();
    assert_eq!(adopted.current_conclusion, change.summary);
    assert_eq!(adopted.conclusion_owner, "manual");
    assert!(adopted.suggestions.is_empty());
    drop(vault);
    let vault = Vault::open(root.path()).unwrap();
    let reopened = vault.read(&first.summary.id).unwrap();
    assert_eq!(reopened.current_conclusion, change.summary);
    assert_eq!(
        reopened.evidence_sources[1].quote.as_deref(),
        Some(change.evidence.as_str())
    );
}

#[test]
fn single_save_and_refresh_touch_only_changed_records_and_owned_edges() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "incremental");
    let a = vault.save(new_memory(&repo, "A", "## 结论\nA")).unwrap();
    let b = vault.save(new_memory(&repo, "B", "## 结论\nB")).unwrap();
    let mut c = new_memory(&repo, "C", "## 结论\nC");
    c.related_ids = vec![a.summary.id.clone()];
    let c = vault.save(c).unwrap();
    vault.db.execute_batch("CREATE TEMP TABLE writes(id TEXT); CREATE TEMP TRIGGER track_memory AFTER INSERT ON memories BEGIN INSERT INTO writes VALUES(new.id); END; CREATE TEMP TABLE edges(id TEXT); CREATE TEMP TRIGGER track_edge AFTER DELETE ON relations BEGIN INSERT INTO edges VALUES(old.from_id); END;").unwrap();
    let mut input = edit_memory(a);
    input.related_ids = vec![b.summary.id.clone()];
    let a = vault.save(input).unwrap();
    let writes: String = vault
        .db
        .query_row("SELECT group_concat(id) FROM writes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(writes, a.summary.id);
    assert!(vault
        .read(&a.summary.id)
        .unwrap()
        .related_ids
        .contains(&c.summary.id));
    vault
        .db
        .execute_batch("DELETE FROM writes; DELETE FROM edges;")
        .unwrap();
    vault.refresh().unwrap();
    let count: i64 = vault
        .db
        .query_row("SELECT count(*) FROM writes", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
    let moved = Path::new(&a.summary.path).with_file_name("moved.md");
    fs::rename(&a.summary.path, &moved).unwrap();
    fs::remove_file(&b.summary.path).unwrap();
    vault.refresh().unwrap();
    assert_eq!(
        vault.read(&a.summary.id).unwrap().summary.path,
        moved.display().to_string()
    );
    assert!(vault.read(&b.summary.id).is_err());
    let graph = serde_json::to_value(vault.graph().unwrap()).unwrap();
    let rows = serde_json::to_value(vault.search(None, "").unwrap()).unwrap();
    vault.rebuild().unwrap();
    assert_eq!(serde_json::to_value(vault.graph().unwrap()).unwrap(), graph);
    assert_eq!(
        serde_json::to_value(vault.search(None, "").unwrap()).unwrap(),
        rows
    );
}

fn fixture() -> tempfile::TempDir {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dev-data/test-runs");
    fs::create_dir_all(&directory).unwrap();
    tempfile::tempdir_in(directory).unwrap()
}

fn add_repository(vault: &mut Vault, name: &str) -> Repository {
    vault
        .add_repository(RepositoryInput {
            name: name.into(),
            remote: format!("git@github.com:aimemory-demo/{name}.git"),
        })
        .unwrap()
}

fn new_memory(repository: &Repository, title: &str, markdown: &str) -> MemoryInput {
    MemoryInput {
        id: None,
        repository_id: repository.id.clone(),
        title: title.into(),
        kind: "技术决策".into(),
        tags: vec!["本地测试".into()],
        markdown: markdown.into(),
        related_ids: Vec::new(),
        revision: None,
        source: Some("手动记录".into()),
    }
}

fn edit_memory(memory: MemoryRecord) -> MemoryInput {
    MemoryInput {
        id: Some(memory.summary.id),
        repository_id: memory.summary.repository_id,
        title: memory.summary.title,
        kind: memory.summary.kind,
        tags: memory.summary.tags,
        markdown: memory.markdown,
        related_ids: memory.outgoing_related_ids,
        revision: Some(memory.revision),
        source: memory.source,
    }
}

#[test]
fn create_edit_reopen_and_search_real_markdown() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repository = add_repository(&mut vault, "frontend-web");
    let record = vault
        .save(new_memory(
            &repository,
            "任务进度改用短轮询",
            "## 结论\n每 2 秒查询任务状态。\n\n## 原文依据\n> 旧代理会缓冲 SSE。\n",
        ))
        .unwrap();
    let id = record.summary.id.clone();
    let path = PathBuf::from(&record.summary.path);
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("repository_remote: https://github.com/aimemory-demo/frontend-web"));
    assert!(raw.contains("每 2 秒查询任务状态。"));
    assert_eq!(
        vault
            .search(Some(&repository.id), "为什么改成轮询")
            .unwrap()[0]
            .id,
        id
    );
    let mut edited = edit_memory(record);
    edited.markdown = "## 结论\n每 3 秒查询任务状态，离开页面停止。\n".into();
    let updated = vault.save(edited).unwrap();
    assert_eq!(updated.summary.id, id);
    assert_eq!(updated.summary.path, path.display().to_string());
    drop(vault);
    let reopened = Vault::open(root.path()).unwrap();
    let restored = reopened.read(&id).unwrap();
    assert!(restored.markdown.contains("每 3 秒"));
    assert_eq!(restored.source.as_deref(), Some("手动记录"));
    assert_eq!(
        reopened.workspace().unwrap().repositories[0].memory_count,
        1
    );
    assert_eq!(
        reopened
            .search(Some(&repository.id), "完全不存在的词xyz")
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn imports_plain_markdown_and_preserves_custom_frontmatter_on_edit() {
    let root = fixture();
    fs::create_dir_all(root.path().join("existing")).unwrap();
    let path = root.path().join("existing/手写.md");
    fs::write(&path, "---\ncustom_owner: Alice\ncustom_flags:\n  important: true\n---\n# 旧记忆\n\n## 结论\n这是直接存入目录的正文。\n").unwrap();
    let mut vault = Vault::open(root.path()).unwrap();
    let found = vault.search(None, "手写").unwrap();
    assert!(found.is_empty());
    let memory = vault.search(None, "直接存入").unwrap().remove(0);
    let id = memory.id.clone();
    let mut input = edit_memory(vault.read(&id).unwrap());
    input.title = "更新后的旧记忆".into();
    vault.save(input).unwrap();
    let raw = fs::read_to_string(&path).unwrap();
    assert!(raw.contains("custom_owner: Alice"));
    assert!(raw.contains("important: true"));
    assert_eq!(vault.read(&id).unwrap().summary.title, "更新后的旧记忆");
    drop(vault);
    assert_eq!(
        Vault::open(root.path())
            .unwrap()
            .read(&id)
            .unwrap()
            .summary
            .id,
        id
    );
}

#[test]
fn refresh_reconciles_external_edits_and_removed_files() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repository = add_repository(&mut vault, "frontend-web");
    let record = vault
        .save(new_memory(&repository, "外部编辑", "## 结论\n旧内容\n"))
        .unwrap();
    let mut input = edit_memory(vault.read(&record.summary.id).unwrap());
    input.markdown = "## 结论\n应用中的待保存内容\n".into();
    let raw = fs::read_to_string(&record.summary.path)
        .unwrap()
        .replace("旧内容", "外部更新的正文");
    fs::write(&record.summary.path, &raw).unwrap();
    assert!(vault.save(input).unwrap_err().contains("其他编辑器"));
    assert_eq!(fs::read_to_string(&record.summary.path).unwrap(), raw);
    vault.refresh().unwrap();
    assert_eq!(
        vault
            .search(Some(&repository.id), "外部更新")
            .unwrap()
            .len(),
        1
    );
    fs::remove_file(&record.summary.path).unwrap();
    vault.refresh().unwrap();
    assert_eq!(vault.search(None, "").unwrap().len(), 0);
    assert_eq!(vault.workspace().unwrap().repositories[0].memory_count, 0);
}

#[test]
fn cross_repository_relations_are_bidirectional_and_persist() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let frontend = add_repository(&mut vault, "frontend-web");
    let backend = add_repository(&mut vault, "task-api");
    let target = vault
        .save(new_memory(
            &backend,
            "后端轮询约束",
            "## 结论\n终态必须停止查询。\n",
        ))
        .unwrap();
    let mut input = new_memory(&frontend, "前端轮询决定", "## 结论\n使用后端状态约定。\n");
    input.related_ids.push(target.summary.id.clone());
    let source = vault.save(input).unwrap();
    let target_record = vault.read(&target.summary.id).unwrap();
    assert_eq!(target_record.related_ids, vec![source.summary.id.clone()]);
    assert!(target_record.outgoing_related_ids.is_empty());
    assert_eq!(source.outgoing_related_ids, vec![target.summary.id.clone()]);
    assert!(vault
        .search(Some(&frontend.id), "轮询")
        .unwrap()
        .iter()
        .all(|m| m.repository_id == frontend.id));
    drop(vault);
    let reopened = Vault::open(root.path()).unwrap();
    assert_eq!(
        reopened.read(&source.summary.id).unwrap().related_ids,
        vec![target.summary.id]
    );
}

#[test]
fn graph_uses_indexed_summaries_and_existing_undirected_relations() {
    let root = fixture();
    for (id, repository, related) in [
        ("A", "frontend", "[B, C, A, MISSING]"),
        ("B", "backend", "[A]"),
        ("C", "frontend", "[B]"),
        ("D", "backend", "[]"),
    ] {
        fs::write(root.path().join(format!("{id}.md")), format!(
            "---\nid: {id}\nrepository_id: {repository}\nrelated_ids: {related}\ntitle: 记忆{id}\n---\n## 结论\n结论{id}\n\n## 详细说明\n仅在详情读取。\n"
        )).unwrap();
    }
    let mut vault = Vault::open(root.path()).unwrap();
    let graph = vault.graph().unwrap();
    assert_eq!(
        graph
            .nodes
            .iter()
            .map(|node| node.id.as_str())
            .collect::<Vec<_>>(),
        ["A", "B", "C", "D"]
    );
    assert_eq!(graph.nodes[0].repository_id, "frontend");
    assert_eq!(graph.nodes[1].repository_id, "backend");
    assert_eq!(graph.nodes[0].summary, "结论A");
    assert_eq!(
        graph.edges,
        vec![
            MemoryGraphEdge {
                source: "A".into(),
                target: "B".into(),
                attachment: None,
            },
            MemoryGraphEdge {
                source: "A".into(),
                target: "C".into(),
                attachment: None,
            },
            MemoryGraphEdge {
                source: "B".into(),
                target: "C".into(),
                attachment: None,
            },
        ]
    );
    let serialized = serde_json::to_value(&graph).unwrap();
    assert!(serialized["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|node| node.get("markdown").is_none()));
    fs::remove_file(root.path().join("B.md")).unwrap();
    assert_eq!(vault.graph().unwrap().nodes.len(), 4);
    vault.refresh().unwrap();
    let refreshed = vault.graph().unwrap();
    assert_eq!(refreshed.nodes.len(), 3);
    assert_eq!(
        refreshed.edges,
        vec![MemoryGraphEdge {
            source: "A".into(),
            target: "C".into(),
            attachment: None,
        }]
    );
}

#[test]
fn graph_empty_vault_has_no_nodes_or_edges() {
    let root = fixture();
    let vault = Vault::open(root.path()).unwrap();
    let graph = vault.graph().unwrap();
    assert!(graph.nodes.is_empty());
    assert!(graph.edges.is_empty());
}

#[test]
fn canonical_git_remote_deduplicates_repository() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let first = add_repository(&mut vault, "frontend-web");
    let second = vault
        .add_repository(RepositoryInput {
            name: "同一个仓库".into(),
            remote: "https://github.com/aimemory-demo/frontend-web.git/".into(),
        })
        .unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(vault.workspace().unwrap().repositories.len(), 1);
}

#[test]
fn malformed_file_is_reported_and_other_memories_still_open() {
    let root = fixture();
    fs::write(root.path().join("bad.md"), "---\ntags: [broken\n---\n正文").unwrap();
    fs::write(
        root.path().join("good.md"),
        "# 有效记忆\n\n## 结论\n仍然可读。\n",
    )
    .unwrap();
    let vault = Vault::open(root.path()).unwrap();
    assert_eq!(vault.workspace().unwrap().warnings.len(), 1);
    assert_eq!(vault.search(None, "有效记忆").unwrap().len(), 1);
}

#[test]
fn archive_followups_preserve_edits_links_and_evidence_and_replay_once() {
    use crate::{
        mcp::{read_memory, ReadMemoryRequest, ReadMode},
        model_api::ExtractedMemory,
    };
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "frontend-web");
    let other = add_repository(&mut vault, "another-repo");
    let related = vault.save(new_memory(&other, "关联", "外部约束")).unwrap();
    let source = |n| ArchiveSource {
        completed_at: None,
        client: None,
        source_id: format!("codex:s:{n}"),
        session_id: "s".into(),
        turn_id: format!("t{n}"),
        input_truncated: n == 2,
        message_role: None,
    };
    let id = "ARC-update";
    let mut input = new_memory(&repo, "检查更新", "## 结论\n\n支持检查正式版本。\n\n## 详细说明\n\n版本列表来自发布仓库。\n\n## 原文依据\n\n> 检查更新。\n");
    input.related_ids.push(related.summary.id.clone());
    let first = vault
        .save_archive(id, input, &source(1), &[], None)
        .unwrap();
    let mut edit = edit_memory(first);
    edit.title = "应用更新（人工命名）".into();
    edit.markdown = edit
        .markdown
        .replace("支持检查正式版本。", "仅检查正式版本。");
    edit.markdown
        .push_str("\n## 人工验证\n\n启动时不访问网络。\n");
    let edited = vault.save(edit).unwrap();
    let mut change = ExtractedMemory {
        op: None,
        target_id: Some(id.into()),
        title: "新标题".into(),
        kind: "实现约束".into(),
        tags: vec!["本地测试".into(), "安装包".into()],
        summary: "正式版支持直接下载。".into(),
        details: "在设置中选择下载位置。".into(),
        evidence: "不能直接下载吗？".into(),
        ..Default::default()
    };
    assert!(vault
        .extend_archive(id, &other.id, &change, &source(2), None)
        .is_err());
    assert_eq!(
        vault
            .extend_archive(id, &repo.id, &change, &source(1), None)
            .unwrap()
            .revision,
        edited.revision
    );
    let second = vault
        .extend_archive(id, &repo.id, &change, &source(2), None)
        .unwrap();
    assert_eq!(second.summary.title, "应用更新（人工命名）");
    assert_eq!(second.summary.tags, ["本地测试", "安装包"]);
    assert_eq!(second.outgoing_related_ids, [related.summary.id.clone()]);
    assert_eq!(second.summary.summary, "仅检查正式版本。");
    assert_eq!(second.conclusion_owner, "manual");
    assert_eq!(second.suggestions[0].summary, change.summary);
    assert!(second.markdown.contains("仅检查正式版本。"));
    drop(vault);

    let mut vault = Vault::open(root.path()).unwrap();
    assert_eq!(
        vault
            .extend_archive(id, &repo.id, &change, &source(2), None)
            .unwrap()
            .revision,
        second.revision
    );
    change.summary = "正式版支持直接下载并核对大小。".into();
    change.details = "下载完成后核对大小。".into();
    change.evidence = "检查安装包字节数。".into();
    let third = vault
        .extend_archive(id, &repo.id, &change, &source(3), None)
        .unwrap();
    assert_eq!(third.summary.path, edited.summary.path);
    assert_eq!(third.summary.summary, "仅检查正式版本。");
    assert_eq!(third.suggestions.len(), 2);
    assert_eq!(third.suggestions[1].summary, change.summary);
    assert!(third.markdown.contains("正式版支持直接下载。"));
    for text in [
        "启动时不访问网络。",
        "在设置中选择下载位置。",
        "下载完成后核对大小。",
    ] {
        assert_eq!(third.markdown.matches(text).count(), 1);
    }
    let read = |mode| {
        read_memory(
            &vault,
            ReadMemoryRequest {
                source_id: None,
                id: id.into(),
                mode,
                section: None,
            },
        )
        .unwrap()
        .markdown
    };
    let conclusion = read(ReadMode::Section);
    assert!(conclusion.contains("仅检查正式版本。"));
    assert!(!conclusion.contains(&change.summary));
    assert!(!conclusion.contains("人工验证"));
    let evidence = read(ReadMode::Evidence);
    for quote in ["> 检查更新。", "> 不能直接下载吗？", "> 检查安装包字节数。"]
    {
        assert_eq!(evidence.matches(quote).count(), 1);
    }
    let document = parse_document(Path::new(&third.summary.path)).unwrap();
    assert_eq!(
        field(&document.meta, "codex_turn_id").as_deref(),
        Some("t1")
    );
    let followups: Vec<ArchiveSource> =
        serde_yaml_ng::from_value(document.meta["codex_followups"].clone()).unwrap();
    assert_eq!(followups.len(), 2);
    assert_eq!(followups[0].turn_id, "t2");
    assert!(followups[0].input_truncated);
    assert_eq!(vault.read(&related.summary.id).unwrap().related_ids, [id]);
}

#[test]
fn snapshots_preserve_original_versions_for_each_memory_and_source() {
    let root = fixture();
    let files = fixture();
    let path = files.path().join("原型.op");
    fs::write(&path, b"original\0bytes").unwrap();
    let mut vault = Vault::open(root.path()).unwrap();
    let first_repo = add_repository(&mut vault, "snapshots");
    let second_repo = add_repository(&mut vault, "shared-snapshots");
    let source = |n| ArchiveSource {
        completed_at: Some(format!("2026-12-01T00:00:0{n}Z")),
        client: None,
        source_id: format!("file-source-{n}"),
        session_id: "file-session".into(),
        turn_id: format!("turn-{n}"),
        input_truncated: false,
        message_role: Some("user".into()),
    };
    let mut extraction = ExtractedMemory {
        file_paths: vec![path.canonicalize().unwrap().display().to_string()],
        summary: "已保存设计。".into(),
        evidence: "已保存设计。".into(),
        ..Default::default()
    };
    let input = |repo: &Repository| {
        new_memory(
            repo,
            "设计稿",
            "## 结论\n\n已保存设计。\n\n## 原文依据\n\n> 已保存设计。\n",
        )
    };
    let a = vault
        .save_archive(
            "ARC-file-a",
            input(&first_repo),
            &source(1),
            &[],
            Some(&extraction),
        )
        .unwrap();
    let b = vault
        .save_archive(
            "ARC-file-b",
            input(&second_repo),
            &source(2),
            &[],
            Some(&extraction),
        )
        .unwrap();
    assert_eq!(a.summary.state.attachment_count, 1);
    assert_eq!(a.attachments[0].file_id, b.attachments[0].file_id);
    assert_eq!(a.attachments[0].version_id, b.attachments[0].version_id);
    assert_eq!(vault.list_files().unwrap()[0].manifest.versions.len(), 1);
    let repeated = vault
        .extend_archive(&a.summary.id, &first_repo.id, &extraction, &source(5), None)
        .unwrap();
    assert_eq!(repeated.revision, a.revision);
    assert_eq!(repeated.evidence_sources.len(), 1);

    fs::write(&path, b"updated\0bytes").unwrap();
    let a = vault
        .extend_archive("ARC-file-a", &first_repo.id, &extraction, &source(3), None)
        .unwrap();
    assert_eq!(vault.list_files().unwrap()[0].manifest.versions.len(), 2);
    fs::remove_file(&path).unwrap();
    let latest = crate::mcp::read_memory(
        &vault,
        crate::mcp::ReadMemoryRequest {
            id: a.summary.id.clone(),
            mode: crate::mcp::ReadMode::Section,
            section: None,
            source_id: None,
        },
    )
    .unwrap();
    let historical = crate::mcp::read_memory(
        &vault,
        crate::mcp::ReadMemoryRequest {
            id: a.summary.id.clone(),
            mode: crate::mcp::ReadMode::Evidence,
            section: None,
            source_id: Some(source(1).source_id),
        },
    )
    .unwrap();
    assert_eq!(
        fs::read(latest.attachments[0].backup_path.as_ref().unwrap()).unwrap(),
        b"updated\0bytes"
    );
    assert_eq!(
        fs::read(historical.attachments[0].backup_path.as_ref().unwrap()).unwrap(),
        b"original\0bytes"
    );
    assert_eq!(
        vault.read(&b.summary.id).unwrap().attachments[0].version_id,
        historical.attachments[0].version_id
    );
    let graph = vault.graph().unwrap();
    assert_eq!(graph.files.len(), 1);
    assert_eq!(
        graph
            .edges
            .iter()
            .filter(|edge| edge.attachment.is_some())
            .count(),
        2
    );

    vault
        .change_state(&a.summary.id, &a.revision, MemoryStateChange::Forget)
        .unwrap();
    assert_eq!(vault.graph().unwrap().edges.len(), 1);
    vault
        .change_state(&b.summary.id, &b.revision, MemoryStateChange::Forget)
        .unwrap();
    assert!(vault.graph().unwrap().files.is_empty());
    assert_eq!(vault.list_files().unwrap()[0].manifest.versions.len(), 2);

    let missing = files.path().canonicalize().unwrap().join("补充.svg");
    extraction.file_paths = vec![missing.display().to_string()];
    let mut rejected = vault
        .save_archive(
            "ARC-file-retry",
            input(&first_repo),
            &source(4),
            &[],
            Some(&extraction),
        )
        .unwrap();
    assert!(rejected.attachments[0].backup_path.is_none());
    assert!(rejected.attachments[0].error.is_some());
    fs::write(&missing, b"<svg />").unwrap();
    rejected = vault
        .change_file(
            &rejected.summary.id,
            &rejected.revision,
            FileChange::Retry {
                file_id: rejected.attachments[0].file_id.clone(),
                source_id: rejected.attachments[0].source_id.clone(),
            },
        )
        .unwrap();
    assert_eq!(rejected.evidence_sources.len(), 1);
    assert_eq!(
        fs::read(rejected.attachments[0].backup_path.as_ref().unwrap()).unwrap(),
        b"<svg />"
    );
    vault.rebuild().unwrap();
    let recovered = vault.read(&rejected.summary.id).unwrap();
    assert_eq!(
        recovered.attachments[0].version_id,
        rejected.attachments[0].version_id
    );
}

#[test]
fn automatic_forgetting_copies_sources_and_versions_and_keeps_independent_history() {
    let root = fixture();
    let external = fixture();
    let design = external.path().join("flow.svg");
    fs::write(&design, b"<svg/>").unwrap();
    let revision = "2026-12-01T00:00:00Z";
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "reconcile");
    let source = |id: &str| ArchiveSource {
        source_id: id.into(),
        client: None,
        session_id: id.into(),
        turn_id: id.into(),
        completed_at: Some(revision.into()),
        input_truncated: false,
        message_role: Some("user".into()),
    };
    let original = "## 结论\n\n打开备份版本。\n\n## 详细说明\n\n保留原路径。\n\n## 原文依据\n\n> 归档时取快照。\n";
    let independent = original.replace("保留原路径。", "用户否定过将文件全文上传。");
    let incoming = original.replace("归档时取快照。", "复核了打开备份的行为。");
    let extraction = ExtractedMemory {
        file_paths: vec![design.canonicalize().unwrap().display().to_string()],
        ..Default::default()
    };
    let previous = vault
        .save_archive(
            "ARC-old",
            new_memory(&repo, "文件备份", original),
            &source("old"),
            &[],
            Some(&extraction),
        )
        .unwrap();
    let independent = vault
        .save_archive(
            "ARC-independent",
            new_memory(&repo, "文件备份", &independent),
            &source("independent"),
            &[],
            None,
        )
        .unwrap();
    let current = vault
        .save_archive(
            "ARC-successor",
            new_memory(&repo, "文件备份", &incoming),
            &source("successor"),
            &[],
            None,
        )
        .unwrap();
    vault
        .reconcile_archive(&independent.summary.id, &current.summary.id, revision)
        .unwrap();
    assert!(!vault
        .read(&independent.summary.id)
        .unwrap()
        .summary
        .state
        .forgotten());
    vault
        .reconcile_archive(&previous.summary.id, &current.summary.id, revision)
        .unwrap();
    let old = vault.read(&previous.summary.id).unwrap();
    assert!(old.summary.state.forgotten());
    assert_eq!(
        old.summary.state.conclusion_state,
        ConclusionState::Superseded
    );
    assert_eq!(
        old.summary.state.superseded_by.as_deref(),
        Some(current.summary.id.as_str())
    );
    let current = vault.read(&current.summary.id).unwrap();
    let carried = current
        .evidence_sources
        .iter()
        .find(|source| source.source_id == "old")
        .unwrap();
    assert_eq!(carried.quote.as_deref(), Some("归档时取快照。"));
    assert_eq!(
        current.attachments[0].version_id,
        previous.attachments[0].version_id
    );
    assert_eq!(
        vault
            .attachments(&current.summary.id, Some("old"))
            .unwrap()
            .len(),
        1
    );
    vault
        .change_state(
            &old.summary.id,
            &old.revision,
            MemoryStateChange::Restore { priority: None },
        )
        .unwrap();
    assert!(vault
        .search_in(None, "", Some(MemoryScope::Current))
        .unwrap()
        .iter()
        .all(|memory| memory.id != old.summary.id));
    assert!(vault
        .search_in(None, "", Some(MemoryScope::Historical))
        .unwrap()
        .iter()
        .any(|memory| memory.id == old.summary.id));
}

#[test]
fn preview_leaves_markdown_untouched_and_applies_only_selected_candidate() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "review");
    let body = |n| {
        format!("---\nid: MEM-legacy-{n}\ntitle: 文件备份\nupdated_at: '2026-12-01T00:00:0{n}Z'\n---\n## 结论\n\n方案 {n}。\n")
    };
    for n in 1..=3 {
        fs::write(
            vault.root.join(&repo.id).join(format!("note-{n}.md")),
            body(n),
        )
        .unwrap();
    }
    vault.refresh().unwrap();
    let candidates = vault.preview_reconciliation(Some(&repo.id)).unwrap();
    assert_eq!(candidates.len(), 2);
    for n in 1..=3 {
        assert_eq!(
            fs::read_to_string(vault.root.join(&repo.id).join(format!("note-{n}.md"))).unwrap(),
            body(n)
        );
    }
    let selection = candidates
        .iter()
        .find(|c| c.selection.previous_id == "MEM-legacy-1")
        .unwrap()
        .selection
        .clone();
    assert_eq!(vault.apply_reconciliation(&[selection.clone()]).unwrap(), 1);
    let previous = vault.read("MEM-legacy-1").unwrap();
    assert_eq!(
        previous.summary.state.superseded_by.as_deref(),
        Some("MEM-legacy-3")
    );
    assert_eq!(previous.current_conclusion, "方案 1。");
    assert_eq!(previous.conclusion_owner, "manual");
    assert!(!previous.summary.state.forgotten());
    assert!(vault.read("MEM-legacy-2").unwrap().summary.state.current());
    assert!(vault.apply_reconciliation(&[selection]).is_err());
}

#[test]
fn folder_repository_keeps_id_when_root_changes_and_reopens() {
    let temp = tempfile::tempdir().unwrap();
    let vault_path = temp.path().join("vault");
    let first = temp.path().join("first");
    let second = temp.path().join("second");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    let mut vault = Vault::open(&vault_path).unwrap();
    let original = vault
        .ensure_folder_repository("folder-123", first.to_str().unwrap())
        .unwrap();
    let moved = vault
        .ensure_folder_repository("folder-123", second.to_str().unwrap())
        .unwrap();
    assert_eq!(original.id, moved.id);
    drop(vault);
    let vault = Vault::open(&vault_path).unwrap();
    let actual = vault
        .workspace()
        .unwrap()
        .repositories
        .into_iter()
        .find(|r| r.id == "folder-123")
        .unwrap();
    assert_eq!(actual.basis, "folder");
    assert_eq!(
        actual.root.as_deref(),
        Some(second.canonicalize().unwrap().to_str().unwrap())
    );
    assert!(actual.remote.is_empty());
}

#[test]
fn repository_remote_change_migrates_topics_and_drafts() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let source = add_repository(&mut vault, "topic-repo");
    let other = add_repository(&mut vault, "other-topic-repo");
    let a = vault
        .save(new_memory(&source, "第一事项", "第一事实"))
        .unwrap();
    let b = vault
        .save(new_memory(&source, "第二事项", "第二事实"))
        .unwrap();
    let c = vault
        .save(new_memory(&other, "其他事项", "其他事实"))
        .unwrap();
    let topic = vault
        .save_topic(TopicInput {
            id: None,
            repository_id: source.id.clone(),
            title: "原主题".into(),
            content: "主题结论".into(),
            memory_ids: vec![a.summary.id.clone()],
            revision: None,
        })
        .unwrap();
    let other_topic = vault
        .save_topic(TopicInput {
            id: None,
            repository_id: other.id.clone(),
            title: "其他主题".into(),
            content: "其他结论".into(),
            memory_ids: vec![c.summary.id],
            revision: None,
        })
        .unwrap();
    let task = vault.prepare_topic_task(&topic.id).unwrap();
    vault.claim_topic_task(&task.id, "codex", false).unwrap();
    let draft = vault
        .propose_topic_draft(TopicDraftInput {
            repository_id: source.id.clone(),
            title: "待审草稿".into(),
            content: "草稿内容".into(),
            memory_ids: vec![a.summary.id, b.summary.id],
        })
        .unwrap();
    let changed = vault
        .update_repository(
            &source.id,
            RepositoryInput {
                name: "改名仓库".into(),
                remote: "https://github.com/example/changed-topic.git".into(),
            },
        )
        .unwrap();
    assert_ne!(changed.id, source.id);
    assert_eq!(vault.topics(Some(&changed.id)).unwrap()[0].id, topic.id);
    assert!(vault.topics(Some(&source.id)).unwrap().is_empty());
    assert_eq!(
        vault.topic_draft(&draft.id).unwrap().repository_id,
        changed.id
    );
    assert_eq!(vault.topics(Some(&other.id)).unwrap()[0].id, other_topic.id);
    drop(vault);
    let mut vault = Vault::open(root.path()).unwrap();
    assert_eq!(vault.topic(&topic.id).unwrap().repository_id, changed.id);
    assert!(!vault.topic(&topic.id).unwrap().stale);
    assert_eq!(
        vault.topic_drafts(Some(&changed.id)).unwrap()[0].id,
        draft.id
    );
    assert_eq!(
        vault
            .submit_topic_task(&task.id, "codex", "整理后结论")
            .unwrap()
            .status,
        "review"
    );
    assert_eq!(
        vault.apply_topic_draft(&draft.id).unwrap().repository_id,
        changed.id
    );
}

#[test]
fn deleting_repository_moves_topics_to_recoverable_trash_and_cleans_only_its_records() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let source = add_repository(&mut vault, "delete-topic");
    let other = add_repository(&mut vault, "keep-topic");
    let a = vault
        .save(new_memory(&source, "第一事项", "第一事实"))
        .unwrap();
    let b = vault
        .save(new_memory(&source, "第二事项", "第二事实"))
        .unwrap();
    let c = vault
        .save(new_memory(&other, "其他事项", "其他事实"))
        .unwrap();
    let d = vault
        .save(new_memory(&other, "其他第二事项", "其他事实"))
        .unwrap();
    let original_a = PathBuf::from(&a.summary.path);
    let original_b = PathBuf::from(&b.summary.path);
    let topic = vault
        .save_topic(TopicInput {
            id: None,
            repository_id: source.id.clone(),
            title: "要回收的主题".into(),
            content: "主题正文".into(),
            memory_ids: vec![a.summary.id.clone()],
            revision: None,
        })
        .unwrap();
    let other_topic = vault
        .save_topic(TopicInput {
            id: None,
            repository_id: other.id.clone(),
            title: "保留主题".into(),
            content: "保留正文".into(),
            memory_ids: vec![c.summary.id.clone()],
            revision: None,
        })
        .unwrap();
    let other_task = vault.prepare_topic_task(&other_topic.id).unwrap();
    let other_draft = vault
        .propose_topic_draft(TopicDraftInput {
            repository_id: other.id.clone(),
            title: "保留草稿".into(),
            content: "保留草稿正文".into(),
            memory_ids: vec![c.summary.id, d.summary.id],
        })
        .unwrap();
    let task = vault.prepare_topic_task(&topic.id).unwrap();
    vault.claim_topic_task(&task.id, "codex", false).unwrap();
    vault.issue_topic_claim_receipt(&task.id).unwrap();
    let draft = vault
        .propose_topic_draft(TopicDraftInput {
            repository_id: source.id.clone(),
            title: "草稿".into(),
            content: "草稿正文".into(),
            memory_ids: vec![a.summary.id, b.summary.id],
        })
        .unwrap();
    let topic_file = root
        .path()
        .join(".aimemory/topics")
        .join(format!("{}.md", topic.id));
    let expected = fs::read(&topic_file).unwrap();
    vault.delete_repository(&source.id).unwrap();
    assert!(!topic_file.exists());
    assert!(vault.topic(&topic.id).is_err());
    assert!(vault.topic_task(&task.id).is_err());
    assert!(vault.topic_draft(&draft.id).is_err());
    let trash = fs::read_dir(root.path().join(".aimemory/trash"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(&source.id)
        })
        .unwrap();
    assert_eq!(
        fs::read(trash.join("topics").join(format!("{}.md", topic.id))).unwrap(),
        expected
    );
    let backup: serde_json::Value =
        serde_json::from_slice(&fs::read(trash.join("topic-data.json")).unwrap()).unwrap();
    assert_eq!(backup["drafts"][0]["content"], "草稿正文");
    assert_eq!(backup["tasks"][0]["id"], task.id);
    assert_eq!(backup["claims"][0]["task_id"], task.id);
    assert_eq!(backup["members"][0]["topic_id"], topic.id);
    vault.refresh().unwrap();
    vault.rebuild().unwrap();
    drop(vault);
    let mut vault = Vault::open(root.path()).unwrap();
    assert!(vault.topic(&topic.id).is_err());
    assert_eq!(vault.topic(&other_topic.id).unwrap().title, "保留主题");
    assert_eq!(
        vault.topic_task(&other_task.id).unwrap().topic_id,
        other_topic.id
    );
    assert_eq!(
        vault.topic_draft(&other_draft.id).unwrap().title,
        "保留草稿"
    );
    vault
        .add_repository(RepositoryInput {
            name: source.name.clone(),
            remote: source.remote.clone(),
        })
        .unwrap();
    for path in [&original_a, &original_b] {
        let relative = path
            .strip_prefix(root.path().canonicalize().unwrap())
            .unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(trash.join("memories").join(relative), path).unwrap();
    }
    fs::copy(
        trash.join("topics").join(format!("{}.md", topic.id)),
        &topic_file,
    )
    .unwrap();
    vault.refresh().unwrap();
    assert_eq!(vault.topic(&topic.id).unwrap().content, "主题正文");
}

#[test]
fn repository_remote_change_does_not_clear_existing_topic_or_draft_conflicts() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "stale-topic");
    let a = vault.save(new_memory(&repo, "事项一", "旧结论")).unwrap();
    let b = vault.save(new_memory(&repo, "事项二", "其他结论")).unwrap();
    let topic = vault
        .save_topic(TopicInput {
            id: None,
            repository_id: repo.id.clone(),
            title: "主题".into(),
            content: "旧主题".into(),
            memory_ids: vec![a.summary.id.clone()],
            revision: None,
        })
        .unwrap();
    let task = vault.prepare_topic_task(&topic.id).unwrap();
    vault.claim_topic_task(&task.id, "codex", false).unwrap();
    let draft = vault
        .propose_topic_draft(TopicDraftInput {
            repository_id: repo.id.clone(),
            title: "草稿".into(),
            content: "草稿内容".into(),
            memory_ids: vec![a.summary.id.clone(), b.summary.id],
        })
        .unwrap();
    let mut edit = new_memory(&repo, "事项一", "人工新结论");
    edit.id = Some(a.summary.id);
    edit.revision = Some(a.revision);
    vault.save(edit).unwrap();
    assert!(vault.topic(&topic.id).unwrap().stale);
    let changed = vault
        .update_repository(
            &repo.id,
            RepositoryInput {
                name: "新仓库".into(),
                remote: "https://github.com/example/stale-new.git".into(),
            },
        )
        .unwrap();
    assert!(vault.topic(&topic.id).unwrap().stale);
    assert_eq!(
        vault.topic_draft(&draft.id).unwrap().repository_id,
        changed.id
    );
    assert!(vault
        .apply_topic_draft(&draft.id)
        .unwrap_err()
        .contains("来源已变更"));
    assert!(vault
        .submit_topic_task(&task.id, "codex", "新建议")
        .is_err());
}

#[test]
fn repository_name_change_keeps_topic_and_draft_revisions_current() {
    let root = fixture();
    let mut vault = Vault::open(root.path()).unwrap();
    let repo = add_repository(&mut vault, "rename-topic");
    let a = vault.save(new_memory(&repo, "事项一", "结论一")).unwrap();
    let b = vault.save(new_memory(&repo, "事项二", "结论二")).unwrap();
    let topic = vault
        .save_topic(TopicInput {
            id: None,
            repository_id: repo.id.clone(),
            title: "主题".into(),
            content: "主题正文".into(),
            memory_ids: vec![a.summary.id.clone()],
            revision: None,
        })
        .unwrap();
    let draft = vault
        .propose_topic_draft(TopicDraftInput {
            repository_id: repo.id.clone(),
            title: "草稿".into(),
            content: "草稿正文".into(),
            memory_ids: vec![a.summary.id, b.summary.id],
        })
        .unwrap();
    let updated = vault
        .update_repository(
            &repo.id,
            RepositoryInput {
                name: "新名称".into(),
                remote: repo.remote,
            },
        )
        .unwrap();
    assert_eq!(updated.id, repo.id);
    assert!(!vault.topic(&topic.id).unwrap().stale);
    assert_eq!(
        vault.apply_topic_draft(&draft.id).unwrap().repository_id,
        repo.id
    );
}
