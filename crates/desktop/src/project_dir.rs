//! 项目里 Digger 的数据目录是 `.digger/`(稿件数据库也在这里),不是 Dozer 的 `.dozer/`。
//! 共享的项目面板库按这里的配置读写;删除项目时它只移走面板自己的两个文件。

use std::path::Path;

use dozer_panel_project::dir;

/// 告诉项目面板库用哪个目录。进程级、只认第一次,重复调用无害。
pub fn install() {
    dir::configure(dir::ProjectDir {
        name: ".digger",
        exclusive: false,
    });
}

/// 旧项目的描述与文档链接写在 `.dozer/` 里:`.digger/` 里还没有时复制一份过来。
/// `.dozer/` 保持原样(Dozer 可能在用同一个目录);两边此后各记各的。
pub fn adopt_legacy(repo: &Path) {
    install();
    let new = dir::path(repo);
    // `.digger` 是符号链接时不往里写(稿件库同样拒绝这种目录)。
    if new.is_symlink() {
        return;
    }
    for file in [dir::DESCRIPTION_FILE, dir::LINKS_FILE] {
        let from = repo.join(dir::DEFAULT.name).join(file);
        let to = new.join(file);
        if !from.is_file() || to.exists() {
            continue;
        }
        if let Err(e) = std::fs::create_dir_all(&new).and_then(|()| std::fs::copy(&from, &to)) {
            eprintln!("digger: 复制 {} 失败: {e}", from.display()); // cli-output
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy(repo: &Path, file: &str, content: &str) {
        std::fs::create_dir_all(repo.join(".dozer")).unwrap();
        std::fs::write(repo.join(".dozer").join(file), content).unwrap();
    }

    fn read(path: std::path::PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn old_description_and_links_are_copied_once_and_left_in_place() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path();
        legacy(root, "description.md", "旧描述");
        legacy(root, "links.json", "{}");
        legacy(root, "ssh_hosts.json", "[]");
        adopt_legacy(root);
        assert_eq!(read(root.join(".digger/description.md")), "旧描述");
        assert_eq!(read(root.join(".digger/links.json")), "{}");
        assert!(
            !root.join(".digger/ssh_hosts.json").exists(),
            "别的文件不搬"
        );
        assert_eq!(read(root.join(".dozer/description.md")), "旧描述");

        std::fs::write(root.join(".digger/description.md"), "新描述").unwrap();
        legacy(root, "description.md", "Dozer 又改了");
        adopt_legacy(root);
        assert_eq!(read(root.join(".digger/description.md")), "新描述");
    }

    #[test]
    fn a_project_without_old_files_is_not_written_to() {
        let repo = tempfile::tempdir().unwrap();
        adopt_legacy(repo.path());
        assert_eq!(std::fs::read_dir(repo.path()).unwrap().count(), 0);
    }
}
