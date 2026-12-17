use super::{
    generation,
    history::{Batch, Item, DIRECTORY},
    recycle_bin::{RecycleReason, RecycledItem},
    AppState, Draft, HISTORY_WRITE,
};
use chrono::Utc;
use serde::Deserialize;
use std::{fs, path::Path};
use tauri::{ipc::Channel, State};
use tauri_plugin_opener::OpenerExt;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    Merge,
    Expand,
    Delete,
}

impl From<Action> for RecycleReason {
    fn from(action: Action) -> Self {
        match action {
            Action::Merge => Self::Merge,
            Action::Expand => Self::Expand,
            Action::Delete => Self::Delete,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProcessOptions {
    action: Action,
    instruction: String,
    use_model: bool,
    recycle_originals: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Selection {
    index: usize,
    draft: Draft,
    document_id: Option<String>,
}

/// 资料可能刚被编辑或推送，执行前和写回前都核对正文、下标及远端回执。
fn checked_batch(root: &Path, id: &str, selected: &[Selection]) -> Result<Batch, String> {
    if selected.is_empty()
        || selected
            .windows(2)
            .any(|pair| pair[0].index >= pair[1].index)
    {
        return Err("请重新勾选知识".into());
    }
    let batch = Batch::load(root, id)?;
    for selection in selected {
        let item = batch
            .items
            .get(selection.index)
            .ok_or("知识已删除，请重新打开转换记录")?;
        let receipt = item
            .upload
            .as_ref()
            .and_then(|u| u.document.as_ref())
            .map(|d| &d.id);
        if item.draft != selection.draft || receipt != selection.document_id.as_ref() {
            return Err("知识或推送状态已变更，请重新打开转换记录核对".into());
        }
    }
    Ok(batch)
}

/// 在同一次磁盘写入中回收原稿并追加新稿，生成失败时不会改动原稿。
fn save_results(
    root: &Path,
    mut batch: Batch,
    selected: &[Selection],
    drafts: Vec<Draft>,
    recycle: Option<RecycleReason>,
) -> Result<Option<Batch>, String> {
    if let Some(reason) = recycle {
        let now = Utc::now();
        let mut positions = selected.iter().map(|entry| entry.index).peekable();
        let mut kept = Vec::with_capacity(batch.items.len() - selected.len() + drafts.len());
        for (index, item) in batch.items.into_iter().enumerate() {
            if positions.next_if_eq(&index).is_some() {
                batch.recycled.push(RecycledItem::new(item, reason, now));
            } else {
                kept.push(item);
            }
        }
        batch.items = kept;
    }
    batch.items.extend(drafts.into_iter().map(|draft| Item {
        draft,
        upload: None,
    }));
    batch.save(root)?;
    Ok((!batch.items.is_empty()).then_some(batch))
}

#[tauri::command]
pub(crate) async fn weknora_process(
    state: State<'_, AppState>,
    id: String,
    selected: Vec<Selection>,
    options: ProcessOptions,
    progress: Channel<usize>,
) -> Result<Option<Batch>, String> {
    let root = &state.data_directory;
    let action = options.action;
    let instruction = options.instruction.trim();
    if instruction.chars().count() > 2000 {
        return Err("编辑要求不能超过 2000 个字符".into());
    }
    {
        let _guard = HISTORY_WRITE.lock().await;
        let batch = checked_batch(root, &id, &selected)?;
        if matches!(action, Action::Delete) {
            return save_results(root, batch, &selected, Vec::new(), Some(action.into()));
        }
    }
    // 模型请求期间不占用处理记录的写锁，保存前重新校验所选资料。
    let drafts = if matches!(action, Action::Merge) && !options.use_model {
        vec![generation::merge(
            instruction,
            selected.iter().map(|s| &s.draft),
        )?]
    } else {
        let service = generation::chat_service(&state)?;
        let timeout = generation::model_timeout(&state)?;
        super::cancellable(async {
            if matches!(action, Action::Merge) {
                let _ = progress.send(0);
                let merged = generation::merge_with_model(
                    &service,
                    instruction,
                    selected.iter().map(|entry| &entry.draft),
                    timeout,
                    &|_| {},
                )
                .await?;
                return Ok(vec![merged]);
            }
            let mut results = Vec::new();
            for (i, entry) in selected.iter().enumerate() {
                let _ = progress.send(i);
                results.push(
                    generation::optimize(&service, &entry.draft, instruction, timeout, &|_| {
                        let _ = progress.send(i);
                    })
                    .await
                    .map_err(|e| format!("第 {} 份处理失败，{e}。本次未写入新稿", i + 1))?,
                );
            }
            Ok::<_, String>(results)
        })
        .await??
    };
    let _guard = HISTORY_WRITE.lock().await;
    let batch = checked_batch(root, &id, &selected)?;
    save_results(
        root,
        batch,
        &selected,
        drafts,
        options.recycle_originals.then(|| action.into()),
    )
}

#[tauri::command]
pub(crate) fn weknora_open_history(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let path = state.data_directory.join(DIRECTORY);
    fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    app.opener()
        .open_path(path.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn weknora_clear_failure(
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    let _guard = HISTORY_WRITE.lock().await;
    let root = &state.data_directory;
    let batch = Batch::load(root, &id)?;
    if batch.error.is_none() || !batch.items.is_empty() || !batch.recycled.is_empty() {
        return Err("只能清理未生成知识的失败记录".into());
    }
    fs::remove_file(Batch::path(root, &id)?).map_err(|e| format!("清理失败记录出错：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recycling_checks_snapshot_and_hides_a_batch_without_active_items() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut batch = Batch::new(vec![]);
        let id = batch.id.clone();
        let mut entries = Vec::new();
        for index in 0..3 {
            let draft = Draft {
                title: index.to_string(),
                markdown: format!("内容{index}"),
                kind: "测试".into(),
                source_ids: vec![index.to_string()],
            };
            entries.push(Selection {
                index,
                draft: draft.clone(),
                document_id: None,
            });
            batch.items.push(Item {
                draft,
                upload: None,
            });
        }
        batch.save(root).unwrap();
        entries[0].document_id = Some("过期回执".into());
        assert!(checked_batch(root, &id, &entries).is_err());
        entries[0].document_id = None;
        let mut middle = entries.remove(1);
        let batch = checked_batch(root, &id, &entries).unwrap();
        let batch = save_results(root, batch, &entries, vec![], Some(RecycleReason::Delete))
            .unwrap()
            .unwrap();
        assert_eq!(batch.items[0].draft.title, "1");
        assert!(checked_batch(root, &id, &entries).is_err());
        middle.index = 0;
        assert!(
            save_results(root, batch, &[middle], vec![], Some(RecycleReason::Delete))
                .unwrap()
                .is_none()
        );
        let stored = Batch::load(root, &id).unwrap();
        assert_eq!(stored.recycled.len(), 3);
        assert!(crate::weknora::history::list(root).unwrap().is_empty());
        assert!(serde_json::to_value(stored)
            .unwrap()
            .get("recycled")
            .is_none());
    }
}
