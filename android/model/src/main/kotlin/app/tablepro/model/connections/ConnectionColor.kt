package app.tablepro.model.connections

/** The colors a connection can have in every TablePro app. [id] is how the core keeps one. */
public enum class ConnectionColor(
    public val id: String,
) {
    Blue("blue"),
    Teal("teal"),
    Green("green"),
    Yellow("yellow"),
    Orange("orange"),
    Red("red"),
    Pink("pink"),
    Purple("purple"),
    Slate("slate"),
    ;

    internal companion object {
        fun of(id: String?): ConnectionColor? = entries.find { it.id == id }
    }
}
