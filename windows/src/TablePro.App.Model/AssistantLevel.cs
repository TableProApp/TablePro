namespace TablePro.App.Model;

// What the assistant may do in a conversation. The core gates each statement of Full access, whatever is chosen here.
public enum AssistantLevel
{
    // The structure of the tables goes with the question, and the model gets no tools.
    SchemaOnly,

    // The model reads rows and runs statements through the MCP tools, and the user is asked before each change.
    FullAccess,
}
