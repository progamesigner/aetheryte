import AetheryteKit
import SwiftUI

/// One screen: banner on top, news on the left, the login panel on the right.
struct MainView: View {
    @ObservedObject var controller: LaunchController
    @ObservedObject var feeds: FeedsModel
    @ObservedObject var updates: UpdateModel
    @EnvironmentObject private var themes: ThemeModel
    let hideLauncher: () -> Void
    @State private var banner = 0

    /// A navigation container lets the toolbar put the region menu first and the rest trailing.
    var body: some View {
        NavigationStack { content }
    }

    private var content: some View {
        VStack(spacing: 16) {
            // Official banners are 1200×400: exactly 3:1 shows the whole image without cropping.
            BannerView(feeds: feeds, index: $banner)
                .aspectRatio(3, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: Theme.bannerRadius))
                .padding([.horizontal, .top], Theme.glass ? 0 : 20)
                // Sized before the news: a squeezed height would narrow it below the window width.
                .layoutPriority(1)
                .artPart(.banner)
            HStack(alignment: .top, spacing: 16) {
                NewsView(feeds: feeds)
                    .artPart(.news)
                LoginPanel(controller: controller, hideLauncher: hideLauncher)
                    .frame(width: LoginPanel.width)
                    .artPart(.login)
            }
            .padding([.horizontal, .bottom], 20)
        }
        .backgroundPreferenceValue(ArtFrames.self) { frames in
            if let art = themes.current?.art { FestivalArt(motif: art.motif, frames: frames) }
        }
        .coordinateSpace(.named(ArtFrames.space))
        .modifier(GlassBanner())
        .toolbar {
            MainToolbar(
                feeds: feeds, updates: updates, updateBlocker: UpdateBlocker(controller.phase), themes: themes)
        }
        .task { await feeds.load() }
        .task {
            // A launcher left open for days still hears about a release.
            while !Task.isCancelled {
                await updates.check()
                try? await Task.sleep(for: .seconds(6 * 60 * 60))
            }
        }
    }
}

/// On macOS 26 the banner runs under a transparent toolbar, like the Liquid Glass artboard.
/// macOS 15 has no flexible toolbar spacer, so there the window title pushes the items trailing.
private struct GlassBanner: ViewModifier {
    func body(content: Content) -> some View {
        if Theme.glass {
            content
                .toolbar(removing: .title)
                .ignoresSafeArea(.container, edges: .top)
                .toolbarBackgroundVisibility(.hidden, for: .windowToolbar)
                // Light items on the banner's dark scrim in either appearance.
                .toolbarColorScheme(.dark, for: .windowToolbar)
        } else {
            content
        }
    }
}

// MARK: - Toolbar

private struct MainToolbar: ToolbarContent {
    @ObservedObject var feeds: FeedsModel
    @ObservedObject var updates: UpdateModel
    let updateBlocker: UpdateBlocker?
    @State private var showWorlds = false
    @ObservedObject var themes: ThemeModel
    @Environment(\.colorScheme) private var colorScheme

    /// Only Taiwan works today; the region menu returns when another region does.
    private static let showsRegionMenu = false
    /// The toolbar lies outside the window's content, so its motifs have places of their own.
    private static let titleMotifs: [(size: CGFloat, turn: Double)] =
        [(22, -14), (14, 22), (26, 12), (15, -26), (20, 16)]

