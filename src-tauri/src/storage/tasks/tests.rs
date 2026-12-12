use super::*;

fn register(vault: &mut Vault, path: &Path) -> String {
    fs::create_dir_all(path).unwrap();
    vault
        .save_project(ProjectInput {
            root: path.to_string_lossy().into_owned(),
            git: false,
            folder: true,
            default_basis: "folder".into(),
        })
        .unwrap()
        .id
}

fn draft(stages: Vec<StageDraft>, review: bool) -> TaskDraft {
    TaskDraft {
        title: "登录".into(),
        description: "实现账号登录".into(),
        stages,
        needs_review: review,
    }
}
fn stages() -> Vec<StageDraft> {
    [
        ("需求确认", 20.),
        ("登录接口", 30.),
        ("登录页面", 30.),
        ("联调测试", 20.),
    ]
    .into_iter()
    .map(|(name, w)| StageDraft {
        id: None,
        name: name.into(),
        weight: Some(w),
    })
    .collect()
}
fn plan(task: &ProjectTask) -> Vec<StageDraft> {
    task.stages
        .iter()
        .map(|s| StageDraft {
            id: Some(s.id.clone()),
            name: s.name.clone(),
            weight: s.weight,
        })
        .collect()
}
fn claim(id: &str, agent: &str, takeover: bool) -> TaskChange {
    TaskChange::Claim {
        stage_id: Some(id.into()),
        agent: agent.into(),
        initial: vec![],
        edit_token: None,
        takeover,
    }
}
fn report(id: &str, key: &str, p: u8, message: &str) -> TaskChange {
    TaskChange::Report {
        stage_id: id.into(),
        receipt: key.into(),
        progress: p,
        message: message.into(),
    }
}

#[test]
fn login_history_progress_and_editing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut v = Vault::open(&tmp.path().join("vault")).unwrap();
    let a = register(&mut v, &tmp.path().join("a"));
    let b = register(&mut v, &tmp.path().join("b"));
    let t = v
        .create_project_task(&a, draft(stages(), false), None)
        .unwrap()
        .task;
    let id = &t.id;
    let other = v
        .create_project_task(&b, draft(vec![], false), None)
        .unwrap()
        .task;
    assert_eq!((other.status.as_str(), other.progress), ("pending", 0.));
    assert_eq!(v.project_tasks(&a, true).unwrap().len(), 1);
    assert!(v.project_task(&b, id).is_err());
    assert!(v.change_task(&b, &other.id, TaskChange::Accept).is_err());
    let s = t.stages.iter().map(|s| s.id.as_str()).collect::<Vec<_>>();
    let mut keys = vec![];
    for (i, name) in ["DeepSeek", "DeepSeek", "Gemini"].iter().enumerate() {
        let r = v.change_task(&a, id, claim(s[i], name, false)).unwrap();
        assert!(r.edit_token.is_none());
        assert_eq!(r.task.stages[i].name, t.stages[i].name);
        keys.push(r.claim_receipt.unwrap());
    }
    for (i, p) in [(0, 100), (2, 25), (1, 40), (2, 60)] {
        v.change_task(&a, id, report(s[i], &keys[i], p, "进度"))
            .unwrap();
    }
    let handoff = v.change_task(&a, id, claim(s[1], "Codex", true)).unwrap();
    assert!(handoff.edit_token.is_none());
    assert_eq!(handoff.task.stages[1].progress, 40);
    assert!(v
        .change_task(&a, id, report(s[1], &keys[1], 70, "旧凭证"))
        .is_err());
    keys[1] = handoff.claim_receipt.unwrap();
    let result = v
        .change_task(&a, id, report(s[1], &keys[1], 80, "已接手"))
        .unwrap();
    let saved = v.project_task(&a, id).unwrap();
    assert_eq!(saved.progress, 62.);
    assert_eq!(saved.history.len(), 5);
    assert_eq!(saved.history[0].seq, result.report_id.unwrap());
    assert_eq!(saved.history[0].agent, "Codex");
    assert_eq!(saved.history[2].agent, "DeepSeek");
    assert_eq!(
        saved.stages.iter().map(|s| s.progress).collect::<Vec<_>>(),
        [100, 80, 60, 0]
    );
    let mut updated = plan(&t);
    for s in &mut updated {
        s.weight = None;
    }
    let edit = |list| TaskChange::UserEdit(draft(list, false));
    assert_eq!(
        v.change_task(&a, id, edit(updated.clone()))
            .unwrap()
            .task
            .progress,
        60.
    );
    updated[0].weight = Some(40.);
    updated[1].name = "新版接口".into();
    updated.swap(1, 2);
    assert_eq!(
        v.change_task(&a, id, edit(updated)).unwrap().task.progress,
        68.
    );
    v.change_task(&a, id, report(s[1], &keys[1], 80, "补充详情"))
        .unwrap();
    let saved = v.project_task(&a, id).unwrap();
    assert_eq!(saved.history.len(), 6);
    assert_eq!(saved.history[0].stage_name, "新版接口");
    assert_eq!(saved.history[1].stage_name, "登录接口");
    assert_eq!(saved.history[0].stage_id, saved.history[1].stage_id);
    assert_eq!(saved.progress, 68.);
    let mut bad = plan(&t);
    bad[0].weight = Some(1.);
    assert!(v.change_task(&a, id, edit(bad)).is_err());
    v.change_task(&a, id, edit(plan(&t))).unwrap();
    for i in [1, 2] {
        v.change_task(&a, id, report(s[i], &keys[i], 100, "完工"))
            .unwrap();
    }
    let key = v
        .change_task(&a, id, claim(s[3], "Gemini", false))
        .unwrap()
        .claim_receipt
        .unwrap();
    let near = v
        .change_task(&a, id, report(s[3], &key, 99, "测试中"))
        .unwrap()
        .task;
    assert_eq!((near.progress, near.status.as_str()), (99.8, "running"));
    let done = v
        .change_task(&a, id, report(s[3], &key, 100, "测试通过"))
        .unwrap()
        .task;
    assert_eq!((done.progress, done.status.as_str()), (100., "completed"));
}

