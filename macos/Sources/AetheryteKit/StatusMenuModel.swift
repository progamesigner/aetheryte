/// The menu bar item's menu: a status line only during a game session, then one show/hide toggle.
public struct StatusMenuModel: Equatable, Sendable {
    public let status: String?
    public let toggle: String

    public init(status: String?, toggle: String) {
        self.status = status
        self.toggle = toggle
    }

    @MainActor
    public init(gameSession: Bool, syncing: Bool, windowShown: Bool) {
        status = gameSession ? (syncing ? t("sync.running") : t("running.title")) : nil
        toggle = windowShown ? t("app.hide") : t("app.show")
    }
}
