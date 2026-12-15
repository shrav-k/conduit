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

struct Request {
    struct Sign {
        let point: Data
        let message: Data
        let reason: String

        init?(_ key: String, _ value: String) {
            guard let key = Data(url64: key), key.count == 65, key.first == 4,
                  let bytes = Data(url64: value), (1...32768).contains(bytes.count),
                  String(data: bytes, encoding: .utf8) != nil, bytes.suffix(2) == Data("}]".utf8)
            else { return nil }
            if bytes.starts(with: #"["enroll-v1",{"#.utf8) {
                reason = "prove this Mac holds your Conduit key"
            } else if bytes.starts(with: #"["answer-v1",{"#.utf8) {
                reason = "sign the Conduit answer shown in your Conduit window"
            } else { return nil }
            point = key
            message = bytes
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
