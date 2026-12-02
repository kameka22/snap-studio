"use strict";
/* AI setup: what the AI needs, mode by mode, and how to install it.

   The user says how they want to use the AI — in a sandbox, on this Mac,
   both, or not now (`state.aiModes`). The checks (setup.rs) say which modes
   are ready. A mode is offered only when it is both chosen and ready: that
   is `aiAllowed()`, which the AI tab and Files ask.

   The same pieces serve the welcome assistant's step and Settings → AI.
   Nothing is installed from here: each missing item says how. */

const AIS = {
  report: null,
  /* The check in flight, shared by whoever asks meanwhile. */
  pending: null,
};

/* The choice: "container" (the Sandbox side), "local", "both" or "off".
   Not chosen yet (an older install, the assistant skipped) counts as
   "both": every ready mode stays usable. */
const aiChoice = () => state.aiModes || "both";

/* The Sandbox side's engine: Claude Code's built-in sandbox or yolobox
   (ai-logic.js). Decided once, at the first start that needs it, from
   what was used before: a yolobox user keeps yolobox. */
const AI_OS = /Windows/i.test(navigator.userAgent) ? "windows" : /Mac/i.test(navigator.userAgent) ? "macos" : "linux";
const aiSandbox = () => (AI_SANDBOXES.includes(state.aiSandbox) ? state.aiSandbox : "builtin");
AIS.init = (async () => {
  const list = await invoke("ia_list").catch(() => []);
  AIS.containers = (list || []).filter((c) => c.engine === "container").length;
  // The provider, decided once: whoever already used Claude keeps it.
  if (state.aiProvider !== aiProviderDefault({ saved: state.aiProvider })) {
    state.aiProvider = aiProviderDefault({ aiModes: state.aiModes, conversations: (list || []).length });
    save();
  }
  if (AI_SANDBOXES.includes(state.aiSandbox)) return;
  state.aiSandbox = aiSandboxDefault({ saved: state.aiSandbox, aiModes: state.aiModes, containerConversations: AIS.containers, os: AI_OS });
  save();
})();

/* Who answers in new conversations: "anthropic" (Claude Code) or a
   provider through OpenCode ("opencode": its free models). Until decided
   (AIS.init), what the default would say without the conversations. */
const aiProvider = () => aiProviderDefault({ saved: state.aiProvider, aiModes: state.aiModes });
const aiUsesOpenCode = () => aiViaOpenCode(aiProvider());

/* A provider by name, for the screens. */
const AI_PROVIDER_NAMES = { opencode: "OpenCode", openai: "OpenAI", anthropic: "Anthropic", google: "Google", openrouter: "OpenRouter", mistral: "Mistral", groq: "Groq", deepseek: "DeepSeek", xai: "xAI", "github-copilot": "GitHub Copilot", ollama: "Ollama" };
const aiProviderName = (p = aiProvider()) => AI_PROVIDER_NAMES[p] || p;

/* Another provider for new conversations; the existing ones keep theirs.
   Choosing one turns the AI back on. */
function aiSetProvider(provider) {
  state.aiProvider = provider;
  if (state.aiModes === "off") state.aiModes = null;
  save();
  (AIS.pending || Promise.resolve()).then(() => aiCheck(true));
  window.dispatchEvent(new Event("aichange"));
  // Snappy takes the provider's default model.
  aiSnappyModelSync();
}

/* What the Sandbox choice uses, in words (welcome, Settings). */
const aiSandboxSub = () => (aiSandbox() === "yolobox" ? "welcome.ai.container.sub" : "welcome.ai.sandbox.sub");

/* Another sandbox for new conversations; the existing ones keep theirs. */
function aiSetSandbox(sandbox) {
  if (!AI_SANDBOXES.includes(sandbox) || sandbox === state.aiSandbox) return;
  state.aiSandbox = sandbox;
  save();
  // Checked again with the new scope, after a check already under way.
  (AIS.pending || Promise.resolve()).then(() => aiCheck(true));
  window.dispatchEvent(new Event("aichange"));
}

/* yolobox and its engines are only checked when they matter: chosen, or
   holding a conversation. */
const aiYoloboxScope = () =>
  aiSandbox() === "yolobox" || AIS.containers > 0 || (typeof IA !== "undefined" && (IA.list || []).some((c) => c.engine === "container"));

function aiSetChoice(choice) {
  state.aiModes = choice;
  save();
  window.dispatchEvent(new Event("aichange"));
}

