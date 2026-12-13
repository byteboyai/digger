# Local Project Create Implementation Plan

**Spec:** `docs/superpowers/specs/2026-12-13-local-project-create-design.md`

**Execution:** native (in this session), test first, branch `feat/local-project-create`.

## Global Constraints

- No new dependencies; reuse `dozer-panel-project` (`meta`, `scaffold`) at the pinned tag.
- Opening an existing folder still writes nothing.
- UI copy is Chinese, matching the rest of the shell.

## Review Focus

Empty or relative root dir; name equal to the root's last segment (reuse, never overwrite);
double submit / cancel while creating; a file sitting at the target path; scaffold step failure.

### Task 1: form and creation logic — `crates/desktop/src/projects/create.rs`

- `CreateForm` (root_dir, name, name_touched, description, create_git, error, busy)
- `CreateForm::submit() -> Option<Request>`: validates, sets `error` or `busy`
- `async create_local(Request, Arc<dyn ProjectService>) -> Result<Created, String>`
- `Created { info: ProjectInfo, failed_steps: Vec<&'static str> }`
- Tests: name derivation and manual edit; each validation rule; collapse reuse keeps README and
  description; git on/off; non-absolute root rejected.

### Task 2: shell wiring

- `projects::Message::{NewProject, Create(create::Message)}`, `ProjectsState::create_form()`
- `ModalKind::ProjectCreate`, card view, Esc, non-macOS overlay fallback
- Tests in `product/tests/home.rs`: dialog opens as modal; cancel closes; cancel while busy is
  ignored; success opens the tab and leaves home; failure keeps the dialog.

### Task 3: entries

- Home footer "创建项目" beside "打开项目"; "＋" menu item with `IconKind::FolderPlus`.
- Full gate: `cargo test --workspace`, clippy `-D warnings`, fmt; then manual acceptance.
