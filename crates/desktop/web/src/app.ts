// 正常运行:挂载编辑器,向 Rust 说 ready,文档由 Rust 在 open 里给出(页面不自带语料)。
import type { Engine } from "./engine";
import { post } from "./bridge";

export function baseStyle() {
  document.documentElement.dataset.theme = window.__DIGGER_THEME__ ?? "light";
  const style = document.createElement("style");
  style.textContent = `:root{--editor-bg:#fbfaf7;--editor-fg:#1d1d1b;--editor-code:#eee;--editor-link:#2a62c9;--editor-muted:#555;--editor-border:#bbb;--editor-selection:#cde0ff;color-scheme:light}
  :root[data-theme="dark"]{--editor-bg:#161820;--editor-fg:#e6e1d5;--editor-code:#292c36;--editor-link:#9bb8ff;--editor-muted:#b0abb5;--editor-border:#51545e;--editor-selection:#3c4965;color-scheme:dark}
  html,body{margin:0;height:100%;background:var(--editor-bg);color:var(--editor-fg)}
  body{display:flex;align-items:stretch}
  #editor{flex:1;min-width:0;height:100%;overflow:auto;font:17px/1.8 -apple-system,"PingFang SC",sans-serif}
  #outline{flex:0 0 220px;width:220px;height:100%;overflow:auto;box-sizing:border-box;padding:20px 10px;
    border-left:1px solid var(--editor-border);font:13px/1.7 -apple-system,"PingFang SC",sans-serif;color:var(--editor-muted)}
  #outline[hidden]{display:none}
  #outline button{display:block;width:100%;border:0;border-radius:6px;background:transparent;color:inherit;
    font:inherit;text-align:left;padding:2px 6px;cursor:pointer;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  #outline button:hover{background:var(--editor-code);color:var(--editor-fg)}
  #outline button.current{color:var(--editor-fg);font-weight:600}
  #outline .outline-empty{margin:0;padding:0 6px;color:var(--editor-muted)}
  @media (max-width: 719px){
    #outline{position:fixed;top:0;right:0;bottom:0;width:min(260px,80vw);flex:none;z-index:20;background:var(--editor-bg);
      box-shadow:-6px 0 24px rgba(0,0,0,.18)}
  }`;
  document.head.appendChild(style);
}

export function startApp(e: Engine) {
  baseStyle();
  e.mount(document.getElementById("editor")!);
  window.addEventListener("error", (ev) => post({ t: "info", name: "page error", detail: ev.message }));
  if (e.rust) e.rust.start(e.name);
  else post({ t: "ready", protocol: 2, engine: e.name });
}
