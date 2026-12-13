use super::*;
use digger_store::ProjectHost;

fn form(root: &Path, name: &str) -> CreateForm {
    let mut form = CreateForm::default();
    form.set_root_dir(root.to_string_lossy().into_owned());
    form.set_name(name.into());
    form
}

fn host(dir: &Path) -> ProjectHost {
    ProjectHost::open_in_with_outcome(&dir.join("registry.db"), &dir.join("legacy.db"))
        .expect("注册表")
        .0
}

async fn create(dir: &Path, mut form: CreateForm) -> Result<Created, String> {
    let request = form.submit().expect("表单应通过校验");
    create_local(request, host(dir).projects).await
}

#[test]
fn the_name_follows_the_root_dir_until_it_is_edited_by_hand() {
    let mut form = CreateForm::default();
    assert!(form.create_git, "默认勾选初始化 Git");
    form.set_root_dir("/tmp/novel/".into());
    assert_eq!(form.name, "novel");
    form.set_name("draft".into());
    form.set_root_dir("/tmp/other".into());
    assert_eq!(form.name, "draft");
}

#[test]
fn a_bad_name_or_root_is_refused_with_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("taken")).unwrap();
    for name in ["", "   ", " a", "a ", "a/b", "a\\b", "taken"] {
        let mut form = form(dir.path(), name);
        assert_eq!(form.submit(), None, "{name:?}");
        assert!(form.error.is_some(), "{name:?}");
        assert!(!form.busy, "{name:?}");
    }
    for root in ["", "relative/dir"] {
        let mut form = form(Path::new(root), "x");
        assert_eq!(form.submit(), None, "{root:?}");
        assert!(form.error.is_some(), "{root:?}");
    }
}

#[test]
fn a_file_at_the_root_that_shares_the_name_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes");
    std::fs::write(&file, "x").unwrap();
    let mut form = form(&file, "notes");
    assert_eq!(form.submit(), None);
    assert!(form.error.is_some());
}

#[test]
fn a_second_submit_while_creating_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut form = form(dir.path(), "once");
    assert!(form.submit().is_some());
    assert!(form.busy);
    assert_eq!(form.submit(), None);
    assert!(form.error.is_none());
}

#[tokio::test]
async fn creating_writes_the_scaffold_and_registers_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut new = form(dir.path(), "novel");
    new.description = text_editor::Content::with_text("长篇草稿");
    let created = create(dir.path(), new).await.expect("创建成功");
    let target = dir.path().join("novel");
    assert_eq!(created.info.name, "novel");
    assert!(
        created.failed_steps.is_empty(),
        "{:?}",
        created.failed_steps
    );
    assert!(target.join("README.md").is_file());
    assert!(target.join(".digger/description.md").is_file());
    assert!(!target.join(".dozer").exists(), "不得创建 .dozer");
    assert!(target.join(".git").is_dir());
    assert_eq!(
        dozer_panel_project::meta::load_description(&target).as_deref(),
        Some("长篇草稿")
    );
}

#[tokio::test]
async fn unchecking_git_leaves_no_repository() {
    let dir = tempfile::tempdir().unwrap();
    let mut new = form(dir.path(), "plain");
    new.create_git = false;
    create(dir.path(), new).await.expect("创建成功");
    assert!(dir.path().join("plain/README.md").is_file());
    assert!(!dir.path().join("plain/.git").exists());
}

#[tokio::test]
async fn a_root_named_like_the_project_is_reused_without_overwriting_it() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("book");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("README.md"), "原有正文").unwrap();
    // 目录是以前用 `.dozer/` 记的。
    std::fs::create_dir_all(root.join(".dozer")).unwrap();
    std::fs::write(root.join(".dozer/description.md"), "原有描述").unwrap();
    create(dir.path(), form(&root, "book"))
        .await
        .expect("复用已有目录");
    assert!(!root.join("book").exists(), "不嵌一层同名目录");
    assert_eq!(
        std::fs::read_to_string(root.join("README.md")).unwrap(),
        "原有正文"
    );
    assert_eq!(
        dozer_panel_project::meta::load_description(&root).as_deref(),
        Some("原有描述")
    );
}

#[tokio::test]
async fn a_failed_scaffold_step_is_reported_but_the_project_still_registers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("odd");
    std::fs::create_dir_all(&root).unwrap();
    // `.digger` 被同名文件占住:缓存目录那一步必然失败。
    std::fs::write(root.join(".digger"), "x").unwrap();
    let created = create(dir.path(), form(&root, "odd"))
        .await
        .expect("项目照常创建");
    assert!(
        created.failed_steps.contains(&"缓存目录"),
        "{:?}",
        created.failed_steps
    );
}
