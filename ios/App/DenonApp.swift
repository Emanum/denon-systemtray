import SwiftUI
import WidgetKit

/// The settings of the widget. iOS also asks for access to the local network here, which a widget cannot do itself.
@main
struct DenonApp: App {
    var body: some Scene {
        WindowGroup { SettingsView() }
    }
}

struct SettingsView: View {
    @Environment(\.scenePhase) private var phase
    @State private var state: SpeakerState?
    @State private var connecting = true
    @State private var limit = Double(MaximumVolumeSetting.current ?? 60)
    @State private var text = ""
    /// nil while the favorites are shown.
    @State private var found: [SpeakerState.Input]?
    @State private var notice: String?
    @State private var busy = false

    var body: some View {
        NavigationStack {
            Form {
                speaker
                volume
                stations
                Section {
                    Text("To add the widget, hold the Home Screen, tap Edit, then Add Widget, and choose Denon.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
            .navigationTitle("Denon")
            .navigationBarTitleDisplayMode(.inline)
            .scrollDismissesKeyboard(.immediately)
        }
        .onChange(of: phase, initial: true) {
            if phase == .active { Task { await connect() } }
        }
    }

    private var speaker: some View {
        Section("Speaker") {
            if let state {
                Label(state.name, systemImage: "checkmark.circle.fill").symbolRenderingMode(.multicolor)
            } else if connecting {
                HStack(spacing: 10) {
                    ProgressView()
                    Text("Searching for the speaker…")
                }
            } else {
                Text("Not found. Check that the iPhone is on the same Wi-Fi, and that Denon is allowed under Settings > Privacy & Security > Local Network.")
                    .font(.footnote)
                Button("Try again") { Task { await connect() } }
            }
        }
    }

    private var volume: some View {
        Section {
            HStack(spacing: 14) {
                Slider(value: $limit, in: Double(MaximumVolumeSetting.range.lowerBound)...Double(MaximumVolumeSetting.range.upperBound)) {
                    Text("Maximum volume")
                } onEditingChanged: { editing in
                    guard !editing else { return }
                    limit = limit.rounded()
                    MaximumVolumeSetting.choose(Int(limit))
                    WidgetCenter.shared.reloadAllTimelines()
                }
                .accessibilityValue("\(Int(limit.rounded()))")
                Text("\(Int(limit.rounded()))").font(.title3.weight(.semibold)).monospacedDigit().frame(width: 40, alignment: .trailing)
            }
        } header: {
            Text("Maximum volume")
        } footer: {
            Text("The widget never sets a volume above this.")
        }
    }

    private var stations: some View {
        Section {
            HStack {
                TextField("Search stations", text: $text)
                    .submitLabel(.search)
                    .autocorrectionDisabled()
                    .onSubmit { Task { await find() } }
                    .onChange(of: text) { if text.isEmpty { showFavorites() } }
                if busy {
                    ProgressView()
                } else if !text.isEmpty {
                    Button("Back to the favorites", systemImage: "xmark.circle.fill") { text = "" }
                        .labelStyle(.iconOnly)
                        .foregroundStyle(.secondary)
                }
            }
            if let notice { Text(notice).font(.footnote).foregroundStyle(.secondary) }
            ForEach(found ?? favorites, id: \.self, content: row)
            if found == nil, notice == nil, state?.stations?.isEmpty == true {
                Text("No stations yet. Search for one above.").font(.footnote).foregroundStyle(.secondary)
            }
        } header: {
            Text("Radio stations")
        } footer: {
            Text("They are your HEOS favorites, the same on every device.")
        }
        .disabled(state == nil)
        .buttonStyle(.borderless)
    }

    private var favorites: [SpeakerState.Input] { state?.stations ?? [] }

    private func row(_ station: SpeakerState.Input) -> some View {
        HStack {
            Text(station.name)
            Spacer()
            if found == nil {
                Button("Remove \(station.name)", systemImage: "minus.circle") { Task { await change("remove:\(station.id)") } }
                    .foregroundStyle(.red)
            } else if favorites.contains(where: { $0.id == station.id }) {
                Image(systemName: "checkmark").foregroundStyle(.secondary).accessibilityLabel("Added")
            } else {
                Button("Add \(station.name)", systemImage: "plus.circle") { Task { await change("add:\(station.id)\t\(station.name)") } }
            }
        }
        .labelStyle(.iconOnly)
        .disabled(busy)
    }

    private func connect() async {
        connecting = true
        if let new = await run("") {
            state = new
            if found == nil { notice = new.notice }
        } else {
            state = nil
        }
        connecting = false
        WidgetCenter.shared.reloadAllTimelines()
        // The widget may just have handed over the maximum volume that was set there.
        try? await Task.sleep(for: .seconds(2))
        if let current = MaximumVolumeSetting.current { limit = Double(current) }
    }

    private func find() async {
        let wanted = text.trimmingCharacters(in: .whitespaces)
        guard !wanted.isEmpty, !busy else { return }
        busy = true
        let new = await run("find:\(wanted)")
        busy = false
        guard !text.isEmpty else { return } // cleared in the meantime
        found = new?.found ?? []
        notice = new == nil ? "The speaker did not answer" : new?.notice
    }

    private func change(_ command: String) async {
        busy = true
        let new = await run(command)
        busy = false
        if let new { state = new }
        notice = new == nil ? "The speaker did not answer" : new?.notice
        WidgetCenter.shared.reloadAllTimelines()
    }

    private func showFavorites() {
        found = nil
        notice = state?.notice
    }

    private func run(_ command: String) async -> SpeakerState? {
        await Speaker.run(command, address: "", limit: Int(limit.rounded()))
    }
}
