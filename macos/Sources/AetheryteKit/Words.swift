import Foundation
import Observation

/// A language the interface can use; the name is in the language itself.
public struct Language: Decodable, Equatable, Identifiable, Sendable {
    public let tag: String
    public let name: String
    public var id: String { tag }
}

/// Something to tell the player, kept as a key so that it follows a change of language.
public indirect enum Message: Equatable, Sendable, Decodable, ExpressibleByStringLiteral {
    /// Shown as it is: a name, a number or what a server said.
    case text(String)
    case key(String, [String: Message] = [:])

    private enum Key: String, CodingKey { case key, args }

    public init(stringLiteral value: String) { self = .text(value) }

    public init(from decoder: Decoder) throws {
        if let text = try? decoder.singleValueContainer().decode(String.self) {
            self = .text(text)
        } else {
            let parts = try decoder.container(keyedBy: Key.self)
            self = .key(
                try parts.decode(String.self, forKey: .key),
                try parts.decodeIfPresent([String: Message].self, forKey: .args) ?? [:])
        }
    }

    /// In the language in use now.
    @MainActor public var shown: String { shown(in: Words.shared.texts) }

    /// An unknown key shows itself.
    func shown(in texts: [String: String]) -> String {
        guard case .key(let key, let args) = self else {
            if case .text(let text) = self { return text }
            return ""
        }
        // Filled in once, so a value that holds braces stays as it is.
        var out = "", rest = Substring(texts[key] ?? key)
        while let open = rest.firstIndex(of: "{"), let close = rest[open...].firstIndex(of: "}") {
            let name = String(rest[rest.index(after: open)..<close])
            out += rest[..<open] + (args[name]?.shown(in: texts) ?? "{\(name)}")
            rest = rest[rest.index(after: close)...]
        }
        return out + rest
    }
}

/// The interface's words from the core. Views that read them redraw when the language changes.
@MainActor
@Observable
public final class Words {
    public static let shared = Words()
    static let key = "language"
    /// Where macOS keeps an app's language, for the menus and dialogs that it words itself.
    static let systemKey = "AppleLanguages"

    /// What the core answers for a choice.
    struct Reply: Decodable {
        let language: String
        let texts: [String: String]
        let languages: [Language]
    }

    public private(set) var language: String
    public private(set) var languages: [Language]
    /// The player's choice; empty follows the system.
    public private(set) var saved = ""
    fileprivate(set) var texts: [String: String]
    @ObservationIgnored private var defaults: SettingsStore?
    @ObservationIgnored private let system: () -> String

    init(system: @escaping () -> String = { Locale.preferredLanguages.first ?? "" }) {
        self.system = system
        let reply = CoreBridge.texts(saved: "zh-TW", system: "")
        (language, texts, languages) = (reply.language, reply.texts, reply.languages)
    }

    /// Takes the saved choice; called once, before the first window.
    public func start(defaults: SettingsStore) {
        self.defaults = defaults
        saved = defaults.string(forKey: Self.key) ?? ""
        load()
    }

    /// Applies at once. macOS takes the language of its own menus at the next launch.
    public func pick(_ tag: String) {
        saved = tag
        defaults?.set(tag.isEmpty ? nil : tag, forKey: Self.key)
        defaults?.set(tag.isEmpty ? nil : [tag], forKey: Self.systemKey)
        load()
    }

    private func load() {
        let reply = CoreBridge.texts(saved: saved, system: system())
        (language, texts, languages) = (reply.language, reply.texts, reply.languages)
    }
}

/// The text of a key in the language in use, with its values filled in.
@MainActor
public func t(_ key: String, _ values: [String: String] = [:]) -> String {
    Message.key(key, values.mapValues(Message.text)).shown
}

/// Two sentences in a row; only languages that end them with "." need a space between.
public func sentences(_ first: String, _ second: String) -> String {
    first + (first.hasSuffix(".") ? " " : "") + second
}
