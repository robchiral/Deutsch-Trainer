import SwiftUI
import AppKit

final class AppDelegate: NSObject, NSApplicationDelegate {
    weak var appModel: AppModel?

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }

    func applicationWillTerminate(_ notification: Notification) {
        appModel?.dictation.cancel()
        appModel?.speaker.stop()
        appModel?.backend.stop()
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        for url in urls {
            Task { @MainActor in
                appModel?.handleIncomingURL(url)
            }
        }
    }

    func applicationDidBecomeActive(_ notification: Notification) {
        Task { @MainActor in
            if appModel?.route == .settings {
                appModel?.chatgptRefreshToken = UUID()
            }
        }
    }
}

@main
struct DeutschTrainerApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) var delegate
    @StateObject private var appModel = AppModel()

    var body: some Scene {
        Window("Deutsch Trainer", id: "main") {
            RootView()
                .environmentObject(appModel)
                .environmentObject(appModel.vocabStore)
                .tint(Theme.accent)
                .frame(minWidth: 720, minHeight: 540)
                .background(WindowConfigurator())
                .onAppear {
                    delegate.appModel = appModel
                    appModel.start()
                }
                .onOpenURL { url in
                    appModel.handleIncomingURL(url)
                }
                .handlesExternalEvents(preferring: ["*"], allowing: ["*"])
        }
        .windowStyle(.hiddenTitleBar)
        .defaultSize(width: 1280, height: 900)
        .commands {
            CommandGroup(replacing: .appSettings) {
                Button("Einstellungen …") {
                    appModel.selectSidebar(.settings)
                }
                .keyboardShortcut(",", modifiers: .command)
            }

            CommandGroup(after: .toolbar) {
                Button("Aktualisieren") {
                    appModel.reloadCurrentView()
                }
                .keyboardShortcut("r", modifiers: .command)

                Divider()

                Button("Vergrößern") {
                    appModel.zoomIn()
                }
                .keyboardShortcut("+", modifiers: .command)

                Button("Verkleinern") {
                    appModel.zoomOut()
                }
                .keyboardShortcut("-", modifiers: .command)

                Button("Originalgröße") {
                    appModel.zoomReset()
                }
                .keyboardShortcut("0", modifiers: .command)
            }

            CommandMenu("Gehe zu") {
                Button("Zurück") {
                    appModel.goBack()
                }
                .keyboardShortcut("[", modifiers: .command)
                .disabled(!appModel.canGoBack)

                Button("Vorwärts") {
                    appModel.goForward()
                }
                .keyboardShortcut("]", modifiers: .command)
                .disabled(!appModel.canGoForward)

                Divider()

                goButton(.start, key: "1")
                goButton(.ueben, key: "2")

                Divider()

                goButton(.schreiben, key: "3")
                goButton(.gespraech, key: "4")
                goButton(.lesen, key: "5")
                goButton(.translate, key: "6")

                Divider()

                goButton(.lehrplan, key: "7")
                goButton(.wortschatz, key: "8")
                goButton(.fehler, key: "9")
            }
        }
    }

    private func goButton(_ area: SidebarArea, key: KeyEquivalent) -> some View {
        Button(area.title) {
            appModel.selectSidebar(area)
        }
        .keyboardShortcut(key, modifiers: .command)
    }
}
