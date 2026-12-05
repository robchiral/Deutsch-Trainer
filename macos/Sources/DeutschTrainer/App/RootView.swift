import SwiftUI
import AppKit

struct RootView: View {
    @EnvironmentObject var app: AppModel

    var body: some View {
        RootContentView(backend: app.backend)
    }
}

private struct RootContentView: View {
    @EnvironmentObject var app: AppModel
    @ObservedObject var backend: BackendManager

    var body: some View {
        Group {
            switch backend.state {
            case .starting:
                VStack(spacing: 12) {
                    ProgressView()
                        .controlSize(.small)
                    Text("Deutsch Trainer startet …")
                        .font(.system(size: 14))
                        .foregroundStyle(Theme.muted)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Theme.bg)

            case .failed(let message):
                VStack(spacing: 14) {
                    Image(systemName: "exclamationmark.triangle")
                        .font(.system(size: 34))
                        .foregroundStyle(Theme.bad)
                    Text("Deutsch Trainer konnte nicht starten")
                        .font(.system(size: 20, weight: .bold))
                        .foregroundStyle(Theme.text)
                    Text(message)
                        .font(.system(size: 14))
                        .foregroundStyle(Theme.muted)
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: 460)
                        .textSelection(.enabled)
                    HStack(spacing: 10) {
                        Button("Erneut versuchen") {
                            backend.start()
                        }
                        .buttonStyle(AppPrimaryButtonStyle())
                        Button("Beenden") {
                            NSApp.terminate(nil)
                        }
                        .buttonStyle(AppSecondaryButtonStyle())
                    }
                    .padding(.top, 4)
                }
                .padding(32)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(Theme.bg)

            case .ready(let url):
                mainShell
                    .onAppear {
                        app.onBackendReady(url)
                    }
            }
        }
        .onChange(of: backend.state) { _, newState in
            if case .ready(let url) = newState {
                app.onBackendReady(url)
            }
        }
    }

    private var mainShell: some View {
        GeometryReader { geo in
            let compact = geo.size.width < 760
            let sidebarWidth: CGFloat = compact ? 60 : 216

            HStack(spacing: 0) {
                sidebarView(compact: compact)
                    .frame(width: sidebarWidth)
                    .frame(maxHeight: .infinity)
                    .background(Theme.sidebar)
                    .overlay(alignment: .trailing) {
                        Rectangle()
                            .fill(Theme.border)
                            .frame(width: 1)
                    }

                ZStack(alignment: .bottom) {
                    detailView
                        .id(app.reloadToken)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .background(Theme.bg)
                        .overlay(alignment: .top) {
                            // Subtle top fade veil under the transparent title bar so scrolling text softens cleanly.
                            LinearGradient(
                                stops: [
                                    .init(color: Theme.bg, location: 0.0),
                                    .init(color: Theme.bg.opacity(0.82), location: 0.52),
                                    .init(color: Theme.bg.opacity(0.0), location: 1.0),
                                ],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                            .frame(height: 28)
                            .allowsHitTesting(false)
                        }

                    ToastHostOverlay(toastStore: app.toastStore) {
                        app.dismissToast()
                    }
                    .padding(.bottom, 22)
                    .zIndex(50)
                }
            }
            .ignoresSafeArea(.container, edges: .top)
            .dynamicTypeSize(mappedDynamicType)
        }
    }

    private var mappedDynamicType: DynamicTypeSize {
        switch app.textScale {
        case ..<0.85: return .small
        case 0.85..<0.95: return .medium
        case 0.95..<1.05: return .large
        case 1.05..<1.15: return .xLarge
        case 1.15..<1.25: return .xxLarge
        case 1.25..<1.40: return .xxxLarge
        default: return .accessibility1
        }
    }

    private func sidebarView(compact: Bool) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            // Room for macOS traffic-light window controls + top breathing space.
            WindowDragSpacer()
                .frame(height: 44)

            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    sidebarRow(.start, compact: compact)
                    SidebarUebenRow(
                        badgeStore: app.badgeStore,
                        isActive: app.route.sidebarArea == .ueben,
                        compact: compact
                    ) {
                        app.selectSidebar(.ueben)
                    }

                    sidebarSection("Anwenden", compact: compact)
                    sidebarRow(.schreiben, compact: compact)
                    sidebarRow(.gespraech, compact: compact)
                    sidebarRow(.lesen, compact: compact)
                    sidebarRow(.translate, compact: compact)

                    sidebarSection("Nachschlagen", compact: compact)
                    sidebarRow(.lehrplan, compact: compact)
                    sidebarRow(.wortschatz, compact: compact)
                    sidebarRow(.fehler, compact: compact)
                }
                .padding(.horizontal, 10)
            }
            .scrollIndicators(.hidden)
            .background(ScrollViewNoBounce())

            Spacer(minLength: 8)

            VStack(spacing: 2) {
                sidebarRow(.settings, compact: compact)
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 12)
            .padding(.top, 6)
        }
    }

    @ViewBuilder
    private func sidebarSection(_ title: String, compact: Bool) -> some View {
        if compact {
            Rectangle()
                .fill(Theme.border)
                .frame(height: 1)
                .padding(.horizontal, 6)
                .padding(.vertical, 9)
        } else {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Theme.muted)
                .padding(.horizontal, 10)
                .padding(.top, 16)
                .padding(.bottom, 4)
        }
    }

    private func sidebarRow(_ area: SidebarArea, compact: Bool, badge: Int = 0) -> some View {
        SidebarNavButton(
            area: area,
            isActive: app.route.sidebarArea == area,
            compact: compact,
            badge: badge
        ) {
            app.selectSidebar(area)
        }
    }

    @ViewBuilder
    private var detailView: some View {
        switch app.route {
        case .start:
            StartView()
        case .ueben(let filter, let ahead, let formSet):
            UebenView(filter: filter, ahead: ahead, formSet: formSet)
        case .schreiben(let tab, let writingID, let sentenceID):
            SchreibenView(initialTab: tab, writingID: writingID, sentenceID: sentenceID)
        case .gespraech(let id):
            GespraechView(conversationID: id)
        case .lesen(let id):
            LesenView(readingID: id)
        case .translate(let id):
            RueckuebersetzungView(passageID: id)
        case .lehrplan(let tab, let focusID):
            LehrplanView(tab: tab, focusItemID: focusID)
        case .wortschatz:
            EigeneKartenView()
        case .fehler(let tab, let presetDays, let sessionCat, let extraRound, let stubbornID, let stubbornChain):
            FehlerView(tab: tab, presetDays: presetDays, sessionCategory: sessionCat, extraRound: extraRound, stubbornID: stubbornID, stubbornChain: stubbornChain)
        case .settings:
            EinstellungenView()
        }
    }
}

