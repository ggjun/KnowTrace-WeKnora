use super::*;
use crate::config::FolderRoot;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub root: String,
    pub git_id: Option<String>,
    pub folder_id: Option<String>,
    pub default_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    pub root: String,
    pub git: bool,
    pub folder: bool,
    pub default_basis: String,
}

pub(super) fn initialize(db: &Connection) -> Result<(), String> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS projects (
            id TEXT PRIMARY KEY, root TEXT NOT NULL UNIQUE,
            git_id TEXT, folder_id TEXT, default_id TEXT
        );
        CREATE TABLE IF NOT EXISTS project_migrations (version INTEGER PRIMARY KEY);",
    )
    .map_err(|e| e.to_string())
}

impl Project {
    pub fn contains(&self, id: &str) -> bool {
        self.git_id.as_deref() == Some(id) || self.folder_id.as_deref() == Some(id)
    }

    pub fn matching<'a>(projects: &'a [Self], cwd: &Path) -> Option<&'a Self> {
        let cwd = cwd.canonicalize().unwrap_or_else(|_| cwd.to_owned());
        projects
            .iter()
            .filter(|p| cwd.starts_with(&p.root))
            .max_by_key(|p| Path::new(&p.root).components().count())
    }

    pub fn repositories(&self) -> impl Iterator<Item = &String> {
        self.git_id.iter().chain(&self.folder_id)
    }
}

impl Vault {
    pub(crate) fn route_project_turn(&self, project: &Project, turn: &mut crate::codex::CodexTurn) {
        let original = turn.repositories();
        turn.repository_remote = None;
        turn.code_repositories.clear();
        let Some(default) = project.default_id.as_ref() else {
            return;
        };
        let mut paths = turn.produced_files.clone();
        crate::code_context::collect_paths(&turn.user_text, &turn.cwd, &mut paths);
        crate::code_context::collect_paths(&turn.assistant_text, &turn.cwd, &mut paths);
        for repository in &original {
            for file in &repository.files {
                paths.insert(Path::new(&repository.root).join(file));
            }
        }
        for id in std::iter::once(default).chain(project.repositories().filter(|id| *id != default))
        {
            let Some(repo) = self.repositories.get(id) else {
                continue;
            };
            let root = original
                .iter()
                .find(|r| r.id == *id && Path::new(&turn.cwd).starts_with(&r.root))
                .map(|r| r.root.clone())
                .unwrap_or_else(|| project.root.clone());
            let files = paths
                .iter()
                .filter_map(|path| path.strip_prefix(&root).ok())
                .map(|path| path.to_string_lossy().replace('\\', "/"))
                .collect();
            turn.code_repositories
                .push(crate::code_context::CodeRepository {
                    id: id.clone(),
                    name: repo.name.clone(),
                    remote: repo.remote.clone(),
                    root,
                    files,
                });
        }
        if let Some(primary) = turn.code_repositories.first() {
            turn.repository_name = primary.name.clone()
        }
    }

    pub fn projects(&self) -> Result<Vec<Project>, String> {
        let mut stmt = self
            .db
            .prepare("SELECT id,root,git_id,folder_id,default_id FROM projects ORDER BY root")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    root: row.get(1)?,
                    git_id: row.get(2)?,
                    folder_id: row.get(3)?,
                    default_id: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn migrate_projects(&mut self, mode: &str, roots: &[FolderRoot]) -> Result<(), String> {
        let migrated: bool = self
            .db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM project_migrations WHERE version=1)",
                [],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if migrated {
            return Ok(());
        }
        for entry in roots {
            if Path::new(&entry.path).is_dir() {
                self.ensure_folder_repository(&entry.id, &entry.path)?;
            }
        }
        let mut members: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
        for repo in self.repositories.values() {
            let Some(path) = &repo.root else { continue };
            let root = Path::new(path)
                .canonicalize()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| path.clone());
            let (git, folder) = members.entry(root).or_default();
            if repo.basis == "folder" {
                *folder = Some(repo.id.clone());
            } else {
                *git = Some(repo.id.clone());
            }
        }
        let tx = self.db.transaction().map_err(|e| e.to_string())?;
        for (root, (git, folder)) in members {
            let default = if mode == "folder" { &folder } else { &git };
            tx.execute("INSERT OR IGNORE INTO projects (id,root,git_id,folder_id,default_id) VALUES (?1,?2,?3,?4,?5)",
                params![Uuid::new_v4().to_string(),root,git,folder,default]).map_err(|e|e.to_string())?;
        }
        tx.execute("INSERT OR IGNORE INTO project_migrations VALUES (1)", [])
            .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn link_project_checkout(&mut self, id: &str, path: &str) -> Result<Repository, String> {
        let repo = self.link_repository_checkout(id, path)?;
        self.db.execute(
            "INSERT INTO projects (id,root,git_id,default_id) VALUES (?1,?2,?3,?3)
             ON CONFLICT(root) DO UPDATE SET git_id=excluded.git_id,
             default_id=CASE WHEN projects.default_id=projects.git_id THEN excluded.git_id ELSE projects.default_id END",
            params![Uuid::new_v4().to_string(),repo.root,id],
        ).map_err(|e| e.to_string())?;
        Ok(repo)
    }

