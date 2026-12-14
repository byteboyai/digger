//! 写作台左侧栏的纯模型:分节与排序、拖放落点、新文稿的文件名。不碰 IO,也不碰 iced。

use digger_store::writing::{DocStatus, Document, DocumentId, Group, GroupId, GroupKind};

/// 侧栏宽度(逻辑像素)。
pub const WIDTH: f64 = 220.0;
/// 面板内容区窄于这个宽度时不显示侧栏(不改偏好)。
const MIN_PANEL_WIDTH: f64 = 640.0;
/// 文件名主干的字节上限,留出扩展名和重名后缀。
const MAX_STEM_BYTES: usize = 200;

#[derive(Debug, Clone)]
pub struct Section {
    /// `None` = 未分组,固定排在最后。
    pub group: Option<Group>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub id: DocumentId,
    pub title: String,
    /// 只有作品里的文稿有序号。
    pub number: Option<u32>,
    /// 只有栏目里的文稿显示状态。
    pub status: Option<DocStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placement {
    pub group: Option<GroupId>,
    /// `None` = 放末尾(栏目和未分组不看位置)。
    pub index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hover {
    Row(DocumentId),
    Group(Option<GroupId>),
}

/// 作品按手动顺序,栏目按正文保存时间倒序,未分组按创建时间。
pub fn sections(groups: &[Group], documents: &[Document]) -> Vec<Section> {
    let mut ordered: Vec<&Group> = groups.iter().collect();
    ordered.sort_by_key(|group| group.position);
    ordered
        .into_iter()
        .map(Some)
        .chain([None])
        .map(|group| {
            let id = group.map(|g| &g.id);
            let kind = group.map(|g| g.kind);
            let mut members: Vec<&Document> = documents
                .iter()
                .filter(|d| d.group.as_ref() == id)
                .collect();
            match kind {
                Some(GroupKind::Work) => {
                    members.sort_by_key(|d| (d.position, d.created_ms, &d.id.0))
                }
                Some(GroupKind::Column) => {
                    members.sort_by_key(|d| (std::cmp::Reverse(d.updated_ms), &d.id.0))
                }
                None => members.sort_by_key(|d| (d.created_ms, &d.id.0)),
            }
            let rows = members
                .into_iter()
                .zip(1..)
                .map(|(document, number)| Row {
                    id: document.id.clone(),
                    title: document.title.clone(),
                    number: (kind == Some(GroupKind::Work)).then_some(number),
                    status: (kind == Some(GroupKind::Column)).then_some(document.status),
                })
                .collect();
            Section {
                group: group.cloned(),
                rows,
            }
        })
        .collect()
}

/// 松手时该做什么;`None` = 什么都不变(松在侧栏外、原地、栏目或未分组内部拖动)。
pub fn drop_placement(
    sections: &[Section],
    dragged: &DocumentId,
    hover: Option<&Hover>,
) -> Option<Placement> {
    let group_of = |section: &Section| section.group.as_ref().map(|g| g.id.clone());
    let holds = |section: &&Section, id: &DocumentId| section.rows.iter().any(|r| &r.id == id);
    let source = group_of(sections.iter().find(|s| holds(s, dragged))?);
    let (target, index) = match hover? {
        Hover::Row(row) => {
            if row == dragged {
                return None;
            }
            let section = sections.iter().find(|s| holds(s, row))?;
            (section, section.rows.iter().position(|r| &r.id == row))
        }
        Hover::Group(group) => (sections.iter().find(|s| &group_of(s) == group)?, None),
    };
    let group = group_of(target);
    let is_work = target
        .group
        .as_ref()
        .is_some_and(|g| g.kind == GroupKind::Work);
    // 同一组里只有“作品内换到另一行”才有意义。
    if group == source && !(is_work && index.is_some()) {
        return None;
    }
    Some(Placement {
        group,
        index: index.filter(|_| is_work),
    })
}

/// 标题 → 项目根下的文件名;非法字符换成 `-`,重名加 `-2`、`-3`……
pub fn file_name_for(title: &str, taken: impl Fn(&str) -> bool) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => '-',
            c => c,
        })
        .collect();
    let mut stem = cleaned
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_owned();
    while stem.len() > MAX_STEM_BYTES {
        stem.pop();
    }
    if stem.is_empty() {
        stem = "未命名".into();
    }
    let mut name = format!("{stem}.md");
    let mut n = 2;
    while taken(&name) {
        name = format!("{stem}-{n}.md");
        n += 1;
    }
    name
}

/// 侧栏里一行的文字:作品带序号,栏目带状态标记。
pub fn row_label(row: &Row) -> String {
    match (row.number, row.status) {
        (Some(number), _) => format!("{number}  {}", row.title),
        (None, Some(DocStatus::Draft)) => format!("○ {}", row.title),
        (None, Some(DocStatus::Ready)) => format!("● {}", row.title),
        (None, Some(DocStatus::Published)) => format!("✓ {}", row.title),
        (None, None) => row.title.clone(),
    }
}

