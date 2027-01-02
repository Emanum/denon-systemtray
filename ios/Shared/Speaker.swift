import Foundation
import Network

/// The speaker's state, as the Rust code reports it.
struct SpeakerState: Codable {
    struct Input: Codable, Hashable {
        let id: String
        let name: String
    }

    let name: String
    /// nil if the speaker has no power control.
    let power: Bool?
    let volume: Int
    let muted: Bool
    let inputs: [Input]
    let input: String?
    let limit: Int
    /// Whether the CD, the radio or AirPlay plays; nil if none is on.
    let playing: Bool?
    /// What the CD or AirPlay plays, e.g. "Titel 1", or the name of the radio station.
    let title: String?
    /// Whether the title comes from AirPlay.
    var airplay: Bool?
    /// The id of the radio station that is on.
    let station: String?
    /// The HEOS favorites; nil if the speaker was not asked, or has no HEOS account.
    var stations: [Input]?
    /// What a search found.
    var found: [Input] = []
    /// Why something about the stations did not work.
    var notice: String?

    var standby: Bool { power == false }

    static let sample = SpeakerState(
        name: "Living Room", power: true, volume: 20, muted: false,
        inputs: [
            Input(id: "inputs/cd", name: "CD"), Input(id: "inputs/tuner", name: "Tuner"),
            Input(id: "inputs/optical_in_1", name: "Optical 1"), Input(id: "inputs/optical_in_2", name: "Optical 2"),
            Input(id: "inputs/analog_in_1", name: "Analog"),
        ],
        input: "inputs/optical_in_1", limit: 60, playing: nil, title: nil, station: nil, stations: [Input(id: "s1", name: "Radio")])
}

/// The maximum volume, shared by the app and the widget.
enum MaximumVolumeSetting {
    static let range = 10...100
    private static let key = "limit"
    /// Whether it was set in the app.
    private static let chosen = "limitChosen"

    /// The app and the widget can only share storage through a group, named like the app.
    private static let store: UserDefaults = {
        let id = Bundle.main.bundleIdentifier ?? ""
        return UserDefaults(suiteName: "group." + (id.hasSuffix(".widget") ? String(id.dropLast(7)) : id)) ?? .standard
    }()

    static var current: Int? {
        (store.object(forKey: key) as? Int).map { min(max($0, range.lowerBound), range.upperBound) }
    }

    static func choose(_ limit: Int) {
        store.set(limit, forKey: key)
        store.set(true, forKey: chosen)
    }

    /// Before the app had this setting, every widget had its own. The lowest one counts until the app sets another.
    static func current(widget: Int) -> Int {
        if store.bool(forKey: chosen), let current { return current }
        let lowest = min(current ?? widget, widget)
        if lowest != current { store.set(lowest, forKey: key) }
        return lowest
    }
}

/// Runs the Rust code (core/src/heos.rs) through its C interface.
enum Speaker {
    private static let saved = "speaker"

    private static let latest = "latest"
    private static let stations = "stations"
    private static let lastStation = "station"

    /// The station the radio starts with: the last one if it is still a favorite, else the first.
    static func firstStation(of state: SpeakerState) -> SpeakerState.Input? {
        let last = UserDefaults.standard.string(forKey: lastStation)
        return state.stations?.first { $0.id == last } ?? state.stations?.first
    }

    /// Asking for the favorites takes time, so most taps do not, and get the remembered ones.
    private static func withStations(_ state: SpeakerState) -> SpeakerState {
        var state = state
        let store = UserDefaults.standard
        if let stations = state.stations {
            store.set(try? JSONEncoder().encode(stations), forKey: self.stations)
            if let station = state.station, stations.contains(where: { $0.id == station }) {
                store.set(station, forKey: lastStation)
            }
        } else if let data = store.data(forKey: self.stations) {
            state.stations = try? JSONDecoder().decode([SpeakerState.Input].self, from: data)
        }
        return state
    }

    private struct Latest: Codable {
        let state: SpeakerState
        let address: String
        let date: Date
    }