/* OpenCode runs on this computer only. */
const aiWanted = (choice = aiChoice()) => (choice !== "off" && aiUsesOpenCode() ? ["local"] : aiWantedFor(choice, aiSandbox()));

/* Python and its modules, which the conversations' tools need on this
   computer. */
const aiHostReady = () => {
  const items = (AIS.report?.items || []).filter((i) => i.key === "python" || AIS_MODULES.includes(i.key));
  return items.length > 0 && items.every((i) => i.state === "ok");
};

/* OpenCode can run a conversation with `provider`: installed, signed in,
   Python ready. */
const aiOpenCodeReady = (provider = aiProvider()) =>
  aiChoice() !== "off" && !!AIS.oc?.path && aiHostReady() && aiProviderSignedIn(provider, AIS.ocModels || []);

/* The modes a conversation may use now. */
function aiAllowed() {
  const r = AIS.report;
  if (!r) return [];
  if (aiChoice() !== "off" && aiUsesOpenCode()) return aiOpenCodeReady() ? ["local"] : [];
  return aiWanted().filter((m) => r.ready[m]);
}

/* A conversation's engine is usable: its side chosen, its engine ready. */
const aiEngineReady = (engine) => !!AIS.report?.ready[engine] && aiWantedFor(aiChoice(), aiSandbox()).map(aiSide).includes(aiSide(engine));

/* A conversation can go on: an OpenCode one with its provider, a Claude
   one as its engine allows. */
const aiConversationReady = (c) => (c?.agent?.backend === "opencode" ? aiOpenCodeReady(c.agent.provider) : aiEngineReady(c.engine));

/* OpenCode: whether it is installed, and the models of the providers
   signed in (`opencode models`, Ollama's asked of it). */
async function aiOpenCodeState() {
  AIS.oc = await invoke("ai_opencode_status").catch(() => null);
  AIS.ocModels = AIS.oc?.path ? await invoke("ia_opencode_models").catch(() => []) : [];
  if (typeof chatOcModels !== "undefined") chatOcModels = null;
  // Snappy's model may only be known now.
  aiSnappyModelSync();
}

/* ------------------------------------------------------------ default model

   The model of every new conversation, whatever the module (Settings →
   AI): Claude's, "" being the account's own, or one of the provider's
   models listed by OpenCode ("provider/model"). One kept per side, so
   going back to a provider finds its model again. A conversation may
   still change its own. */
const AI_MODEL_KEY = "snapstudio.ia.newModel";
const AI_OC_MODEL_KEY = "snapstudio.ia.newModel.opencode";
const aiLs = (k) => {
  try {
    return localStorage.getItem(k);
  } catch {
    return null;
  }
};

function aiDefaultModel(provider = aiProvider()) {
  if (aiViaOpenCode(provider)) return aiProviderModel(provider, AIS.ocModels || [], aiLs(AI_OC_MODEL_KEY));
  const m = aiLs(AI_MODEL_KEY) || "";
  return typeof CHAT_MODELS !== "undefined" && CHAT_MODELS.some(([x]) => x === m) ? m : "";
}

/* The models offered for `provider`, as [value, name]: Claude's, or those
   OpenCode lists for the provider (the free ones marked so). */
function aiModelChoices(provider = aiProvider()) {
  if (!aiViaOpenCode(provider)) return [["", tr("chat.model.default")], ...(typeof CHAT_MODELS !== "undefined" ? CHAT_MODELS : [])];
  return (AIS.ocModels || [])
    .filter((m) => m.startsWith(provider + "/"))
    .map((m) => [m, provider === "opencode" ? tr("ai.model.free", { model: m.slice(provider.length + 1) }) : m.slice(provider.length + 1)]);
}

function aiSetDefaultModel(model) {
  const opencode = aiUsesOpenCode();
  try {
    localStorage.setItem(opencode ? AI_OC_MODEL_KEY : AI_MODEL_KEY, model || "");
  } catch {}
  aiSnappyModelSync();
  window.dispatchEvent(new Event("aichange"));
}

/* Snappy answers with the provider chosen, in its default model: Claude's,
   or a provider's through OpenCode ("provider/model"). Snappy's own Claude
   choice, from before there was one default, becomes it when none was
   ever made for Create. */
