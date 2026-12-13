//! "新建本地项目"对话框的表单与落盘(设计 `2026-12-13-local-project-create-design.md`)。
//! 规则照 Dozer 的 `project_create`;这里不碰界面,只管校验与建目录 / 初始化 / 登记。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use byteui::interaction::icons::{self, IconKind};
use byteui::theme::{color, font, icon_size};
use dozer_model::ProjectInfo;
use dozer_services::ProjectService;
use iced::widget::{button, column, container, row, text, text_editor};
use iced::{Element, Length};

/// 校验通过、可以落盘的一次创建。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub target: PathBuf,
    pub description: String,
    pub create_git: bool,
}

/// 创建结果:登记好的项目,外加没跑成的初始化步骤(项目照常打开,只做提示)。
#[derive(Debug, Clone)]
pub struct Created {
    pub info: ProjectInfo,
    pub failed_steps: Vec<&'static str>,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// 取消 / Esc。创建进行中忽略。
    Cancel,
    RootDirChanged(String),
    PickRootDir,
    /// 选择器返回(取消为 `None`)。
    RootDirPicked(Option<PathBuf>),
    NameChanged(String),
    Description(text_editor::Action),
    CreateGitToggled(bool),
    Submit,
    Done(Result<Created, String>),
}

pub struct CreateForm {
    pub root_dir: String,
    pub name: String,
    /// 手改过名称后,根目录再变化就不拿推导值覆盖。
    name_touched: bool,
    pub description: text_editor::Content,
    pub create_git: bool,
    pub error: Option<String>,
    pub busy: bool,
}

impl Default for CreateForm {
    fn default() -> Self {
        Self {
            root_dir: String::new(),
            name: String::new(),
            name_touched: false,
            description: text_editor::Content::new(),
            create_git: true,
            error: None,
            busy: false,
        }
    }
}

impl CreateForm {
    pub fn set_root_dir(&mut self, dir: String) {
        if !self.name_touched {
            self.name = Path::new(dir.trim())
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
        }
        self.root_dir = dir;
        self.error = None;
    }

    pub fn set_name(&mut self, name: String) {
        self.name = name;
        self.name_touched = true;
        self.error = None;
    }

    /// 校验并进入"创建中";不通过则把原因放进 `error`。创建中重复提交返回 `None`。
    pub fn submit(&mut self) -> Option<Request> {
        if self.busy {
            return None;
        }
        match self.check() {
            Ok(request) => {
                self.error = None;
                self.busy = true;
                Some(request)
            }
            Err(e) => {
                self.error = Some(e);
                None
            }
        }
    }

    fn check(&self) -> Result<Request, String> {
        let name = self.name.as_str();
        if name.trim().is_empty() {
            return Err("项目名称不能为空".into());
        }
        if name.trim() != name {
            return Err("项目名称首尾不能有空格".into());
        }
        if name.contains(['/', '\\']) {
            return Err("项目名称不能包含 / 或 \\".into());
        }
        let root = Path::new(&self.root_dir);
        // 空串或相对路径会把项目建到进程当前目录下(从访达启动时是 `/`)。
        if !root.is_absolute() {
            return Err("请选择根目录(绝对路径)".into());
        }
        // 名称与根目录最后一段同名:根目录本身就是项目目录,不再嵌一层。
        let collapses = root.file_name().is_some_and(|n| n == name);
        let target = if collapses {
            root.to_path_buf()
        } else {
            root.join(name)
        };
        if target.exists() {
            if !collapses {
                return Err(format!("目标目录已存在: {}", target.display()));
            }
            if !target.is_dir() {
                return Err(format!("目标路径上已有同名文件: {}", target.display()));
            }
        }
        Ok(Request {
            target,
            description: self.description.text(),
            create_git: self.create_git,
        })
    }
}