    /// Keeps the state after a tap for the widget update that follows it: the speaker itself
    /// still reports the old input for a few seconds.
    static func keep(_ state: SpeakerState?, address: String) {
        let latest = state.map { Latest(state: $0, address: address, date: .now) }
        UserDefaults.standard.set(latest.flatMap { try? JSONEncoder().encode($0) }, forKey: self.latest)
    }

    static func kept(address: String, limit: Int) -> SpeakerState? {
        guard let data = UserDefaults.standard.data(forKey: latest),
              let latest = try? JSONDecoder().decode(Latest.self, from: data),
              latest.address == address, latest.state.limit == limit,
              (0..<5).contains(Date.now.timeIntervalSince(latest.date)) else { return nil }
        return latest.state
    }

    /// Runs a command ("" only reads) and returns the state after it, or nil if no speaker answers.
    /// `address` is what the user entered; if empty, the speaker is searched for and remembered.
    static func run(_ command: String, address: String, limit: Int) async -> SpeakerState? {
        #if targetEnvironment(simulator)
        // The simulator only ever talks to `cargo run --example fake_speaker`, never to a real speaker.
        return await call(command, address: "127.0.0.1:12550", limit: limit)
        #else
        let entered = address.trimmingCharacters(in: .whitespaces)
        if !entered.isEmpty {
            return await call(command, address: entered, limit: limit)
        }
        if let known = UserDefaults.standard.string(forKey: saved),
           let state = await call(command, address: known, limit: limit) {
            return state
        }
        guard let found = await Discovery.find() else { return nil }
        UserDefaults.standard.set(found, forKey: saved)
        return await call(command, address: found, limit: limit)
        #endif
    }

    private static func call(_ command: String, address: String, limit: Int) async -> SpeakerState? {
        await withCheckedContinuation { done in
            DispatchQueue.global(qos: .userInitiated).async {
                let reply = denon_run(address, UInt8(clamping: limit), command)
                defer { denon_free(reply) }
                let state = try? JSONDecoder().decode(SpeakerState.self, from: Data(String(cString: reply).utf8))
                done.resume(returning: state.map(withStations))
            }
        }
    }
}

/// Finds a HEOS speaker with Bonjour. The SSDP search of the desktop app would need
/// Apple's multicast entitlement, which free developer accounts do not get.
final class Discovery: @unchecked Sendable {
    private let queue = DispatchQueue(label: "discovery")
    private let browser = NWBrowser(for: .bonjour(type: "_heos-audio._tcp", domain: nil), using: .tcp)
    private var connection: NWConnection?
    private var done: CheckedContinuation<String?, Never>?

    static func find() async -> String? {
        let discovery = Discovery()
        return await withCheckedContinuation { done in
            discovery.queue.async { discovery.start(done) }
        }
    }

    private func start(_ done: CheckedContinuation<String?, Never>) {
        self.done = done
        browser.browseResultsChangedHandler = { results, _ in
            if self.connection == nil, let result = results.first { self.resolve(result.endpoint) }
        }
        browser.start(queue: queue)
        queue.asyncAfter(deadline: .now() + 5) { self.finish(nil) }
    }

    /// Bonjour gives a name; a short connection turns it into an IP address.
    private func resolve(_ endpoint: NWEndpoint) {
        let options = NWParameters.tcp
        (options.defaultProtocolStack.internetProtocol as? NWProtocolIP.Options)?.version = .v4
        let connection = NWConnection(to: endpoint, using: options)
        self.connection = connection
        connection.stateUpdateHandler = { state in
            if case .ready = state, case .hostPort(let host, _)? = connection.currentPath?.remoteEndpoint {
                // "192.168.1.2%en0" names the network interface too.
                self.finish("\(host)".split(separator: "%").first.map(String.init))
            }
        }
        connection.start(queue: queue)
    }

    private func finish(_ address: String?) {
        done?.resume(returning: address)
        done = nil
        browser.cancel()
        connection?.cancel()
    }
}
