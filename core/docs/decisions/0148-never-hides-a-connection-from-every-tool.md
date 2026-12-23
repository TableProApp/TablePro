# 0148: An AI policy of Never hides a connection from every tool

- **Status**: Accepted; amends 0018, 0032 and 0036, and Linux 0022
- **Date**: 2026-12-23

## Context

A saved connection carries two choices. Its AI policy (Ask, Allow or Never) governs the assistant. Its External Clients level governs MCP clients and the `tablepro` command. The tools in `tablepro-mcp` read only the second one, which matched [Linux 0022](../../../linux/docs/decisions/0022-ai-assistant-and-mcp-server.md): "one governs the assistant, the other MCP clients".

Windows' Agent mode then gave the assistant the same tools ([0032](0032-ai-through-the-ffi.md)). The policy was checked for the connection the question was asked on and for no other, so the model could list, read and query a connection set to Never and send its rows to the provider ([#5339](https://github.com/TableProApp/TablePro/issues/5339)).

An outside client is most often an AI too, and what it reads goes to that AI's provider. The macOS app already refuses Never to every client.

## Decision

1. **Never hides a connection from every tool, whoever calls it.** `ToolContext` leaves it out of `list_connections` and answers any call that names it with `not_found`, as for a connection set to Blocked. That covers Agent mode, MCP clients and the `tablepro` command, on Linux and Windows.
2. **Agent mode asks before it uses another connection on Ask.** `McpHost::may_use` runs before any tool touches the connection it was given. The agent's host lets the conversation's own connection and one on Allow through, and puts any other to the app with `AiApprover::approve_connection`. One answer, yes or no, holds for that connection until the reply ends. The app may remember a yes for longer, as it does for the conversation's own connection. The question carries the connection as its open session was dialed, so an edit saved since cannot make it name another server.
3. **The connection is read again after the answer,** so a policy or a level changed while the question was open applies, to a no as well.
4. **MCP clients are not asked about a connection on Ask.** They keep what External Clients gives them.

## Rationale

- One check in `ToolContext` covers all 11 tools and every caller, and a new tool gets it by asking for its connection.
- `not_found` says nothing about the connection. A client that kept its id learns no more than one that guessed it.

## Consequences

- **Existing users:** a connection on Never whose External Clients level is not Blocked disappears from MCP clients and from the `tablepro` command. To use it there again, the person changes its AI policy.
- `list_connections` still names the connections on Ask to Agent mode's provider, with their host and database. The Windows app says so before the first request.
- A connection on Ask is still open to MCP clients without a question, unlike on the Mac, which asks once per client. Linux 0022 left per-client approvals out, and Ask is the default here, so asking would stop every client in use today.

## Alternatives considered

- **Check the policy in the agent's host alone.** MCP clients would keep reading what a person kept from AI.
- **Refuse with `denied` and a reason.** It would tell a client that the connection exists, which Blocked does not.
