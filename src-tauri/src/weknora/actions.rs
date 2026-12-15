use super::{
    generation,
    history::{Batch, Item, DIRECTORY},
    AppState, Draft, HISTORY_WRITE,
};
use serde::Deserialize;
use std::{fs, path::Path};
use tauri::{ipc::Channel, State};
use tauri_plugin_opener::OpenerExt;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Action {
    Merge,
    Expand,
    Focus,
    Delete,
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
        return Err("请重新勾选资料".into());
    }
    let batch = Batch::load(root, id)?;
    for selection in selected {
        let item = batch
            .items
            .get(selection.index)
            .ok_or("资料已删除，请重新打开处理记录")?;
        let receipt = item
            .upload
            .as_ref()
            .and_then(|u| u.document.as_ref())
            .map(|d| &d.id);
        if item.draft != selection.draft || receipt != selection.document_id.as_ref() {
            return Err("资料或推送状态已变更，请重新打开处理记录核对".into());
        }
    }
    Ok(batch)
}

/// 反序删除，最后一份移除时同步清理本机批次。此路径不请求 WeKnora。
fn remove(root: &Path, mut batch: Batch, selected: &[Selection]) -> Result<Option<Batch>, String> {
    for entry in selected.iter().rev() {
        batch.items.remove(entry.index);
    }
    if batch.items.is_empty() {
        fs::remove_file(Batch::path(root, &batch.id)?)
            .map_err(|e| format!("删除本机批次失败：{e}"))?;
        return Ok(None);
    }
    batch.save(root)?;
    Ok(Some(batch))
}

#[tauri::command]
pub(crate) async fn weknora_process(
    state: State<'_, AppState>,
    id: String,
    selected: Vec<Selection>,
    action: Action,
    instruction: String,
    progress: Channel<String>,
) -> Result<Option<Batch>, String> {
    let root = &state.data_directory;
    let instruction = instruction.trim();
    if instruction.chars().count() > 2000 {
        return Err("编辑要求不能超过 2000 个字符".into());
    }
    {
        let _guard = HISTORY_WRITE.lock().await;
        let batch = checked_batch(root, &id, &selected)?;
        if matches!(action, Action::Delete) {
            return remove(root, batch, &selected);
        }
    }
    // 推理期间允许其他批次继续查询。所有输出完成后一次保存，原有版本和回执保持不变。
    let mut results = Vec::new();
    if matches!(action, Action::Merge) {
        results.push(generation::merge(
            instruction,
            selected.iter().map(|s| &s.draft),
        )?);
    } else {
        let service = generation::chat_service(&state)?;
        let focus = matches!(action, Action::Focus);
        if focus && instruction.is_empty() {
            return Err("请填写希望保留的主题".into());
        }
        super::cancellable(async {
            for (i, entry) in selected.iter().enumerate() {
                let _ = progress.send(format!("正在处理第 {} / {} 份资料", i + 1, selected.len()));
                results.push(
                    generation::revise(&service, &entry.draft, focus, instruction)
                        .await
                        .map_err(|e| format!("第 {} 份处理失败，{e}。本次未写入新稿", i + 1))?,
                );
            }
            Ok::<_, String>(())
        })
        .await??;
    }
    let _guard = HISTORY_WRITE.lock().await;
    let mut batch = checked_batch(root, &id, &selected)?;
    batch.items.extend(results.into_iter().map(|draft| Item {
        draft,
        upload: None,
    }));
    batch.save(root)?;
    Ok(Some(batch))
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
    if batch.error.is_none() || !batch.items.is_empty() {
        return Err("只能清理没有资料的失败记录".into());
    }
    fs::remove_file(Batch::path(root, &id)?).map_err(|e| format!("清理失败记录出错：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deletion_checks_snapshot_and_cleans_last_local_file() {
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
        let batch = remove(root, batch, &entries).unwrap().unwrap();
        assert_eq!(batch.items[0].draft.title, "1");
        assert!(checked_batch(root, &id, &entries).is_err());
        middle.index = 0;
        assert!(remove(root, batch, &[middle]).unwrap().is_none());
        assert!(!Batch::path(root, &id).unwrap().exists());
    }
}
