import AetheryteKit
import AppKit
import SwiftUI

private struct LicenseDocument: Decodable, Identifiable, Sendable {
    let name: String
    let version: String
    let license: String
    let path: String
    let size: Int64
    var id: String { path }

    init(from decoder: Decoder) throws {
        var row = try decoder.unkeyedContainer()
        name = try row.decode(String.self)
        version = try row.decode(String.self)
        license = try row.decode(String.self)
        path = try row.decode(String.self)
        size = try row.decode(Int64.self)
    }
}

@MainActor
private func licenseWord(_ value: String) -> String {
    switch value {
    case "licenses.rust": return t("licenses.rust")
    case "licenses.notices": return t("licenses.notices")
    default: return value
    }
}

struct LicenseList: View {
    @State private var documents: [LicenseDocument]?
    @State private var failed = false
    @State private var query = ""
    @State private var expanded: Set<String> = []
    @State private var texts: [String: String] = [:]
    @State private var failures: Set<String> = []
    @Environment(\.look) private var look
    private let root = Bundle.main.resourceURL!.appendingPathComponent("licenses")

    private var filtered: [LicenseDocument] {
        let search = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return (documents ?? []).filter { row in
            search.isEmpty || [licenseWord(row.name), row.version, row.path, licenseWord(row.license)]
                .contains { $0.localizedCaseInsensitiveContains(search) }
        }
    }

    private var heading: some View {
        HStack {
            Text(t("licenses.title")).font(.headline)
            Text(t("licenses.count", ["n": String(filtered.count)])).font(.caption).secondaryText()
        }
    }

    private var search: some View {
        HStack(spacing: 4) {
            TextField(t("licenses.search"), text: $query, prompt: Text(t("licenses.search")))
                .labelsHidden().textFieldStyle(.roundedBorder)
                .accessibilityLabel(t("licenses.search"))
            if !query.isEmpty {
                Button { query = "" } label: { Image(systemName: "xmark.circle.fill") }
                    .buttonStyle(.plain).help(t("licenses.clear"))
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ViewThatFits(in: .horizontal) {
                HStack { heading; Spacer(); search.frame(width: 250) }
                VStack(alignment: .leading) { heading; search }
            }
            if failed {
                Text(t("licenses.failed")).secondaryText()
            } else if documents == nil {
                Text(t("licenses.loading")).secondaryText()
            } else {
                ScrollViewReader { scroll in
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            Color.clear.frame(height: 0).id("license-top")
                            if filtered.isEmpty { Text(t("licenses.empty")).padding() }
                            ForEach(filtered) { document in
                                LicenseRow(document: document, root: root, expanded: $expanded,
                                           texts: $texts, failures: $failures)
                                Divider()
                            }
                        }
                    }
                    .frame(height: 310)
                    .background(look.card, in: RoundedRectangle(cornerRadius: 10))
                    .onChange(of: query) {
                        expanded.removeAll()
                        scroll.scrollTo("license-top", anchor: .top)
                    }
                }
            }
        }
        .task {
            guard documents == nil, !failed else { return }
            do {
                let url = root.appendingPathComponent("list.json")
                documents = try await Task.detached {
                    try JSONDecoder().decode([LicenseDocument].self, from: Data(contentsOf: url))
                }.value
            } catch { failed = true }
        }
    }
}

private struct LicenseRow: View {
    let document: LicenseDocument
    let root: URL
    @Binding var expanded: Set<String>
    @Binding var texts: [String: String]
    @Binding var failures: Set<String>
    @State private var copyLabel = "licenses.copy"
    @State private var selectAll = false
    private var isExpanded: Bool { expanded.contains(document.id) }

    var body: some View {
        DisclosureGroup(isExpanded: Binding(get: { isExpanded }, set: {
            if $0 { expanded.insert(document.id) } else { expanded.remove(document.id) }
        })) {
            if failures.contains(document.id) {
                Text(t("licenses.failed")).secondaryText()
            } else if let text = texts[document.id] {
                VStack(spacing: 8) {
                    HStack {
                        Text(ByteCountFormatter.string(fromByteCount: document.size, countStyle: .file))
                            .font(.caption).secondaryText()
                        Spacer()
                        Button(t(copyLabel)) {
                            NSPasteboard.general.clearContents()
                            if NSPasteboard.general.setString(text, forType: .string) {
                                selectAll = false
                                copyLabel = "licenses.copied"
                                Task {
                                    try? await Task.sleep(for: .milliseconds(1500))
                                    copyLabel = "licenses.copy"
                                }
                            } else {
                                selectAll = true
                                copyLabel = "licenses.selected"
                            }
                        }.buttonStyle(.borderless)
                    }
                    LicenseText(text: text, selectAll: selectAll).frame(height: 220)
                }.padding(.top, 8)
            } else {
                Text(t("licenses.loading")).secondaryText()
            }
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "doc.text").foregroundStyle(.tint)
                VStack(alignment: .leading, spacing: 3) {
                    HStack {
                        Text(licenseWord(document.name)).fontWeight(.semibold)
                        Text(document.version).font(.caption).secondaryText()
                    }
                    Text(document.path).font(.system(.caption, design: .monospaced))
                        .secondaryText().lineLimit(1).truncationMode(.middle)
                }
                Spacer(minLength: 8)
                Text(licenseWord(document.license)).font(.caption).secondaryText()
            }
        }
        .padding(12)
        .task(id: isExpanded) {
            guard isExpanded, texts[document.id] == nil, !failures.contains(document.id) else { return }
            do {
                let url = root.appendingPathComponent(document.path)
                texts[document.id] = try await Task.detached {
                    try String(contentsOf: url, encoding: .utf8)
                }.value
            } catch { failures.insert(document.id) }
        }
    }
}

private struct LicenseText: NSViewRepresentable {
    let text: String
    let selectAll: Bool

    func makeNSView(context: Context) -> NSScrollView {
        let view = NSTextView()
        view.isEditable = false
        view.isSelectable = true
        view.isHorizontallyResizable = false
        view.isVerticallyResizable = true
        view.autoresizingMask = [.width]
        view.textContainer?.widthTracksTextView = true
        view.textContainerInset = NSSize(width: 8, height: 8)
        view.font = .monospacedSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
        view.drawsBackground = false
        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        scroll.documentView = view
        return scroll
    }

    func updateNSView(_ view: NSScrollView, context: Context) {
        let content = view.documentView as! NSTextView
        if content.string != text { content.string = text }
        if selectAll {
            view.window?.makeFirstResponder(content)
            content.selectAll(nil)
        }
    }
}
