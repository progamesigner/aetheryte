/// The menu bar item's menu: a status line only during a game session, then one show/hide toggle.
public struct StatusMenuModel: Equatable, Sendable {
    public let status: String?
    public let toggle: String

    public init(status: String?, toggle: String) {
        self.status = status
        self.toggle = toggle
    }

    public init(gameSession: Bool, syncing: Bool, windowShown: Bool) {
        status = gameSession ? (syncing ? "正在同步角色設定…" : "遊戲執行中") : nil
        toggle = windowShown ? "隱藏 Aetheryte" : "顯示 Aetheryte"
    }
}