pub fn sidebar_width(open: bool, panel_width: f64) -> f64 {
    if open && panel_width >= MIN_PANEL_WIDTH {
        WIDTH
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use digger_store::writing::NewlineStyle;

    fn group(id: &str, kind: GroupKind, position: u32) -> Group {
        Group {
            id: GroupId(id.into()),
            name: id.into(),
            kind,
            position,
        }
    }

    fn doc(id: &str, group: Option<&str>, position: u32, created: i64, saved: i64) -> Document {
        Document {
            id: DocumentId(id.into()),
            title: id.to_uppercase(),
            relative_path: format!("{id}.md"),
            revision: 1,
            newline: NewlineStyle::Lf,
            bom: false,
            created_ms: created,
            updated_ms: saved,
            group: group.map(|g| GroupId(g.into())),
            position,
            status: DocStatus::Ready,
        }
    }

    fn sample() -> Vec<Section> {
        sections(
            &[
                group("column", GroupKind::Column, 1),
                group("book", GroupKind::Work, 0),
            ],
            &[
                doc("w2", Some("book"), 1, 1, 9),
                doc("w1", Some("book"), 0, 2, 1),
                doc("old", Some("column"), 0, 3, 10),
                doc("new", Some("column"), 1, 4, 20),
                doc("later", None, 0, 8, 1),
                doc("early", None, 0, 7, 2),
            ],
        )
    }

    fn ids(section: &Section) -> Vec<&str> {
        section.rows.iter().map(|row| row.id.as_str()).collect()
    }

    fn id(value: &str) -> DocumentId {
        DocumentId(value.into())
    }

    #[test]
    fn works_are_numbered_in_manual_order_columns_newest_first_ungrouped_by_creation() {
        let all = sample();
        let names: Vec<_> = all
            .iter()
            .map(|s| s.group.as_ref().map(|g| g.name.as_str()))
            .collect();
        assert_eq!(names, [Some("book"), Some("column"), None]);
        assert_eq!(ids(&all[0]), ["w1", "w2"]);
        assert_eq!(
            all[0].rows.iter().map(|r| r.number).collect::<Vec<_>>(),
            [Some(1), Some(2)]
        );
        assert!(all[0].rows.iter().all(|r| r.status.is_none()));
        assert_eq!(ids(&all[1]), ["new", "old"]);
        assert!(all[1].rows.iter().all(|r| r.number.is_none()));
        assert!(
            all[1]
                .rows
                .iter()
                .all(|r| r.status == Some(DocStatus::Ready))
        );
        assert_eq!(ids(&all[2]), ["early", "later"]);
        assert!(
            all[2]
                .rows
                .iter()
                .all(|r| r.number.is_none() && r.status.is_none())
        );
        // The ungrouped section is there even when nothing is in it.
        assert_eq!(sections(&[], &[]).len(), 1);
    }

    #[test]
    fn a_drop_lands_on_the_row_in_a_work_and_anywhere_elsewhere() {
        let all = sample();
        let book = Some(GroupId("book".into()));
        let place = |dragged: &str, hover: Hover| drop_placement(&all, &id(dragged), Some(&hover));
        assert_eq!(
            place("w2", Hover::Row(id("w1"))),
            Some(Placement {
                group: book.clone(),
                index: Some(0)
            })
        );
        assert_eq!(
            place("early", Hover::Row(id("w2"))),
            Some(Placement {
                group: book.clone(),
                index: Some(1)
            })
        );
        assert_eq!(
            place("w1", Hover::Row(id("old"))),
            Some(Placement {
                group: Some(GroupId("column".into())),
                index: None
            })
        );
        assert_eq!(
            place("w1", Hover::Group(None)),
            Some(Placement {
                group: None,
                index: None
            })
        );
        assert_eq!(
            place("early", Hover::Group(book.clone())),
            Some(Placement {
                group: book.clone(),
                index: None
            })
        );
    }

    #[test]
    fn a_drop_that_would_change_nothing_is_ignored() {
        let all = sample();
        assert_eq!(
            drop_placement(&all, &id("w1"), None),
            None,
            "released outside"
        );
        for (dragged, hover) in [
            ("w1", Hover::Row(id("w1"))),
            ("w1", Hover::Group(Some(GroupId("book".into())))),
            ("new", Hover::Row(id("old"))),
            ("early", Hover::Row(id("later"))),
            ("w1", Hover::Row(id("gone"))),
        ] {
            assert_eq!(
                drop_placement(&all, &id(dragged), Some(&hover)),
                None,
                "{dragged} {hover:?}"
            );
        }
    }

    #[test]
    fn a_title_becomes_a_legal_unused_file_name() {
        let free = |_: &str| false;
        assert_eq!(file_name_for("a/b: c", free), "a-b- c.md");
        assert_eq!(file_name_for("  ", free), "未命名.md");
        assert_eq!(file_name_for(".hidden", free), "hidden.md");
        assert_eq!(file_name_for("..", free), "未命名.md");
        assert_eq!(
            file_name_for("为什么?\"好\"<*>|", free),
            "为什么--好-----.md"
        );
        assert_eq!(
            file_name_for("稿", |name| matches!(name, "稿.md" | "稿-2.md")),
            "稿-3.md"
        );
        let long = file_name_for(&"长".repeat(300), free);
        assert!(long.len() <= 204, "{} bytes", long.len());
    }

    #[test]
    fn the_sidebar_is_hidden_in_a_narrow_panel_or_when_switched_off() {
        assert_eq!(sidebar_width(true, 640.0), 220.0);
        assert_eq!(sidebar_width(true, 639.0), 0.0);
        assert_eq!(sidebar_width(false, 1000.0), 0.0);
    }
}
