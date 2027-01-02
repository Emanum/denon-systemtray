import AppIntents
import SwiftUI
import WidgetKit

/// A pick list, because iOS can save a number field as empty, which would undo the limit.
enum MaximumVolume: Int, AppEnum {
    case v10 = 10, v15 = 15, v20 = 20, v25 = 25, v30 = 30, v35 = 35, v40 = 40, v45 = 45, v50 = 50, v55 = 55, v60 = 60, v65 = 65, v70 = 70, v75 = 75, v80 = 80, v85 = 85, v90 = 90, v95 = 95, v100 = 100

    static let typeDisplayRepresentation: TypeDisplayRepresentation = "Maximum volume"
    // Xcode reads these at build time, so they have to be written out.
    static let caseDisplayRepresentations: [MaximumVolume: DisplayRepresentation] = [
        .v10: "10", .v15: "15", .v20: "20", .v25: "25", .v30: "30",
        .v35: "35", .v40: "40", .v45: "45", .v50: "50", .v55: "55",
        .v60: "60", .v65: "65", .v70: "70", .v75: "75", .v80: "80",
        .v85: "85", .v90: "90", .v95: "95", .v100: "100",
    ]
}

struct Configuration: WidgetConfigurationIntent {
    static let title: LocalizedStringResource = "Denon"

    @Parameter(title: "Maximum volume", default: .v60)
    var limit: MaximumVolume

    @Parameter(title: "Speaker IP (optional)")
    var address: String?

    /// Only the address shows: the maximum volume moved to the app, but what was set here still counts until then.
    static var parameterSummary: some ParameterSummary { Summary { \.$address } }

    var target: Target { Target(address: address ?? "", limit: MaximumVolumeSetting.current(widget: limit.rawValue)) }
}

struct Entry: TimelineEntry {
    let date: Date
    let state: SpeakerState?
    let target: Target
}

struct Provider: AppIntentTimelineProvider {
    func placeholder(in context: Context) -> Entry {
        Entry(date: .now, state: .sample, target: Target())
    }

    func snapshot(for configuration: Configuration, in context: Context) async -> Entry {
        context.isPreview ? placeholder(in: context) : await read(configuration)
    }

    func timeline(for configuration: Configuration, in context: Context) async -> Timeline<Entry> {
        // iOS allows a limited number of updates a day; every tap updates at once.
        let target = configuration.target
        if let state = Speaker.kept(address: target.address, limit: target.limit) {
            // A CD that was just selected may have no disc, and a station may not start, so look again soon.
            return Timeline(entries: [Entry(date: .now, state: state, target: target)], policy: .after(.now + (state.playing == nil ? 15 : 1) * 60))
        }
        return Timeline(entries: [await read(configuration)], policy: .after(.now + 15 * 60))
    }

    private func read(_ configuration: Configuration) async -> Entry {
        let target = configuration.target
        return Entry(date: .now, state: await Speaker.run("", address: target.address, limit: target.limit), target: target)
    }
}

@main
struct DenonWidget: Widget {
    var body: some WidgetConfiguration {
        AppIntentConfiguration(kind: "denon", intent: Configuration.self, provider: Provider()) { entry in
            Panel(state: entry.state, target: entry.target)
                .containerBackground(.background, for: .widget)
        }
        .configurationDisplayName("Denon")
        .description("Power, volume, mute, input, CD, radio and AirPlay.")
        .supportedFamilies([.systemMedium])
    }
}
