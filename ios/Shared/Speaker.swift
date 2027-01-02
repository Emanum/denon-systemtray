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
    /// Whether the CD plays; nil if the input is not CD.
    let cd: Bool?
    /// What the CD plays, e.g. "Titel 1".
    let title: String?

    var standby: Bool { power == false }

    static let sample = SpeakerState(
        name: "Living Room", power: true, volume: 20, muted: false,
        inputs: [
            Input(id: "inputs/cd", name: "CD"), Input(id: "inputs/tuner", name: "Tuner"),
            Input(id: "inputs/optical_in_1", name: "Optical 1"), Input(id: "inputs/optical_in_2", name: "Optical 2"),
            Input(id: "inputs/analog_in_1", name: "Analog"),
        ],
        input: "inputs/optical_in_1", limit: 60, cd: nil, title: nil)
}

/// Runs the Rust code (core/src/heos.rs) through its C interface.
enum Speaker {
    private static let saved = "speaker"

    private static let latest = "latest"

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
                done.resume(returning: try? JSONDecoder().decode(SpeakerState.self, from: Data(String(cString: reply).utf8)))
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
