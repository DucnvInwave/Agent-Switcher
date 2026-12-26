import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import antigravityIcon from "./assets/antigravity.webp";
import claudeIcon from "./assets/claude.webp";
import codexIcon from "./assets/codex.webp";
import emptyArt from "./assets/empty.webp";

type AgentId = "claude" | "codex" | "antigravity";
type Kind = "account" | "api" | "proxy";
type AuthStyle = "bearer" | "apikey";

interface Profile {
  id: string;
  agent: AgentId;
  kind: Kind;
  name: string;
  email: string;
  base_url: string;
  model: string;
  auth_style: AuthStyle;
  env: Record<string, string>;
  hint: string;
}

interface AgentView {
  agent: AgentId;
  title: string;
  installed: boolean;
  active: string | null;
  profiles: Profile[];
  warning: string | null;
}

const ICONS: Record<AgentId, string> = { claude: claudeIcon, codex: codexIcon, antigravity: antigravityIcon };
const ACCOUNT: Record<AgentId, string> = {
  claude: "Gói Claude Pro, Max, Team hoặc Enterprise",
  codex: "Gói ChatGPT của bạn",
  antigravity: "Tài khoản Google của bạn",
};
const VENDOR: Record<AgentId, string> = { claude: "Anthropic", codex: "OpenAI", antigravity: "Google Gemini" };
const URL_HINT: Record<AgentId, string> = {
  claude: "https://llm.congty.com",
  codex: "https://llm.congty.com/v1",
  antigravity: "https://llm.congty.com",
};

let agents: AgentView[] = [];
let selected = (localStorage.getItem("agent") as AgentId | null) ?? "claude";
let busy = false;
let fatal = "";

const side = document.getElementById("side")!;
const main = document.getElementById("main")!;
const toastBox = document.getElementById("toast")!;

type Child = Node | string | null | false;
type Props = Record<string, string | boolean | ((event: Event) => void)>;

function h<K extends keyof HTMLElementTagNameMap>(tag: K, props: Props = {}, ...children: Child[]) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (typeof value === "function") node.addEventListener(name, value);
    else if (typeof value === "boolean") node.toggleAttribute(name, value);
    else node.setAttribute(name, value);
  }
  node.append(...children.filter((c): c is Node | string => c !== null && c !== false));
  return node;
}

function iconButton(label: string, path: string, click: () => void) {
  const button = h("button", { class: "icon", title: label, "aria-label": label, click, disabled: busy });
  button.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${path}"/></svg>`;
  return button;
}

let toastTimer = 0;
function toast(text: string) {
  // A modal dialog covers everything outside it.
  (document.querySelector("dialog[open]") ?? document.body).append(toastBox);
  toastBox.textContent = text;
  toastBox.classList.add("show");
  clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => toastBox.classList.remove("show"), 4500);
}

const message = (error: unknown) => {
  const text = String(error);
  return text.charAt(0).toUpperCase() + text.slice(1);
};

/** Runs a command that returns the new state. */
async function change(command: string, args: Record<string, unknown>, done?: string) {
  if (busy) return;
  busy = true;
  render();
  try {
    agents = await invoke<AgentView[]>(command, args);
    if (done) toast(done);
  } catch (error) {
    toast(message(error));
  } finally {
    busy = false;
    render();
  }
}

async function refresh() {
  if (busy) return;
  try {
    agents = await invoke<AgentView[]>("state");
    fatal = "";
  } catch (error) {
    fatal = message(error);
  }
  render();
}

function describe(profile: Profile) {
  if (profile.kind === "account") {
    return ["Tài khoản cá nhân", profile.email !== profile.name && profile.email].filter(Boolean).join(" · ");
  }
  const key = profile.hint ? `key …${profile.hint}` : "";
  const source = profile.kind === "api" ? `API ${VENDOR[profile.agent]}` : profile.base_url;
  return [source, key, profile.model].filter(Boolean).join(" · ");
}

function card(view: AgentView, profile: Profile) {
  const active = view.active === profile.id;
  return h(
    "div",
    { class: active ? "card on" : "card" },
    h("div", { class: "info" }, h("b", {}, profile.name), h("div", { class: "muted", title: describe(profile) }, describe(profile))),
    h(
      "div",
      { class: "acts" },
      profile.kind !== "account" &&
        iconButton("Kiểm tra kết nối", "M22 12h-4l-3 8L9 4l-3 8H2", async () => {
          toast("Đang kiểm tra…");
          toast(await invoke<string>("check_profile", { id: profile.id }).catch(message));
        }),
      iconButton("Sửa", "M12 20h9M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z", () => editForm(view, profile.kind, profile)),
      !active && iconButton("Xoá", "M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14M10 11v5M14 11v5", () => confirmRemove(profile)),
      active
        ? h("span", { class: "used" }, "Đang dùng")
        : h(
            "button",
            {
              class: "btn main",
              disabled: busy,
              "aria-label": `Dùng ${profile.name}`,
              click: () =>
                change("activate", { id: profile.id }, `Đã chuyển ${view.title} sang ${profile.name}. Mở phiên ${view.title} mới để áp dụng.`),
            },
            "Dùng",
          ),
    ),
  );
}

