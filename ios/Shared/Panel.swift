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
        Speaker.keep(await Speaker.run(command, address: address, limit: MaximumVolumeSetting.current(widget: limit)), address: address)
        return .result() // the widget then shows the new state
    }
}

/// The speaker and the maximum volume of a widget.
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
                Spacer(minLength: 0)
                Group {
                    volume(state)
                    Spacer(minLength: 0)
                    if let playing = state.playing {
                        player(playing, state)
                        Spacer(minLength: 0)
                    }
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
            // iOS decides when widgets refresh, so this reads the speaker now.
            Button(intent: ControlIntent("", target)) {
                Image(systemName: "arrow.clockwise")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(.secondary)
                    .frame(width: 36, height: 28)
                    .contentShape(Rectangle())
            }
            .accessibilityLabel("Refresh")
            Spacer()
            if state.standby {
                Text("Off").font(.footnote).foregroundStyle(.secondary)
            } else {
                Text("\(state.volume)").font(.title3.weight(.semibold)).monospacedDigit().contentTransition(.numericText())
            }
        }
        .frame(height: state.playing == nil ? 28 : 24)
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
        .frame(height: state.playing == nil ? 34 : 26)
        .buttonStyle(.plain)
    }

    /// The title or station, then previous, play or pause, next.
    private func player(_ playing: Bool, _ state: SpeakerState) -> some View {
        let kind = state.station == nil ? "track" : "station"
        return HStack(spacing: 0) {
            if state.airplay == true {
                Image(systemName: "airplayaudio").font(.footnote).foregroundStyle(.secondary).padding(.trailing, 6).accessibilityLabel("AirPlay")
            }
            Text(state.title ?? "")
                .font(.footnote.weight(.medium))
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
            cdButton("backward.fill", "Previous \(kind)", "previous")
            cdButton(playing ? "pause.fill" : "play.fill", playing ? "Pause" : "Play", playing ? "pause" : "play")
            cdButton("forward.fill", "Next \(kind)", "next")
        }
        .frame(height: 30)
        .buttonStyle(.plain)
    }

    private func cdButton(_ symbol: String, _ label: String, _ command: String) -> some View {
        Button(intent: ControlIntent("cd:\(command)", target)) {
            Image(systemName: symbol)
                .font(.system(size: 17))
                .frame(width: 52)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
        }
        .accessibilityLabel(label)
    }

    private func inputs(_ state: SpeakerState) -> some View {
        // Smaller while the CD row needs room.
        let size: CGFloat = state.playing == nil ? 34 : 24
        return HStack(alignment: .top, spacing: 0) {
            let inputs = state.inputs.prefix(5)
            ForEach(inputs, id: \.self) { input in
                if input.id == "inputs/tuner" {
                    radio(size, state)
                } else {
                    tile(input.name, icon(input.id), "input:\(input.id)", selected: input.id == state.input, size, state)
                }
            }
            if !inputs.contains(where: { $0.id == "inputs/tuner" }) {
                radio(size, state)
            }
        }
        .buttonStyle(.plain)
    }

    /// Internet radio, in the place of the tuner. Without known stations it asks the speaker for them.
    private func radio(_ size: CGFloat, _ state: SpeakerState) -> some View {
        let on = state.station != nil
        let start = Speaker.firstStation(of: state).map { "station:\($0.id)" } ?? ""
        return tile("Radio", "radio", on ? "cd:play" : start, selected: on, size, state)
    }

    private func tile(_ name: String, _ symbol: String, _ command: String, selected: Bool, _ size: CGFloat, _ state: SpeakerState) -> some View {
        let selected = selected && !state.standby
        return Button(intent: ControlIntent(command, target)) {
            VStack(spacing: state.playing == nil ? 3 : 1) {
                Image(systemName: symbol)
                    .font(.system(size: state.playing == nil ? 15 : 12, weight: .medium))
                    .foregroundStyle(selected ? Color.white : .primary)
                    .frame(width: size, height: size)
                    .background(selected ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.primary.opacity(0.12)), in: Circle())
                Text(name)
                    .font(.system(size: 10))
                    .lineLimit(1)
                    .foregroundStyle(selected ? .primary : .secondary)
            }
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func icon(_ id: String) -> String {
        let name = id.replacingOccurrences(of: "inputs/", with: "")
        if name == "cd" { return "opticaldisc" }
        if name.hasPrefix("optical") { return "dot.square" }
        if name.hasPrefix("analog") || name.hasPrefix("aux") { return "cable.connector" }
        return "arrow.right.to.line"
    }
}