async function aiSnappyModelSync() {
  const has = await invoke("snappy_model").catch(() => undefined);
  if (has === undefined) return;
  const opencode = aiUsesOpenCode();
  if (!opencode && aiLs(AI_MODEL_KEY) === null && has && typeof CHAT_MODELS !== "undefined" && CHAT_MODELS.some(([m]) => m === has)) {
    try {
      localStorage.setItem(AI_MODEL_KEY, has);
    } catch {}
    window.dispatchEvent(new Event("aichange"));
  }
  const want = aiDefaultModel() || null;
  // The provider's models not listed yet: synced once they are.
  if (opencode && !want) return;
  if ((has || null) === want) return;
  await invoke("snappy_set_model", { model: want }).catch((e) => console.warn("Snappy model:", e));
}
AIS.init.then(aiSnappyModelSync);

/* Runs the checks; `force` runs them again even if a report exists. */
function aiCheck(force = false) {
  if (AIS.pending) return AIS.pending;
  if (AIS.report && !force) return Promise.resolve(AIS.report);
  AIS.pending = AIS.init
    .then(() => Promise.all([invoke("ai_check", { scope: { yolobox: aiYoloboxScope() } }), aiOpenCodeState()]))
    .then(([r]) => (AIS.report = r))
    .catch((e) => {
      toast(String(e), true);
      return AIS.report;
    })
    .finally(() => {
      // Cleared first: a view redrawn on "aichange" no longer shows the
      // check as running, even when it failed.
      AIS.pending = null;
      window.dispatchEvent(new Event("aichange"));
    });
  return AIS.pending;
}

/* Why the AI cannot be used, in one line; null when it can. */
function aiBlockedReason() {
  if (aiChoice() === "off") return tr("ais.reason.off");
  if (!AIS.report) return tr("ais.checking");
  if (aiAllowed().length) return null;
  return tr("ais.reason.missing");
}

/* Settings, on the AI category. */
function aiOpenSettings() {
  switchView("settings");
  if (typeof setCategory === "function") setCategory("ai", false);
}

document.addEventListener("click", (e) => {
  if (e.target.closest("[data-ai-settings]")) aiOpenSettings();
});

/* The first check runs in the background soon after launch: Files' "Edit
   with AI" needs to know. */
setTimeout(() => aiCheck(), 1500);

/* ------------------------------------------------------------ checklist */

const AIS_LINKS = {
  claude: "https://docs.claude.com/en/docs/claude-code/setup",
  yolobox: "https://github.com/finbarr/yolobox",
  docker: "https://www.docker.com/products/docker-desktop/",
  orbstack: "https://orbstack.dev",
  podman: "https://podman.io",
  python: "https://www.python.org/downloads/",
  sandboxing: "https://code.claude.com/docs/en/sandboxing",
};

const AIS_MODULES = ["trimesh", "manifold3d", "numpy"];

/* Rows to show for the chosen modes: the modules are folded into one. */
const AIS_HOST = ["local", "sandbox"];
function aisRows(report, choice) {
  const wanted = aiWanted(choice);
  const rows = [];
  for (const it of report.items) {
    if (!it.modes.some((m) => wanted.includes(m))) continue;
    if (AIS_MODULES.includes(it.key)) continue;
    rows.push({ ...it });
  }
  if (wanted.some((m) => AIS_HOST.includes(m))) {
    const mods = report.items.filter((i) => AIS_MODULES.includes(i.key));
    const missing = mods.filter((i) => i.state !== "ok");
    const skipped = mods.every((i) => i.state === "skipped");
    rows.push({
      key: "modules",
      modes: AIS_HOST,
      state: skipped ? "skipped" : missing.length ? "missing" : "ok",
      detail: missing.length && !skipped ? missing.map((i) => i.key).join(", ") : null,
      // Python's error for a module that is there but does not import (a
      // library it lacks, a build for another Python); "No module named"
      // is what "missing" already says.
      errors: missing.filter((i) => i.detail && !/^ModuleNotFoundError: No module named '?\w+'?$/.test(i.detail)).map((i) => `${i.key}: ${i.detail}`),
    });
  }
  return rows;
}

/* With OpenCode: OpenCode itself, the provider's sign-in, then Python and
   its modules as on this computer. */