/// 建目录 → 写描述 → 初始化(README / `.digger` / 文档索引 / 可选 git)→ 登记。
/// 目录、描述、登记失败即整体失败(已建的目录不删);初始化步骤失败只记下来。
pub async fn create_local(
    request: Request,
    projects: Arc<dyn ProjectService>,
) -> Result<Created, String> {
    let path = request.target.to_string_lossy().into_owned();
    let failed_steps = tokio::task::spawn_blocking(move || prepare_folder(&request))
        .await
        .map_err(|e| format!("内部错误: {e}"))??;
    match projects.open_project(path).await {
        Ok(Some(info)) => Ok(Created { info, failed_steps }),
        Ok(None) => Err("项目目录建好了,但无法打开".into()),
        Err(e) => Err(format!("登记项目失败: {e}")),
    }
}

fn prepare_folder(request: &Request) -> Result<Vec<&'static str>, String> {
    use dozer_panel_project::{meta, scaffold};

    let target = &request.target;
    std::fs::create_dir_all(target).map_err(|e| format!("创建目录失败: {e}"))?;
    // 在写任何东西之前:复用的旧目录里若有 `.dozer/` 的描述与链接,先带过来。
    crate::project_dir::adopt_legacy(target);
    // 空描述不写:折叠复用已有目录时,写空串会清掉原来的描述。
    if !request.description.trim().is_empty() {
        meta::write_description(target, &request.description)
            .map_err(|e| format!("写入项目描述失败: {e}"))?;
    }
    Ok(scaffold::run_sync_steps(target, !request.create_git)
        .into_iter()
        .filter(|(_, result)| matches!(result, scaffold::ScaffoldStepResult::Failed(_)))
        .map(|(key, _)| step_label(&key))
        .collect())
}

fn step_label(key: &str) -> &'static str {
    match key {
        "scaffold.step.dir" => "缓存目录",
        "scaffold.step.readme" => "README",
        "scaffold.step.git" => "Git 仓库",
        "scaffold.step.docs" => "项目文档",
        _ => "其它",
    }
}

/// 对话框卡片(不带遮罩;遮罩与居中由弹窗窗口负责)。
pub fn card(form: &CreateForm) -> Element<'_, Message> {
    let tokens = color::current();
    let label = |s: &'static str| text(s).size(font::label()).color(tokens.dim);
    let pick = button(icons::view(
        IconKind::FolderOpen,
        icon_size::row(),
        tokens.dim,
    ))
    .padding(2)
    .style(button::text)
    .on_press(Message::PickRootDir);
    let root = byteui::form::input_text::view_with_suffix(
        "项目放在哪个目录下",
        &form.root_dir,
        false,
        None,
        false,
        Some(Message::Submit),
        Message::RootDirChanged,
        pick.into(),
    );
    let name = byteui::form::input_text::view(
        "项目名称",
        &form.name,
        false,
        None,
        false,
        Some(Message::Submit),
        false,
        Message::NameChanged,
    );
    let description = byteui::form::text_area::view(
        &form.description,
        "可以留空",
        None,
        false,
        Some(88.0),
        Message::Description,
    );
    let git = byteui::form::checkbox::view(
        "初始化 Git 仓库",
        form.create_git,
        Message::CreateGitToggled,
    );
    let cancel = button(text("取消").size(font::body()))
        .padding([6, 16])
        .style(byteui::feedback::dialog::action_button_style(tokens.dim))
        .on_press_maybe((!form.busy).then_some(Message::Cancel));
    let create = button(text(if form.busy { "创建中…" } else { "创建" }).size(font::body()))
        .padding([6, 16])
        .style(byteui::feedback::dialog::action_button_style(tokens.gold))
        .on_press_maybe((!form.busy).then_some(Message::Submit));
    let mut body = column![
        text("创建项目").size(font::subtitle()).color(tokens.cream),
        column![label("根目录"), root].spacing(4),
        column![label("项目名称"), name].spacing(4),
        column![label("描述"), description].spacing(4),
        git,
    ]
    .spacing(12);
    if let Some(error) = &form.error {
        body = body.push(text(error.clone()).size(font::body()).color(tokens.red));
    }
    body = body.push(byteui::feedback::dialog::actions(
        row![cancel, create].spacing(8),
    ));
    container(body)
        .padding(20)
        .width(Length::Fill)
        .style(byteui::feedback::dialog::card_style)
        .into()
}

#[cfg(test)]
mod tests;