function render() {
  const view = agents.find((a) => a.agent === selected) ?? agents[0];
  side.replaceChildren(
    ...agents.map((a) =>
      h(
        "button",
        {
          class: "nav",
          "aria-current": String(a === view),
          click: () => {
            selected = a.agent;
            localStorage.setItem("agent", selected);
            render();
          },
        },
        h("img", { src: ICONS[a.agent], alt: "" }),
        h("span", {}, h("b", {}, a.title), h("small", {}, a.profiles.find((p) => p.id === a.active)?.name ?? "Chưa chọn")),
      ),
    ),
    h("div", { class: "grow", "data-tauri-drag-region": "" }),
    ...footer,
    ...updateBox().filter((c): c is Node => c instanceof Node),
  );

  if (!view) {
    main.replaceChildren(h("p", { class: fatal ? "note bad" : "muted" }, fatal || "Đang tải…"));
    return;
  }
  const add = () => chooseKind(view);
  main.replaceChildren(
    h(
      "header",
      { "data-tauri-drag-region": "" },
      h(
        "div",
        { "data-tauri-drag-region": "" },
        h("h1", {}, view.title),
        !view.installed && h("p", { class: "muted" }, `Chưa tìm thấy ${view.title} trên máy này`),
      ),
      h("button", { class: "btn", disabled: busy, click: add }, "Thêm tài khoản"),
    ),
    fatal ? h("p", { class: "note bad" }, fatal) : "",
    view.warning ? h("p", { class: "note bad" }, message(view.warning)) : "",
    view.profiles.length
      ? h("div", { class: "list" }, ...view.profiles.map((p) => card(view, p)))
      : h(
          "div",
          { class: "empty" },
          h("img", { src: emptyArt, alt: "" }),
          h("h2", {}, `Chưa có tài khoản ${view.title}`),
          h("p", { class: "muted" }, "Thêm tài khoản cá nhân, API key hoặc proxy công ty, rồi chuyển qua lại bằng một cú bấm."),
          h(
            "div",
            { class: "row" },
            h("button", { class: "btn main", disabled: busy, click: add }, "Thêm tài khoản"),
            h("button", { class: "btn", disabled: busy, click: () => change("import_current", { agent: view.agent }) }, "Lấy tài khoản đang dùng"),
          ),
        ),
  );
}

function open(title: string, ...children: Child[]) {
  const dialog = h("dialog", { "aria-label": title }, h("h2", {}, title), ...children);
  dialog.addEventListener("close", () => {
    document.body.append(toastBox);
    dialog.remove();
  });
  document.body.append(dialog);
  dialog.showModal();
  return dialog;
}

function chooseKind(view: AgentView) {
  const option = (title: string, text: string, pick: () => void, disabled = false) =>
    h(
      "button",
      {
        class: "kind",
        disabled,
        click: () => {
          dialog.close();
          pick();
        },
      },
      h("b", {}, title),
      h("span", { class: "muted" }, text),
    );
  const dialog = open(
    `Thêm tài khoản ${view.title}`,
    h(
      "div",
      { class: "kinds" },
      option(
        "Tài khoản cá nhân",
        view.installed ? `${ACCOUNT[view.agent]}, đăng nhập qua trình duyệt` : `Cần cài ${view.title} trước`,
        () => signIn(view),
        !view.installed,
      ),
      option(`API ${VENDOR[view.agent]}`, "Dùng API key chính chủ", () => editForm(view, "api")),
      option("Proxy công ty", "Dùng URL và key do công ty cấp", () => editForm(view, "proxy")),
    ),
    h("div", { class: "end", style: "margin-top:16px" }, h("button", { class: "btn", click: () => dialog.close() }, "Huỷ")),
  );
}

function parseEnv(text: string) {
  const env: Record<string, string> = {};
  for (const line of text.split("\n").map((l) => l.trim()).filter(Boolean)) {
    const at = line.indexOf("=");
    if (at < 1) throw `dòng "${line}" phải có dạng TÊN=giá trị`;
    env[line.slice(0, at).trim()] = line.slice(at + 1).trim();
  }
  return env;
}