    var body: some ToolbarContent {
        if Self.showsRegionMenu { regionMenu }
        if #available(macOS 26, *) {
            ToolbarSpacer(.flexible)
        } else if let art = themes.current?.art {
            // macOS 26 runs the banner under the toolbar, where line art would be unreadable.
            ToolbarItem(placement: .principal) {
                HStack(spacing: 34) {
                    ForEach(Self.titleMotifs, id: \.turn) { motif in
                        LineArt(
                            path: art.motif, size: CGSize(width: 24, height: 24),
                            color: Look(themes.current, dark: colorScheme == .dark).link)
                            .frame(height: motif.size)
                            .rotationEffect(.degrees(motif.turn))
                            .opacity(0.5)
                    }
                }
            }
        }
        // One item, so the three buttons share one backing pill over the banner.
        ToolbarItem(placement: .primaryAction) {
            HStack(spacing: 2) { trailingButtons }
                .modifier(TitleBarPill())
        }
        .hidingSharedBackground()
    }

    @ViewBuilder
    private var trailingButtons: some View {
        UpdatePill(updates: updates, blocker: updateBlocker)
            .padding(.horizontal, 4)
        if feeds.worldsSummary != .loading {
            Button {
                showWorlds.toggle()
            } label: {
                // A non-template image keeps the status colour inside the toolbar.
                Image(nsImage: TitleBarGlyph.image(
                    TitleBarGlyph.worldStatus, .fill, size: 16,
                    color: WorldColors.button(
                        feeds.worldsSummary, dark: Theme.glass || colorScheme == .dark,
                        ok: Theme.glass ? nil : Look(themes.current, dark: colorScheme == .dark).ok)))
            }
            .opacity(feeds.worldsSummary == .unavailable ? 0.45 : 1)
            .modifier(TitleBarButton())
            .help(worldsLabel)
            .accessibilityLabel(worldsLabel)
            .popover(isPresented: $showWorlds, arrowEdge: .bottom) {
                WorldsPopover(worlds: feeds.worlds, updated: feeds.worldsUpdated)
            }
            .onChange(of: showWorlds) { _, shown in
                if shown { Task { await feeds.reloadWorlds() } }
            }
        }
        if let links = feeds.links {
            Menu {
                linkItem(t("links.account"), "person.crop.circle", links.member)
                linkItem(t("links.store"), "bag", links.store)
                linkItem(t("links.buy"), "cart", links.upgrade)
            } label: {
                Image(nsImage: TitleBarGlyph.image(TitleBarGlyph.officialMenu, .stroke, size: 16, color: nil))
            }
            .menuStyle(.borderlessButton)
            .tint(.primary)
            .modifier(TitleBarButton(width: 44))
            .help(t("links.label"))
            .accessibilityLabel(t("links.title"))
        }
        SettingsLink {
            Image(systemName: "gearshape")
        }
        .modifier(TitleBarButton())
        .help(t("app.settings"))
        .accessibilityLabel(t("app.settings"))
    }

    private var regionMenu: some ToolbarContent {
        ToolbarItem(placement: .navigation) {
            Menu {
                Toggle(t("region.taiwan"), isOn: .constant(true))
                ForEach([t("region.global"), t("region.korea"), t("region.china")], id: \.self) { name in
                    Button("\(name) · \(t("region.unsupported"))") {}.disabled(true)
                }
            } label: {
                Label(t("region.taiwan"), systemImage: "globe").labelStyle(.titleAndIcon)
            }
            .menuStyle(.borderlessButton)
            .padding(.horizontal, 8)
            .modifier(TitleBarPill())
            .help(t("region.title"))
        }
        .hidingSharedBackground()
    }

    private var worldsLabel: String {
        switch feeds.worldsSummary {
        case .loading, .normal: t("worlds.title")
        case .unavailable: t("worlds.unavailable_label")
        case .maintenance: t("worlds.maintenance_label")
        }
    }

    @ViewBuilder
    private func linkItem(_ title: String, _ icon: String, _ url: String) -> some View {
        if let url = URL(string: url) {
            Link(destination: url) { Label(title, systemImage: icon) }
        }
    }
}

/// A borderless icon button sized for the title bar pill.
private struct TitleBarButton: ViewModifier {
    var width: CGFloat = 32

    func body(content: Content) -> some View {
        content
            .buttonStyle(.borderless)
            // Not a theme's text colour, which vanishes on the toolbar's dark glass.
            .foregroundStyle(Color.primary)
            .font(.system(size: 15))
            .frame(width: width, height: 28)
            .contentShape(Rectangle())
    }
}

