import Foundation
import Testing
@testable import SignerCore

let slot = String(repeating: "d", count: 32)
let point = Data([4] + Array(repeating: 1, count: 64))
let answer = Data(#"["answer-v1",{"sample":"café!"}]"#.utf8)

func frame(_ bytes: Data = answer, expectedPoint: Data = point) -> Data {
    let fields = ["contract": "confirmer-signer.v1", "id": slot, "message": bytes.url64,
                  "op": "sign", "publicKey": expectedPoint.url64, "slot": slot]
    return try! JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys]) + Data([10])
}

@Test func duplicateFrame() {
    #expect(Request(frame() + frame()) == nil)
}

@Test func wrongTag() {
    #expect(Request(frame(Data(#"["request-v1",{}]"#.utf8))) == nil)
}

@Test func changedByte() throws {
    var changed = answer
    changed[changed.count - 4] = 63
    for bytes in [answer, changed] {
        let parsed = try #require(Request(frame(bytes)))
        #expect(parsed.sign?.message == bytes)
    }
}

@Test func canonicalEnvelope() throws {
    let good = String(decoding: frame(), as: UTF8.self)
    let altered = [
        good.replacingOccurrences(of: "{", with: "{ "),
        good.replacingOccurrences(of: "{", with: "{\"id\":\"\(slot)\","),
        good.replacingOccurrences(of: "\"id\"", with: #""\u0069d""#),
        good.replacingOccurrences(of: slot, with: slot.uppercased()),
        good.replacingOccurrences(of: "sign\"", with: "sign\",\"prompt\":\"arbitrary\""),
        good.replacingOccurrences(of: ",\"slot\":\"\(slot)\"", with: ""),
        good.replacingOccurrences(of: "\"id\":\"\(slot)\",", with: "")
            .replacingOccurrences(of: "}", with: ",\"id\":\"\(slot)\"}"),
        good.replacingOccurrences(of: point.url64, with: String(point.url64.dropLast()) + "F"),
        good.replacingOccurrences(of: point.url64, with: Data(repeating: 0, count: 65).url64),
        good.replacingOccurrences(of: point.url64, with: Data(point.prefix(64)).url64),
        good + "\n", String(good.dropLast()), good + "x",
    ]
    for input in altered {
        let accepted = Request(Data(input.utf8)) != nil
        #expect(!accepted)
    }
    for malformed in ["", "{}", #"["act-v1",{}]"#, #"["answer-v1",[]]"#,
                      #"["enroll-v1",{}] "#, #"["answer-v1", {}]"#] {
        #expect(Request(frame(Data(malformed.utf8))) == nil)
    }
    let start = Data(#"["answer-v1",{"x":""#.utf8)
    let end = Data(#""}]"#.utf8)
    for count in [32768, 32769] {
        let payload = start + Data(repeating: 97, count: count - start.count - end.count) + end
        let accepted = Request(frame(payload)) != nil
        #expect(accepted == (count == 32768))
    }
}

@Test func closedFailures() throws {
    let request = try #require(Request(frame()))
    for code in Failure.allCases {
        let data = request.reply(.failure(code))
        let result = try JSONDecoder().decode([String: String].self, from: data)
        #expect(result == ["contract": "confirmer-signer.v1", "id": slot, "op": "sign", "error": code.rawValue])
    }
}
