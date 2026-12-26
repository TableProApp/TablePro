import TableProPluginKit

extension PluginDriverAdapter {
    func escapeStringLiteral(_ value: String) -> String {
        pluginDriver.escapeStringLiteral(value)
    }

    func literal(for value: PluginCellValue, valueType: String) -> String? {
        pluginDriver.literal(for: value, valueType: valueType)
    }
}