/// Keeps title bar buttons legible over any banner on macOS 26; the opaque macOS 15 bar needs none.
private struct TitleBarPill: ViewModifier {
    func body(content: Content) -> some View {
        if Theme.glass {
            content
                .padding(.horizontal, 4)
                .background(.ultraThinMaterial, in: Capsule())
                .background(Capsule().fill(.black.opacity(0.25)))
                .overlay(Capsule().strokeBorder(.white.opacity(0.18), lineWidth: 0.5))
        } else {
            content
        }
    }
}

private extension ToolbarContent {
    /// Our pill is the backing; without this macOS 26 would wrap it in a second glass capsule.
    @ToolbarContentBuilder
    func hidingSharedBackground() -> some ToolbarContent {
        if #available(macOS 26, *) {
            sharedBackgroundVisibility(.hidden)
        } else {
            self
        }
    }
}

/// The design canvas palette: only maintenance is red; the button is otherwise a plain glyph.
private enum WorldColors {
    /// nil keeps the template glyph in the title bar's normal foreground colour.
    static func button(_ summary: FeedsModel.WorldsSummary, dark: Bool, ok: NSColor?) -> NSColor? {
        switch summary {
        case .maintenance: .systemRed
        case .loading, .unavailable: nil
        default: ok ?? NSColor(hex: dark ? 0x6CCB5F : 0x1F7A35)
        }
    }

    /// Design ok/danger tones, each at least 4.5:1 on the popover's card background.
    static let ok = Color.dynamic(light: 0x1F7A35, dark: 0x34C759)
    static let danger = Color.dynamic(light: 0xC42B1C, dark: 0xFF6B6B)
    /// An opaque card, so the banner behind the popover cannot wash out the status colours.
    static let card = Color.dynamic(light: 0xF7F7F8, dark: 0x2A2B2F)

    static func dot(_ status: Int) -> Color {
        status == 0 ? danger : ok
    }

    static func text(_ status: Int) -> Color {
        switch status {
        case 0: danger
        case 2, 3: ok
        default: .primary
        }
    }
}

private struct WorldsPopover: View {
    let worlds: [World]?
    let updated: Date?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(t("worlds.title")).font(.headline)
                Spacer()
                if let updated {
                    TimelineView(.everyMinute) { context in
                        Text(ago(updated, now: context.date)).font(.caption).secondaryText()
                    }
                }
            }
            if worlds == nil {
                Text(t("worlds.unavailable"))
                    .secondaryText()
                    .frame(maxWidth: .infinity, minHeight: 60)
            }
            VStack(spacing: 0) {
                ForEach(worlds ?? [], id: \.name) { world in
                    let canCreate = world.canCreate && world.status != 4
                    HStack(spacing: 10) {
                        Circle().fill(WorldColors.dot(world.status)).frame(width: 8, height: 8)
                        Text(world.name).fontWeight(.semibold)
                        Spacer()
                        Text(statusName(world.status))
                            .foregroundStyle(WorldColors.text(world.status))
                        createIcon(canCreate)
                            .frame(width: 22)
                            .help(canCreate ? t("worlds.creation_open") : t("worlds.creation_closed"))
                            .accessibilityLabel(canCreate ? t("worlds.creation_open") : t("worlds.creation_closed"))
                    }
                    .frame(minHeight: 34)
                    Divider()
                }
            }
            HStack(spacing: 18) {
                Label { Text(t("worlds.creation_open")) } icon: { createIcon(true) }
                Label { Text(t("worlds.creation_closed")) } icon: { createIcon(false) }
            }
            .font(.caption)
            .secondaryText()
            .frame(maxWidth: .infinity)
            .padding(.top, 4)
        }
        .font(.body)
        .padding(14)
        .frame(width: 300)
        .presentationBackground(WorldColors.card)
    }

    private func createIcon(_ can: Bool) -> some View {
        Image(systemName: can ? "person.badge.plus" : "person.badge.minus")
            .foregroundStyle(can ? WorldColors.ok : WorldColors.danger)
    }

    private func statusName(_ status: Int) -> String {
        switch status {
        case 0: t("worlds.maintenance")
        case 1: t("worlds.normal")
        case 2: t("worlds.preferred_plus")
        case 3: t("worlds.preferred")
        case 4: t("worlds.congested")
        default: t("common.unknown")
        }
    }

    private func ago(_ date: Date, now: Date) -> String {
        let minutes = max(0, Int(now.timeIntervalSince(date)) / 60)
        return minutes == 0 ? t("worlds.updated_now") : t("worlds.updated_minutes", ["n": String(minutes)])
    }
}