function editForm(view: AgentView, kind: Kind, profile?: Profile) {
  const input = (name: string, value: string, extra: Props = {}) =>
    h("input", { name, value, autocomplete: "off", spellcheck: "false", autocapitalize: "off", ...extra });
  const field = (label: string, control: HTMLElement, hint?: string) =>
    h("label", { class: "field" }, label, control, hint ? h("small", {}, hint) : null);

  const name = input("name", profile?.name ?? "", { required: true, placeholder: kind === "proxy" ? "Công ty" : "Cá nhân" });
  const url = input("url", profile?.base_url ?? "", { required: true, type: "url", placeholder: URL_HINT[view.agent] });
  const key = input("key", "", {
    type: "password",
    required: !profile?.hint,
    placeholder: profile?.hint ? `Giữ key hiện tại (…${profile.hint})` : "",
  });
  const model = input("model", profile?.model ?? "", { placeholder: "Mặc định" });
  const env = h("textarea", { name: "env", spellcheck: "false", placeholder: "API_TIMEOUT_MS=600000" });
  env.value = Object.entries(profile?.env ?? {}).map(([k, v]) => `${k}=${v}`).join("\n");
  const style = (value: AuthStyle, label: string) =>
    h("label", {}, h("input", { type: "radio", name: "style", value, checked: (profile?.auth_style ?? "bearer") === value }), label);
  const styles = h("fieldset", { class: "seg", "aria-label": "Cách gửi key" }, style("bearer", "Bearer token"), style("apikey", "x-api-key"));
  const error = h("p", { class: "err", role: "alert" });
  const save = h("button", { class: "btn main", type: "submit" }, "Lưu");

  const submit = async (event: Event) => {
    event.preventDefault();
    save.disabled = true;
    try {
      const draft = {
        id: profile?.id ?? null,
        agent: view.agent,
        kind,
        name: name.value,
        base_url: url.value,
        key: key.value,
        model: model.value,
        auth_style: styles.querySelector<HTMLInputElement>(":checked")?.value ?? "bearer",
        env: parseEnv(env.value),
      };
      agents = await invoke<AgentView[]>("save_profile", { draft });
      dialog.close();
      render();
    } catch (reason) {
      error.textContent = message(reason);
      save.disabled = false;
    }
  };

  const claudeProxy = view.agent === "claude" && kind === "proxy";
  const dialog = open(
    profile ? "Sửa tài khoản" : kind === "proxy" ? "Thêm proxy công ty" : `Thêm API ${VENDOR[view.agent]}`,
    h(
      "form",
      { submit },
      field("Tên", name),
      kind === "proxy" && field("URL proxy", url),
      kind !== "account" && field("API key", key, "Được mã hoá khi lưu. Tài khoản đang dùng sẽ ghi key vào cấu hình của agent."),
      claudeProxy && h("div", { class: "field" }, h("label", { class: "field" }, "Cách gửi key"), styles),
      // agy has no setting for the model outside its own menu.
      view.agent !== "antigravity" &&
        h(
          "details",
          { open: Boolean(profile?.model || env.value) },
          h("summary", {}, "Tuỳ chọn thêm"),
          h(
            "div",
            {},
            field("Model", model),
            view.agent === "claude" && field("Biến môi trường", env, "Mỗi dòng một biến, chỉ có hiệu lực khi dùng tài khoản này."),
          ),
        ),
      error,
      h("div", { class: "end" }, h("button", { class: "btn", type: "button", click: () => dialog.close() }, "Huỷ"), save),
    ),
  );
}

function confirmRemove(profile: Profile) {
  const dialog = open(
    `Xoá ${profile.name}?`,
    h("p", { class: "muted", style: "margin:8px 0 18px" }, "Muốn dùng lại, bạn sẽ phải đăng nhập hoặc nhập key từ đầu."),
    h(
      "div",
      { class: "end" },
      h("button", { class: "btn", click: () => dialog.close() }, "Huỷ"),
      h(
        "button",
        {
          class: "btn bad",
          click: () => {
            dialog.close();
            void change("remove_profile", { id: profile.id });
          },
        },
        "Xoá",
      ),
    ),
  );
}

