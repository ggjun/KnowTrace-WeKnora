use super::recycle_bin::RecycledItem;
use super::{Document, Draft, Session};
use crate::storage::write_atomic;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// 推送目标记录在资料上，同一批的不同资料可以分别投递到不同的库。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Upload {
    pub base_url: String,
    pub knowledge_base_id: String,
    pub name: String,
    pub attempted_at: String,
    pub document: Option<Document>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Item {
    pub draft: Draft,
    pub upload: Option<Upload>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Batch {
    pub(super) id: String,
    created_at: String,
    sessions: Vec<Session>,
    pub(super) items: Vec<Item>,
    pub(super) error: Option<String>,
    #[serde(default, skip_serializing)]
    pub(super) recycled: Vec<RecycledItem>,
}

// 磁盘文件同时保存现用资料和原稿，使一次替换只需原子写入一个文件。
#[derive(Serialize)]
struct StoredBatch<'a> {
    #[serde(flatten)]
    batch: &'a Batch,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recycled: &'a Vec<RecycledItem>,
}

#[derive(Serialize)]
struct ItemSummary {
    title: String,
    kind: String,
    upload: Option<Upload>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchSummary {
    id: String,
    created_at: String,
    sessions: Vec<Session>,
    items: Vec<ItemSummary>,
    error: Option<String>,
}

pub(super) const DIRECTORY: &str = "weknora-history";

impl Batch {
    pub(super) fn new(sessions: Vec<Session>) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            created_at: Utc::now().to_rfc3339(),
            sessions,
            items: Vec::new(),
            error: None,
            recycled: Vec::new(),
        }
    }

    /// 限定为程序生成的批次标识，文件始终保存在应用数据目录。
    pub(super) fn path(root: &Path, id: &str) -> Result<PathBuf, String> {
        let uuid = Uuid::parse_str(id).map_err(|_| "转换记录编号无效")?;
        Ok(root.join(DIRECTORY).join(format!("{uuid}.json")))
    }

    pub(super) fn load(root: &Path, id: &str) -> Result<Self, String> {
        let path = Self::path(root, id)?;
        let bytes = fs::read(path).map_err(|error| format!("无法读取转换记录：{error}"))?;
        let batch: Self =
            serde_json::from_slice(&bytes).map_err(|_| format!("转换记录 {id} 格式错误"))?;
        if batch.id != id {
            return Err("转换记录编号与文件不一致".into());
        }
        Ok(batch)
    }

    pub(super) fn save(&self, root: &Path) -> Result<(), String> {
        let content = serde_json::to_vec(&StoredBatch {
            batch: self,
            recycled: &self.recycled,
        })
        .map_err(|_| "生成转换记录失败")?;
        write_atomic(&Self::path(root, &self.id)?, &content)
    }

    /// 已有回执的资料保留已上传版本，重试只针对没有回执的条目。
    pub(super) fn editable(&mut self, index: usize) -> Result<&mut Item, String> {
        let item = self
            .items
            .get_mut(index)
            .ok_or("知识不存在，请重新打开转换记录")?;
        if item
            .upload
            .as_ref()
            .and_then(|upload| upload.document.as_ref())
            .is_some()
        {
            return Err("知识已有接收回执，请在 WeKnora 管理已推送版本".into());
        }
        Ok(item)
    }

    fn summary(self) -> BatchSummary {
        BatchSummary {
            id: self.id,
            created_at: self.created_at,
            sessions: self.sessions,
            items: self
                .items
                .into_iter()
                .map(|item| ItemSummary {
                    title: item.draft.title,
                    kind: item.draft.kind,
                    upload: item.upload,
                })
                .collect(),
            error: self.error,
        }
    }
}

pub(super) fn batch_ids(root: &Path) -> Result<Vec<String>, String> {
    let entries = match fs::read_dir(root.join(DIRECTORY)) {
        Ok(files) => files,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("无法打开转换记录目录：{error}")),
    };
    let mut ids = Vec::new();
    for result in entries {
        let path = result.map_err(|error| error.to_string())?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if Uuid::parse_str(id).is_err() {
                continue;
            }
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}

pub(super) fn list(root: &Path) -> Result<Vec<BatchSummary>, String> {
    let mut history = Vec::new();
    for id in batch_ids(root)? {
        match Batch::load(root, &id) {
            Ok(batch) if batch.items.is_empty() && batch.error.is_none() => {}
            Ok(batch) => history.push(batch.summary()),
            Err(error) => {
                let mut broken = Batch::new(Vec::new()).summary();
                broken.id = id;
                broken.created_at.clear();
                broken.error = Some(error);
                history.push(broken);
            }
        }
    }
    history.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_upload_preserves_the_selected_library_and_pending_draft() {
        let dir = tempfile::tempdir().unwrap();
        let mut batch = Batch::new(Vec::new());
        for title in ["筹备经验", "活动计划"] {
            batch.items.push(Item {
                draft: Draft {
                    title: title.into(),
                    markdown: format!("# {title}"),
                    kind: "经验".into(),
                    source_ids: vec!["a".into()],
                },
                upload: None,
            });
        }
        batch.items[0].upload = Some(Upload {
            base_url: "http://127.0.0.1:18081".into(),
            knowledge_base_id: "selected".into(),
            name: "项目经验".into(),
            attempted_at: Utc::now().to_rfc3339(),
            document: Some(Document {
                id: "doc".into(),
                knowledge_base_id: "selected".into(),
                parse_status: "pending".into(),
            }),
            error: None,
        });
        batch.save(dir.path()).unwrap();
        let mut restored = Batch::load(dir.path(), &batch.id).unwrap();
        assert!(restored.editable(0).is_err());
        assert!(restored.editable(1).is_ok());
        assert_eq!(
            list(dir.path()).unwrap()[0].items[0]
                .upload
                .as_ref()
                .unwrap()
                .knowledge_base_id,
            "selected"
        );
        assert!(Batch::load(dir.path(), "../outside").is_err());
    }
}