// MARK: - Banner and news

private struct BannerView: View {
    @ObservedObject var feeds: FeedsModel
    @Binding var index: Int
    @Environment(\.openURL) private var openURL
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var hovering = false
    @State private var paused = false
    @FocusState private var focus: Control?
    private enum Control: Hashable { case previous, next, pause }

    private var banners: [NewsFeed.Banner] { feeds.news?.banners ?? [] }

    var body: some View {
        ZStack {
            Theme.hero
            if !banners.isEmpty {
                let banner = banners[index % banners.count]
                Button {
                    if let url = URL(string: banner.link) { openURL(url) }
                } label: {
                    AsyncImage(url: URL(string: banner.image)) { image in
                        image.resizable().aspectRatio(contentMode: .fill)
                    } placeholder: {
                        Theme.hero
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .clipped()
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .id(banner.image)
                .transition(.opacity)
                .accessibilityAddTraits(.isLink)
                .accessibilityLabel(t("banner.position", ["n": String(index % banners.count + 1), "total": String(banners.count)]))
                .accessibilityAction(named: paused ? t("banner.resume") : t("banner.pause")) { paused.toggle() }
            }
        }
        .frame(maxWidth: .infinity)
        .overlay(alignment: .top) {
            // Keeps the glass toolbar items legible over bright banners.
            if Theme.glass {
                LinearGradient(colors: [.black.opacity(0.6), .clear], startPoint: .top, endPoint: .bottom)
                    .frame(height: 110)
                    .allowsHitTesting(false)
            }
        }
        .overlay { if banners.count > 1 { controls } }
        .clipped()
        .onHover { hovering = $0 }
        // Hovering or a VoiceOver pause holds the slide; Reduce Motion turns auto-advance off.
        .task(id: banners.count) {
            guard banners.count > 1 else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(6))
                guard !hovering, !paused, !reduceMotion else { continue }
                withAnimation(.easeInOut(duration: 0.4)) { index = (index + 1) % banners.count }
            }
        }
    }

