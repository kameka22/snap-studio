// node scripts/test-ai-provider.js — who answers in the conversations:
// Anthropic (Claude Code) or a provider through OpenCode, free by default.
const assert = require("assert");
const A = require("../ui/ai-logic.js");

const d = (o) => A.aiProviderDefault(o);
// A saved provider always wins.
assert.strictEqual(d({ saved: "openai", aiModes: "both", conversations: 4 }), "openai");
assert.strictEqual(d({ saved: "opencode", aiModes: "local" }), "opencode");
// Claude already set up: Anthropic stays.
assert.strictEqual(d({ aiModes: "container" }), "anthropic");
assert.strictEqual(d({ aiModes: "local" }), "anthropic");
assert.strictEqual(d({ aiModes: "both" }), "anthropic");
assert.strictEqual(d({ conversations: 1 }), "anthropic");
// Everyone else starts free, without a key.
assert.strictEqual(d({}), "opencode");
assert.strictEqual(d({ aiModes: "off" }), "opencode");
// A corrupt saved value is not a choice.
assert.strictEqual(d({ saved: "Open AI", aiModes: "local" }), "anthropic");
assert.strictEqual(d({ saved: 3 }), "opencode");

assert.ok(!A.aiViaOpenCode("anthropic"));
assert.ok(A.aiViaOpenCode("opencode") && A.aiViaOpenCode("openai") && A.aiViaOpenCode("openrouter"));

const models = ["opencode/big-pickle", "opencode/grok-code", "openai/gpt-5", "openai/gpt-5-mini"];
// Signed in: the free models always; another provider once it lists models.
assert.ok(A.aiProviderSignedIn("opencode", []));
assert.ok(A.aiProviderSignedIn("openai", models));
assert.ok(!A.aiProviderSignedIn("google", models));
assert.ok(!A.aiProviderSignedIn("open", models), "a prefix of another provider is not that provider");

// A new conversation's model.
const m = A.aiProviderModel;
assert.strictEqual(m("anthropic", models), null);
assert.strictEqual(m("opencode", models), "opencode/big-pickle");
assert.strictEqual(m("opencode", []), "opencode/big-pickle", "the free default before the list arrives");
assert.strictEqual(m("opencode", ["opencode/other"]), "opencode/other", "the free default gone: another free one");
assert.strictEqual(m("opencode", models, "opencode/grok-code"), "opencode/grok-code");
assert.strictEqual(m("openai", models), "openai/gpt-5");
assert.strictEqual(m("openai", models, "openai/gpt-5-mini"), "openai/gpt-5-mini");
assert.strictEqual(m("openai", models, "opencode/grok-code"), "openai/gpt-5", "another provider's model is not kept");
assert.strictEqual(m("openai", models, "openai/gone"), "openai/gpt-5", "a model no longer listed is not kept");
assert.strictEqual(m("google", models), null, "not signed in: no model");


// Every provider with a card of its own, and Ollama's models, as OpenCode names them.
const L = require("../ui/ai-logos.js");
for (const p of ["opencode", "openai", "google", "anthropic", "ollama"]) assert.ok(L.aiLogo(p).startsWith("<svg"), `logo for ${p}`);
assert.strictEqual(L.aiLogo("unknown-provider"), "", "no logo: the caller shows the name");
const local = ["ollama/llama3.2:latest", "ollama/qwen3:8b", "opencode/big-pickle"];
assert.ok(A.aiProviderSignedIn("ollama", local) && !A.aiProviderSignedIn("ollama", models));
assert.strictEqual(m("ollama", local), "ollama/llama3.2:latest");
assert.strictEqual(m("ollama", models), null, "Ollama not running: no model");
console.log("ai provider: ok");
