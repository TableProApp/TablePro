public enum DamengConnectionLoss {
    // A rebuild under way belongs to the driver: reporting a loss then would start the app's own redial beside it.
    public static func isLost(isOpen: Bool, hasConnected: Bool, isRebuilding: Bool) -> Bool {
        hasConnected && !isOpen && !isRebuilding
    }
}
