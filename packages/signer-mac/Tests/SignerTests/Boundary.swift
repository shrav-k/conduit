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

@Test func consolePurpose() throws {
    let bytes = Data(#"["console-v1",{"transaction":"recovery-admission"}]"#.utf8)
    let sign = try #require(Request(frame(bytes))?.sign)
    #expect(sign.reason == "sign the Conduit transaction shown at the controller console")
    #expect(sign.message == bytes)
    for malformed in [#"["console-v2",{}]"#, #"["console-v1", {}]"#, #"["console-v1",[]]"#,
                      #"["console-v1",{}] "#, #"["console-v1-extra",{}]"#] {
        #expect(Request(frame(Data(malformed.utf8))) == nil)
    }
}

@Test func incompleteConsoleJSON() throws {
    let full = Data(#"["console-v1",{"transactionId":"t}]end"}]"#.utf8)
    let cut = Data(full.dropLast(6))
    try #require(Request(frame(full))?.sign?.message == full)
    try #require(cut.suffix(2) == Data("}]".utf8))
    try #require((try? JSONSerialization.jsonObject(with: cut)) == nil)
    #expect(Request(frame(cut)) == nil)
}

// Each payload holds `}]` or `]` inside a string, so a suffix check would accept
// some of its prefixes. The second mirrors the founding console payload.
let delimited = [
    #"{"id":"t}]end","more":["a]b","\":,]","café",{}]}"#,
    #"{"controller":"installation-console","epoch":1,"expires":"2030-01-01T00:01:00Z","keyId":"key-founding","nonce":"1ano80jCnHATePetrLpYj4zUV7ExeZ1cra19Mjfu_Zk","publicKey":"B","termsHash":"0f","transaction":"founding","transactionId":"transaction-}]founding"}"#,
    #"{"a":"]","b":[["]"],{"c":"}]}]"}],"d":"\\\"}]","e":[-0.5e+10,true,false,null,"é\u00e9\/\b\f\n\r\t\uD83D\uDE00😀"]}"#,
]

@Test(arguments: ["enroll-v1", "answer-v1", "console-v1"])
func completeMessage(purpose: String) throws {
    for payload in delimited {
        let full = Data((#"["\#(purpose)","# + payload + "]").utf8)
        let sign = try #require(Request(frame(full))?.sign)
        #expect(sign.message == full)
        // Reframe each prefix so it is the decoded message that ends early.
        for end in full.indices {
            #expect(Request(frame(full.prefix(end))) == nil, "accepted \(end) bytes")
        }
    }
}

@Test(arguments: ["enroll-v1", "answer-v1", "console-v1"])
func strictPair(purpose: String) {
    let tails = [
        #"{}] "#, #"{}][]"#, #"{}]garbage}]"#, #"{}]{}]"#, #"{} ]"#, #"{},{}]"#, #"{},]"#,
        #"{}}"#, #"{}x"#, #"{"x":1}}"#,
        #"{"x":{"y":1]}]"#, #"{"x":[1}}]"#,
        #"{"x" "y"}]"#, #"{"x",1}]"#,
        #"{]"#, #"{"x":}]"#, #"{"x":1,}]"#, #"{"x":[true,]}]"#, #"{"x":[1, 2]}]"#,
        #"{"x" :1}]"#, #"{"x":1 }]"#, #"{ "x":1}]"#, #"{"x":01}]"#, #"{"x":+1}]"#,
        #"{"x":.5}]"#, #"{"x":1.}]"#, #"{"x":1e}]"#, #"{"x":-}]"#, #"{"x":tru}]"#,
        #"{"x":True}]"#, #"{"x":NaN}]"#, #"{'x':1}]"#, #"{x:1}]"#, #"{"x":[}]"#, #"{"x":1}]]"#,
        #"{"x":"\q"}]"#, #"{"x":"\u00"}]"#, #"{"x":"\uD800"}]"#, #"{"x":"\uDC00"}]"#,
        #"{"x":"\uD800\u0041"}]"#, "{\"x\":\"\u{01}\"}]", "{\"x\":\"\t\"}]",
        #"{"x":1,"x":2}]"#, #"{"a":[{"x":1,"\u0078":2}]}]"#, #"{"é":1,"\u00e9":2}]"#,
        #"[]]"#, #""x"]"#, #"1]"#, #"null]"#,
    ]
    for tail in tails {
        let bytes = Data((#"["\#(purpose)","# + tail).utf8)
        #expect(Request(frame(bytes)) == nil, "accepted \(tail)")
    }
    // The purpose is literal. An escaped spelling never selects a reason.
    let escaped = purpose.replacingOccurrences(of: "-", with: #"\u002d"#)
    #expect(Request(frame(Data(#"["\#(escaped)",{}]"#.utf8))) == nil)
    #expect(Request(frame(Data(#"["\#(purpose)" ,{}]"#.utf8))) == nil)
    #expect(Request(frame(Data([0xEF, 0xBB, 0xBF] + Array(#"["\#(purpose)",{}]"#.utf8)))) == nil)
    // Raw UTF-8 must be valid even inside a string.
    let invalid = Array(#"["\#(purpose)",{"x":""#.utf8) + [0xC0, 0xAF] + Array(#""}]"#.utf8)
    #expect(Request(frame(Data(invalid))) == nil)
    // Nesting is bounded by the message size, never by the thread stack.
    let open = Array(#"["\#(purpose)",{"x":"#.utf8)
    let depth = (32768 - open.count - 2) / 2
    let deep = open + [UInt8](repeating: 0x5B, count: depth) + [UInt8](repeating: 0x5D, count: depth) + Array("}]".utf8)
    #expect(Request(frame(Data(deep)))?.sign?.message == Data(deep))
    #expect(Request(frame(Data(deep.dropLast(depth / 2)))) == nil)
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
