use super::{MemoryRecord, Vault};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub fn initialize(db: &Connection, root: &Path) -> Result<(), String> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS knowledge_topics (
        id TEXT PRIMARY KEY, repository_id TEXT NOT NULL, title TEXT NOT NULL,
        content TEXT NOT NULL, revision INTEGER NOT NULL, owner TEXT NOT NULL, updated_at TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS knowledge_topic_members (
        topic_id TEXT NOT NULL, memory_id TEXT NOT NULL, source_revision TEXT NOT NULL,
        PRIMARY KEY(topic_id, memory_id)
    );
    CREATE INDEX IF NOT EXISTS knowledge_topic_member_memory ON knowledge_topic_members(memory_id);
    CREATE TABLE IF NOT EXISTS knowledge_topic_drafts (id TEXT PRIMARY KEY, repository_id TEXT NOT NULL, title TEXT NOT NULL, content TEXT NOT NULL, members TEXT NOT NULL, status TEXT NOT NULL, topic_id TEXT, created_at TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS knowledge_topic_access (topic_id TEXT PRIMARY KEY, accessed_at TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS knowledge_topic_task_claims (task_id TEXT PRIMARY KEY, receipt TEXT NOT NULL UNIQUE);
    CREATE TABLE IF NOT EXISTS knowledge_topic_task_turns (task_id TEXT PRIMARY KEY, session_id TEXT NOT NULL, turn_id TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS knowledge_topic_tasks (
        id TEXT PRIMARY KEY, topic_id TEXT NOT NULL, input_hash TEXT NOT NULL,
        input TEXT NOT NULL, status TEXT NOT NULL, claimant TEXT, proposal TEXT,
        created_at TEXT NOT NULL, UNIQUE(topic_id, input_hash)
    );").map_err(|e| e.to_string())?;
    fs::create_dir_all(root.join(".aimemory/topics")).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn sync(db: &Connection, root: &Path) -> Result<Vec<String>, String> {
    let directory = root.join(".aimemory/topics");
    fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let mut warnings = Vec::new();
    let mut entries = fs::read_dir(&directory)
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    entries.sort_by_key(|entry| entry.path());
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    tx.execute_batch("DELETE FROM knowledge_topic_members; DELETE FROM knowledge_topics;")
        .map_err(|e| e.to_string())?;
    for entry in entries {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.')
            || !path.is_file()
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        let parsed = (|| -> Result<(TopicFile, String), String> {
            let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let document = super::parse_document_text(&raw)?;
            let stored: TopicFile =
                serde_yaml_ng::from_value(serde_yaml_ng::Value::Mapping(document.meta))
                    .map_err(|e| e.to_string())?;
            let content = document.markdown;
            if stored.id.trim().is_empty()
                || stored.repository_id.trim().is_empty()
                || stored.title.trim().is_empty()
            {
                return Err("主题文件缺少必要字段".into());
            }
            Ok((stored, content.trim_end().to_string()))
        })();
        let (stored, content) = match parsed {
            Ok(item) => item,
            Err(error) => {
                warnings.push(format!("{}：{error}", path.display()));
                continue;
            }
        };
        tx.execute("INSERT OR REPLACE INTO knowledge_topics(id,repository_id,title,content,revision,owner,updated_at) VALUES(?1,?2,?3,?4,?5,?6,?7)", params![stored.id, stored.repository_id, stored.title, content, stored.revision, stored.owner, stored.updated_at]).map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM knowledge_topic_members WHERE topic_id=?1",
            [&stored.id],
        )
        .map_err(|e| e.to_string())?;
        for member in stored.members {
            tx.execute("INSERT OR REPLACE INTO knowledge_topic_members(topic_id,memory_id,source_revision) VALUES(?1,?2,?3)", params![stored.id, member.memory_id, member.source_revision]).map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(warnings)
}

fn repository_topic_files(
    root: &Path,
    repository_id: &str,
) -> Result<Vec<(std::path::PathBuf, super::Document)>, String> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root.join(".aimemory/topics")).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if !path.is_file()
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            continue;
        }
        let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        if let Ok(document) = super::parse_document_text(&raw) {
            if super::field(&document.meta, "repository_id").as_deref() == Some(repository_id) {
                files.push((path, document));
            }
        }
    }
    Ok(files)
}

pub(super) fn update_repository(
    db: &mut Connection,
    root: &Path,
    old_id: &str,
    new_id: &str,
    revisions: &BTreeMap<String, (String, String)>,
) -> Result<(), String> {
    for (path, mut document) in repository_topic_files(root, old_id)? {
        super::set(&mut document.meta, "repository_id", &new_id)?;
        if let Some(serde_yaml_ng::Value::Sequence(members)) = document
            .meta
            .get_mut(serde_yaml_ng::Value::String("members".into()))
        {
            for member in members {
                if let serde_yaml_ng::Value::Mapping(member) = member {
                    if let Some(id) = super::field(member, "memory_id") {
                        if let Some((old, new)) = revisions.get(&id) {
                            if super::field(member, "source_revision").as_deref() == Some(old) {
                                super::set(member, "source_revision", new)?;
                            }
                        }
                    }
                }
            }
        }
        let text = format!(
            "---\n{}---\n{}",
            serde_yaml_ng::to_string(&document.meta).map_err(|e| e.to_string())?,
            document.markdown
        );
        super::write_atomic(&path, text.as_bytes())?;
    }
    let drafts = {
        let mut statement = db
            .prepare("SELECT id,members FROM knowledge_topic_drafts WHERE repository_id=?1")
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([old_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    let tasks = {
        let mut statement = db.prepare("SELECT id,input FROM knowledge_topic_tasks WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1)").map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([old_id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    let tx = db.transaction().map_err(|e| e.to_string())?;
    for (id, (old, new)) in revisions {
        tx.execute("UPDATE knowledge_topic_members SET source_revision=?3 WHERE memory_id=?1 AND source_revision=?2 AND topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?4)", params![id,old,new,old_id]).map_err(|e| e.to_string())?;
    }
    for (id, json) in drafts {
        let (ids, mut saved): (Vec<String>, Vec<String>) =
            serde_json::from_str(&json).map_err(|e| e.to_string())?;
        for (memory_id, revision) in ids.iter().zip(saved.iter_mut()) {
            if let Some((old, new)) = revisions.get(memory_id) {
                if revision == old {
                    revision.clone_from(new);
                }
            }
        }
        tx.execute(
            "UPDATE knowledge_topic_drafts SET members=?2 WHERE id=?1",
            params![
                id,
                serde_json::to_string(&(ids, saved)).map_err(|e| e.to_string())?
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    for (id, json) in tasks {
        let mut input: TaskInput = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        for member in &mut input.members {
            if let Some((old, new)) = revisions.get(&member.memory_id) {
                if &member.source_revision == old {
                    member.source_revision.clone_from(new);
                }
                if member.current_revision.as_ref() == Some(old) {
                    member.current_revision = Some(new.clone());
                }
            }
        }
        let serialized = serde_json::to_string(&input).map_err(|e| e.to_string())?;
        let hash = blake3::hash(serialized.as_bytes()).to_hex().to_string();
        tx.execute(
            "UPDATE knowledge_topic_tasks SET input=?2,input_hash=?3 WHERE id=?1",
            params![id, serialized, hash],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.execute(
        "UPDATE knowledge_topics SET repository_id=?2 WHERE repository_id=?1",
        params![old_id, new_id],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "UPDATE knowledge_topic_drafts SET repository_id=?2 WHERE repository_id=?1",
        params![old_id, new_id],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

pub(super) fn trash_repository_files(
    db: &Connection,
    root: &Path,
    repository_id: &str,
    trash: &Path,
) -> Result<(), String> {
    let datasets = [
        ("topics", "SELECT COALESCE(json_group_array(json_object('id',id,'repository_id',repository_id,'title',title,'content',content,'revision',revision,'owner',owner,'updated_at',updated_at)),'[]') FROM knowledge_topics WHERE repository_id=?1"),
        ("members", "SELECT COALESCE(json_group_array(json_object('topic_id',topic_id,'memory_id',memory_id,'source_revision',source_revision)),'[]') FROM knowledge_topic_members WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1)"),
        ("drafts", "SELECT COALESCE(json_group_array(json_object('id',id,'repository_id',repository_id,'title',title,'content',content,'members',members,'status',status,'topic_id',topic_id,'created_at',created_at)),'[]') FROM knowledge_topic_drafts WHERE repository_id=?1"),
        ("tasks", "SELECT COALESCE(json_group_array(json_object('id',id,'topic_id',topic_id,'input_hash',input_hash,'input',input,'status',status,'claimant',claimant,'proposal',proposal,'created_at',created_at)),'[]') FROM knowledge_topic_tasks WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1)"),
        ("claims", "SELECT COALESCE(json_group_array(json_object('task_id',task_id,'receipt',receipt)),'[]') FROM knowledge_topic_task_claims WHERE task_id IN (SELECT id FROM knowledge_topic_tasks WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1))"),
        ("turns", "SELECT COALESCE(json_group_array(json_object('task_id',task_id,'session_id',session_id,'turn_id',turn_id)),'[]') FROM knowledge_topic_task_turns WHERE task_id IN (SELECT id FROM knowledge_topic_tasks WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1))"),
        ("access", "SELECT COALESCE(json_group_array(json_object('topic_id',topic_id,'accessed_at',accessed_at)),'[]') FROM knowledge_topic_access WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1)"),
    ];
    let mut backup = serde_json::Map::new();
    for (name, sql) in datasets {
        let json: String = db
            .query_row(sql, [repository_id], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        backup.insert(
            name.into(),
            serde_json::from_str(&json).map_err(|e| e.to_string())?,
        );
    }
    super::write_atomic(
        &trash.join("topic-data.json"),
        &serde_json::to_vec_pretty(&backup).map_err(|e| e.to_string())?,
    )?;
    for (path, _) in repository_topic_files(root, repository_id)? {
        let destination = trash.join("topics").join(path.file_name().unwrap());
        fs::create_dir_all(destination.parent().unwrap()).map_err(|e| e.to_string())?;
        fs::rename(path, destination).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub(super) fn delete_repository_records(
    tx: &rusqlite::Transaction<'_>,
    repository_id: &str,
) -> Result<(), String> {
    for sql in [
        "DELETE FROM knowledge_topic_task_claims WHERE task_id IN (SELECT id FROM knowledge_topic_tasks WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1))",
        "DELETE FROM knowledge_topic_task_turns WHERE task_id IN (SELECT id FROM knowledge_topic_tasks WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1))",
        "DELETE FROM knowledge_topic_access WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1)",
        "DELETE FROM knowledge_topic_tasks WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1)",
        "DELETE FROM knowledge_topic_members WHERE topic_id IN (SELECT id FROM knowledge_topics WHERE repository_id=?1)",
        "DELETE FROM knowledge_topics WHERE repository_id=?1",
        "DELETE FROM knowledge_topic_drafts WHERE repository_id=?1",
    ] { tx.execute(sql, [repository_id]).map_err(|e| e.to_string())?; }
    Ok(())
}

#[derive(Serialize, Deserialize)]
struct TopicFile {
    id: String,
    repository_id: String,
    title: String,
    revision: i64,
    owner: String,
    updated_at: String,
    members: Vec<TopicFileMember>,
}

#[derive(Serialize, Deserialize)]
struct TopicFileMember {
    memory_id: String,
    source_revision: String,
}

fn write_topic_file(root: &Path, topic: &Topic) -> Result<(), String> {
    let file = TopicFile {
        id: topic.id.clone(),
        repository_id: topic.repository_id.clone(),
        title: topic.title.clone(),
        revision: topic.revision,
        owner: topic.owner.clone(),
        updated_at: topic.updated_at.clone(),
        members: topic
            .members
            .iter()
            .map(|m| TopicFileMember {
                memory_id: m.memory_id.clone(),
                source_revision: m.source_revision.clone(),
            })
            .collect(),
    };
    let header = serde_yaml_ng::to_string(&file).map_err(|e| e.to_string())?;
    let content = format!("---\n{}---\n{}\n", header, topic.content);
    super::write_atomic(
        &root
            .join(".aimemory/topics")
            .join(format!("{}.md", topic.id)),
        content.as_bytes(),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopicMember {
    pub memory_id: String,
    pub source_revision: String,
    pub current_revision: Option<String>,
    pub title: Option<String>,
    pub changed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Topic {
    pub id: String,
    pub repository_id: String,
    pub title: String,
    pub content: String,
    pub revision: i64,
    pub owner: String,
    pub updated_at: String,
    pub stale: bool,
    pub members: Vec<TopicMember>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopicInput {
    pub id: Option<String>,
    pub repository_id: String,
    pub title: String,
    pub content: String,
    pub memory_ids: Vec<String>,
    pub revision: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopicTask {
    pub id: String,
    pub topic_id: String,
    pub input_hash: String,
    pub topic_revision: i64,
    pub members: Vec<TopicMember>,
    pub status: String,
    pub claimant: Option<String>,
    pub proposal: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopicDraft {
    pub id: String,
    pub repository_id: String,
    pub title: String,
    pub content: String,
    pub memory_ids: Vec<String>,
    pub source_revisions: Vec<String>,
    pub status: String,
    pub topic_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TopicDraftInput {
    pub repository_id: String,
    pub title: String,
    pub content: String,
    pub memory_ids: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskInput {
    topic_revision: i64,
    members: Vec<TopicMember>,
}

fn task_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<(
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    String,
)> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
        row.get(7)?,
    ))
}

impl Vault {
    pub fn topics(&self, repository_id: Option<&str>) -> Result<Vec<Topic>, String> {
        let mut statement = self.db.prepare("SELECT id FROM knowledge_topics WHERE (?1 IS NULL OR repository_id=?1) ORDER BY updated_at DESC, id").map_err(|e| e.to_string())?;
        let ids = statement
            .query_map([repository_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        ids.iter().map(|id| self.topic(id)).collect()
    }

    pub fn topic(&self, id: &str) -> Result<Topic, String> {
        let mut topic = self.db.query_row("SELECT id, repository_id, title, content, revision, owner, updated_at FROM knowledge_topics WHERE id=?1", [id], |row| Ok(Topic {
            id: row.get(0)?, repository_id: row.get(1)?, title: row.get(2)?, content: row.get(3)?, revision: row.get(4)?, owner: row.get(5)?, updated_at: row.get(6)?, stale: false, members: Vec::new(),
        })).optional().map_err(|e| e.to_string())?.ok_or("未找到主题")?;
        let mut statement = self.db.prepare("SELECT memory_id, source_revision FROM knowledge_topic_members WHERE topic_id=?1 ORDER BY memory_id").map_err(|e| e.to_string())?;
        let members = statement
            .query_map([id], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        for (memory_id, source_revision) in members {
            let record = self.read(&memory_id).ok();
            let current_revision = record.as_ref().map(|record| record.revision.clone());
            let changed = record.as_ref().map_or(true, |record| {
                record.revision != source_revision
                    || record.summary.state.forgotten()
                    || !record.summary.state.current()
            });
            topic.stale |= changed;
            topic.members.push(TopicMember {
                memory_id,
                source_revision,
                current_revision,
                title: record.map(|r| r.summary.title),
                changed,
            });
        }
        Ok(topic)
    }

    pub fn save_topic(&mut self, input: TopicInput) -> Result<Topic, String> {
        if input.title.trim().is_empty()
            || input.content.trim().is_empty()
            || input.memory_ids.is_empty()
        {
            return Err("请填写主题标题、结论并选择来源事项".into());
        }
        let id = input
            .id
            .unwrap_or_else(|| format!("TOP-{}", uuid::Uuid::new_v4().simple()));
        let existing = self
            .db
            .query_row(
                "SELECT revision, repository_id FROM knowledge_topics WHERE id=?1",
                [&id],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((revision, repository_id)) = &existing {
            if Some(*revision) != input.revision || *repository_id != input.repository_id {
                return Err("主题已变更，请刷新后重试".into());
            }
        }
        let mut seen = BTreeSet::new();
        let mut members = Vec::new();
        for memory_id in &input.memory_ids {
            if !seen.insert(memory_id.clone()) {
                continue;
            }
            let memory = self.read(memory_id)?;
            if memory.summary.repository_id != input.repository_id
                || memory.summary.state.forgotten()
                || !memory.summary.state.current()
            {
                return Err("来源事项不属于当前项目或已失效".into());
            }
            members.push((memory_id.clone(), memory.revision));
        }
        let now = chrono::Utc::now().to_rfc3339();
        let tx = self.db.transaction().map_err(|e| e.to_string())?;
        tx.execute("INSERT INTO knowledge_topics(id,repository_id,title,content,revision,owner,updated_at) VALUES(?1,?2,?3,?4,1,'manual',?5) ON CONFLICT(id) DO UPDATE SET title=excluded.title,content=excluded.content,revision=revision+1,owner='manual',updated_at=excluded.updated_at", params![id, input.repository_id, input.title.trim(), input.content.trim(), now]).map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM knowledge_topic_members WHERE topic_id=?1",
            [&id],
        )
        .map_err(|e| e.to_string())?;
        for (memory_id, revision) in members {
            tx.execute("INSERT INTO knowledge_topic_members(topic_id,memory_id,source_revision) VALUES(?1,?2,?3)", params![id, memory_id, revision]).map_err(|e| e.to_string())?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        let topic = self.topic(&id)?;
        write_topic_file(&self.root, &topic)?;
        Ok(topic)
    }

    pub fn propose_topic_draft(&mut self, input: TopicDraftInput) -> Result<TopicDraft, String> {
        if input.title.trim().is_empty()
            || input.content.trim().is_empty()
            || input.memory_ids.len() < 2
        {
            return Err("请填写主题和至少两条来源事项".into());
        }
        let ids: BTreeSet<&str> = input.memory_ids.iter().map(String::as_str).collect();
        if ids.len() != input.memory_ids.len() {
            return Err("来源事项不能重复".into());
        }
        let mut revisions = Vec::new();
        for id in &input.memory_ids {
            let memory = self.read(id)?;
            if memory.summary.repository_id != input.repository_id
                || memory.summary.state.forgotten()
                || !memory.summary.state.current()
            {
                return Err("来源事项不属于当前项目或已失效".into());
            }
            revisions.push(memory.revision);
        }
        let id = format!("DRAFT-{}", uuid::Uuid::new_v4().simple());
        self.db.execute("INSERT INTO knowledge_topic_drafts(id,repository_id,title,content,members,status,created_at) VALUES(?1,?2,?3,?4,?5,'review',?6)", params![id,input.repository_id,input.title.trim(),input.content.trim(),serde_json::to_string(&(input.memory_ids, revisions)).map_err(|e| e.to_string())?,chrono::Utc::now().to_rfc3339()]).map_err(|e| e.to_string())?;
        self.topic_draft(&id)
    }

    pub fn topic_draft(&self, id: &str) -> Result<TopicDraft, String> {
        let (id,repository_id,title,content,members,status,topic_id,created_at) = self.db.query_row("SELECT id,repository_id,title,content,members,status,topic_id,created_at FROM knowledge_topic_drafts WHERE id=?1",[id],|r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,Option<String>>(6)?,r.get::<_,String>(7)?))).optional().map_err(|e| e.to_string())?.ok_or("未找到主题草稿")?;
        let (memory_ids, source_revisions): (Vec<String>, Vec<String>) =
            serde_json::from_str(&members).map_err(|e| e.to_string())?;
        Ok(TopicDraft {
            id,
            repository_id,
            title,
            content,
            memory_ids,
            source_revisions,
            status,
            topic_id,
            created_at,
        })
    }

    pub fn topic_drafts(&self, repository_id: Option<&str>) -> Result<Vec<TopicDraft>, String> {
        let mut stmt = self.db.prepare("SELECT id FROM knowledge_topic_drafts WHERE (?1 IS NULL OR repository_id=?1) ORDER BY created_at DESC").map_err(|e| e.to_string())?;
        let ids = stmt
            .query_map([repository_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        ids.iter().map(|id| self.topic_draft(id)).collect()
    }

    pub fn apply_topic_draft(&mut self, id: &str) -> Result<Topic, String> {
        let draft = self.topic_draft(id)?;
        if let Some(topic_id) = draft.topic_id {
            return self.topic(&topic_id);
        }
        for (memory_id, revision) in draft.memory_ids.iter().zip(&draft.source_revisions) {
            if self.read(memory_id)?.revision != *revision {
                return Err("草稿来源已变更，请重新整理".into());
            }
        }
        let topic = self.save_derived_topic(TopicInput {
            id: None,
            repository_id: draft.repository_id,
            title: draft.title,
            content: draft.content,
            memory_ids: draft.memory_ids,
            revision: None,
        })?;
        self.db
            .execute(
                "UPDATE knowledge_topic_drafts SET status='applied',topic_id=?2 WHERE id=?1",
                params![id, topic.id],
            )
            .map_err(|e| e.to_string())?;
        Ok(topic)
    }

    pub fn save_derived_topic(&mut self, input: TopicInput) -> Result<Topic, String> {
        if input.id.is_some() {
            return Err("派生主题只能新建".into());
        }
        let topic = self.save_topic(input)?;
        self.db
            .execute(
                "UPDATE knowledge_topics SET owner='auto' WHERE id=?1",
                [&topic.id],
            )
            .map_err(|e| e.to_string())?;
        let topic = self.topic(&topic.id)?;
        write_topic_file(&self.root, &topic)?;
        Ok(topic)
    }

    pub fn topic_member_record(
        &self,
        topic_id: &str,
        memory_id: &str,
    ) -> Result<MemoryRecord, String> {
        let found: bool = self.db.query_row("SELECT EXISTS(SELECT 1 FROM knowledge_topic_members WHERE topic_id=?1 AND memory_id=?2)", params![topic_id, memory_id], |r| r.get(0)).map_err(|e| e.to_string())?;
        if !found {
            return Err("该事项不是主题来源".into());
        }
        self.read(memory_id)
    }

    pub fn prepare_topic_task(&mut self, topic_id: &str) -> Result<TopicTask, String> {
        let topic = self.topic(topic_id)?;
        let input = TaskInput {
            topic_revision: topic.revision,
            members: topic.members,
        };
        let serialized = serde_json::to_string(&input).map_err(|e| e.to_string())?;
        let hash = blake3::hash(serialized.as_bytes()).to_hex().to_string();
        let id = format!("TASK-{}", uuid::Uuid::new_v4().simple());
        self.db.execute("INSERT OR IGNORE INTO knowledge_topic_tasks(id,topic_id,input_hash,input,status,created_at) VALUES(?1,?2,?3,?4,'waiting',?5)", params![id, topic_id, hash, serialized, chrono::Utc::now().to_rfc3339()]).map_err(|e| e.to_string())?;
        let actual: String = self
            .db
            .query_row(
                "SELECT id FROM knowledge_topic_tasks WHERE topic_id=?1 AND input_hash=?2",
                params![topic_id, hash],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        self.topic_task(&actual)
    }

    pub fn matching_topics(
        &self,
        repository_id: &str,
        query: &str,
        memory_ids: &[String],
    ) -> Result<Vec<Topic>, String> {
        let needle = query.trim().to_lowercase();
        let ids: BTreeSet<&str> = memory_ids.iter().map(String::as_str).collect();
        Ok(self
            .topics(Some(repository_id))?
            .into_iter()
            .filter(|topic| {
                (!needle.is_empty() && topic.title.to_lowercase().contains(&needle))
                    || topic
                        .members
                        .iter()
                        .any(|member| ids.contains(member.memory_id.as_str()))
            })
            .collect())
    }

    pub fn record_topic_access(&self, id: &str) -> Result<(), String> {
        self.db.execute("INSERT INTO knowledge_topic_access(topic_id,accessed_at) VALUES(?1,?2) ON CONFLICT(topic_id) DO UPDATE SET accessed_at=excluded.accessed_at", params![id,chrono::Utc::now().to_rfc3339()]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn next_related_topic_task(
        &mut self,
        repository_id: &str,
        memory_ids: &[String],
    ) -> Result<Option<TopicTask>, String> {
        let ids: BTreeSet<&str> = memory_ids.iter().map(String::as_str).collect();
        let mut topics = self.topics(Some(repository_id))?;
        let mut access = self
            .db
            .prepare(
                "SELECT topic_id,accessed_at FROM knowledge_topic_access ORDER BY accessed_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let order = access
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        topics.sort_by_key(|topic| {
            order
                .iter()
                .position(|id| id == &topic.id)
                .unwrap_or(usize::MAX)
        });
        drop(access);
        for topic in topics {
            if topic.stale
                && topic
                    .members
                    .iter()
                    .any(|member| ids.contains(member.memory_id.as_str()))
            {
                let task = self.prepare_topic_task(&topic.id)?;
                if task.status == "waiting" {
                    return Ok(Some(task));
                }
            }
        }
        Ok(None)
    }

    pub fn topic_task(&self, id: &str) -> Result<TopicTask, String> {
        let (id, topic_id, input_hash, input, status, claimant, proposal, created_at) = self.db.query_row("SELECT id,topic_id,input_hash,input,status,claimant,proposal,created_at FROM knowledge_topic_tasks WHERE id=?1", [id], task_row).optional().map_err(|e| e.to_string())?.ok_or("未找到整理任务")?;
        let input: TaskInput = serde_json::from_str(&input).map_err(|e| e.to_string())?;
        Ok(TopicTask {
            id,
            topic_id,
            input_hash,
            topic_revision: input.topic_revision,
            members: input.members,
            status,
            claimant,
            proposal,
            created_at,
        })
    }

    pub fn topic_tasks(&self, repository_id: Option<&str>) -> Result<Vec<TopicTask>, String> {
        let mut stmt = self.db.prepare("SELECT task.id FROM knowledge_topic_tasks task JOIN knowledge_topics topic ON topic.id=task.topic_id WHERE (?1 IS NULL OR topic.repository_id=?1) ORDER BY task.created_at DESC, task.rowid DESC").map_err(|e| e.to_string())?;
        let ids = stmt
            .query_map([repository_id], |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        ids.iter().map(|id| self.topic_task(id)).collect()
    }

    pub fn has_active_topic_claims(&self) -> Result<bool, String> {
        self.db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM knowledge_topic_tasks WHERE status='claimed')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }

    pub fn claim_topic_task(
        &mut self,
        id: &str,
        claimant: &str,
        release: bool,
    ) -> Result<TopicTask, String> {
        let tx = self.db.transaction().map_err(|e| e.to_string())?;
        let changed = if release { tx.execute("UPDATE knowledge_topic_tasks SET status='waiting', claimant=NULL WHERE id=?1 AND status='claimed' AND claimant=?2", params![id, claimant]) } else { tx.execute("UPDATE knowledge_topic_tasks SET status='claimed', claimant=?2 WHERE id=?1 AND status='waiting'", params![id, claimant]) }.map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("任务状态已变化，请刷新".into());
        }
        tx.execute(
            "DELETE FROM knowledge_topic_task_claims WHERE task_id=?1",
            [id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute(
            "DELETE FROM knowledge_topic_task_turns WHERE task_id=?1",
            [id],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        self.topic_task(id)
    }

    pub fn claim_topic_task_for_turn(
        &mut self,
        id: &str,
        claimant: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Result<TopicTask, String> {
        let tx = self.db.transaction().map_err(|e| e.to_string())?;
        let claimed: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM knowledge_topic_task_turns turn JOIN knowledge_topic_tasks task ON task.id=turn.task_id WHERE turn.session_id=?1 AND turn.turn_id=?2 AND task.status<>'waiting')", params![session_id,turn_id], |r| r.get(0)).map_err(|e| e.to_string())?;
        if claimed {
            return Err("当前轮次已有整理任务".into());
        }
        let changed = tx.execute("UPDATE knowledge_topic_tasks SET status='claimed',claimant=?2 WHERE id=?1 AND status='waiting'", params![id,claimant]).map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("任务状态已变化，请刷新".into());
        }
        tx.execute(
            "DELETE FROM knowledge_topic_task_claims WHERE task_id=?1",
            [id],
        )
        .map_err(|e| e.to_string())?;
        tx.execute("INSERT OR REPLACE INTO knowledge_topic_task_turns(task_id,session_id,turn_id) VALUES(?1,?2,?3)", params![id,session_id,turn_id]).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        self.topic_task(id)
    }

    pub fn issue_topic_claim_receipt(&mut self, task_id: &str) -> Result<String, String> {
        let receipt = format!("CLAIM-{}", uuid::Uuid::new_v4().simple());
        self.db
            .execute(
                "INSERT OR REPLACE INTO knowledge_topic_task_claims(task_id,receipt) VALUES(?1,?2)",
                params![task_id, receipt],
            )
            .map_err(|e| e.to_string())?;
        Ok(receipt)
    }

    pub fn release_topic_task_receipt(&mut self, receipt: &str) -> Result<usize, String> {
        self.db.execute("UPDATE knowledge_topic_tasks SET status='waiting',claimant=NULL WHERE status='claimed' AND id=(SELECT task_id FROM knowledge_topic_task_claims WHERE receipt=?1)", [receipt]).map_err(|e| e.to_string())
    }

    pub fn release_topic_tasks_for_receipts(
        &mut self,
        receipts: &[String],
    ) -> Result<usize, String> {
        let mut released = 0;
        for receipt in receipts {
            released += self.release_topic_task_receipt(receipt)?;
        }
        Ok(released)
    }

    pub fn bind_topic_task_turn(
        &mut self,
        task_id: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Result<(), String> {
        self.db.execute("INSERT OR REPLACE INTO knowledge_topic_task_turns(task_id,session_id,turn_id) VALUES(?1,?2,?3)", params![task_id,session_id,turn_id]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn release_topic_tasks_for_turn(
        &mut self,
        session_id: &str,
        turn_id: &str,
    ) -> Result<usize, String> {
        self.db.execute("UPDATE knowledge_topic_tasks SET status='waiting',claimant=NULL WHERE status='claimed' AND id IN (SELECT task_id FROM knowledge_topic_task_turns WHERE session_id=?1 AND turn_id=?2)", params![session_id,turn_id]).map_err(|e| e.to_string())
    }

    pub fn submit_topic_task(
        &mut self,
        id: &str,
        claimant: &str,
        proposal: &str,
    ) -> Result<TopicTask, String> {
        if proposal.trim().is_empty() {
            return Err("整理结果不能为空".into());
        }
        let task = self.topic_task(id)?;
        if (task.status == "review" || task.status == "applied")
            && task.claimant.as_deref() == Some(claimant)
            && task.proposal.as_deref() == Some(proposal)
        {
            return Ok(task);
        }
        if task.status != "claimed" || task.claimant.as_deref() != Some(claimant) {
            return Err("任务未由当前助手领取".into());
        }
        let topic = match self.validate_topic_task(&task) {
            Ok(topic) => topic,
            Err(error) => {
                self.db
                    .execute(
                        "UPDATE knowledge_topic_tasks SET proposal=?2 WHERE id=?1",
                        params![id, proposal],
                    )
                    .map_err(|e| e.to_string())?;
                return Err(error);
            }
        };
        self.db
            .execute(
                "UPDATE knowledge_topic_tasks SET status='review',proposal=?2 WHERE id=?1",
                params![id, proposal],
            )
            .map_err(|e| e.to_string())?;
        if topic.owner == "auto" {
            self.apply_topic_task(id)?;
        }
        self.topic_task(id)
    }

    fn validate_topic_task(&mut self, task: &TopicTask) -> Result<Topic, String> {
        let topic = self.topic(&task.topic_id)?;
        if topic.revision != task.topic_revision
            || topic.members.len() != task.members.len()
            || topic.members.iter().zip(&task.members).any(|(a, b)| {
                a.memory_id != b.memory_id
                    || a.current_revision != b.current_revision
                    || a.changed != b.changed
            })
        {
            self.db
                .execute(
                    "UPDATE knowledge_topic_tasks SET status='conflict' WHERE id=?1",
                    [&task.id],
                )
                .map_err(|e| e.to_string())?;
            return Err("主题或来源已变更，请刷新整理任务".into());
        }
        Ok(topic)
    }

    pub fn apply_topic_task(&mut self, id: &str) -> Result<Topic, String> {
        let task = self.topic_task(id)?;
        if task.status == "applied" {
            return self.topic(&task.topic_id);
        }
        if task.status != "review" {
            return Err("任务尚未提交审阅".into());
        }
        let topic = self.validate_topic_task(&task)?;
        let proposal = task.proposal.ok_or("整理结果为空")?;
        let members = task.members.iter().map(|m| m.memory_id.clone()).collect();
        let derived = topic.owner == "auto";
        let mut updated = self.save_topic(TopicInput {
            id: Some(topic.id),
            repository_id: topic.repository_id,
            title: topic.title,
            content: proposal,
            memory_ids: members,
            revision: Some(topic.revision),
        })?;
        if derived {
            self.db
                .execute(
                    "UPDATE knowledge_topics SET owner='auto' WHERE id=?1",
                    [&updated.id],
                )
                .map_err(|e| e.to_string())?;
            updated = self.topic(&updated.id)?;
            write_topic_file(&self.root, &updated)?;
        }
        self.db
            .execute(
                "UPDATE knowledge_topic_tasks SET status='applied' WHERE id=?1",
                [id],
            )
            .map_err(|e| e.to_string())?;
        Ok(updated)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactContext {
    pub text: String,
    pub estimated_tokens: usize,
    pub max_chars: usize,
    pub truncated: bool,
}

impl Vault {
    pub fn compact_context_for_query(
        &self,
        repository_id: &str,
        query: &str,
        memories: &[super::MemorySummary],
        max_chars: usize,
    ) -> Result<CompactContext, String> {
        self.compact_project_context(&[repository_id], query, memories, max_chars)
    }

    pub(crate) fn compact_project_context(
        &self,
        repositories: &[&str],
        query: &str,
        memories: &[super::MemorySummary],
        max_chars: usize,
    ) -> Result<CompactContext, String> {
        let mut seen_memories = BTreeSet::new();
        let mut active = memories
            .iter()
            .filter(|m| {
                !m.state.forgotten() && m.state.current() && seen_memories.insert(m.id.as_str())
            })
            .collect::<Vec<_>>();
        if query.trim().is_empty() {
            active.sort_by(|a, b| b.state.priority.cmp(&a.state.priority));
        } else {
            active.sort_by_key(|m| usize::from(m.state.priority != super::Priority::Core));
        }
        let ids = active.iter().map(|m| m.id.clone()).collect::<Vec<_>>();
        let mut lines = Vec::new();
        let mut used = 0;
        let mut truncated = false;
        let mut push_line = |line: String| {
            let len = line.chars().count() + usize::from(!lines.is_empty());
            if used + len > max_chars {
                truncated = true;
            } else {
                used += len;
                lines.push(line);
            }
        };
        for memory in &active {
            push_line(format!(
                "[{}] {}：{}",
                memory.id, memory.title, memory.summary
            ));
        }
        let mut seen_topics = BTreeSet::new();
        let mut topics = Vec::new();
        for id in repositories {
            topics.extend(self.matching_topics(id, query, &ids)?);
        }
        for topic in topics {
            if !seen_topics.insert(topic.id.clone()) {
                continue;
            }
            push_line(format!(
                "[{}] {}{}",
                topic.id,
                topic.title,
                if topic.stale {
                    "（来源已变更，主题待更新；仅作索引）"
                } else {
                    "（主题入口）"
                }
            ));
        }
        let text = lines.join("\n");
        Ok(CompactContext {
            estimated_tokens: (text.chars().count() + 2) / 3,
            text,
            max_chars,
            truncated,
        })
    }

    pub fn compact_context(
        &self,
        repository_id: &str,
        memories: &[super::MemorySummary],
        max_chars: usize,
    ) -> Result<CompactContext, String> {
        self.compact_context_for_query(repository_id, "", memories, max_chars)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{MemoryInput, RepositoryInput};

    #[test]
    fn topics_track_revisions_review_and_rebuild() {
        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "topic test".into(),
                remote: "https://github.com/example/topic-test".into(),
            })
            .unwrap();
        let input = |title: &str| MemoryInput {
            id: None,
            repository_id: repo.id.clone(),
            title: title.into(),
            kind: "决策".into(),
            tags: vec![],
            markdown: "## 结论\n原始结论".into(),
            related_ids: vec![],
            revision: None,
            source: None,
        };
        let first = vault.save(input("第一条")).unwrap();
        let second = vault.save(input("第二条")).unwrap();
        let create = |id: &str| TopicInput {
            id: None,
            repository_id: repo.id.clone(),
            title: "主题".into(),
            content: "旧结论".into(),
            memory_ids: vec![id.into()],
            revision: None,
        };
        let first_topic = vault.save_topic(create(&first.summary.id)).unwrap();
        let other_topic = vault.save_topic(create(&second.summary.id)).unwrap();
        let derived = vault
            .save_derived_topic(create(&second.summary.id))
            .unwrap();
        let derived_task = vault.prepare_topic_task(&derived.id).unwrap();
        vault
            .claim_topic_task(&derived_task.id, "codex", false)
            .unwrap();
        let result = vault
            .submit_topic_task(&derived_task.id, "codex", "自动更新")
            .unwrap();
        assert_eq!(result.status, "applied");
        assert_eq!(vault.topic(&derived.id).unwrap().owner, "auto");

        let mut edited = input("第一条");
        edited.id = Some(first.summary.id.clone());
        edited.revision = Some(first.revision);
        edited.markdown = "## 结论\n新结论".into();
        vault.save(edited).unwrap();
        assert!(vault.topic(&first_topic.id).unwrap().stale);
        assert!(!vault.topic(&other_topic.id).unwrap().stale);
        let first_summary = vault.read(&first.summary.id).unwrap().summary;
        let stale_context = vault
            .compact_context(&repo.id, &[first_summary.clone()], 500)
            .unwrap();
        assert!(stale_context.text.contains("主题待更新"));
        assert!(!stale_context.text.contains("旧结论"));
        for budget in 0..100 {
            let result = vault
                .compact_context(&repo.id, &[first_summary.clone()], budget)
                .unwrap();
            assert!(result.text.chars().count() <= budget);
            for line in result.text.lines() {
                assert!(line.contains(']'));
            }
        }

        let task = vault.prepare_topic_task(&first_topic.id).unwrap();
        assert_eq!(
            task.id,
            vault.prepare_topic_task(&first_topic.id).unwrap().id
        );
        vault.claim_topic_task(&task.id, "codex", false).unwrap();
        vault
            .bind_topic_task_turn(&task.id, "session", "turn")
            .unwrap();
        assert_eq!(
            vault
                .release_topic_tasks_for_turn("session", "other")
                .unwrap(),
            0
        );
        assert_eq!(
            vault
                .release_topic_tasks_for_turn("session", "turn")
                .unwrap(),
            1
        );
        vault.claim_topic_task(&task.id, "codex", false).unwrap();
        let old_receipt = vault.issue_topic_claim_receipt(&task.id).unwrap();
        assert_eq!(vault.release_topic_task_receipt(&old_receipt).unwrap(), 1);
        vault.claim_topic_task(&task.id, "codex", false).unwrap();
        let current_receipt = vault.issue_topic_claim_receipt(&task.id).unwrap();
        assert_eq!(vault.release_topic_task_receipt(&old_receipt).unwrap(), 0);
        assert_eq!(
            vault.release_topic_task_receipt(&current_receipt).unwrap(),
            1
        );
        vault.claim_topic_task(&task.id, "codex", false).unwrap();
        vault
            .submit_topic_task(&task.id, "codex", "新主题结论")
            .unwrap();
        let updated = vault.apply_topic_task(&task.id).unwrap();
        assert!(!updated.stale);
        assert_eq!(updated.content, "新主题结论");
        assert_eq!(
            vault.apply_topic_task(&task.id).unwrap().revision,
            updated.revision
        );
        let conflict = vault.prepare_topic_task(&updated.id).unwrap();
        vault
            .claim_topic_task(&conflict.id, "harness", false)
            .unwrap();
        vault
            .submit_topic_task(&conflict.id, "harness", "助手建议")
            .unwrap();
        let manual = vault
            .save_topic(TopicInput {
                id: Some(updated.id.clone()),
                repository_id: repo.id.clone(),
                title: updated.title.clone(),
                content: "人工修改".into(),
                memory_ids: vec![first.summary.id.clone()],
                revision: Some(updated.revision),
            })
            .unwrap();
        assert!(vault.apply_topic_task(&conflict.id).is_err());
        assert_eq!(vault.topic(&manual.id).unwrap().content, "人工修改");

        let context = vault
            .compact_context(&repo.id, &[second.summary], 60)
            .unwrap();
        assert!(context.text.chars().count() <= 60);
        drop(vault);
        let db = Connection::open(root.path().join(".aimemory/index.sqlite")).unwrap();
        db.execute_batch("DELETE FROM knowledge_topic_members; DELETE FROM knowledge_topics;")
            .unwrap();
        drop(db);
        let reopened = Vault::open(root.path()).unwrap();
        assert_eq!(reopened.topic(&first_topic.id).unwrap().content, "人工修改");
    }
    #[test]
    fn draft_requires_review_and_checks_source_revision() {
        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "draft".into(),
                remote: "https://github.com/example/draft".into(),
            })
            .unwrap();
        let make = |title: &str| MemoryInput {
            id: None,
            repository_id: repo.id.clone(),
            title: title.into(),
            kind: "决策".into(),
            tags: vec![],
            markdown: "## 结论\n原始结论".into(),
            related_ids: vec![],
            revision: None,
            source: None,
        };
        let first = vault.save(make("第一条")).unwrap();
        let second = vault.save(make("第二条")).unwrap();
        let draft = || TopicDraftInput {
            repository_id: repo.id.clone(),
            title: "合并主题".into(),
            content: "草稿结论".into(),
            memory_ids: vec![first.summary.id.clone(), second.summary.id.clone()],
        };
        let pending = vault.propose_topic_draft(draft()).unwrap();
        assert_eq!(pending.status, "review");
        assert!(vault.topics(Some(&repo.id)).unwrap().is_empty());
        let mut edit = make("第一条");
        edit.id = Some(first.summary.id.clone());
        edit.revision = Some(first.revision);
        edit.markdown = "## 结论\n新结论".into();
        vault.save(edit).unwrap();
        assert!(vault.apply_topic_draft(&pending.id).is_err());
        let pending = vault.propose_topic_draft(draft()).unwrap();
        let topic = vault.apply_topic_draft(&pending.id).unwrap();
        assert_eq!(topic.owner, "auto");
        assert_eq!(vault.apply_topic_draft(&pending.id).unwrap().id, topic.id);
    }

    #[test]
    fn topic_refresh_reads_bom_and_crlf_markdown() {
        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let file = root.path().join(".aimemory/topics/crlf.md");
        let text = "---\nid: TOP-crlf\nrepository_id: repo\ntitle: 跨平台主题\nrevision: 1\nowner: manual\nupdated_at: '2026-12-03'\nmembers: []\n---\n主题正文\n";
        for (bom, crlf) in [(false, false), (true, false), (false, true), (true, true)] {
            let content = if crlf {
                text.replace('\n', "\r\n")
            } else {
                text.to_string()
            };
            fs::write(
                &file,
                format!("{}{}", if bom { "\u{feff}" } else { "" }, content),
            )
            .unwrap();
            vault.refresh().unwrap();
            assert_eq!(vault.topic("TOP-crlf").unwrap().content, "主题正文");
        }
    }

    #[test]
    fn malformed_topic_file_reports_warning_and_vault_still_opens_and_refreshes() {
        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "broken-topic".into(),
                remote: "https://github.com/example/broken-topic".into(),
            })
            .unwrap();
        let memory = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "正常事项".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\n依然可用".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        let valid_topic = vault
            .save_topic(TopicInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "有效主题".into(),
                content: "有效主题结论".into(),
                memory_ids: vec![memory.summary.id.clone()],
                revision: None,
            })
            .unwrap();
        let broken_path = root.path().join(".aimemory/topics/broken.md");
        fs::write(&broken_path, "---\ntitle: [broken\n---\n坏内容\n").unwrap();
        drop(vault);

        let mut reopened = Vault::open(root.path()).unwrap();
        let workspace = reopened.workspace().unwrap();
        assert_eq!(workspace.warnings.len(), 1);
        assert!(workspace.warnings[0].contains("broken.md"));
        assert_eq!(reopened.topic(&valid_topic.id).unwrap().title, "有效主题");
        assert_eq!(
            reopened.search(Some(&repo.id), "正常事项").unwrap().len(),
            1
        );

        fs::remove_file(&broken_path).unwrap();
        reopened.refresh().unwrap();
        assert!(reopened.workspace().unwrap().warnings.is_empty());
        assert_eq!(reopened.topic(&valid_topic.id).unwrap().title, "有效主题");
    }

    #[test]
    fn refresh_and_rebuild_sync_topic_markdown_and_preserve_tasks_and_drafts() {
        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "sync-topic".into(),
                remote: "https://github.com/example/sync-topic".into(),
            })
            .unwrap();
        let make = |title: &str| MemoryInput {
            id: None,
            repository_id: repo.id.clone(),
            title: title.into(),
            kind: "决策".into(),
            tags: vec![],
            markdown: "## 结论\n原始结论".into(),
            related_ids: vec![],
            revision: None,
            source: None,
        };
        let first = vault.save(make("事项一")).unwrap();
        let second = vault.save(make("事项二")).unwrap();
        let manual = vault
            .save_topic(TopicInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "同步主题".into(),
                content: "初始主题结论".into(),
                memory_ids: vec![first.summary.id.clone()],
                revision: None,
            })
            .unwrap();
        let task = vault.prepare_topic_task(&manual.id).unwrap();
        vault.claim_topic_task(&task.id, "codex", false).unwrap();
        vault
            .submit_topic_task(&task.id, "codex", "待审阅建议")
            .unwrap();
        let draft = vault
            .propose_topic_draft(TopicDraftInput {
                repository_id: repo.id.clone(),
                title: "待审阅草稿".into(),
                content: "草稿内容".into(),
                memory_ids: vec![first.summary.id.clone(), second.summary.id.clone()],
            })
            .unwrap();

        let topic_path = root
            .path()
            .join(".aimemory/topics")
            .join(format!("{}.md", manual.id));
        let original_md = fs::read_to_string(&topic_path).unwrap();
        let edited_md = original_md
            .replace("title: 同步主题", "title: 外部修改主题")
            .replace("初始主题结论", "外部编辑后的主题正文")
            .replace(&first.summary.id, &second.summary.id)
            .replace(&first.revision, &second.revision);
        fs::write(&topic_path, &edited_md).unwrap();

        vault.refresh().unwrap();
        let after_edit = vault.topic(&manual.id).unwrap();
        assert_eq!(after_edit.title, "外部修改主题");
        assert_eq!(after_edit.content, "外部编辑后的主题正文");
        assert_eq!(after_edit.members.len(), 1);
        assert_eq!(after_edit.members[0].memory_id, second.summary.id);
        assert!(!after_edit.stale);
        assert_eq!(vault.topic_task(&task.id).unwrap().status, "review");
        assert_eq!(vault.topic_draft(&draft.id).unwrap().status, "review");

        fs::remove_file(&topic_path).unwrap();
        vault.refresh().unwrap();
        assert!(vault.topic(&manual.id).is_err());
        assert!(vault.topics(Some(&repo.id)).unwrap().is_empty());

        fs::write(&topic_path, &edited_md).unwrap();
        vault.refresh().unwrap();
        assert_eq!(vault.topic(&manual.id).unwrap().title, "外部修改主题");
        assert_eq!(vault.topic_tasks(Some(&repo.id)).unwrap().len(), 1);
        assert_eq!(vault.topic_draft(&draft.id).unwrap().title, "待审阅草稿");

        vault.rebuild().unwrap();
        let after_rebuild = vault.topic(&manual.id).unwrap();
        assert_eq!(after_rebuild.content, "外部编辑后的主题正文");
        assert_eq!(after_rebuild.members[0].memory_id, second.summary.id);
        assert_eq!(
            vault.topic_task(&task.id).unwrap().proposal.as_deref(),
            Some("待审阅建议")
        );
        assert_eq!(vault.topic_draft(&draft.id).unwrap().status, "review");
    }

    #[test]
    fn manual_protection_survives_topic_and_memory_refresh_and_rebuild() {
        use crate::model_api::{ArchivePriority, ConclusionChange, ExtractedMemory};
        use crate::storage::{ArchiveSource, MemoryStateChange, Priority};

        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "manual-protect".into(),
                remote: "https://github.com/example/manual-protect".into(),
            })
            .unwrap();
        let source = ArchiveSource {
            completed_at: Some("2026-12-03T10:00:00Z".into()),
            client: None,
            source_id: "codex:protect:1".into(),
            session_id: "protect".into(),
            turn_id: "1".into(),
            input_truncated: false,
            message_role: Some("user".into()),
        };
        let core = vault
            .save_archive(
                "MEM-core-protect",
                MemoryInput {
                    id: None,
                    repository_id: repo.id.clone(),
                    title: "轮询核心约定".into(),
                    kind: "规范".into(),
                    tags: vec![],
                    markdown: "## 结论\n轮询固定两秒。\n\n## 原文依据\n> 轮询固定两秒。\n".into(),
                    related_ids: vec![],
                    revision: None,
                    source: None,
                },
                &source,
                &[],
                Some(&ExtractedMemory {
                    priority: Some(ArchivePriority::Normal),
                    ..Default::default()
                }),
            )
            .unwrap();
        let core = vault
            .change_state(
                &core.summary.id,
                &core.revision,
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
                markdown: "## 结论\n遗忘轮询旧结论".into(),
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
        let withdrawn = vault
            .save_archive(
                "MEM-withdrawn-protect",
                MemoryInput {
                    id: None,
                    repository_id: repo.id.clone(),
                    title: "已撤销轮询".into(),
                    kind: "决策".into(),
                    tags: vec![],
                    markdown: "## 结论\n初始轮询。\n\n## 原文依据\n> 初始轮询。\n".into(),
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
                    summary: "已撤销轮询结论".into(),
                    evidence: "初始轮询。".into(),
                    conclusion_change: Some(ConclusionChange::Withdrawn),
                    ..Default::default()
                },
                &ArchiveSource {
                    source_id: "codex:protect:2".into(),
                    turn_id: "2".into(),
                    ..source
                },
                None,
            )
            .unwrap();

        let manual_topic = vault
            .save_topic(TopicInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "人工主题".into(),
                content: "人工锁定结论".into(),
                memory_ids: vec![core.summary.id.clone()],
                revision: None,
            })
            .unwrap();
        let task = vault.prepare_topic_task(&manual_topic.id).unwrap();
        vault.claim_topic_task(&task.id, "codex", false).unwrap();
        let submitted = vault
            .submit_topic_task(&task.id, "codex", "助手提议")
            .unwrap();
        assert_eq!(submitted.status, "review");
        assert_eq!(
            vault.topic(&manual_topic.id).unwrap().content,
            "人工锁定结论"
        );

        vault
            .save_topic(TopicInput {
                id: Some(manual_topic.id.clone()),
                repository_id: repo.id.clone(),
                title: "人工主题".into(),
                content: "人工二次修订".into(),
                memory_ids: vec![core.summary.id.clone()],
                revision: Some(manual_topic.revision),
            })
            .unwrap();

        vault.refresh().unwrap();
        vault.rebuild().unwrap();
        let reloaded_core = vault.read(&core.summary.id).unwrap();
        assert_eq!(reloaded_core.summary.state.priority, Priority::Core);
        assert_eq!(vault.topic(&manual_topic.id).unwrap().owner, "manual");
        assert_eq!(
            vault.topic(&manual_topic.id).unwrap().content,
            "人工二次修订"
        );
        assert!(vault.apply_topic_task(&task.id).is_err());
        assert_eq!(vault.topic_task(&task.id).unwrap().status, "conflict");
        assert!(vault
            .read(&forgotten.summary.id)
            .unwrap()
            .summary
            .state
            .forgotten());
        assert!(!vault
            .read(&withdrawn.summary.id)
            .unwrap()
            .summary
            .state
            .current());
    }

    #[test]
    fn compact_context_filters_states_prioritizes_relevant_core_and_handles_no_topics() {
        use crate::model_api::{ConclusionChange, ExtractedMemory};
        use crate::storage::{
            ArchiveSource, ConclusionState, MemoryScope, MemoryStateChange, Priority,
            ReconcileSelection,
        };

        let root = tempfile::tempdir().unwrap();
        let mut vault = Vault::open(root.path()).unwrap();
        let repo = vault
            .add_repository(RepositoryInput {
                name: "context-budget".into(),
                remote: "https://github.com/example/context-budget".into(),
            })
            .unwrap();
        let source = ArchiveSource {
            completed_at: Some("2026-12-03T10:00:00Z".into()),
            client: None,
            source_id: "codex:ctx:1".into(),
            session_id: "ctx".into(),
            turn_id: "1".into(),
            input_truncated: false,
            message_role: Some("user".into()),
        };

        let relevant_core = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "轮询核心规范".into(),
                kind: "规范".into(),
                tags: vec![],
                markdown: "## 结论\n轮询必须每两秒检查终态。".into(),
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
                title: "数据库备份规范".into(),
                kind: "规范".into(),
                tags: vec![],
                markdown: "## 结论\n上线前先做冷备份。".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        vault
            .change_state(
                &unrelated_core.summary.id,
                &unrelated_core.revision,
                MemoryStateChange::SetPriority {
                    priority: Priority::Core,
                },
            )
            .unwrap();

        let relevant_normal = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "轮询重试".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\n轮询失败后退避重试，避免瞬时抖动导致误报。".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();

        let forgotten = vault
            .save(MemoryInput {
                id: None,
                repository_id: repo.id.clone(),
                title: "已遗忘轮询".into(),
                kind: "决策".into(),
                tags: vec![],
                markdown: "## 结论\nFORGOTTEN_POLL_TEXT".into(),
                related_ids: vec![],
                revision: None,
                source: None,
            })
            .unwrap();
        let forgotten = vault
            .change_state(
                &forgotten.summary.id,
                &forgotten.revision,
                MemoryStateChange::Forget,
            )
            .unwrap();

        let old_superseded = vault
            .save_archive(
                "MEM-old-sup",
                MemoryInput {
                    id: None,
                    repository_id: repo.id.clone(),
                    title: "旧轮询方案".into(),
                    kind: "决策".into(),
                    tags: vec![],
                    markdown:
                        "## 结论\nSUPERSEDED_POLL_TEXT。\n\n## 原文依据\n> SUPERSEDED_POLL_TEXT。\n"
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
                previous_id: old_superseded.summary.id.clone(),
                current_id: relevant_normal.summary.id.clone(),
                previous_revision: old_superseded.revision.clone(),
                current_revision: relevant_normal.revision.clone(),
            }])
            .unwrap();
        let old_superseded = vault.read(&old_superseded.summary.id).unwrap();
        assert_eq!(
            old_superseded.summary.state.conclusion_state,
            ConclusionState::Superseded
        );

        let withdrawn = vault
            .save_archive(
                "MEM-withdrawn-ctx",
                MemoryInput {
                    id: None,
                    repository_id: repo.id.clone(),
                    title: "已撤销轮询".into(),
                    kind: "决策".into(),
                    tags: vec![],
                    markdown:
                        "## 结论\nWITHDRAWN_POLL_TEXT。\n\n## 原文依据\n> WITHDRAWN_POLL_TEXT。\n"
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
        let withdrawn = vault
            .extend_archive(
                &withdrawn.summary.id,
                &repo.id,
                &ExtractedMemory {
                    summary: "WITHDRAWN_POLL_TEXT".into(),
                    evidence: "WITHDRAWN_POLL_TEXT。".into(),
                    conclusion_change: Some(ConclusionChange::Withdrawn),
                    ..Default::default()
                },
                &ArchiveSource {
                    source_id: "codex:ctx:2".into(),
                    turn_id: "2".into(),
                    ..source
                },
                None,
            )
            .unwrap();

        // No topics yet: pass mixed states & duplicate normal; only active current remain, Core first.
        let mixed = vec![
            forgotten.summary.clone(),
            old_superseded.summary.clone(),
            withdrawn.summary.clone(),
            relevant_normal.summary.clone(),
            relevant_normal.summary.clone(),
            relevant_core.summary.clone(),
        ];
        let core_line_len = format!(
            "[{}] {}：{}",
            relevant_core.summary.id, relevant_core.summary.title, relevant_core.summary.summary
        )
        .chars()
        .count();
        let no_topic_ctx = vault
            .compact_context_for_query(&repo.id, "轮询", &mixed, core_line_len + 5)
            .unwrap();
        assert!(no_topic_ctx.text.contains(&relevant_core.summary.id));
        assert!(!no_topic_ctx.text.contains(&relevant_normal.summary.id));
        assert!(!no_topic_ctx.text.contains("FORGOTTEN_POLL_TEXT"));
        assert!(!no_topic_ctx.text.contains("SUPERSEDED_POLL_TEXT"));
        assert!(!no_topic_ctx.text.contains("WITHDRAWN_POLL_TEXT"));
        assert!(!no_topic_ctx.text.contains(&unrelated_core.summary.id));
        assert!(no_topic_ctx.truncated);

        // Search via Current scope also excludes unrelated Core and invalid states.
        let current_hits = vault
            .search_in(Some(&repo.id), "轮询", Some(MemoryScope::Current))
            .unwrap();
        let full_ctx = vault
            .compact_context_for_query(&repo.id, "轮询", &current_hits, 2000)
            .unwrap();
        assert!(full_ctx.text.contains(&relevant_core.summary.id));
        assert!(full_ctx.text.contains(&relevant_normal.summary.id));
        assert!(!full_ctx.text.contains(&unrelated_core.summary.id));
        assert!(!full_ctx.text.contains(&forgotten.summary.id));
        assert!(!full_ctx.text.contains(&old_superseded.summary.id));
        assert!(!full_ctx.text.contains(&withdrawn.summary.id));
        assert_eq!(full_ctx.text.matches(&relevant_core.summary.id).count(), 1);
    }
}
