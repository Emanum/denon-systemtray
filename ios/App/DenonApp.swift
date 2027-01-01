import SwiftUI
import WidgetKit

/// Only carries the widget. iOS asks for access to the local network here, which a widget cannot do itself.
@main
struct DenonApp: App {
    @Environment(\.scenePhase) private var phase
    @State private var state: SpeakerState?
    @State private var searching = true

    var body: some Scene {
        WindowGroup {
            VStack(spacing: 12) {
                if searching {
                    ProgressView()
                    Text("Searching for the speaker…")
                } else if let state {
                    Image(systemName: "checkmark.circle.fill").font(.largeTitle).foregroundStyle(.green)
                    Text("\(state.name) found").font(.headline)
                    Text("Hold the Home Screen, tap Edit, then Add Widget, and choose Denon.\n\nTo change the maximum volume, hold the widget and tap Edit Widget.")
                        .foregroundStyle(.secondary)
                } else {
                    Image(systemName: "wifi.exclamationmark").font(.largeTitle)
                    Text("No speaker found").font(.headline)
                    Text("Check that the iPhone is on the same Wi-Fi, and that Denon is allowed under Settings > Privacy & Security > Local Network.")
                        .foregroundStyle(.secondary)
                    Button("Try again") { Task { await search() } }.buttonStyle(.borderedProminent)
                }
            }
            .multilineTextAlignment(.center)
            .padding(32)
            .onChange(of: phase, initial: true) {
                if phase == .active { Task { await search() } }
            }
        }
    }

    private func search() async {
        searching = state == nil
        state = await Speaker.run("", address: "", limit: 60)
        searching = false
        WidgetCenter.shared.reloadAllTimelines()
    }
}
