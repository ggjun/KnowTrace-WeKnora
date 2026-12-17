use super::{
    history::{self, Batch, Item},
    AppState, HISTORY_WRITE,
};
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tauri::State;
use uuid::Uuid;

const RETENTION: TimeDelta = TimeDelta::days(7);

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum RecycleReason {
    Delete,
    Merge,
    Expand,
    Focus,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RecycledItem {
    id: Uuid,
    reason: RecycleReason,
    recycled_at: DateTime<Utc>,
    item: Item,
}

impl RecycledItem {
    pub(super) fn new(item: Item, reason: RecycleReason, now: DateTime<Utc>) -> Self {
        Self {
            id: Uuid::new_v4(),
            reason,
            recycled_at: now,
            item,
        }
    }

    fn expires_at(&self) -> DateTime<Utc> {
        self.recycled_at + RETENTION
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RecycledSummary {
    id: Uuid,
    batch_id: String,
    title: String,
    kind: String,
    reason: RecycleReason,
    recycled_at: DateTime<Utc>,
    expires_at: DateTime<Utc>,
}

fn list(root: &Path, now: DateTime<Utc>) -> Result<Vec<RecycledSummary>, String> {
    let mut items = Vec::new();
    for id in history::batch_ids(root)? {
        // 单个损坏的旧批次可在转换记录中查看，不影响其他批次的还原。
        let Ok(batch) = Batch::load(root, &id) else {
            continue;
        };
        for entry in batch.recycled {
            let expires_at = entry.expires_at();
            if expires_at > now {
                items.push(RecycledSummary {
                    id: entry.id,
                    batch_id: id.clone(),
                    title: entry.item.draft.title,
                    kind: entry.item.draft.kind,
                    reason: entry.reason,
                    recycled_at: entry.recycled_at,
                    expires_at,
                });
            }
        }
    }
    items.sort_by_key(|item| std::cmp::Reverse(item.recycled_at));
    Ok(items)
}

/// 同批勾选的资料一次性还原，保留正文、来源和推送回执。
fn restore(root: &Path, batch_id: &str, ids: &[Uuid], now: DateTime<Utc>) -> Result<Batch, String> {
    let mut batch =
        Batch::load(root, batch_id).map_err(|error| format!("无法还原所选知识，{error}"))?;
    let selected: HashSet<_> = ids.iter().copied().collect();
    let available = batch
        .recycled
        .iter()
        .filter(|entry| selected.contains(&entry.id) && entry.expires_at() > now)
        .count();
    if available == 0 || available != selected.len() {
        return Err("所选知识已过期或已还原，请重新勾选".into());
    }
    let mut kept = Vec::with_capacity(batch.recycled.len() - available);
    for entry in batch.recycled {
        if selected.contains(&entry.id) {
            batch.items.push(entry.item);
        } else {
            kept.push(entry);
        }
    }
    batch.recycled = kept;
    batch.save(root)?;
    Ok(batch)
}

/// 清除匹配的回收条目，保留同批的现用资料和相应推送回执。
fn purge_batch(
    root: &Path,
    mut batch: Batch,
    matches: impl Fn(&RecycledItem) -> bool,
) -> Result<usize, String> {
    let previous = batch.recycled.len();
    batch.recycled.retain(|entry| !matches(entry));
    let removed = previous - batch.recycled.len();
    if removed == 0 {
        return Ok(0);
    }
    if batch.recycled.is_empty() && batch.items.is_empty() && batch.error.is_none() {
        fs::remove_file(Batch::path(root, &batch.id)?)
            .map_err(|error| format!("无法清理知识文件：{error}"))?;
    } else {
        batch.save(root)?;
    }
    Ok(removed)
}

fn purge_expired(root: &Path, now: DateTime<Utc>) -> Result<(), String> {
    for id in history::batch_ids(root)? {
        let Ok(batch) = Batch::load(root, &id) else {
            continue;
        };
        if batch.recycled.iter().any(|entry| entry.expires_at() <= now) {
            // 加锁后重读，防止清理覆盖刚完成的还原、加工或回执写入。
            let _guard = HISTORY_WRITE.blocking_lock();
            if let Ok(current) = Batch::load(root, &id) {
                if let Err(error) = purge_batch(root, current, |entry| entry.expires_at() <= now) {
                    eprintln!("知识回收站清理失败：{error}");
                }
            }
        }
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(tag = "scope", rename_all = "camelCase")]
pub(crate) enum RecycleRemoval {
    Selected {
        batches: BTreeMap<String, HashSet<Uuid>>,
    },
    All,
}

#[derive(Default, Serialize)]
pub(crate) struct RemovalResult {
    removed: usize,
    failures: Vec<String>,
}

/// 每批独立落盘，某个批次清理失败时返回其错误及已成功清理的数量。
fn remove_recycled(root: &Path, request: RecycleRemoval) -> Result<RemovalResult, String> {
    let cutoff = Utc::now();
    let targets: Vec<_> = match request {
        RecycleRemoval::Selected { batches } => batches
            .into_iter()
            .filter(|(_, ids)| !ids.is_empty())
            .map(|(id, ids)| (id, Some(ids)))
            .collect(),
        RecycleRemoval::All => history::batch_ids(root)?
            .into_iter()
            .map(|id| (id, None))
            .collect(),
    };
    let mut report = RemovalResult::default();
    for (id, selected) in targets {
        let _guard = HISTORY_WRITE.blocking_lock();
        let outcome = (|| {
            let path = Batch::path(root, &id)?;
            if !path
                .try_exists()
                .map_err(|error| format!("无法读取知识文件：{error}"))?
            {
                // 定时清理可能已移除该文件，重复删除无需再写入。
                return Ok(0);
            }
            let batch = Batch::load(root, &id)?;
            purge_batch(root, batch, |entry| match &selected {
                Some(ids) => ids.contains(&entry.id),
                None => entry.recycled_at <= cutoff,
            })
        })();
        match outcome {
            Ok(count) => report.removed += count,
            Err(error) => report.failures.push(error),
        }
    }
    Ok(report)
}

/// 启动时补清理离线期间到期的资料，运行期间每小时检查一次。
pub(crate) fn start_cleanup(root: PathBuf) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let root = root.clone();
            match tauri::async_runtime::spawn_blocking(move || purge_expired(&root, Utc::now()))
                .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => eprintln!("知识回收站扫描失败：{error}"),
                Err(error) => eprintln!("知识回收站清理任务中断：{error}"),
            }
        }
    });
}