async function signIn(view: AgentView) {
  const terminal = view.agent === "antigravity";
  const manual = h("div", { hidden: true });
  const cancel = () => void invoke("cancel_sign_in");
  const dialog = open(
    `Đăng nhập ${view.title}`,
    h(
      "p",
      { class: "muted", style: "margin:8px 0 16px" },
      terminal
        ? "Hoàn tất đăng nhập Google trong cửa sổ dòng lệnh vừa mở. Hãy đóng các phiên Antigravity khác trước."
        : "Hoàn tất đăng nhập trong trình duyệt. Tài khoản đang dùng vẫn được giữ nguyên.",
    ),
    manual,
    h("div", { class: "end" }, h("button", { class: "btn", click: cancel }, "Huỷ")),
  );
  dialog.addEventListener("cancel", (event) => {
    event.preventDefault();
    cancel();
  });

  const stop = await listen<{ url: string | null }>("login", ({ payload: { url } }) => {
    if (!url || !manual.hidden) return;
    manual.hidden = false;
    manual.append(h("button", { class: "link", style: "padding:0 0 14px", click: () => void invoke("open_url", { url }) }, "Trình duyệt không mở? Bấm vào đây"));
    if (view.agent !== "claude") return;
    const code = h("input", { autocomplete: "off", spellcheck: "false" });
    const send = (event: Event) => {
      event.preventDefault();
      if (code.value.trim()) invoke("sign_in_code", { code: code.value }).catch((e) => toast(message(e)));
    };
    manual.append(
      h(
        "form",
        { submit: send, style: "margin:0 0 16px" },
        h("label", { class: "field" }, "Mã xác nhận", code, h("small", {}, "Chỉ cần nhập nếu trang web hiện mã.")),
        h("div", { class: "end" }, h("button", { class: "btn", type: "submit" }, "Gửi mã")),
      ),
    );
  });
  try {
    agents = await invoke<AgentView[]>("sign_in", { agent: view.agent });
    dialog.close();
    toast("Đã thêm tài khoản");
  } catch (error) {
    dialog.close();
    toast(message(error));
  } finally {
    stop();
    render();
  }
}

const footer: HTMLElement[] = [];

function setTheme(theme: string) {
  document.documentElement.dataset.theme = theme;
  invoke("set_theme", { theme }).catch((error) => toast(message(error)));
}

async function setUpFooter() {
  const auto = h("input", { type: "checkbox" });
  auto.checked = await invoke<boolean>("autostart");
  auto.addEventListener("change", () =>
    invoke("set_autostart", { on: auto.checked }).catch((error) => {
      auto.checked = !auto.checked;
      toast(message(error));
    }),
  );
  const saved = await invoke<string>("theme");
  document.documentElement.dataset.theme = saved;
  const themes = Object.entries({ system: "Tự động", light: "Sáng", dark: "Tối" }).map(([value, label]) =>
    h("label", {}, h("input", { type: "radio", name: "theme", value, checked: value === saved, change: () => setTheme(value) }), label),
  );
  footer.push(
    h("fieldset", { class: "seg themes", "aria-label": "Giao diện" }, ...themes),
    h("label", { class: "switch" }, auto, "Mở cùng máy tính"),
  );
  render();

  version = await getVersion();
  latest = await invoke<string | null>("update_version");
  render();
}

let version = "";
let latest: string | null = null;
/** Percent downloaded; `null` when no update is being installed. */
let progress: number | null = null;
let checking = false;

function updateBox(): Child[] {
  if (progress !== null) {
    const text = progress < 100 ? `Đang tải ${progress}%` : "Đang cài đặt…";
    return [h("div", { class: "update", role: "status" }, text, h("progress", { max: "100", value: String(progress), "aria-label": "Tiến độ tải" }))];
  }
  if (latest) return [h("button", { class: "btn main", click: installUpdate }, `Cập nhật lên ${latest}`)];
  if (!version) return [];
  return [h("button", { class: "link", disabled: checking, click: checkUpdate }, checking ? "Đang kiểm tra…" : `Phiên bản ${version} · Kiểm tra`)];
}

async function checkUpdate() {
  checking = true;
  render();
  try {
    latest = await invoke<string | null>("check_update");
    if (!latest) toast("Bạn đang dùng bản mới nhất");
  } catch (error) {
    toast(message(error));
  } finally {
    checking = false;
    render();
  }
}

async function installUpdate() {
  if (progress !== null) return;
  progress = 0;
  render();
  try {
    // The app restarts by itself when this succeeds.
    await invoke("install_update");
  } catch (error) {
    progress = null;
    render();
    toast(message(error));
  }
}

document.body.classList.toggle("mac", navigator.userAgent.includes("Mac"));
void invoke<boolean>("glass").then((on) => document.body.classList.toggle("solid", !on));
void listen("changed", refresh);
void listen<string>("failed", ({ payload }) => toast(message(payload)));
void listen<string | null>("update", ({ payload }) => {
  latest = payload;
  render();
});
void listen<number>("update-progress", ({ payload }) => {
  progress = payload;
  render();
});
void listen("start-update", installUpdate);
window.addEventListener("focus", refresh);
render();
void refresh().then(setUpFooter);
