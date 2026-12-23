# ai-bridge

Lets an AI edit the open Tandem design in two ways, with the same five tools
(`get_design`, `render_design`, `edit_design`, `undo_ai_edit`, `redo_ai_edit`):

1. **MCP server** on 127.0.0.1, for assistants such as Claude Code (HTTP) or Claude Desktop (stdio).
2. **Prompt box** in the app, using the person's own API key (official `anthropic` Rust SDK).

## Wiring it into the app

Add `ai-bridge = { path = "../ai-bridge" }` to `tandem-app`, then:

1. **Implement `ai_bridge::DesignHost`** over tandem-core: `snapshot`, `render` (your PNG export
   at a smaller size), `apply`, `undo`, `redo`.
2. **At startup**, before any window: if `argv[1] == "mcp-stdio"`, return
   `ai_bridge::service::run_stdio(&args[2..])`.
3. **Create** `AiService::new(move || ctx.request_repaint())`.
4. **Every frame**, in `eframe::App::logic` (it also runs while the window is hidden):
   `service.pump(&mut my_host)`, then handle `service.poll()`.
5. **UI**:
   - A switch "Allow AI connections", off by default: `allow_connections(DEFAULT_PORT)` returns
     the text to copy into Claude Code or Claude Desktop; `stop_connections()`, `reset_token()`.
   - A prompt box: `send_prompt(text, &PromptSettings::default())`, `cancel_prompt()`,
     `is_busy()`, progress from `poll()`.
   - Settings: API key field (`set_api_key`, `has_api_key`), model (`agent::MODELS`).
   - `new_conversation()` when another document is opened.

### Rules for `DesignHost`

- `apply` gets an already validated batch (`commands::validate`). Apply **all or nothing** as
  **one undo step** named `label`. Edits from the AI have labels starting with `AI: `.
- `snapshot().undo_label` / `redo_label` must carry those labels: the AI may only undo its own.
- `Scope::All` follows interface spec 3.2 and 3.3: placements and overrides made for one format
  are kept. Put a note such as "Story kept its own position." in `ApplyReport::notes`.
- `src/stub.rs` is a small working implementation to copy from.
- `get_design` returns `Snapshot` (see `src/model.rs`). Report layer types that have no editing
  commands yet as `LayerKind::Other`.

## Security

- Off until the person turns it on. Listens on 127.0.0.1 only.
- Every request needs a random 256-bit token; requests with an `Origin` header (web pages) or a
  foreign `Host` are refused.
- API key and token live in Keychain (macOS) or Credential Manager (Windows).
- No tool reads or writes files. Locked layers cannot be changed. Every edit is undoable.

## Model choices

Default `claude-opus-5-6` at medium effort. For Opus and Sonnet the request turns on the API's
server-side fallback, which retries a declined request on another model.

## Tests

    cargo test --features stub

The model API is mocked; no key or network is needed. To try it with a real assistant:
`cargo run --example demo --features stub` and paste the printed command.

## Not done yet

- Adding or replacing images, rotation, groups, vector paths, masks and effects: waits for
  those in the document model (`tandem-core`).
- Tried with Claude Code 2.1.357 (HTTP and stdio connect). Not yet tried with Claude Desktop,
  a real API key, or on a real Windows or macOS machine.
