import Foundation

extension Data {
    var url64: String {
        base64EncodedString().replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }

    init?(url64 value: String) {
        let padded = value.replacingOccurrences(of: "-", with: "+")
            .replacingOccurrences(of: "_", with: "/") + String(repeating: "=", count: (4 - value.utf8.count % 4) % 4)
        guard let bytes = Data(base64Encoded: padded), bytes.url64 == value else { return nil }
        self = bytes
    }
}

private func hexID(_ value: String?) -> Bool {
    guard let value, value.utf8.count == 32 else { return false }
    return value.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) }
}

// The only strings this protocol admits need no escapes. Reconstructing the exact
// bytes also rejects duplicate keys discarded by the decoder, whitespace and extra LF.
private func line(_ fields: [String: String]) -> Data {
    let pairs = fields.keys.sorted().map { "\"\($0)\":\"\(fields[$0]!)\"" }
    return Data(("{" + pairs.joined(separator: ",") + "}\n").utf8)
}

// IFC-069 messages are RFC 8785 JSON of [purpose,payload]. Each literal purpose
// selects a fixed local reason. The payload's meaning stays with Rust.
private let purposes: [(prefix: [UInt8], reason: String)] = [
    (Array(#"["enroll-v1","#.utf8), "prove this Mac holds your Conduit key"),
    (Array(#"["answer-v1","#.utf8), "sign the Conduit answer shown in your Conduit window"),
    (Array(#"["console-v1","#.utf8), "sign the Conduit transaction shown at the controller console"),
]

private func hex4(_ b: [UInt8], _ at: Int) -> UInt32? {
    guard at + 4 <= b.count else { return nil }
    var unit: UInt32 = 0
    for c in b[at..<at + 4] {
        switch c {
        case 0x30...0x39: unit = unit << 4 | UInt32(c - 0x30)
        case 0x41...0x46: unit = unit << 4 | UInt32(c - 0x37)
        case 0x61...0x66: unit = unit << 4 | UInt32(c - 0x57)
        default: return nil
        }
    }
    return unit
}

// One RFC 8259 string. Returns the index after the closing quote and the decoded
// scalars as UTF-8, so names compare by value. Lone surrogates are not I-JSON.
private func string(_ b: [UInt8], _ start: Int) -> (end: Int, text: [UInt8])? {
    guard start < b.count, b[start] == 0x22 else { return nil }
    var at = start + 1
    var text: [UInt8] = []
    while at < b.count {
        let c = b[at]
        if c == 0x22 { return (at + 1, text) }
        if c < 0x20 { return nil }
        if c != 0x5C {
            text.append(c)
            at += 1
            continue
        }
        guard at + 1 < b.count else { return nil }
        let escape = b[at + 1]
        at += 2
        switch escape {
        case 0x22, 0x2F, 0x5C: text.append(escape)
        case 0x62: text.append(0x08)
        case 0x66: text.append(0x0C)
        case 0x6E: text.append(0x0A)
        case 0x72: text.append(0x0D)
        case 0x74: text.append(0x09)
        case 0x75:
            guard var unit = hex4(b, at) else { return nil }
            at += 4
            if (0xD800...0xDBFF).contains(unit) {
                guard at + 6 <= b.count, b[at] == 0x5C, b[at + 1] == 0x75,
                      let low = hex4(b, at + 2), (0xDC00...0xDFFF).contains(low)
                else { return nil }
                at += 6
                unit = 0x10000 + ((unit - 0xD800) << 10) + (low - 0xDC00)
            }
            guard let scalar = Unicode.Scalar(unit) else { return nil }
            UTF8.encode(scalar) { text.append($0) }
        default: return nil
        }
    }
    return nil
}

private func number(_ b: [UInt8], _ start: Int) -> Int? {
    var at = start
    func digits() -> Bool {
        let first = at
        while at < b.count, (0x30...0x39).contains(b[at]) { at += 1 }
        return at > first
    }
    if at < b.count, b[at] == 0x2D { at += 1 }
    guard at < b.count, (0x30...0x39).contains(b[at]) else { return nil }
    if b[at] == 0x30 { at += 1 } else { _ = digits() }
    if at < b.count, b[at] == 0x2E {
        at += 1
        guard digits() else { return nil }
    }
    if at < b.count, b[at] == 0x45 || b[at] == 0x65 {
        at += 1
        if at < b.count, b[at] == 0x2B || b[at] == 0x2D { at += 1 }
        guard digits() else { return nil }
    }
    return at
}

private enum Open { case array, object(Set<[UInt8]>) }

// Parse one compact RFC 8259 object starting at `start` and return the index after
// it. No whitespace, since RFC 8785 emits none. Every object rejects a duplicate name
// (IFC-069). An explicit stack bounds nesting by input size, not by the thread stack.
private func object(_ b: [UInt8], _ start: Int) -> Int? {
    guard start < b.count, b[start] == 0x7B else { return nil }
    enum Step { case value, name, next }
    var at = start
    var open: [Open] = []
    var step = Step.value
    while true {
        switch step {
        case .value:
            guard at < b.count else { return nil }
            switch b[at] {
            case 0x7B:
                at += 1
                if at < b.count, b[at] == 0x7D { at += 1; step = .next } else { open.append(.object([])); step = .name }
            case 0x5B:
                at += 1
                if at < b.count, b[at] == 0x5D { at += 1; step = .next } else { open.append(.array) }
            case 0x22:
                guard let s = string(b, at) else { return nil }
                at = s.end
                step = .next
            case 0x66, 0x6E, 0x74:
                guard let word = ["false", "null", "true"].first(where: { b[at...].starts(with: $0.utf8) })
                else { return nil }
                at += word.utf8.count
                step = .next
            default:
                guard let end = number(b, at) else { return nil }
                at = end
                step = .next
            }
        case .name:
            guard let s = string(b, at), s.end < b.count, b[s.end] == 0x3A,
                  case .object(var names)? = open.popLast()
            else { return nil }
            guard names.insert(s.text).inserted else { return nil }
            open.append(.object(names))
            at = s.end + 1
            step = .value
        case .next:
            guard let top = open.last else { return at }
            guard at < b.count else { return nil }
            switch (b[at], top) {
            case (0x2C, .array): at += 1; step = .value
            case (0x2C, .object): at += 1; step = .name
            case (0x5D, .array), (0x7D, .object): at += 1; open.removeLast()
            default: return nil
            }
        }
    }
}

// Accept a message only after parsing all of it as exactly [purpose,object].
// A delimiter inside a string can never end the message early.
private func signingReason(_ bytes: Data) -> String? {
    let b = [UInt8](bytes)
    guard String(validating: b, as: UTF8.self) != nil,
          let use = purposes.first(where: { b.starts(with: $0.prefix) }),
          let end = object(b, use.prefix.count), end + 1 == b.count, b[end] == 0x5D
    else { return nil }
    return use.reason
}

struct Request {
    struct Sign {
        let point: Data
        let message: Data
        let reason: String

        init?(_ key: String, _ value: String) {
            guard let key = Data(url64: key), key.count == 65, key.first == 4,
                  let bytes = Data(url64: value), (1...32768).contains(bytes.count),
                  let reason = signingReason(bytes)
            else { return nil }
            point = key
            message = bytes
            self.reason = reason
        }
    }

    static let limit = 65536
    private let common: [String: String]
    let slot: String
    let sign: Sign?

    init?(_ bytes: Data) {
        guard bytes.count <= Self.limit, bytes.last == 10,
              bytes.allSatisfy({ $0 < 128 && $0 != 92 }),
              var fields = try? JSONDecoder().decode([String: String].self, from: bytes),
              line(fields) == bytes, fields["contract"] == "confirmer-signer.v1", hexID(fields["id"]),
              let slot = fields.removeValue(forKey: "slot"), hexID(slot)
        else { return nil }
        self.slot = slot
        switch fields["op"] {
        case "create": sign = nil
        case "sign":
            guard let key = fields.removeValue(forKey: "publicKey"),
                  let message = fields.removeValue(forKey: "message"),
                  let use = Sign(key, message) else { return nil }
            sign = use
        default: return nil
        }
        guard fields.count == 3 else { return nil }
        common = fields
    }

    func reply(_ result: Result<Data, Failure>) -> Data {
        var fields = common
        switch result {
        case .success(let value): fields[sign == nil ? "publicKey" : "signature"] = value.url64
        case .failure(let error): fields["error"] = error.rawValue
        }
        return line(fields)
    }
}
