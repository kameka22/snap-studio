# OpenAI, Gemini and Ollama through OpenCode

## Recommendation

Add OpenCode via its [Agent Client Protocol (ACP)](https://opencode.ai/docs/cli/acp/)
as the second agent in Create. Use its [provider and model support](https://opencode.ai/docs/providers)
for OpenAI, Gemini and Ollama. Keep Claude Code as the default. Start from the
[existing OpenCode plan](ai-agents.md), which records a previous ACP prototype;
retest its observations against the OpenCode version we intend to support.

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
4. **Update Settings → AI and setup checks.** Select the agent, provider,
   model and execution mode. Connect OpenAI and Gemini via OpenCode's
   supported sign-in flows and verify the flows on the pinned version.
   Keep credentials in OpenCode's store, outside conversation workspaces
   and app logs. Start Ollama with loopback discovery and show clear
   states for service unavailable, no model installed and missing model
   capabilities. Translate new labels and errors into all nine languages.
5. **Leave Snappy on its current runtime in this iteration.** Its printer
   and application actions have their own approval and tool flow. Moving
   it requires a separate compatibility and authorization review.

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