    pub fn save_project(&mut self, input: ProjectInput) -> Result<Project, String> {
        let path = Path::new(&input.root)
            .canonicalize()
            .map_err(|e| format!("无法访问项目目录：{e}"))?;
        if !path.is_dir() {
            return Err("请选择项目文件夹".into());
        }
        let root = path.display().to_string();
        let basis = match (input.git, input.folder) {
            (false, false) => return Err("请选择仓库依据".into()),
            (true, false) => "git",
            (false, true) => "folder",
            (true, true) if matches!(input.default_basis.as_str(), "git" | "folder") => {
                &input.default_basis
            }
            _ => return Err("请选择默认归档仓库".into()),
        };
        let git_id = if input.git {
            let checkout = crate::code_context::resolve_repositories(&BTreeSet::from([path]))
                .into_iter()
                .next()
                .ok_or("目录没有可用的 Git origin，可仅按文件夹接入")?;
            Some(
                self.add_repository(RepositoryInput {
                    name: checkout.name,
                    remote: checkout.remote,
                })?
                .id,
            )
        } else {
            None
        };
        let folder_id = if input.folder {
            let id = self
                .repositories
                .values()
                .find(|repo| repo.basis == "folder" && repo.root.as_ref() == Some(&root))
                .map(|repo| repo.id.clone())
                .unwrap_or_else(|| format!("folder-{}", Uuid::new_v4().simple()));
            Some(self.ensure_folder_repository(&id, &root)?.id)
        } else {
            None
        };
        let default = if basis == "git" { &git_id } else { &folder_id };
        let id = self.db.query_row(
            "INSERT INTO projects(id,root,git_id,folder_id,default_id) VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(root) DO UPDATE SET git_id=excluded.git_id,folder_id=excluded.folder_id,default_id=excluded.default_id RETURNING id",
            params![Uuid::new_v4().to_string(),root,git_id,folder_id,default], |row|row.get(0)
        ).map_err(|e|e.to_string())?;
        Ok(Project {
            id,
            root,
            default_id: default.clone(),
            git_id,
            folder_id,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup_checkout(path: &Path, remote: &str) {
        fs::create_dir_all(path).unwrap();
        for args in [vec!["init", "-q"], vec!["remote", "add", "origin", remote]] {
            assert!(crate::git::command()
                .current_dir(path)
                .args(args)
                .status()
                .unwrap()
                .success());
        }
    }
    fn input(path: &Path, git: bool, folder: bool, basis: &str) -> ProjectInput {
        ProjectInput {
            root: path.display().to_string(),
            git,
            folder,
            default_basis: basis.into(),
        }
    }
    #[test]
    fn projects_are_scoped_by_root_not_by_origin() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("dev");
        let b = dir.path().join("review");
        setup_checkout(&a, "git@example.com:org/app.git");
        setup_checkout(&b, "https://example.com/org/app");
        let mut vault = Vault::open(&dir.path().join("vault")).unwrap();
        let original = vault.save_project(input(&a, true, false, "")).unwrap();
        let dev = vault.save_project(input(&a, true, true, "git")).unwrap();
        let review = vault.save_project(input(&b, true, true, "folder")).unwrap();
        assert_eq!(dev.id, original.id);
        assert_eq!(dev.git_id, review.git_id);
        assert_ne!(dev.folder_id, review.folder_id);
        assert_ne!(dev.id, review.id);
        assert_eq!(dev.default_id, dev.git_id);
        assert_eq!(review.default_id, review.folder_id);
        assert_eq!(vault.projects().unwrap().len(), 2);
        assert_eq!(vault.workspace().unwrap().repositories.len(), 3);
        let draft = || serde_json::from_value(serde_json::json!({"title":"登录"})).unwrap();
        let a_task = vault
            .create_project_task(&dev.id, draft(), None)
            .unwrap()
            .task;
        let b_task = vault
            .create_project_task(&review.id, draft(), None)
            .unwrap()
            .task;
        let changed = vault.save_project(input(&a, true, true, "folder")).unwrap();
        assert_eq!(changed.id, dev.id);
        assert_eq!(vault.project_tasks(&dev.id, true).unwrap()[0].id, a_task.id);
        assert_eq!(
            vault.project_tasks(&review.id, true).unwrap()[0].id,
            b_task.id
        );
        assert_eq!(
            vault.save_project(input(&a, true, true, "git")).unwrap(),
            dev
        );
        vault
            .link_project_checkout(dev.git_id.as_ref().unwrap(), &b.display().to_string())
            .unwrap();
        assert_eq!(
            Project::matching(&vault.projects().unwrap(), &b),
            Some(&review)
        );
        let sub = a.join("ui");
        fs::create_dir_all(&sub).unwrap();
        assert_eq!(
            Project::matching(&vault.projects().unwrap(), &sub),
            Some(&dev)
        );
        let inner = vault.save_project(input(&sub, false, true, "")).unwrap();
        assert_eq!(
            Project::matching(&vault.projects().unwrap(), &sub),
            Some(&inner)
        );
        let plain = dir.path().join("plain");
        fs::create_dir_all(&plain).unwrap();
        assert!(vault
            .save_project(input(&plain, true, true, "git"))
            .is_err());
        assert!(!plain.join(".git").exists());
        assert!(vault.save_project(input(&a, true, true, "")).is_err());
        let saved = vault.projects().unwrap();
        assert_eq!(Vault::open(&vault.root).unwrap().projects().unwrap(), saved);
    }

    #[test]
    fn legacy_bases_merge_once_and_keep_unbound_history() {
        for mode in ["git", "folder"] {
            let dir = tempfile::tempdir().unwrap();
            let checkout = dir.path().join("old");
            let root = dir.path().join("vault");
            setup_checkout(&checkout, "https://example.com/org/old");
            let mut vault = Vault::open(&root).unwrap();
            let git = vault
                .add_repository(RepositoryInput {
                    name: "old".into(),
                    remote: "https://example.com/org/old".into(),
                })
                .unwrap();
            vault
                .link_repository_checkout(&git.id, &checkout.display().to_string())
                .unwrap();
            let unbound = vault
                .add_repository(RepositoryInput {
                    name: "other".into(),
                    remote: "https://example.com/org/other".into(),
                })
                .unwrap();
            let empty = dir.path().join("empty");
            fs::create_dir_all(&empty).unwrap();
            let roots = [
                FolderRoot {
                    id: "folder-old".into(),
                    path: checkout.display().to_string(),
                },
                FolderRoot {
                    id: "folder-empty".into(),
                    path: empty.display().to_string(),
                },
            ];
            vault.migrate_projects(mode, &roots).unwrap();
            let projects = vault.projects().unwrap();
            assert_eq!(projects.len(), 2);
            let project = Project::matching(&projects, &checkout).unwrap();
            assert_eq!(project.git_id.as_ref(), Some(&git.id));
            assert_eq!(project.folder_id.as_deref(), Some("folder-old"));
            assert_eq!(
                project.default_id,
                if mode == "git" {
                    project.git_id.clone()
                } else {
                    project.folder_id.clone()
                }
            );
            assert!(projects.iter().all(|p| !p.contains(&unbound.id)));
            let folder_only = Project::matching(&projects, &empty).unwrap();
            assert_eq!(folder_only.default_id.is_none(), mode == "git");
            assert_eq!(folder_only.folder_id.as_deref(), Some("folder-empty"));
            for _ in 0..2 {
                let mut reopened = Vault::open(&root).unwrap();
                reopened.migrate_projects(mode, &roots).unwrap();
                assert_eq!(reopened.projects().unwrap(), projects);
                assert_eq!(reopened.workspace().unwrap().repositories.len(), 4);
            }
        }
    }
}