/// Isolated observer for sidebar badge count so badge updates never re-render the active page.
private struct SidebarUebenRow: View {
    @ObservedObject var badgeStore: BadgeStore
    let isActive: Bool
    let compact: Bool
    let action: () -> Void

    var body: some View {
        SidebarNavButton(
            area: .ueben,
            isActive: isActive,
            compact: compact,
            badge: badgeStore.badges?.ueben ?? 0,
            action: action
        )
    }
}

/// Isolated observer for toasts so showing/hiding toasts never re-renders RootView or the active page.
private struct ToastHostOverlay: View {
    @ObservedObject var toastStore: ToastStore
    let onDismiss: () -> Void

    var body: some View {
        Group {
            if let toast = toastStore.toast {
                HStack(spacing: 12) {
                    Text(toast.text)
                        .font(.system(size: 14, weight: .medium))
                        .foregroundStyle(Theme.toastText)
                    if let action = toast.action {
                        Button(action.label) {
                            onDismiss()
                            action.run()
                        }
                        .buttonStyle(.plain)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(Theme.toastText)
                        .padding(.horizontal, 10)
                        .padding(.vertical, 3)
                        .overlay(
                            RoundedRectangle(cornerRadius: 6, style: .continuous)
                                .stroke(Theme.toastText.opacity(0.55), lineWidth: 1)
                        )
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 10)
                .background(
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .fill(Theme.toastBg)
                )
                .shadow(color: .black.opacity(0.22), radius: 16, y: 6)
                .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .animation(.easeOut(duration: 0.14), value: toastStore.toast?.id)
    }
}

private struct SidebarNavButton: View {
    let area: SidebarArea
    let isActive: Bool
    let compact: Bool
    let badge: Int
    let action: () -> Void

    @State private var hovered = false

    var body: some View {
        Button(action: action) {
            Group {
                if compact {
                    ZStack(alignment: .topTrailing) {
                        Image(systemName: area.symbol)
                            .font(.system(size: 17, weight: .regular))
                            .foregroundStyle(isActive ? Theme.accent : Theme.muted)
                            .frame(width: 40, height: 38)
                        if badge > 0 {
                            Text("\(badge)")
                                .font(.system(size: 10.5, weight: .semibold))
                                .monospacedDigit()
                                .padding(.horizontal, 5)
                                .padding(.vertical, 1)
                                .background(Capsule().fill(Theme.accent))
                                .foregroundStyle(.white)
                                .offset(x: 2, y: 1)
                        }
                    }
                    .frame(maxWidth: .infinity)
                } else {
                    HStack(spacing: 10) {
                        Image(systemName: area.symbol)
                            .font(.system(size: 15, weight: .regular))
                            .foregroundStyle(isActive ? Theme.accent : Theme.muted)
                            .frame(width: 19, alignment: .center)
                        Text(area.title)
                            .font(.system(size: 14.5, weight: isActive ? .medium : .regular))
                            .foregroundStyle(isActive ? Theme.accent : Theme.text)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                        if badge > 0 {
                            Text("\(badge)")
                                .font(.system(size: 11.5, weight: .semibold))
                                .monospacedDigit()
                                .padding(.horizontal, 7)
                                .padding(.vertical, 1.5)
                                .background(
                                    Capsule().fill(
                                        isActive ? Theme.accent : Theme.muted.opacity(0.18)
                                    )
                                )
                                .foregroundStyle(isActive ? Theme.primaryText : Theme.text)
                        }
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6.5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .background(
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(isActive ? Theme.accentSoft : (hovered ? Theme.hover : .clear))
            )
            .contentShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
        }
        .buttonStyle(.plain)
        .hoverCursor { hovered = $0 }
        .help(compact ? (badge > 0 ? "\(area.title) (\(badge))" : area.title) : "")
    }
}

/// Invisible AppKit draggable strip for the top area behind the macOS traffic lights.
private struct WindowDragSpacer: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { DragView() }
    func updateNSView(_ nsView: NSView, context: Context) {}

    private final class DragView: NSView {
        override var mouseDownCanMoveWindow: Bool { true }
    }
}