    /// Arrows show on hover or keyboard focus; dots and pause always sit on the bottom edge.
    private var controls: some View {
        let arrowsShown = hovering || focus != nil
        return ZStack {
            HStack {
                arrow("chevron.left", t("banner.previous"), by: -1, .previous)
                Spacer()
                arrow("chevron.right", t("banner.next"), by: 1, .next)
            }
            .padding(.horizontal, 14)
            .opacity(arrowsShown ? 1 : 0)
            .animation(.easeOut(duration: 0.15), value: arrowsShown)
            VStack {
                Spacer()
                HStack(spacing: 10) {
                    BannerDots(count: banners.count, index: $index)
                    Button {
                        paused.toggle()
                    } label: {
                        Image(systemName: paused ? "play.fill" : "pause.fill")
                            .font(.system(size: 9, weight: .bold))
                            .frame(width: 14, height: 14)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .focused($focus, equals: .pause)
                    .help(paused ? t("banner.resume") : t("banner.pause"))
                    .accessibilityLabel(paused ? t("banner.resume") : t("banner.pause"))
                }
                .foregroundStyle(.white)
                .padding(.horizontal, 12)
                .padding(.vertical, 5)
                .background(Capsule().fill(.black.opacity(0.4)))
                .padding(.bottom, 12)
            }
        }
    }

    private func arrow(_ symbol: String, _ label: String, by step: Int, _ control: Control) -> some View {
        Button {
            withAnimation(.easeInOut(duration: 0.3)) {
                index = (index % banners.count + step + banners.count) % banners.count
            }
        } label: {
            Image(systemName: symbol)
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(.white)
                .frame(width: 34, height: 34)
                .background(Circle().fill(.black.opacity(0.4)))
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .focused($focus, equals: control)
        .help(label)
        .accessibilityLabel(label)
    }
}

private struct NewsView: View {
    @ObservedObject var feeds: FeedsModel
    @State private var category = "all"
    @Environment(\.openURL) private var openURL
    @Environment(\.look) private var look

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 12) {
                Picker(t("news.categories"), selection: $category) {
                    Text(t("news.all")).tag("all")
                    Text(t("news.event")).tag("event")
                    Text(t("news.update")).tag("update")
                    Text(t("news.maintenance")).tag("maint")
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .controlSize(.large)
                .fixedSize()
                .disabled(feeds.news == nil)
                Spacer()
                if let more = URL(string: feeds.links?.news ?? "https://www.ffxiv.com.tw/web/news/") {
                    Link(t("news.more"), destination: more).font(.callout).foregroundStyle(look.link)
                }
            }
            if let news = feeds.news {
                // n whole rows stretched to fill the list exactly, so the last row ends where the login
                // card does; no scrollbar, no cut row. The rest is behind 更多消息.
                GeometryReader { space in
                    let height = space.size.height, gap = NewsRow.spacing
                    let fit = max(1, Int((height + gap) / (NewsRow.minHeight + gap)))
                    let row = max(NewsRow.minHeight, (height - gap * CGFloat(fit - 1)) / CGFloat(fit))
                    VStack(spacing: gap) {
                        ForEach(Array(items(news).prefix(fit).enumerated()), id: \.offset) { _, item in
                            NewsRow(item: item, height: row) {
                                if let url = URL(string: item.link) { openURL(url) }
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .top)
                }
            } else if !feeds.newsFailed {
                ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                Spacer()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func items(_ news: NewsFeed) -> [NewsFeed.Item] {
        category == "all" ? news.items : news.items.filter { $0.category == category }
    }
}

private struct BannerDots: View {
    let count: Int
    @Binding var index: Int

    var body: some View {
        HStack(spacing: 6) {
            ForEach(0..<count, id: \.self) { i in
                let current = i == index % max(count, 1)
                Button {
                    withAnimation { index = i }
                } label: {
                    Capsule()
                        .fill(.white.opacity(current ? 1 : 0.5))
                        .frame(width: current ? 18 : 6, height: 6)
                        .padding(.vertical, 4)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(t("banner.position", ["n": String(i + 1), "total": String(count)]))
                .accessibilityAddTraits(current ? .isSelected : [])
            }
        }
    }
}

private struct NewsRow: View {
    static let minHeight: CGFloat = 36
    static let spacing: CGFloat = 2
    let item: NewsFeed.Item
    let height: CGFloat
    let open: () -> Void
    @State private var hover = false
    @Environment(\.look) private var look

    var body: some View {
        Button(action: open) {
            HStack(spacing: 12) {
                // As wide as the longest tag of the language, so the titles line up.
                ZStack(alignment: .leading) {
                    ForEach(["event", "update", "maint", "other"], id: \.self) { Text(tag($0)).hidden() }
                    Text(tag(item.category)).foregroundStyle(tagColor)
                }
                .font(.caption.weight(.semibold))
                .frame(minWidth: 44, alignment: .leading)
                Text(item.pinned ? t("news.pinned", ["title": item.title]) : item.title)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(item.date)
                    .font(.caption.monospacedDigit())
                    .secondaryText()
            }
            .padding(.horizontal, 12)
            .frame(height: height)
            .background(
                RoundedRectangle(cornerRadius: Theme.glass ? 10 : 8)
                    .fill(hover ? Color.primary.opacity(0.06) : .clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hover = $0 }
        .help(item.title)
    }

    private func tag(_ category: String) -> String {
        switch category {
        case "event": t("news.event")
        case "update": t("news.update")
        case "maint": t("news.maintenance")
        default: t("news.other")
        }
    }

    private var tagColor: Color {
        switch item.category {
        case "event": look.link
        case "update": .green
        case "maint": .orange
        default: look.secondary
        }
    }
}
