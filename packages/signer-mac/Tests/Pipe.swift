// A separate executable linked only to SignerCore and given synthetic vectors.
import Darwin
import Foundation
import SignerCore

let mode = CommandLine.arguments[1]
let trace = CommandLine.arguments[3]

func event(_ code: String) {
    let fd = open(trace, O_WRONLY | O_APPEND | O_CREAT, 0o600)
    guard fd >= 0, write(fd, code, code.utf8.count) == code.utf8.count else { _exit(3) }
    close(fd)
}

struct Vector: Decodable {
    let request: [String: String]
    let reply: [String: String]
}

func decode(_ value: String) -> Data {
    let text = value.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    return Data(base64Encoded: text + String(repeating: "=", count: (4 - text.count % 4) % 4))!
}

struct RecordingFake: KeyProvider, SigningContext {
    let vectors: [Vector]
    let behavior: String
    let representation = Data("fake-device-only".utf8)
    var point: Data { decode(vectors[0].reply["publicKey"]!) }

    func create() throws -> (point: Data, representation: Data) {
        event("C")
        return (point, representation)
    }

    func context(reason: String, reuse: TimeInterval) throws -> any SigningContext {
        guard reuse == 0 else { _exit(3) }
        switch reason {
        case "prove this Mac holds your Conduit key": event("E")
        case "sign the Conduit answer shown in your Conduit window": event("A")
        case "sign the Conduit transaction shown at the controller console": event("T")
        default: _exit(3)
        }
        return self
    }

    func reopen(_ bytes: Data) throws -> Data {
        event("R")
        guard bytes == representation else { throw Failure.invalidated }
        return point
    }

    func sign(_ message: Data) throws -> Data {
        event("S")
        if behavior == "hold" { sleep(8); _exit(3) }
        if let refusal = Failure(rawValue: behavior) { throw refusal }
        for row in vectors.dropFirst() where decode(row.request["message"]!) == message {
            return decode(row.reply["signature"]!)
        }
        throw Failure.unavailable
    }

    func invalidate() { event("I") }
}

if mode == "orphan" {
    let child = Process()
    child.executableURL = URL(fileURLWithPath: CommandLine.arguments[0])
    child.arguments = ["hold", CommandLine.arguments[2], trace]
    child.standardInput = FileHandle.standardInput
    child.standardOutput = FileHandle.standardOutput
    child.standardError = FileHandle.standardError
    try child.run()
    for _ in 0..<400 {
        if (try? Data(contentsOf: URL(fileURLWithPath: trace)).last) == 83 { _exit(0) }
        usleep(10000)
    }
    _exit(3)
}

run {
    event("P")
    let data = try! Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2]))
    return RecordingFake(vectors: try! JSONDecoder().decode([Vector].self, from: data), behavior: mode)
}