function aisRowsOpenCode(report) {
  const oc = AIS.oc;
  const provider = aiProvider();
  const rows = [
    {
      key: "opencode",
      modes: ["local"],
      state: AIS.ocProgress ? "installing" : oc?.path ? "ok" : oc && !oc.available ? "unsupported" : "missing",
      detail: oc?.path && oc.installed ? oc.version : null,
    },
  ];
  if (provider !== "opencode")
    rows.push({
      key: "provider",
      modes: ["local"],
      state: !oc?.path ? "skipped" : aiProviderSignedIn(provider, AIS.ocModels || []) ? "ok" : "signed_out",
      detail: aiProviderName(provider),
      provider,
    });
  return [...rows, ...aisRows(report, "local").filter((r) => r.key === "python" || r.key === "modules")];
}

/* Installing OpenCode: the step and how far, in words. */
function aisInstallText() {
  const p = AIS.ocProgress || {};
  if (p.phase === "download" && p.total) return tr("ais.opencode.downloading", { pct: 5 * Math.floor((20 * p.done) / p.total) });
  if (p.phase === "verify") return tr("ais.opencode.verifying");
  if (p.phase === "extract" || p.phase === "done") return tr("ais.opencode.extracting");
  return tr("ais.opencode.starting");
}

/* The line beside an item's name. */
function aisStatus(row, report) {
  const d = row.detail;
  if (row.key === "provider") {
    if (row.provider === "ollama" && row.state !== "skipped") return tr(row.state === "ok" ? "ai.prov.ollama.ok" : "ai.prov.ollama.off");
    if (row.state === "ok") return tr("ais.provider.ok", { provider: d });
    if (row.state === "skipped") return tr("ais.provider.after_opencode");
  }
  switch (row.state) {
    case "installing":
      return aisInstallText();
    case "ok":
      if (row.key === "runtime") return tr("ais.runtime.running", { name: aisRuntimeName(d) });
      if (row.key === "sandbox_account") return tr("ais.sandbox_account.ok");
      return d || tr("ais.ok");
    case "missing":
      if (row.key === "modules" && d) return tr("ais.modules.missing", { list: d });
      return tr("ais.missing");
    case "too_old":
      return tr("ais.too_old", { found: d, min: report.min_claude });
    case "stopped":
      return tr("ais.stopped", { name: (d || "").split(", ").map(aisRuntimeName).join(", ") });
    case "signed_out":
      return tr("ais.signed_out");
    case "skipped":
      return tr(row.key === "modules" ? "ais.modules.after_python" : "ais.account.after_claude");
    case "unsupported":
      return tr("ais.unsupported");
    case "info":
      return tr("ais.image.info");
  }
  return "";
}

const aisRuntimeName = (n) => ({ docker: "Docker", podman: "Podman", container: "container (Apple)" }[n] || n);

