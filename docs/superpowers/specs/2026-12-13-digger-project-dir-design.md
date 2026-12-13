# Digger 的项目数据目录改为 `.digger/`(设计)

日期:2026-12-13。状态:已批准。

## 问题

Digger 复用的项目面板库把描述与文档链接写在项目的 `.dozer/` 里;删除项目的"仅删除登记和缓存"
还会把整个 `.dozer/` 移进废纸篓——同一目录若被 Dozer 使用,它的配置随之丢失。
而 Digger 自己的稿件数据库与草稿恢复文件在 `.digger/` 里。

## 决定

1. 面板库的目录名由产品指定(`dozer_panel_project::dir::configure`):Dozer 默认 `.dozer`,
   整个目录归面板;Digger 用 `.digger`,目录与稿件数据共用。
2. 旧项目的 `.digger/` 里没有 `description.md` / `links.json` 时,从 `.dozer/` 复制一次;
   `.dozer/` 保持原样。两边此后各记各的。
3. Digger 删除项目时只移走 `.digger/` 里的这两个文件,稿件数据库与草稿不动,`.dozer/` 不动。

做法上没有只改 Digger 的选项:目录名写死在库里,要么改库,要么复制一份库。

取代 `2026-12-13-local-project-create-design.md` 里"新建的项目与 Dozer 建出来的一样,
两个应用可混用"的说法。

## 发布顺序

Dozer 分支 `feat/panel-project-dir`(基于 `libs-2026-12-12`)→ 打新库标签并推送 →
Digger 把 `dozer-*` 依赖换到新标签、更新 `Cargo.lock` → 合并。标签发布前,Digger 的
改动只能靠本地 `[patch]` 编译,不能推送。
