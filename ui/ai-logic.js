"use strict";
/* AI modes: which sandbox the "Sandbox" side uses, and what a choice
   allows. Pure, for scripts/test-ai-sandbox.js.

   Three engines run a conversation: "sandbox" (Claude Code's built-in
   sandbox), "container" (yolobox) and "local" (this computer). The user's
   choice (`state.aiModes`) keeps its values — "container" is the Sandbox
   side, "local", "both" or "off" — and `state.aiSandbox` ("builtin" or
   "yolobox") says which engine that side is. */

const AI_SANDBOXES = ["builtin", "yolobox"];

/* The sandbox of someone who never had one saved, decided once: yolobox
   for whoever already chose a sandbox (`aiModes` "container" or "both") or
   holds a container conversation, and on Windows (no built-in sandbox
   there); the built-in one otherwise — even with yolobox and an engine
   ready, never used for the AI. A saved value always wins. */
function aiSandboxDefault({ saved = null, aiModes = null, containerConversations = 0, os = "" } = {}) {
  if (AI_SANDBOXES.includes(saved)) return saved;
  if (aiModes === "container" || aiModes === "both") return "yolobox";
  if (containerConversations > 0) return "yolobox";
  if (os === "windows") return "yolobox";
  return "builtin";
}

/* The engine of the Sandbox side. */
const aiSandboxEngine = (sandbox) => (sandbox === "yolobox" ? "container" : "sandbox");

/* The engines a choice allows, the Sandbox side through `sandbox`. */
function aiWantedFor(choice, sandbox) {
  if (choice === "off") return [];
  const sb = aiSandboxEngine(sandbox);
  if (choice === "both") return [sb, "local"];
  return choice === "local" ? ["local"] : [sb];
}

/* A conversation's side, as the user chose them: both sandboxes are the
   Sandbox side ("container", as `aiModes` names it). */
const aiSide = (engine) => (engine === "local" ? "local" : "container");

/* ------------------------------------------------------------ providers

   Who answers in the conversations (`state.aiProvider`): "anthropic" runs
   Claude Code, as before; every other provider runs through OpenCode, on
   this computer — "opencode" being its free models, with no key. */

const AI_FREE_MODEL = "opencode/big-pickle";
const AI_PROVIDER_RE = /^[a-z0-9][a-z0-9._-]*$/;

/* The provider of someone who never chose one: whoever already set up
   Claude (a choice made in the welcome assistant or Settings, or a
   conversation of theirs) keeps Anthropic; everyone else starts free. A
   saved value always wins. */
function aiProviderDefault({ saved = null, aiModes = null, conversations = 0 } = {}) {
  if (typeof saved === "string" && AI_PROVIDER_RE.test(saved)) return saved;
  if (aiModes && aiModes !== "off") return "anthropic";
  if (conversations > 0) return "anthropic";
  return "opencode";
}

const aiViaOpenCode = (provider) => provider !== "anthropic";

/* The provider is usable: the free models need nothing; another one, its
   models listed by OpenCode once signed in. */
const aiProviderSignedIn = (provider, models = []) =>
  provider === "opencode" || models.some((m) => m.startsWith(provider + "/"));

/* The model of a new conversation: the last one chosen for this provider
   while OpenCode still lists it, else the free default, else the
   provider's first. Null when the provider has none (not signed in). */
function aiProviderModel(provider, models = [], last = null) {
  if (!aiViaOpenCode(provider)) return null;
  const own = models.filter((m) => m.startsWith(provider + "/"));
  if (last && own.includes(last)) return last;
  if (provider === "opencode") return own.includes(AI_FREE_MODEL) || !own.length ? AI_FREE_MODEL : own[0];
  return own[0] || null;
}

if (typeof module !== "undefined")
  module.exports = {
    AI_SANDBOXES,
    aiSandboxDefault,
    aiSandboxEngine,
    aiWantedFor,
    aiSide,
    AI_FREE_MODEL,
    aiProviderDefault,
    aiViaOpenCode,
    aiProviderSignedIn,
    aiProviderModel,
  };