/* What to do about an item: text, commands to copy, links. */
function aisHelp(row, report) {
  const os = report.os;
  const cmd = (c) => ({ cmd: c });
  const link = (url, label) => ({ url, label });
  switch (`${row.key}:${row.state}`) {
    case "opencode:missing":
      return {
        text: tr("ais.help.opencode", { size: fmtSize(AIS.oc?.download_size || 0) }),
        items: [{ action: "oc-install", label: tr("ais.opencode.install"), primary: true }],
      };
    case "opencode:installing":
      return { text: tr("ais.help.opencode_installing"), items: [{ action: "oc-cancel", label: tr("common.cancel") }] };
    case "opencode:unsupported":
      return { text: tr("ais.help.opencode_unsupported"), items: [{ url: "https://opencode.ai/docs/", label: "opencode.ai" }] };
    case "provider:signed_out":
      if (row.provider === "ollama")
        return { text: tr("ai.prov.ollama.none"), items: [link(AI_OLLAMA_URL, "ollama.com"), { action: "recheck", label: tr("ais.recheck") }] };
      return {
        text: tr("ais.help.provider", { provider: row.detail }),
        items: [{ action: "oc-auth", label: tr("ais.provider.connect"), primary: true }],
      };
    case "claude:missing":
      return {
        text: tr("ais.help.claude"),
        items: [cmd(os === "windows" ? "irm https://claude.ai/install.ps1 | iex" : "curl -fsSL https://claude.ai/install.sh | bash"), link(AIS_LINKS.claude, tr("ais.link.claude"))],
      };
    case "claude:too_old":
      return { text: tr("ais.help.claude_update"), items: [cmd("claude update")] };
    case "account:signed_out":
      return { text: tr("ais.help.account"), items: [cmd("claude auth login"), { action: "auth", label: tr("auth.title") + "…" }] };
    case "yolobox:missing":
      return { text: tr("ais.help.yolobox"), items: [link(AIS_LINKS.yolobox, tr("ais.link.yolobox"))] };
    case "runtime:missing":
      return {
        text: tr(os === "macos" ? "ais.help.runtime_mac" : "ais.help.runtime"),
        items:
          os === "macos"
            ? [link(AIS_LINKS.docker, "Docker Desktop"), link(AIS_LINKS.orbstack, "OrbStack"), link(AIS_LINKS.podman, "Podman")]
            : [link("https://docs.docker.com/engine/install/", "Docker Engine"), link(AIS_LINKS.podman, "Podman")],
      };
    case "runtime:stopped": {
      const names = (row.detail || "").split(", ");
      const items = [];
      if (names.includes("docker") && os === "macos") items.push(cmd("open -a Docker"));
      if (names.includes("podman")) items.push(cmd("podman machine start"));
      if (names.includes("container")) items.push(cmd("container system start"));
      return { text: tr("ais.help.runtime_stopped"), items };
    }
    case "runtime:unsupported":
      return { text: tr("ais.help.unsupported"), items: [] };
    case "builtin:unsupported":
      return { text: tr("ais.help.builtin_unsupported"), items: [] };
    case "seatbelt:missing":
      return { text: tr("ais.help.seatbelt"), items: [link(AIS_LINKS.sandboxing, tr("ais.link.sandboxing"))] };
    case "bwrap:missing":
    case "socat:missing":
      // Installed is all the check sees; AppArmor may still stop bwrap.
      return {
        text: tr("ais.help.bwrap"),
        items: [cmd("sudo apt-get install bubblewrap socat"), cmd("sudo dnf install bubblewrap socat"), cmd("sudo pacman -S bubblewrap socat"), link(AIS_LINKS.sandboxing, tr("ais.link.apparmor"))],
      };
    case "python:missing":
      return {
        text: tr("ais.help.python"),
        items:
          os === "macos"
            ? [cmd("xcode-select --install"), cmd("brew install python"), link(AIS_LINKS.python, "python.org")]
            : os === "windows"
              ? [link(AIS_LINKS.python, "python.org")]
              : [cmd("sudo apt install python3 python3-pip"), link(AIS_LINKS.python, "python.org")],
      };
    case "modules:missing":
      return {
        text: tr(report.python_managed ? "ais.help.modules_managed" : "ais.help.modules"),
        items: [
          ...(row.errors || []).map((e) => ({ note: e })),
          cmd(
            `python3 -m pip install --user${report.python_managed ? " --break-system-packages" : ""} ${AIS_MODULES.join(" ")}`
          ),
          // A Python newer than manifold3d's wheels builds it, which needs TBB.
          ...(os === "macos" ? [{ note: tr("ais.help.modules_tbb") }, cmd("brew install tbb")] : []),
        ],
      };
  }
  return null;
}

const AIS_MARK = { ok: "✓", info: "·", signed_out: "!", skipped: "·", installing: "…" };
const aisMark = (s) => AIS_MARK[s] || "✕";
/* Row classes, prefixed: `.info` and `.warn` already style other things. */
const aisKind = (s) => "ais-" + (s === "ok" ? "ok" : s === "info" || s === "skipped" ? "note" : s === "signed_out" || s === "installing" ? "todo" : "bad");

/* Groups: what both modes need, then each mode. */
function aisGroups(rows, choice) {
  const wanted = aiWanted(choice);
  const both = rows.filter((r) => wanted.every((m) => r.modes.includes(m)) && wanted.length > 1);
  const rest = rows.filter((r) => !both.includes(r));
  if (wanted.length < 2) return [{ title: null, rows }];
  return [
    { title: tr("ais.group.common"), rows: both },
    // The Sandbox side: the built-in sandbox or the container, as chosen.
    ...wanted.filter((m) => m !== "local").map((m) => ({ title: tr("ais.group.container"), rows: rest.filter((r) => r.modes.includes(m)), mode: m })),
    { title: tr("ais.group.local"), rows: rest.filter((r) => r.modes.includes("local")), mode: "local" },
  ];
}

