use super::*;
use crate::storage::{ProjectInput, TaskDraft};

fn project(vault: &mut Vault, cwd: &Path) -> String {
    fs::create_dir_all(cwd).unwrap();
    vault
        .save_project(ProjectInput {
            root: cwd.display().to_string(),
            folder: true,
            git: false,
            default_basis: "folder".into(),
        })
        .unwrap()
        .id
}
async fn ok(client: &Client, name: &str, args: Value) -> Value {
    let mut result = client.call(name, args).await;
    assert_eq!(result["isError"], false, "{result}");
    result["structuredContent"].take()
}

#[tokio::test]
async fn project_tasks_inherit_edits_and_preserve_parallel_reports() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let cwd = dir.path().join("app");
    let mut vault = Vault::open(&root).unwrap();
    let project_id = project(&mut vault, &cwd);
    let a = Client::start(&dir.path().join("one"), &root, &cwd).await;
    let b = Client::start(&dir.path().join("two"), &root, &cwd).await;
    let planned=ok(&a,"create_project_task",json!({"cwd":cwd,"agent":"DeepSeek","title":"登录","stages":[{"name":"接口"},{"name":"页面"}]})).await;
    let task = &planned["task"]["id"];
    let s = &planned["task"]["stages"][0]["id"];
    let t = &planned["task"]["stages"][1]["id"];
    let token = &planned["editToken"];
    let first = ok(
        &a,
        "claim_project_task",
        json!({"cwd":cwd,"taskId":task,"stageId":s,"agent":"DeepSeek","editToken":token}),
    )
    .await;
    let second = ok(
        &b,
        "claim_project_task",
        json!({"cwd":cwd,"taskId":task,"stageId":t,"agent":"Gemini"}),
    )
    .await;
    let report = |stage: &Value, receipt: &Value, p: u8| json!({"cwd":cwd,"taskId":task,"stageId":stage,"claimReceipt":receipt,"progress":p,"message":"推进开发"});
    let (one, two) = tokio::join!(
        ok(
            &a,
            "report_stage_progress",
            report(s, &first["claimReceipt"], 40)
        ),
        ok(
            &b,
            "report_stage_progress",
            report(t, &second["claimReceipt"], 60)
        )
    );
    assert_ne!(one["reportId"], two["reportId"]);
    let read = json!({"cwd":cwd,"taskId":task});
    let snapshot = ok(&b, "get_project_task", read.clone()).await;
    assert_eq!(snapshot["task"]["progress"], 50.);
    assert_eq!(snapshot["task"]["history"].as_array().unwrap().len(), 2);
    assert_eq!(
        vault
            .project_task(&project_id, task.as_str().unwrap())
            .unwrap()
            .progress,
        50.
    );
    for secret in [token, &first["claimReceipt"], &second["claimReceipt"]] {
        assert!(!snapshot.to_string().contains(secret.as_str().unwrap()));
    }
    let takeover = json!({"cwd":cwd,"taskId":task,"stageId":s,"agent":"Codex"});
    assert_eq!(
        b.call("claim_project_task", takeover.clone()).await["isError"],
        true
    );
    assert_eq!(ok(&b, "get_project_task", read.clone()).await, snapshot);
    let inherited = ok(&b, "take_over_task_stage", takeover).await;
    assert_eq!(inherited["task"]["progress"], 50.);
    assert_ne!(inherited["editToken"], *token);
    let edit = |key: &Value| json!({"cwd":cwd,"taskId":task,"editToken":key,"stages":[{"id":s,"name":"登录接口","weight":40},{"id":t,"name":"页面"}]});
    assert_eq!(
        a.call("update_task_stages", edit(token)).await["isError"],
        true
    );
    assert_eq!(
        a.call(
            "report_stage_progress",
            report(s, &first["claimReceipt"], 90)
        )
        .await["isError"],
        true
    );
    let update = ok(&b, "update_task_stages", edit(&inherited["editToken"])).await;
    assert_eq!(update["task"]["progress"], 52.);
    ok(
        &b,
        "report_stage_progress",
        report(s, &inherited["claimReceipt"], 80),
    )
    .await;
    let latest = ok(
        &b,
        "report_stage_progress",
        report(t, &second["claimReceipt"], 70),
    )
    .await;
    assert_eq!(latest["task"]["progress"], 74.);
    let saved = ok(&a, "get_project_task", read).await;
    let history = saved["task"]["history"].as_array().unwrap();
    assert_eq!(history.len(), 4);
    assert_eq!(history[1]["agent"], "Codex");
    assert_eq!(history[1]["stageName"], "登录接口");
    assert_eq!(
        ok(&a, "list_project_tasks", json!({"cwd":cwd})).await["tasks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn project_tasks_only_one_claim_per_stage_and_active_vault() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("vault");
    let cwd = dir.path().join("app");
    let data_dir = dir.path().join("one");
    let mut vault = Vault::open(&root).unwrap();
    let project_id = project(&mut vault, &cwd);
    let draft: TaskDraft = serde_json::from_value(
        json!({"title":"用户需求","stages":[{"name":"用户预设","weight":100}]}),
    )
    .unwrap();
    let task = vault
        .create_project_task(&project_id, draft, None)
        .unwrap()
        .task;
    let a = Client::start(&data_dir, &root, &cwd).await;
    let b = Client::start(&dir.path().join("two"), &root, &cwd).await;
    let list = json!({"cwd":cwd});
    let pending = ok(&a, "list_project_tasks", list.clone()).await;
    assert_eq!(pending["tasks"][0]["id"], task.id);
    assert!(pending["tasks"][0]["stages"][0]["owner"].is_null());
    let claim = json!({"cwd":cwd,"taskId":task.id,"stageId":task.stages[0].id,"agent":"Codex"});
    let (left, right) = tokio::join!(
        a.call("claim_project_task", claim.clone()),
        b.call("claim_project_task", claim.clone())
    );
    assert_ne!(left["isError"], right["isError"]);
    let success = if left["isError"] == false {
        left
    } else {
        right
    };
    let mut report = json!({"cwd":cwd,"taskId":task.id,"stageId":task.stages[0].id,"claimReceipt":"Codex","progress":10,"message":"开始"});
    assert_eq!(
        b.call("report_stage_progress", report.clone()).await["isError"],
        true
    );
    report["claimReceipt"] = success["structuredContent"]["claimReceipt"].clone();
    ok(&a, "report_stage_progress", report.clone()).await;
    let next = ok(&b, "take_over_task_stage", claim).await;
    assert!(next.get("editToken").is_none());
    assert_eq!(
        a.call("report_stage_progress", report.clone()).await["isError"],
        true
    );
    report["claimReceipt"] = next["claimReceipt"].clone();
    let other = dir.path().join("other");
    let mut second = Vault::open(&other).unwrap();
    project(&mut second, &cwd);
    fs::write(
        data_dir.join("workspace.json"),
        json!({"root":other}).to_string(),
    )
    .unwrap();
    assert_eq!(
        ok(&a, "list_project_tasks", list.clone()).await["tasks"],
        json!([])
    );
    assert_eq!(
        a.call("report_stage_progress", report.clone()).await["isError"],
        true
    );
    fs::write(
        data_dir.join("workspace.json"),
        json!({"root":root}).to_string(),
    )
    .unwrap();
    ok(&a, "report_stage_progress", report).await;
    let saved = vault.project_task(&project_id, &task.id).unwrap();
    assert_eq!(saved.history.len(), 2);
    assert_ne!(
        saved.history[0].assignment_id,
        saved.history[1].assignment_id
    );
    assert_eq!(saved.history[0].agent, saved.history[1].agent);
    assert_eq!(saved.stages[0].share, 100.);
}
