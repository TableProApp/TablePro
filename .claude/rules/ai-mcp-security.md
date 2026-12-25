---
paths:
  - "apple/TablePro/Core/AI/**/*"
  - "apple/TablePro/Core/MCP/**/*"
  - "apple/Packages/TableProMacCore/Sources/TableProMCP/**/*"
---

# AI and MCP access

This code decides what a model or a paired client can do with someone's databases.

- Keep the checks that are there: provider disclosure, tool approval, Safe Mode, token scope, connection allowlists, query limits, timeouts and the activity log. Read-only is the default, and a destructive action asks first.
- If your change lets a client do more than before, say exactly what in the pull request.
- Run a security review of the diff when it touches any of these.
- External clients are built against the pages in the docs repo's `developers/` folder. Update them in a paired pull request.