/* The checklist for a choice, into `box`. */
function aiRenderChecks(box, choice = aiChoice()) {
  const r = AIS.report;
  box.classList.add("ais-checks");
  if (aiWanted(choice).length === 0) {
    box.innerHTML = `<p class="ais-note">${esc(tr("ais.off_note"))}</p>`;
    return;
  }
  if (!r || AIS.pending) {
    box.innerHTML = `<p class="ais-note ais-spin">${esc(tr("ais.checking"))}</p>`;
    return;
  }
  const wanted = aiWanted(choice);
  const viaOpenCode = choice !== "off" && aiUsesOpenCode();
  const ready = viaOpenCode ? (aiOpenCodeReady() ? ["local"] : []) : wanted.filter((m) => r.ready[m]);
  const rows = viaOpenCode ? aisRowsOpenCode(r) : aisRows(r, choice);
  const todo = rows.filter((x) => x.state !== "ok" && x.state !== "info").length;
  box.dataset.todo = todo;
  const head = ready.length
    ? tr("ais.head.ready", { modes: ready.map((m) => tr("ais.mode." + m)).join(" · ") })
    : tr("ais.head.todo", { n: todo });
  let html = `<div class="ais-head ${ready.length ? "ok" : "bad"}">${esc(head)}</div>`;
  for (const g of viaOpenCode ? [{ title: null, rows }] : aisGroups(rows, choice)) {
    if (!g.rows.length) continue;
    if (g.title) {
      const tag = g.mode ? `<span class="ais-tag ${r.ready[g.mode] ? "ok" : "bad"}">${esc(tr(r.ready[g.mode] ? "ais.tag.ready" : "ais.tag.blocked"))}</span>` : "";
      html += `<div class="ais-group">${esc(g.title)}${tag}</div>`;
    }
    for (const row of g.rows) {
      const help = row.state === "ok" ? null : aisHelp(row, r);
      html += `<div class="ais-row ${aisKind(row.state)}">
        <span class="ais-mark">${aisMark(row.state)}</span>
        <span class="ais-name">${esc(tr("ais.item." + row.key))}</span>
        <span class="ais-status">${esc(aisStatus(row, r))}</span>
        ${help ? `<div class="ais-help"><p>${esc(help.text)}</p>${help.items
          .map((h) =>
            h.note
              ? `<p>${esc(h.note)}</p>`
              : h.cmd
              ? `<div class="ais-cmd"><code>${esc(h.cmd)}</code><button class="btn small" data-copy="${esc(h.cmd)}">${esc(tr("ais.copy"))}</button></div>`
              : h.url
                ? `<button class="w-link" data-url="${esc(h.url)}">${esc(h.label)} ↗</button>`
                : `<button class="btn small${h.primary ? " primary" : ""}" data-action="${esc(h.action)}">${esc(h.label)}</button>`
          )
          .join("")}</div>` : ""}
      </div>`;
    }
  }
  box.innerHTML = html;
}

/* Copy, links and actions of every checklist, wherever it is shown. */
document.addEventListener("click", async (e) => {
  const b = e.target.closest(".ais-checks [data-copy], .ais-checks [data-url], .ais-checks [data-action]");
  if (!b) return;
  if (b.dataset.copy) {
    await navigator.clipboard.writeText(b.dataset.copy).catch(() => {});
    const was = b.textContent;
    b.textContent = tr("ais.copied");
    setTimeout(() => (b.textContent = was), 1200);
  } else if (b.dataset.url) {
    invoke("plugin:opener|open_url", { url: b.dataset.url }).catch((err) => toast(String(err), true));
  } else if (b.dataset.action === "auth") {
    authOpen();
  } else if (b.dataset.action === "oc-install") {
    aiOpenCodeInstall();
  } else if (b.dataset.action === "oc-cancel") {
    invoke("ai_opencode_cancel").catch(() => {});
  } else if (b.dataset.action === "oc-auth") {
    authOpenOpenCode(aiProvider());
  } else if (b.dataset.action === "recheck") {
    aiCheck(true);
  }
});

/* ------------------------------------------------------------ OpenCode */

/* Downloads and installs OpenCode, its progress in the checklists. */
async function aiOpenCodeInstall() {
  if (AIS.ocProgress) return;
  AIS.ocProgress = { phase: "start", done: 0, total: 0 };
  window.dispatchEvent(new Event("aichange"));
  try {
    await invoke("ai_opencode_install");
  } catch (e) {
    toast(String(e), true);
  } finally {
    AIS.ocProgress = null;
    aiCheck(true);
  }
}

/* Progress, redrawn at most every few frames: the checklist is small. */
listen("opencode-progress", (e) => {
  if (!AIS.ocProgress) return;
  const before = aisInstallText();
  AIS.ocProgress = e.payload;
  if (aisInstallText() !== before) window.dispatchEvent(new Event("aichange"));
});

