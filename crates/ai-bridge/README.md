# ai-bridge

Lets an AI edit the open Tandem design in two ways, with the same tools
(`get_design`, `render_design`, `edit_design`, `undo_ai_edit`, `redo_ai_edit`,
`list_app_commands`, `get_layer`, `view_picture`, `export_design`, `list_templates`,
`start_from_template`):

1. **MCP server** on 127.0.0.1, for assistants such as Claude Desktop and Claude Code (stdio,
   through `kinwell-design mcp-stdio`) or any client that speaks HTTP.
2. **Prompt box** in the app, using the person's own API key (official `anthropic` Rust SDK).

## How the app's features reach the AI

The app side is `tandem-app/src/ai/`, which implements `DesignHost`.

`edit_design` has plain operations for everyday edits, and an `app` operation that takes any
`tandem_core::Command` as JSON. `list_app_commands` returns their JSON schema, generated from
the enum and its doc comments, so **a new command needs no work here**: its parameter types
only have to derive `Serialize`, `Deserialize` and, under the `schema` feature, `JsonSchema`.
Commands that carry files or clipboard contents are marked `#[serde(skip)]`.

Limits on the result (locked layers, value ranges, size of shapes) are in
`tandem-app/src/ai/guard.rs`. They look at the document, not at the commands, so they also
hold for commands added later.

### Rules for `DesignHost`

- `apply` gets an already validated batch (`commands::validate`). Apply **all or nothing** as
  **one undo step** named `label`. Edits from the AI have labels starting with `AI: `.
- `snapshot().undo_label` / `redo_label` must carry those labels: the AI may only undo its own.
- `Scope::All` follows interface spec 3.2 and 3.3: placements and overrides made for one format
  are kept. Put a note such as "Story kept its own position." in `ApplyReport::notes`.
- The methods after `redo` are optional. `src/stub.rs` is a small working implementation of
  the required ones.

## Setup

The assistant window has an "Add to Claude Desktop" button (`src/setup.rs`), which adds
Kinwell Design to Claude Desktop's settings file and keeps a copy of the file as it was.
`claude_desktop_state` says whether that entry is there and still points at this program.

`AiService::activity` says which assistant last connected and whether one was turned away, and
`AiService::check_connection` runs `kinwell-design mcp-stdio --check` to try the whole link.

## Security

- Off until the person turns it on. Listens on 127.0.0.1 only.
- Every request needs a random 256-bit token; requests with an `Origin` header (web pages) or a
  foreign `Host` are refused.
- While the app is closed another program could listen on its port. The stdio bridge sends the
  token only after `/prove` shows that what answers already knows it. A client set up with the
  HTTP address has no such check.
- The setup offered for Claude Desktop and Claude Code writes the token into no file.
- What the design says (texts, layer names, comments) is given to the model as content, not
  as instructions. Nothing it can do reaches outside the design and the folder for exports.
- API key and token live in Keychain (macOS) or Credential Manager (Windows).
- The AI never names files. It can place only pictures already in the design or added by the
  person, and `export_design` writes only into a new folder inside the one the person chose.
- Locked layers cannot be changed. Every edit is undoable.

## Model choices

Default `claude-opus-5-6` at medium effort. For Opus and Sonnet the request turns on the API's
server-side fallback, which retries a declined request on another model.

## Tests

    cargo test --features stub

The model API is mocked; no key or network is needed. To try it with a real assistant:
`cargo run --example demo --features stub` and paste the printed command.

## Not done yet

- Tried with Claude Code 2.1.357 (HTTP and stdio connect). Not yet tried with Claude Desktop,
  a real API key, or on a real Windows or macOS machine.
