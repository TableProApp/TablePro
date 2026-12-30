package app.tablepro.workspace

import app.tablepro.interop.Environment
import app.tablepro.model.connections.ConnectionItem

internal val shopConnection =
    ConnectionItem(
        id = "shop",
        name = "Shop",
        engineId = "postgres",
        engine = "PostgreSQL",
        address = "db.example.com:5432",
        environment = Environment.Production,
    )