/* The account window may have signed Claude in: check again when it closes. */
window.addEventListener("authchange", () => aiCheck(true));

/* ------------------------------------------------------------ provider panel */

/* The provider in words: "OpenCode · Free mode", "OpenAI · via OpenCode",
   "Anthropic · Claude Code", or the AI switched off. */
function aiProviderLabel(p = aiChoice() === "off" ? "off" : aiProvider()) {
  if (p === "off") return tr("ai.prov.off_label");
  if (p === "opencode") return tr("ai.prov.free");
  if (p === "anthropic") return tr("ai.prov.anthropic");
  return tr("ai.prov.via", { provider: aiProviderName(p) });
}

/* Ollama, where to get it. */
const AI_OLLAMA_URL = "https://ollama.com/download";

/* A provider's connection through OpenCode, once installed: its title, what
   it says and its button. Ollama has no sign-in: its models are there
   while it runs on this computer. */
function aiOcConn(p) {
  const ok = aiProviderSignedIn(p, AIS.ocModels || []);
  if (p === "ollama") return { ok, title: tr("ai.prov.ollama.k"), sub: tr(ok ? "ai.prov.ollama.ok" : "ai.prov.ollama.none"), tag: tr("ais.tag.ready"), button: tr("ais.recheck") };
  return {
    ok,
    title: tr("settings.ai.account", { provider: aiProviderName(p) }),
    sub: ok ? "" : tr("ai.prov.connect.sub"),
    tag: tr("auth.signed_in"),
    button: tr(ok ? "ai.prov.connect_again" : "ai.prov.connect_go"),
  };
}
/* A state that works: the check of the green tags. */
const AI_CHECK_SVG = `<svg class="ais-tag-ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/></svg>`;

/* A connection's green tag, beside its button: shown while it works. */
function aiConnTag(el, state) {
  el.classList.toggle("hidden", !state?.ok);
  if (state?.ok) el.innerHTML = AI_CHECK_SVG + esc(state.tag);
}

/* Whether a provider signs in: the free models and Ollama do not. */
const aiHasSignIn = (p) => p !== "opencode" && p !== "ollama";

/* Its button: the provider's sign-in, or Ollama looked for again. */
const aiOcConnect = (p) => (p === "ollama" ? aiCheck(true) : authOpenOpenCode(p));

/* Providers with a card of their own; the others go under "Other provider". */
const AI_LISTED_PROVIDERS = ["opencode", "anthropic", "openai", "google", "ollama", "off"];

/* Providers offered by name under "Other provider"; any OpenCode id goes. */
const AI_OTHER_PROVIDERS = ["openrouter", "mistral", "groq", "deepseek", "xai", "github-copilot"];

/* The provider choice, into `box`: the provider, its sign-in (the
   provider's page where it has one), and an API key as a last resort.
   `onChange(value)` hears every new choice; `value()` is the provider
   chosen ("off" for no AI), null while "Other provider" names none. */
