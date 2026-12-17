use super::*;
use std::io::{self, Read};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AttachmentLink {
    pub file_id: String,
    pub version_id: Option<String>,
    pub source_id: Option<String>,
    pub linked_at: String,
    pub current: bool,
    pub original_path: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileVersion {
    pub id: String,
    pub size: u64,
    pub captured_at: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileManifest {
    pub id: String,
    pub name: String,
    pub repository_id: String,
    pub original_path: String,
    pub latest_version_id: Option<String>,
    pub last_captured_at: Option<String>,
    pub versions: Vec<FileVersion>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileView {
    #[serde(flatten)]
    pub manifest: FileManifest,
    pub memories: Vec<FileMemory>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileMemory {
    pub id: String,
    pub title: String,
    pub forgotten: bool,
    pub version_id: Option<String>,
    pub source_id: Option<String>,
    pub unreadable: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    pub file_id: String,
    pub version_id: Option<String>,
    pub name: String,
    pub original_path: String,
    pub backup_path: Option<String>,
    pub captured_at: Option<String>,
    pub linked_at: String,
    pub source_id: Option<String>,
    pub available: bool,
    pub error: Option<String>,
}

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FileChange {
    Add {
        path: PathBuf,
    },
    Link {
        file_id: String,
        version_id: String,
    },
    Unlink {
        file_id: String,
    },
    Retry {
        file_id: String,
        source_id: Option<String>,
    },
}

pub(super) fn links(meta: &Mapping) -> Result<Vec<AttachmentLink>, String> {
    meta_map(meta, "file_links")
}

pub(super) fn attachment_count(links: &[AttachmentLink]) -> usize {
    links.iter().filter(|link| link.current).count()
}

impl Vault {
    pub(super) fn files_root(&self) -> PathBuf {
        self.root.join(".aimemory/files")
    }

    pub(in crate::storage) fn manifests(&self) -> Result<Vec<FileManifest>, String> {
        let entries = match fs::read_dir(self.files_root()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.to_string()),
        };
        let mut manifests = Vec::new();
        for entry in entries {
            let path = entry
                .map_err(|e| e.to_string())?
                .path()
                .join("manifest.json");
            match read_manifest(&path) {
                Ok(manifest) => manifests.push(manifest),
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("无法读取文件清单 {}：{error}", path.display())),
            }
        }
        Ok(manifests)
    }

    pub(super) fn refresh_file_index(&mut self) -> Result<(), String> {
        let manifests = self.manifests()?;
        let transaction = self.db.transaction().map_err(|e| e.to_string())?;
        transaction
            .execute(
                "DELETE FROM registered_files WHERE id NOT IN
            (SELECT value FROM json_each(?1))",
                [
                    serde_json::to_string(
                        &manifests.iter().map(|file| &file.id).collect::<Vec<_>>(),
                    )
                    .map_err(|e| e.to_string())?,
                ],
            )
            .map_err(|e| e.to_string())?;
        for file in manifests {
            let payload = serde_json::to_string(&file).map_err(|e| e.to_string())?;
            index_manifest(&transaction, &file.id, &payload).map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }

    pub(super) fn update_file_repository(
        &mut self,
        previous: &str,
        updated: &str,
    ) -> Result<(), String> {
        for mut file in self
            .manifests()?
            .into_iter()
            .filter(|file| file.repository_id == previous)
        {
            file.repository_id = updated.into();
            let payload = serde_json::to_string(&file).map_err(|e| e.to_string())?;
            write_atomic(
                &self.files_root().join(&file.id).join("manifest.json"),
                payload.as_bytes(),
            )?;
            index_manifest(&self.db, &file.id, &payload).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub(super) fn manifest(&self, id: &str) -> Result<FileManifest, String> {
        if !valid_file_id(id) {
            return Err("文件标识无效".into());
        }
        read_manifest(&self.files_root().join(id).join("manifest.json"))
            .map_err(|e| format!("无法读取关联文件：{e}"))
    }

    pub(in crate::storage) fn snapshot_path(&self, file: &FileManifest, version: &str) -> PathBuf {
        self.files_root()
            .join(&file.id)
            .join(version)
            .join(snapshot_name(&file.name))
    }

    pub fn file_path(&self, id: &str, version: Option<&str>) -> Result<PathBuf, String> {
        let file = self.manifest(id)?;
        let path = if let Some(version) = version {
            let version = file
                .versions
                .iter()
                .find(|v| v.id == version)
                .ok_or("未找到文件版本")?;
            self.snapshot_path(&file, &version.id)
        } else {
            PathBuf::from(&file.original_path)
        };
        path.is_file()
            .then_some(path)
            .ok_or_else(|| "文件当前不可用".into())
    }

    pub fn list_files(&self) -> Result<Vec<FileView>, String> {
        let mut catalog = self
            .db
            .prepare("SELECT payload FROM registered_files")
            .map_err(|e| e.to_string())?;
        let entries = catalog
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        let mut files = BTreeMap::new();
        for raw in entries {
            let manifest: FileManifest = serde_json::from_str(&raw.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            files.insert(
                manifest.id.clone(),
                FileView {
                    manifest,
                    memories: Vec::new(),
                },
            );
        }
        let mut statement = self
            .db
            .prepare(
                "SELECT l.payload,m.id,m.title,m.memory_state FROM memory_file_links l
            JOIN memories m ON m.id=l.memory_id WHERE l.is_current=1 ORDER BY m.title,m.id",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    state_row(row)?,
                ))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (payload, id, title, state) = row.map_err(|e| e.to_string())?;
            let link: AttachmentLink = serde_json::from_str(&payload).map_err(|e| e.to_string())?;
            let file = files
                .entry(link.file_id.clone())
                .or_insert_with(|| FileView {
                    manifest: manifest_for_path(&link.file_id, Path::new(&link.original_path), ""),
                    memories: Vec::new(),
                });
            file.memories.push(FileMemory {
                id,
                title,
                forgotten: state.forgotten(),
                version_id: link.version_id,
                source_id: link.source_id,
                unreadable: link.error,
            });
        }
        let mut files = files.into_values().collect::<Vec<_>>();
        files.sort_by(|a, b| {
            a.manifest
                .name
                .cmp(&b.manifest.name)
                .then_with(|| a.manifest.id.cmp(&b.manifest.id))
        });
        Ok(files)
    }

    pub fn attachments(
        &self,
        id: &str,
        source_id: Option<&str>,
    ) -> Result<Vec<Attachment>, String> {
        let mut statement = self
            .db
            .prepare(
                "SELECT payload FROM memory_file_links WHERE memory_id=?1 AND
            ((?2 IS NULL AND is_current=1) OR (?2 IS NOT NULL AND source_id=?2)) ORDER BY file_id",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![id, source_id], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.map(|row| {
            let link = serde_json::from_str::<AttachmentLink>(&row.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            Ok(self.attachment_view(link))
        })
        .collect()
    }

    pub(super) fn attachment_view(&self, link: AttachmentLink) -> Attachment {
        let manifest = self.manifest(&link.file_id).ok();
        let version = manifest.as_ref().and_then(|file| {
            file.versions
                .iter()
                .find(|version| Some(&version.id) == link.version_id.as_ref())
        });
        let backup = manifest.as_ref().zip(version).and_then(|(file, version)| {
            let path = self.snapshot_path(file, &version.id);
            path.is_file().then(|| path.display().to_string())
        });
        let name = manifest
            .as_ref()
            .map(|file| file.name.clone())
            .unwrap_or_else(|| file_name(Path::new(&link.original_path)));
        let captured_at = version.map(|version| version.captured_at.clone());
        let error = link
            .error
            .or_else(|| backup.is_none().then(|| "备份不可用".into()));
        Attachment {
            file_id: link.file_id,
            version_id: link.version_id,
            name,
            original_path: link.original_path,
            captured_at,
            linked_at: link.linked_at,
            available: backup.is_some(),
            backup_path: backup,
            source_id: link.source_id,
            error,
        }
    }

    pub fn change_file(
        &mut self,
        id: &str,
        revision: &str,
        change: FileChange,
    ) -> Result<MemoryRecord, String> {
        let record = self.read(id)?;
        if record.revision != revision {
            return Err("记忆已更新，请重新读取后操作".into());
        }
        let path = Path::new(&record.summary.path);
        let mut document = parse_document(path)?;
        let mut links = links(&document.meta)?;
        let action = match change {
            FileChange::Add { path } => {
                let path = path
                    .canonicalize()
                    .map_err(|e| format!("无法打开原文件：{e}"))?;
                if !path.is_file() || path.starts_with(self.files_root()) {
                    return Err("请选择原始文件".into());
                }
                let link = self.capture(&record.summary.repository_id, &path, None, None);
                set_current_link(&mut links, link);
                "添加关联文件"
            }
            FileChange::Link {
                file_id,
                version_id,
            } => {
                let file = self.manifest(&file_id)?;
                if !file.versions.iter().any(|version| version.id == version_id) {
                    return Err("未找到文件版本".into());
                }
                set_current_link(
                    &mut links,
                    AttachmentLink {
                        file_id,
                        version_id: Some(version_id),
                        source_id: None,
                        linked_at: Utc::now().to_rfc3339(),
                        current: true,
                        original_path: file.original_path,
                        error: None,
                    },
                );
                "关联指定文件版本"
            }
            FileChange::Unlink { file_id } => {
                links.retain(|link| link.file_id != file_id);
                "解除文件关联"
            }
            FileChange::Retry { file_id, source_id } => {
                let failed = links
                    .iter_mut()
                    .find(|link| {
                        link.file_id == file_id
                            && link.source_id == source_id
                            && link.error.is_some()
                    })
                    .ok_or("未找到失败的备份")?;
                let mut retried = self.capture(
                    &record.summary.repository_id,
                    Path::new(&failed.original_path),
                    source_id.as_deref(),
                    Some(&file_id),
                );
                retried.current = failed.current;
                *failed = retried;
                "重试文件备份"
            }
        };
        set(&mut document.meta, "file_links", &links)?;
        set(&mut document.meta, "updated_at", &Utc::now().to_rfc3339())?;
        self.persist_document(
            id,
            path,
            &document.meta,
            &document.markdown,
            Some(revision),
            action,
        )
    }

    pub(super) fn capture_archive_files(
        &self,
        repository: &str,
        meta: &mut Mapping,
        source: &ArchiveSource,
        paths: &[String],
    ) -> Result<bool, String> {
        if paths.is_empty() {
            return Ok(false);
        }
        let mut links = links(meta)?;
        let mut changed = false;
        for filename in paths {
            let file = Path::new(filename);
            if file.starts_with(self.files_root()) {
                continue;
            }
            let link = self.capture(repository, file, Some(&source.source_id), None);
            changed |= !links.iter().any(|old| {
                old.file_id == link.file_id
                    && old.current
                    && old.version_id == link.version_id
                    && old.error == link.error
            });
            set_current_link(&mut links, link);
        }
        set(meta, "file_links", &links)?;
        Ok(changed)
    }

    fn capture(
        &self,
        repository: &str,
        source: &Path,
        source_id: Option<&str>,
        prior_id: Option<&str>,
    ) -> AttachmentLink {
        let repositories =
            crate::code_context::resolve_repositories(&BTreeSet::from([source.to_path_buf()]));
        let project = repositories.iter().find_map(|repo| {
            source
                .strip_prefix(&repo.root)
                .ok()
                .map(|path| (&repo.id, path))
        });
        let identity = if let Some((repo, path)) = project {
            format!("{repo}\n{}", path.to_string_lossy().replace('\\', "/"))
        } else {
            source.to_string_lossy().into_owned()
        };
        let id = prior_id
            .map(str::to_owned)
            .unwrap_or_else(|| format!("FILE-{}", blake3::hash(identity.as_bytes()).to_hex()));
        let owner = project.map_or(repository, |(id, _)| id);
        let now = Utc::now().to_rfc3339();
        let mut link = AttachmentLink {
            file_id: id.clone(),
            version_id: None,
            source_id: source_id.map(str::to_owned),
            linked_at: now.clone(),
            current: true,
            original_path: source.display().to_string(),
            error: None,
        };
        let result = (|| {
            if prior_id.is_none() {
                let registered: Option<String> = self.db.query_row(
                    "SELECT id FROM registered_files WHERE json_extract(payload,'$.repositoryId')=?1
                    AND json_extract(payload,'$.originalPath')=?2 ORDER BY id LIMIT 1",
                    params![owner, link.original_path], |row| row.get(0),
                ).optional().map_err(io::Error::other)?;
                if let Some(id) = registered {
                    link.file_id = id;
                }
            }
            let id = &link.file_id;
            let folder = self.files_root().join(id);
            let manifest_path = folder.join("manifest.json");
            let mut file = match read_manifest(&manifest_path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    manifest_for_path(id, source, owner)
                }
                Err(error) => return Err(error),
            };
            file.original_path = source.display().to_string();
            let snapshot = save_snapshot(source, &folder, &file.name, &now);
            if let Ok(version) = &snapshot {
                file.latest_version_id = Some(version.id.clone());
                file.last_captured_at = Some(now);
                if !file.versions.iter().any(|v| v.id == version.id) {
                    file.versions.push(version.clone());
                }
            }
            let payload = serde_json::to_string(&file)?;
            write_atomic(&manifest_path, payload.as_bytes()).map_err(io::Error::other)?;
            index_manifest(&self.db, id, &payload).map_err(io::Error::other)?;
            snapshot
        })();
        match result {
            Ok(version) => link.version_id = Some(version.id),
            Err(error) => link.error = Some(error.to_string()),
        }
        link
    }
}

fn index_manifest(db: &Connection, id: &str, payload: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO registered_files VALUES (?1,?2)
        ON CONFLICT(id) DO UPDATE SET payload=excluded.payload
        WHERE registered_files.payload<>excluded.payload",
        params![id, payload],
    )?;
    Ok(())
}

pub(super) fn index_links(
    transaction: &rusqlite::Transaction<'_>,
    id: &str,
    links: &[AttachmentLink],
) -> Result<(), String> {
    transaction
        .execute("DELETE FROM memory_file_links WHERE memory_id=?1", [id])
        .map_err(|e| e.to_string())?;
    for link in links {
        transaction.execute(
            "INSERT INTO memory_file_links (memory_id,file_id,source_id,is_current,payload) VALUES (?1,?2,?3,?4,?5)",
            params![id, link.file_id, link.source_id.as_deref().unwrap_or(""), link.current, serde_json::to_string(link).map_err(|e| e.to_string())?],
        ).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn set_current_link(links: &mut Vec<AttachmentLink>, link: AttachmentLink) {
    links.retain(|old| old.file_id != link.file_id || old.source_id != link.source_id);
    for old in links.iter_mut().filter(|old| old.file_id == link.file_id) {
        old.current = false;
    }
    links.push(link);
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn manifest_for_path(id: &str, path: &Path, repository: &str) -> FileManifest {
    FileManifest {
        id: id.into(),
        name: file_name(path),
        repository_id: repository.into(),
        original_path: path.display().to_string(),
        latest_version_id: None,
        last_captured_at: None,
        versions: Vec::new(),
    }
}

pub(super) fn valid_file_id(id: &str) -> bool {
    id.strip_prefix("FILE-").is_some_and(valid_hash)
}

pub(super) fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn validate_manifest(manifest: &FileManifest) -> io::Result<()> {
    let mut ids = BTreeSet::new();
    if !valid_file_id(&manifest.id)
        || manifest.name.trim().is_empty()
        || manifest.name.contains('\0')
        || manifest
            .versions
            .iter()
            .any(|version| !valid_hash(&version.id) || !ids.insert(&version.id))
        || manifest
            .latest_version_id
            .as_ref()
            .is_some_and(|version| !ids.contains(version))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "文件清单标识、名称或版本无效",
        ));
    }
    Ok(())
}

pub(super) fn read_manifest(path: &Path) -> io::Result<FileManifest> {
    let manifest: FileManifest = serde_json::from_slice(&fs::read(path)?)?;
    if path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        != Some(&manifest.id)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "文件清单目录与标识不符",
        ));
    }
    validate_manifest(&manifest)?;
    Ok(manifest)
}

fn snapshot_name(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map_or_else(|| "snapshot".into(), |ext| format!("snapshot.{ext}"))
}

fn save_snapshot(
    source: &Path,
    folder: &Path,
    name: &str,
    captured_at: &str,
) -> io::Result<FileVersion> {
    let mut source = fs::File::open(source)?;
    fs::create_dir_all(folder)?;
    let mut snapshot = tempfile::NamedTempFile::new_in(folder)?;
    let mut buffer = [0; 64 * 1024];
    let mut hash = blake3::Hasher::new();
    let mut size = 0;
    loop {
        let count = source.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
        snapshot.write_all(&buffer[..count])?;
        size += count as u64;
    }
    let id = hash.finalize().to_hex().to_string();
    let dir = folder.join(&id);
    let path = dir.join(snapshot_name(name));
    if !path.is_file() {
        fs::create_dir_all(&dir)?;
        snapshot.as_file().sync_all()?;
        snapshot.persist(path)?;
    }
    Ok(FileVersion {
        id,
        size,
        captured_at: captured_at.into(),
    })
}
