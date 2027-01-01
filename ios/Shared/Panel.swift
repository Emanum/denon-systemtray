import AppIntents
import SwiftUI
import WidgetKit

/// What every button does. Runs without opening the app.
struct ControlIntent: AppIntent {
    static let title: LocalizedStringResource = "Control speaker"
    static let isDiscoverable = false

    @Parameter(title: "Command") var command: String
    @Parameter(title: "Address") var address: String
    @Parameter(title: "Maximum volume") var limit: Int

    init() {}

    init(_ command: String, _ target: Target) {
        self.command = command
        address = target.address
        limit = target.limit
    }

    func perform() async throws -> some IntentResult {
        _ = await Speaker.run(command, address: address, limit: limit)
        return .result() // the widget then reads the new state
    }
}

/// From the widget's own settings (Edit Widget).
struct Target {
    var address = ""
    var limit = 60
}

/// The same panel as on the desktop, sized for a medium widget.
struct Panel: View {
    let state: SpeakerState?
    let target: Target

    var body: some View {
        if let state {
            VStack(spacing: 0) {
                header(state)
                Spacer(minLength: 2)
                Group {
                    volume(state)
                    Spacer(minLength: 4)
                    inputs(state)
                }
                // Not disabled: tapping a disabled button would open the app. In standby the Rust code refuses these.
                .opacity(state.standby ? 0.4 : 1)
            }
        } else {
            VStack(spacing: 10) {
                Text("Speaker not found").font(.headline)
                Button(intent: ControlIntent("", target)) {
                    Label("Try again", systemImage: "arrow.clockwise").font(.subheadline.weight(.medium))
                }
                .buttonStyle(.bordered)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func header(_ state: SpeakerState) -> some View {
        HStack(spacing: 4) {
            Text(state.name).font(.subheadline.weight(.semibold)).lineLimit(1)
            if let power = state.power {
                Button(intent: ControlIntent(power ? "power:off" : "power:on", target)) {
                    Image(systemName: "power")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(power ? .secondary : .primary)
                        .frame(width: 36, height: 28)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel(power ? "Turn off" : "Turn on")
            }
            Spacer()
            if state.standby {
                Text("Off").font(.footnote).foregroundStyle(.secondary)
            } else {
                Text("\(state.volume)").font(.title3.weight(.semibold)).monospacedDigit().contentTransition(.numericText())
            }
        }
        .frame(height: 28)
        .buttonStyle(.plain)
    }

    /// Widgets cannot have a slider, so the bar is a row of buttons: tap where it should be.
    private func volume(_ state: SpeakerState) -> some View {
        let steps = 12
        return HStack(spacing: 4) {
            let muted = state.muted && !state.standby
            Button(intent: ControlIntent(muted ? "mute:off" : "mute:on", target)) {
                Image(systemName: muted ? "speaker.slash.fill" : "speaker.fill")
                    .font(.system(size: 14))
                    .foregroundStyle(muted ? Color.accentColor : .primary)
                    .frame(width: 32, height: 34, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel(muted ? "Unmute" : "Mute")
            HStack(spacing: 0) {
                ForEach(1...steps, id: \.self) { step in
                    let level = target.limit * step / steps
                    let filled = !state.standby && state.volume * steps * 2 >= target.limit * (step * 2 - 1)
                    Button(intent: ControlIntent("volume:\(level)", target)) {
                        Rectangle()
                            .fill(.primary.opacity(filled ? (muted ? 0.4 : 1) : 0.18))
                            .frame(height: 8)
                            .padding(.trailing, step == steps ? 0 : 2)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel("Volume \(level)")
                }
            }
            .mask(Capsule().frame(height: 8).frame(maxHeight: .infinity))
            .contentShape(Rectangle())
            Image(systemName: "speaker.wave.3.fill").font(.system(size: 14)).accessibilityHidden(true)
        }
        .frame(height: 34)
        .buttonStyle(.plain)
    }

    private func inputs(_ state: SpeakerState) -> some View {
        HStack(alignment: .top, spacing: 0) {
            ForEach(state.inputs.prefix(5), id: \.self) { input in
                let selected = !state.standby && input.id == state.input
                Button(intent: ControlIntent("input:\(input.id)", target)) {
                    VStack(spacing: 3) {
                        Image(systemName: icon(input.id))
                            .font(.system(size: 15, weight: .medium))
                            .foregroundStyle(selected ? Color.white : .primary)
                            .frame(width: 34, height: 34)
                            .background(selected ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.primary.opacity(0.12)), in: Circle())
                        Text(input.name)
                            .font(.system(size: 10))
                            .lineLimit(1)
                            .foregroundStyle(selected ? .primary : .secondary)
                    }
                    .frame(maxWidth: .infinity)
                    .contentShape(Rectangle())
                }
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .buttonStyle(.plain)
    }

    private func icon(_ id: String) -> String {
        let name = id.replacingOccurrences(of: "inputs/", with: "")
        if name == "cd" { return "opticaldisc" }
        if name == "tuner" { return "antenna.radiowaves.left.and.right" }
        if name.hasPrefix("optical") { return "dot.square" }
        if name.hasPrefix("analog") || name.hasPrefix("aux") { return "cable.connector" }
        return "arrow.right.to.line"
    }
}