function aiProviderPanel(box, { onChange = () => {}, onInput = () => {} } = {}) {
  box.innerHTML = `<div class="group ai-prov">
    <div class="grow-row stack"><span class="k"><span>${esc(tr("ai.prov.label"))}</span></span>
      <select data-r="provider">
        <option value="opencode">${esc(tr("ai.prov.free"))}</option>
        <option value="anthropic">${esc(tr("ai.prov.anthropic"))}</option>
        <option value="openai">OpenAI</option>
        <option value="google">Google</option>
        <option value="ollama">Ollama</option>
        <option value="other">${esc(tr("ai.prov.other"))}</option>
        <option value="off">${esc(tr("ai.prov.off"))}</option>
      </select></div>
    <label class="grow-row" data-r="other-row"><span class="k"><span>${esc(tr("ai.prov.other_id"))}</span><span class="sub">${esc(tr("ai.prov.other_id.sub"))}</span></span>
      <input class="field" data-r="other" list="ai-prov-list-${box.id}" autocomplete="off" spellcheck="false" placeholder="openrouter" />
      <datalist id="ai-prov-list-${box.id}">${AI_OTHER_PROVIDERS.map((p) => `<option value="${p}">${esc(aiProviderName(p))}</option>`).join("")}</datalist></label>
    <div class="grow-row" data-r="connect-row"><span class="k"><span data-r="connect-k">${esc(tr("ai.prov.connect"))}</span><span class="sub" data-r="connect-sub"></span></span>
      <span class="ais-tag ok hidden" data-r="connect-tag"></span>
      <button type="button" class="btn small" data-r="connect"></button></div>
    <details class="grow-row stack" data-r="key-row"><summary>${esc(tr("ai.prov.key_other"))}</summary>
      <div class="auth-paste-row"><input class="field" type="password" data-r="key" autocomplete="off" spellcheck="false" placeholder="${esc(tr("ai.prov.key"))}" />
        <button type="button" class="btn small" data-r="key-save">${esc(tr("common.save"))}</button></div></details>
  </div>`;
  const q = (r) => box.querySelector(`[data-r="${r}"]`);
  const sel = q("provider"), other = q("other");
  // Radio cards, as the welcome's choices: each says what it means, with
  // the provider's logo.
  segmented(sel, {
    cls: "cards",
    name: () => tr("ai.prov.label"),
    icons: (v) => aiLogo(v, "ai-logo seg-logo"),
    subs: { opencode: "ai.prov.help.free", openai: "ai.prov.help.opencode", google: "ai.prov.help.opencode", anthropic: "ai.prov.help.anthropic", ollama: "ai.prov.help.ollama", other: "ai.prov.help.opencode", off: "ai.prov.help.off" },
  });

  const value = () => {
    if (sel.value !== "other") return sel.value;
    const id = other.value.trim().toLowerCase();
    return AI_PROVIDER_RE.test(id) && id !== "anthropic" ? id : null;
  };

  const render = () => {
    const v = value();
    const s = sel.value;
    q("other-row").classList.toggle("hidden", s !== "other");
    // A sign-in, or Ollama's state: neither for the free models nor without AI.
    const conn = !!v && v !== "opencode" && v !== "off";
    q("connect-row").classList.toggle("hidden", !conn);
    q("key-row").classList.toggle("hidden", !conn || !aiHasSignIn(v) || v === "anthropic");
    if (!conn) return;
    const btn = q("connect");
    q("connect-k").textContent = tr(v === "ollama" ? "ai.prov.ollama.k" : "ai.prov.connect");
    aiConnTag(q("connect-tag"), null);
    if (v === "anthropic") {
      q("connect-sub").textContent = tr("ai.prov.connect.anthropic");
      btn.textContent = tr("ai.prov.connect_go");
      btn.disabled = false;
    } else if (!AIS.oc?.path) {
      // Signing in goes through OpenCode: installed first, from here.
      q("connect-sub").textContent = AIS.ocProgress ? aisInstallText() : tr("ai.prov.connect.needs_opencode");
      btn.textContent = tr("ais.opencode.install");
      btn.disabled = !!AIS.ocProgress || AIS.oc?.available === false;
    } else {
      const state = aiOcConn(v);
      q("connect-sub").textContent = state.sub;
      aiConnTag(q("connect-tag"), state);
      btn.textContent = state.button;
      btn.disabled = false;
    }
  };

  const changed = () => {
    render();
    onChange(value());
  };
  sel.addEventListener("change", () => {
    changed();
    if (sel.value === "other") other.focus();
  });
  other.addEventListener("input", () => {
    render();
    onInput(value());
  });
  other.addEventListener("change", changed);
  q("connect").addEventListener("click", () => {
    const v = value();
    if (!v) return;
    if (v === "anthropic") authOpen();
    else if (!AIS.oc?.path) aiOpenCodeInstall();
    else aiOcConnect(v);
  });
  q("key-save").addEventListener("click", async () => {
    const v = value(), input = q("key");
    if (!v || !input.value.trim()) return input.focus();
    try {
      await invoke("ai_opencode_set_key", { provider: v, key: input.value });
      input.value = "";
      q("key-row").open = false;
      toast(tr("ai.prov.key_saved", { provider: aiProviderName(v) }));
      aiCheck(true);
    } catch (e) {
      toast(String(e), true);
    }
  });

  /* Shows a provider: one of the list, or "Other provider" with its id. */
  const set = (p) => {
    const listed = AI_LISTED_PROVIDERS.includes(p);
    sel.value = listed ? p : "other";
    other.value = listed ? "" : p;
    render();
  };
  set(aiChoice() === "off" ? "off" : aiProvider());
  return { value, set, render };
}

/* A choice of the panel, applied: a provider, or the AI switched off. */
function aiApplyProvider(v) {
  if (!v) return;
  if (v === "off") aiSetChoice("off");
  else aiSetProvider(v);
}