#[test]
fn simultaneous_initial_claim_and_review_after_reopen() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("vault");
    let mut v = Vault::open(&root).unwrap();
    let project = register(&mut v, &tmp.path().join("a"));
    let id = v
        .create_project_task(&project, draft(vec![], true), None)
        .unwrap()
        .task
        .id;
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let claims: Vec<_> = (0..2)
        .map(|_| {
            let (project, id, barrier, root) =
                (project.clone(), id.clone(), barrier.clone(), root.clone());
            std::thread::spawn(move || {
                let mut db = Vault::open(&root).unwrap();
                barrier.wait();
                db.change_task(
                    &project,
                    &id,
                    TaskChange::Claim {
                        stage_id: None,
                        agent: "Codex".into(),
                        initial: vec![StageDraft {
                            id: None,
                            name: "测试".into(),
                            weight: None,
                        }],
                        edit_token: None,
                        takeover: false,
                    },
                )
            })
        })
        .collect();
    let mut results = claims
        .into_iter()
        .filter_map(|h| h.join().unwrap().ok())
        .collect::<Vec<_>>();
    assert_eq!(results.len(), 1);
    let claim = results.pop().unwrap();
    let stage = &claim.task.stages[0].id;
    let mut adjusted = plan(&claim.task);
    adjusted[0].name = "完成测试".into();
    v.change_task(
        &project,
        &id,
        TaskChange::Adjust {
            token: claim.edit_token.unwrap(),
            stages: adjusted,
        },
    )
    .unwrap();
    let done = v
        .change_task(
            &project,
            &id,
            report(stage, &claim.claim_receipt.unwrap(), 100, "通过"),
        )
        .unwrap()
        .task;
    assert_eq!(done.status, "review");
    drop(v);
    let mut v = Vault::open(&root).unwrap();
    assert_eq!(v.project_task(&project, &id).unwrap().status, "review");
    assert_eq!(
        v.change_task(&project, &id, TaskChange::Accept)
            .unwrap()
            .task
            .status,
        "completed"
    );
    assert_eq!(v.project_task(&project, &id).unwrap().history.len(), 1);
}

#[test]
fn user_weight_overrides_ai_weight() {
    let temp = tempfile::tempdir().unwrap();
    let mut vault = Vault::open(&temp.path().join("vault")).unwrap();
    let p = register(&mut vault, &temp.path().join("app"));
    let r = vault
        .create_project_task(&p, draft(stages(), false), Some("Codex"))
        .unwrap();
    let id = &r.task.id;
    let mut changed = plan(&r.task);
    changed[0].weight = Some(15.);
    changed[1].weight = Some(35.);
    vault
        .change_task(&p, id, TaskChange::UserEdit(draft(changed, false)))
        .unwrap();
    let retry = TaskChange::Adjust {
        token: r.edit_token.unwrap(),
        stages: plan(&r.task),
    };
    assert!(vault
        .change_task(&p, id, retry)
        .unwrap_err()
        .contains("用户设置的权重"));
    assert_eq!(vault.project_task(&p, id).unwrap().stages[0].share, 15.);
}
