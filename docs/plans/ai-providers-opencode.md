# OpenAI, Gemini and Ollama through OpenCode

## Recommendation

Use OpenCode via its [Agent Client Protocol (ACP)](https://opencode.ai/docs/cli/acp/)
for non-Anthropic providers in Create, with OpenCode's free offering as
the first-run default. Keep the existing Claude CLI workflow for Anthropic
and preserve saved settings and existing conversations on upgrade.

The macOS prototype used OpenCode 2.4.3 with srt 0.0.83 and OpenCode Zen
Big Pickle. ACP started a private service even with a background service
running. The workspace access probes behaved as configured and Laurent
opened the generated 3MF in Snap Studio. The prototype export was separate
from Create's exporter. The shell and inference shared the same network
allowlist. Retest the private-service behavior on every runtime update.

Direct integrations are possible through [OpenAI Responses](https://developers.openai.com/api/docs/guides/function-calling),
[Gemini function calling](https://aistudio.google.com/docs/function-calling) and
[Ollama tool calling](https://docs.ollama.com/capabilities/tool-calling).
Those APIs would leave Snap Studio responsible for the tool loop, session
handling and provider-specific errors. Revisit that route if OpenCode cannot
meet the workspace isolation or distribution requirements.

## Implementation

1. **Verify ACP end to end.** Pin the OpenCode version for the prototype. Check
   initialization, model selection, streaming, permissions, cancellation,
   resume after restart and process cleanup. Run one real Create/export
   conversation per provider, plus a model without tool or image support.
2. **Add the second agent in Rust.** Reuse the process lifecycle and view
   events in `chat.rs` where they fit. Translate ACP session updates into
   the existing chat events and retain the existing `claude_pty.rs` path.
   Map permission requests to the existing approval UI, with default denial
   for unsupported options or an aborted turn. Give OpenCode the existing
   geometry/export instructions in `AGENTS.md` and preserve the validated
   workspace-to-3MF pipeline and version history.
3. **Record agent, provider, model and execution mode independently.** Extend
   conversation metadata in `ia.rs` with defaults for existing Claude
   conversations. Store the ACP session ID separately from Snap Studio's
   conversation ID. Route existing sessions by their recorded agent and
   mode. If an agent or model is unavailable, keep history and exports
   accessible and explain how to restore access.
4. **Simplify Welcome and Settings → AI.** Follow the approved mockups
   and reuse the app's settings rows, lists and setup status components.
   Offer a single start action for the free mode; keep provider and model
   controls under advanced options. During setup, detect missing
   dependencies and offer one in-app installation action with progress
   and retry on macOS, Windows and Linux. Prefer provider-hosted OAuth
   where available and show the result in the app. Offer manual keys as
   fallback only where supported. Reuse the current Anthropic sign-in.
   Keep credentials outside agent workspaces, command environments and
   logs. Handle Ollama reachability and model capability explicitly.
   Translate new labels and errors into all nine languages.
5. **Run Snappy with the provider chosen.** Snappy follows the default
   model of Settings → AI: Claude's through `claude_pty.rs`, any other
   provider's through OpenCode (`snappy.rs`). Its approvals stay the app's:
   the app's MCP server is given to the ACP session (`mcpServers`, over
   stdin), and OpenCode's own tools are denied by configuration
   (`opencode::snappy_config`: deny `*`, allow `snap-studio_*` and Code
   Mode's `execute`, whose inner calls are checked again by name).

## OpenCode 2.4.3 protocol

The app pins OpenCode 2.4.3 (`opencode_install.rs`). Its ACP agent differs
from OpenCode 1 on points the app depends on; each one broke the
conversations when the app still spoke OpenCode 1:

- **Model selection**: `session/set_model` no longer exists (the agent answers
  "Method not found"). The model is the session's `model` config option:
  `session/set_config_option` with `configId: "model"` and
  `value: "provider/model"`.
- **Provider errors are retried by OpenCode itself**, with no answer to
  `session/prompt` meanwhile. Each retry arrives as a `session_info_update`
  carrying `_meta["opencode/retry"]` (`attempt`, `nextRetryAt`, `error`).
  Ignoring it left the chat's dots running with nothing said.
- **Tool calls carry their tool's `name`** (`shell`, `read`, `patch`…); the
  `title` describes the call (the command for a shell). File tools name
  their file `path`, no longer `filePath`. MCP tools are
  `<server>_<tool>`, and so is their permission action.
- **Credentials live in OpenCode's database.** `auth.json` is only imported
  once, at the upgrade: a key written there afterwards is ignored. An API
  key goes through `opencode auth import` (stdin) then `opencode auth
  switch`. `opencode auth login` takes the provider as an argument; it no
  longer has `--provider`.
- **`usage_update`'s cost is `{ amount, currency }`.**

The process lifecycle (`opencode.rs`) holds what broke turns:

- **A closed OpenCode ends late.** Its exit came after the next message had
  started a new OpenCode, and its `exited` ended that new turn. An exit is
  now said only when no newer OpenCode runs for the conversation, and
  `close` returns once the process has ended.
- **`session/cancel` is only a request.** A provider retrying, or an
  OpenCode that no longer answers, kept a stopped turn forever: after
  `CANCEL_GRACE` OpenCode is closed and the turn ends as stopped.
- **OpenCode's shell tool starts commands of its own.** Killing OpenCode
  left them running: it starts in its own process group, ended with it.
- **A session that cannot be loaded is replaced by a new one**, which
  remembers nothing: said in the chat (`opencode_session_lost`).

User-facing words name "the AI", not Claude, wherever a conversation may
run on another provider. Claude is named only where only Claude can be
(its account, its sandbox, its session files).

## Google and Ollama in 2.4.3

- **Google** is a models.dev provider (`google`). It signs in with an API key
  only: OpenCode has no browser sign-in for it. The key goes in through the
  sign-in terminal or `opencode::set_key`, and its models are listed once
  the key is stored.
- **Ollama** needs no configuration. OpenCode's built-in `ollama` provider
  discovers the models of `http://127.0.0.1:11434` and keeps those whose
  capabilities include `completion`. The provider exists only once Ollama
  runs with at least one such model.
- **Ollama's models are asked of Ollama by the app**
  (`opencode::ollama_models`). OpenCode discovers them in the background, so
  a one-shot `opencode models` can exit before they are known, and Ollama
  would then look absent.
- **Only Ollama's models with tools are offered.** OpenCode also lists those
  without, and one of them could become the default model by alphabetical
  order: a conversation on it can neither write nor export.
- **Choosing an Ollama model is asked again** (3 times, 1 s apart). A fresh
  `opencode acp` may not have discovered it yet, and its own retry reloads
  the catalog without waiting for the discovery.
- **Never declare a provider in `OPENCODE_CONFIG_CONTENT`.** Any entry under
  `providers.<id>` makes it "enabled": its models are listed without a key,
  then fail at the first request.
- **Logos** come from LobeHub's icons (`ui/ai-logos.js`, MIT), one colour,
  so they follow the theme. A provider without a logo shows its name.

## Sandbox options

| Mode | Approach | Gate |
| --- | --- | --- |
| This computer | Run OpenCode from the Create workspace with explicit user selection and approval for tools. | Describe the actual permissions of the process in Settings. |
| Container (yolobox) | Reuse the existing container path where available. Pin OpenCode and verify the installed executable as part of setup. Use isolated config/home and mount only the conversation workspace and necessary app-owned resources. | Prove provider requests work while generated commands cannot reach host files, credentials, the Docker socket, the printer or arbitrary network destinations. |
| Built-in sandbox | The existing implementation configures Claude Code. An OpenCode equivalent would need its own enforced isolation for file tools and subprocesses. | Only advertise it after proving equivalent confinement on each platform. |

ACP approvals are a user interaction mechanism. OS or container restrictions
must enforce file and network isolation even when a tool runs. For cloud
providers, compare a constrained inference relay outside the execution
environment with independent confinement of agent tools. Keep credentials
and general network access outside the command environment. Ollama on the
host needs an explicitly scoped route to its inference endpoint because
container loopback points back into the container. Avoid host networking
and avoid exposing the host's Ollama listener broadly. If a sandbox cannot
enforce the selected restrictions, block launch and offer an explicit mode
choice. Treat platform availability, including Windows, as unverified until
tested.

## Acceptance checks

- Existing Claude conversations still resume in their original mode.
- Each provider completes a Create/export workflow, streams updates, resumes
  across restarts and handles cancellation and service or authentication
  errors. A provider switch affects new conversations.
- Unsupported image input is handled before upload. OpenAI and Gemini show
  that conversation content is sent to the selected provider. A local
  Ollama configuration should show the local endpoint and use a local model.
- Automated fixtures cover ACP messages, transcripts, error mapping and
  permissions. Sandbox tests use benign access probes for workspace, host
  files and network boundaries, including with Ollama. Test supported modes
  on macOS, Linux and Windows before presenting a platform matrix.
