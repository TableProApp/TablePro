# 0014: The AI assistant

- **Status**: Accepted; the connections agent mode reaches by core 0148; agent mode is a permission since 2026-12-24
- **Date**: 2026-11-18

## Context

The macOS and Linux apps have an AI assistant: a chat about the connection's tables, Explain, Review, Optimize and Fix on a statement, provider keys in the platform's secret store, and an AI policy per connection with a question before the first request under Ask. The core now carries the providers, the prompts, the schema read and the streamed reply across the FFI ([core 0032](../../../core/docs/decisions/0032-ai-through-the-ffi.md)).

## Decision

- Settings has an AI assistant section: Provider (Off, Anthropic, OpenAI, Ollama or compatible server), the server's address for the compatible server, the API key in a PasswordBox saved to Credential Manager through the core with Save key and Remove key, and the model in an editable ComboBox whose list is read from the provider each time it opens. Off is where it starts, so nothing is sent anywhere until a provider is chosen. The key is never shown again; the card says whether one is kept.
- The connection form's Options has AI assistant: Ask each time, Always allow or Never, each with what it sends, saved with the connection. A save that leaves it alone keeps the stored one.
- View > Show AI assistant opens a pane where the query history sits, one at a time. It shows Off with Open Settings, the connection's Never, or the conversation: each question in a card, "Sent with the structure of" the tables described, the reply streaming in as paragraphs with bold and inline code in a RichTextBlock and code blocks with Copy and Insert in editor, then its tokens, Stopped, or an Error `InfoBar` with the error and Try again. Enter sends and Shift+Enter starts a line; Stop ends a reply and keeps what came; New conversation starts again. A reply is painted at most every 80 ms.
- The editor's menu and the Query menu have Review, Explain and Optimize with AI, on the selection or the statement at the caret, enabled while the assistant may be asked and the engine has SQL. A refused run's error bar has Fix with AI, which sends the statement with the error as the results pane words it. Each starts a new conversation.
- Under Ask each time the first request asks in a ContentDialog that names the connection and the provider and host the data goes to, with Cancel the default. The answer lasts for that provider and address until the connection disconnects: the pane is built per session. The policy and the settings are read again before each request, and a change of provider or address, or the policy moving to Never, asks again or stops a reply in flight.
- Insert in editor replaces the selection or inserts at the caret of the query tab in front as one undo step, or opens a new query tab.
- Narrator hears a reply's end and an error through a notification on the pane.
- Each `ai.*` code has its sentence with the host, status or provider it names, and the provider's own words after it.

## Rationale

- Stock WinUI controls: SettingsCard, ComboBox, PasswordBox, TextBox, RichTextBlock, ContentDialog, CommandBar and InfoBar's action button. WinUI has no Markdown control and the Toolkit's is still in Labs, so the reply is read into RichTextBlock paragraphs and code blocks by `ReplyMarkdown` in the app model.
- The pane where the history and saved queries sit keeps the editor and the grid at their width, as the Linux pane beside the tabs does.

## Consequences

- No inline suggestions while typing, no `@` context and no AI rules per connection (roadmap A-06), and three providers (A-07).
- Tables named in SQL outside the editor's schema are not described until the completion scope moves into the core (C-08).
- A connection opened from a file without saving it has no policy of its own, so the assistant asks under Ask.

## Amendment: agent mode (2026-11-27)

Agent mode ships, so "no agent mode" and "no saved conversations" above no longer hold.

- The core owns the loop (`reply_agentic`, core ADR 0014's Design A): model, tool call, dispatch, tool result, model, until a final answer. It offers the model the 11 MCP tools and dispatches them in process through `core/crates/mcp`, not over the HTTP server.
- Approvals surface in the assistant pane, not the connection's window. A read runs on its own; a write is gated by Safe Mode and asked through the agent's approver; a destructive write always asks. The gate is the one in `execute_query`, reused.
- The pane shows a card per tool call with its arguments, an approve-or-deny dialog for a write, and the result. A conversation and its cards stay for the session's life; durable cross-restart persistence is open (A-06).
- `AiReplyEvent` gains `ToolCall`, `ToolStarted` and `ToolFinished`; the agent host is a first-class approver callback, apart from the external-client consent window.

## Amendment: agent mode and other connections (2026-12-23)

- Agent mode's tools never see a connection whose policy is Never ([core 0148](../../../core/docs/decisions/0148-never-hides-a-connection-from-every-tool.md)).
- Before they use another connection on Ask each time, the pane asks in the dialog the first request uses. It names that connection, its address and where its data goes, and Cancel is the default. A yes covers every database open in that connection, and holds for it at that address and for that provider until the conversation's connection disconnects. A no holds for the reply. A question waits for any other open dialog.
- An answer in Agent mode can quote rows, so choosing another provider then starts a new conversation.
- The first question, the empty pane and the connection form say that Agent mode sends the rows it reads. The first question also says that it sends the names and addresses of the other connections, because the model lists them.
- A write's question names the connection it runs on, which may be another than the pane's, with its address and database.

## Amendment: a permission in place of the mode (2026-12-24)

The feature is called Assistant everywhere, as on the Mac, and the Agent mode switch is gone. A button under the question box shows the permission of the conversation and opens a menu with the two levels. They allow what the switch did:

- **Schema only** is the old off, and where a connection starts. The structure of the tables goes with the question and the model gets no tools.
- **Full access** is the old on: `reply_agentic`, with the same tools and the same questions before a change or another connection.

Choosing the other level starts a new conversation, as the switch did, and a new conversation keeps the level. The Mac's middle level, Read & Write, isn't offered: the core has no gate for it, so it would be a new permission. The levels have the Mac's names for the same thing. "Agent mode" in this record and in the code of the core means Full access.
