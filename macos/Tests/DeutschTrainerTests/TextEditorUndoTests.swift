import AppKit
import SwiftUI
import Testing
@testable import DeutschTrainer

@MainActor private final class EditorState: ObservableObject {
    @Published var text = ""
    @Published var shown = true
    @Published var disabled = false
}

private struct EditorHost: View {
    @ObservedObject var state: EditorState
    var body: some View {
        VStack {
            if state.shown { NativeTextEditor(text: $state.text, isDisabled: state.disabled) }
        }
        .frame(width: 400, height: 200)
    }
}

@MainActor private struct EditorWindow {
    let state = EditorState()
    let window: NSWindow

    init() {
        _ = NSApplication.shared
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 200),
                          styleMask: [.titled], backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: EditorHost(state: state))
        settle()
    }

    func settle() {
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.1))
        window.layoutIfNeeded()
    }

    var editor: NSTextView? {
        func find(_ view: NSView) -> NSTextView? {
            if let tv = view as? NSTextView { return tv }
            return view.subviews.lazy.compactMap(find).first
        }
        return window.contentView.flatMap(find)
    }

    func type(_ text: String) throws {
        let tv = try #require(editor)
        window.makeFirstResponder(tv)
        tv.insertText(text, replacementRange: tv.selectedRange())
        settle()
    }

    /// What the menu item ⌘Z does.
    func undo() {
        _ = window.tryToPerform(Selector(("undo:")), with: nil)
        settle()
    }
}

@MainActor @Suite(.serialized) struct TextEditorUndoTests {
    @Test func undoTakesBackTyping() throws {
        let w = EditorWindow()
        try w.type("Hallo Welt")
        #expect(w.state.text == "Hallo Welt")
        #expect(w.editor?.undoManager?.canUndo == true)
        w.undo()
        #expect(w.state.text == "")
    }

    @Test func undoAfterTheEditorIsGoneDoesNothing() throws {
        let w = EditorWindow()
        try w.type("Hallo Welt")
        w.window.makeFirstResponder(nil)
        w.state.shown = false
        w.settle()
        #expect(w.editor == nil)
        #expect(w.window.undoManager?.canUndo != true)
        w.undo()
        #expect(w.state.text == "Hallo Welt")
    }

    @Test func undoAfterTheTextWasReplacedKeepsTheNewText() throws {
        let w = EditorWindow()
        try w.type("Hallo Welt")
        w.state.text = ""
        w.settle()
        #expect(w.editor?.undoManager?.canUndo == false)
        w.undo()
        #expect(w.state.text == "")
        try w.type("Neu")
        w.undo()
        #expect(w.state.text == "")
    }

    @Test func undoLeavesALockedAnswerAlone() throws {
        let w = EditorWindow()
        try w.type("Hallo Welt")
        w.state.disabled = true
        w.settle()
        if let tv = w.editor { w.window.makeFirstResponder(tv) }
        w.undo()
        #expect(w.state.text == "Hallo Welt")
    }
}