#[tauri::command]
pub(crate) async fn weknora_recycle_list(
    state: State<'_, AppState>,
) -> Result<Vec<RecycledSummary>, String> {
    let root = state.data_directory.clone();
    tauri::async_runtime::spawn_blocking(move || list(&root, Utc::now()))
        .await
        .map_err(|_| "读取知识回收站的任务中断")?
}

#[tauri::command]
pub(crate) async fn weknora_recycle_restore(
    batch_id: String,
    ids: Vec<Uuid>,
    state: State<'_, AppState>,
) -> Result<Batch, String> {
    let _guard = HISTORY_WRITE.lock().await;
    restore(&state.data_directory, &batch_id, &ids, Utc::now())
}

#[tauri::command]
pub(crate) async fn weknora_recycle_remove(
    request: RecycleRemoval,
    state: State<'_, AppState>,
) -> Result<RemovalResult, String> {
    let root = state.data_directory.clone();
    tauri::async_runtime::spawn_blocking(move || remove_recycled(&root, request))
        .await
        .map_err(|_| "清理知识回收站的任务中断")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weknora::{history::Upload, Document, Draft};

    fn item(title: &str) -> Item {
        Item {
            draft: Draft {
                title: title.into(),
                markdown: format!("# {title}\n\n可还原的正文"),
                kind: "检查记录".into(),
                source_ids: vec!["session-a".into()],
            },
            upload: Some(Upload {
                base_url: "http://127.0.0.1:18081".into(),
                knowledge_base_id: "test".into(),
                name: "测试知识库".into(),
                attempted_at: Utc::now().to_rfc3339(),
                document: Some(Document {
                    id: "saved-doc".into(),
                    knowledge_base_id: "test".into(),
                    parse_status: "completed".into(),
                }),
                error: None,
            }),
        }
    }

    #[test]
    fn restores_selected_items_and_purges_at_the_seven_day_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let now = Utc::now();
        let boundary = now - RETENTION;
        let mut batch = Batch::new(Vec::new());
        let old = RecycledItem::new(item("到期原稿"), RecycleReason::Delete, boundary);
        let current = RecycledItem::new(item("可还原原稿"), RecycleReason::Merge, now);
        let (old_id, current_id) = (old.id, current.id);
        batch.recycled.extend([old, current]);
        batch.save(root).unwrap();
        let rows = list(root, now).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].expires_at, now + RETENTION);
        assert!(matches!(rows[0].reason, RecycleReason::Merge));
        assert!(restore(root, &batch.id, &[old_id, current_id], now).is_err());
        let restored = restore(root, &batch.id, &[current_id], now).unwrap();
        assert_eq!(restored.items[0].draft.source_ids, ["session-a"]);
        assert!(restored.items[0].draft.markdown.contains("可还原的正文"));
        assert_eq!(
            restored.items[0]
                .upload
                .as_ref()
                .unwrap()
                .document
                .as_ref()
                .unwrap()
                .id,
            "saved-doc"
        );
        assert_eq!(history::list(root).unwrap().len(), 1);
        assert!(restore(root, &batch.id, &[current_id], now).is_err());

        let mut trash_only = Batch::new(Vec::new());
        trash_only.recycled.push(RecycledItem::new(
            item("待清理原稿"),
            RecycleReason::Focus,
            boundary,
        ));
        trash_only.save(root).unwrap();
        purge_expired(root, now).unwrap();
        assert!(Batch::load(root, &batch.id).unwrap().recycled.is_empty());
        assert!(!Batch::path(root, &trash_only.id).unwrap().exists());
    }

    #[test]
    fn manual_removal_rewrites_or_unlinks_only_recycled_records() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let now = Utc::now();
        let mut batch = Batch::new(Vec::new());
        batch.items.push(item("现用资料"));
        let first = RecycledItem::new(item("只删除这一份"), RecycleReason::Delete, now);
        let selected_id = first.id;
        batch.recycled.extend([
            first,
            RecycledItem::new(item("暂时保留的原稿"), RecycleReason::Merge, now),
        ]);
        batch.save(root).unwrap();

        let mut trash_only = Batch::new(Vec::new());
        trash_only.recycled.push(RecycledItem::new(
            item("列表已过期的原稿"),
            RecycleReason::Focus,
            now - RETENTION,
        ));
        trash_only.save(root).unwrap();
        let selected = || RecycleRemoval::Selected {
            batches: BTreeMap::from([(batch.id.clone(), HashSet::from([selected_id]))]),
        };
        let result = remove_recycled(root, selected()).unwrap();
        assert_eq!(result.removed, 1);
        assert!(result.failures.is_empty());
        assert_eq!(list(root, now).unwrap()[0].title, "暂时保留的原稿");
        let bytes = fs::read(Batch::path(root, &batch.id).unwrap()).unwrap();
        assert!(!String::from_utf8(bytes).unwrap().contains("只删除这一份"));
        assert_eq!(remove_recycled(root, selected()).unwrap().removed, 0);

        let result = remove_recycled(root, RecycleRemoval::All).unwrap();
        assert_eq!(result.removed, 2);
        assert!(result.failures.is_empty());
        assert!(!Batch::path(root, &trash_only.id).unwrap().exists());
        let remaining = Batch::load(root, &batch.id).unwrap();
        assert!(remaining.recycled.is_empty());
        assert_eq!(remaining.items[0].draft.title, "现用资料");
        assert!(remaining.items[0].upload.is_some());
    }
}
