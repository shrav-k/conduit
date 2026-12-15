import Foundation
import Synchronization
import Testing
@testable import SignerCore

private final class TestSession: SigningContext {
    let invalidations = Mutex(0)
    let seen = Mutex<[Data]>([])
    let failure: Failure?

    init(_ error: Failure?) { failure = error }

    func reopen(_ representation: Data) throws -> Data {
        guard representation == blob else {
            throw Failure.native(domain: "CryptoTokenKit", code: -3, reopening: true)
        }
        return point
    }

    func sign(_ message: Data) throws -> Data {
        seen.withLock { $0.append(message) }
        if let failure { throw failure }
        return Data("synthetic".utf8)
    }

    func invalidate() { invalidations.withLock { $0 += 1 } }
}

private final class TestProvider: KeyProvider {
    var sessions: [TestSession] = []
    var failure: Failure?

    func create() throws -> (point: Data, representation: Data) {
        if let failure { throw failure }
        return (point, blob)
    }

    func context(reason: String, reuse: TimeInterval) throws -> any SigningContext {
        #expect(reuse == 0)
        let context = TestSession(failure)
        sessions.append(context)
        return context
    }
}

@Test func freshContextEvenAfterRefusal() throws {
    try scratch { path in
        let provider = TestProvider()
        let request = try #require(Request(frame()))
        let store = try Store(request, at: path)
        provider.failure = .noEnclave
        #expect(throws: Failure.noEnclave) { try store.create(provider.create) }
        provider.failure = nil
        _ = try store.create(provider.create)
        for outcome: Failure? in [nil, .denied, .cancelled, .noSession, .unavailable, nil] {
            provider.failure = outcome
            let result = Call().handle(request, provider: provider, store: store)
            if let outcome {
                #expect(result == request.reply(.failure(outcome)))
            }
        }
        #expect(Set(provider.sessions.map(ObjectIdentifier.init)).count == 6)
        for session in provider.sessions {
            #expect(session.invalidations.withLock { $0 } == 1)
            #expect(session.seen.withLock { $0 == [answer] })
        }
    }
}

// One scenario per README refusal. Drive the call through a fake and real scratch
// storage, then require a closed error reply with no signature or native text.
@Test(arguments: Failure.allCases)
func refusalFromFake(_ expected: Failure) throws {
    try scratch { path in
        let provider = TestProvider()
        let create = Data(#"{"contract":"confirmer-signer.v1","id":"\#(slot)","op":"create","slot":"\#(slot)"}"#.utf8) + Data([10])
        let creating = [.noEnclave, .unsafeStore, .exists, .uncertain].contains(expected)
        var key = point
        if expected == .mismatch { key[1] ^= 1 }
        let request = try #require(Request(creating ? create : frame(expectedPoint: key)))
        let store = try Store(request, at: path) { step in
            if expected == .unsafeStore && step == .reserve { throw Failure.unsafeStore }
            if expected == .uncertain && step == .fileSync { throw Failure.unavailable }
        }
        if expected == .exists || (!creating && expected != .missing) {
            _ = try store.create { (point, expected == .invalidated ? Data([1]) : blob) }
        }
        switch expected {
        case .noEnclave: provider.failure = .noEnclave
        case .cancelled:
            let cancel = NSError(domain: "com.apple.LocalAuthentication", code: -2)
            provider.failure = .native(domain: "CryptoTokenKit", code: -5, underlying: cancel)
        case .denied: provider.failure = .native(domain: "CryptoTokenKit", code: -5)
        case .noSession: provider.failure = .native(domain: "CryptoTokenKit", code: -9)
        case .unavailable: provider.failure = .native(domain: "unknown", code: -1)
        case .missing, .invalidated, .unsafeStore, .exists, .mismatch, .uncertain: break
        }
        let reply = Call().handle(request, provider: provider, store: store)
        #expect(reply == request.reply(.failure(expected)))
        if expected == .invalidated || expected == .mismatch {
            #expect(provider.sessions.first?.seen.withLock { $0.isEmpty } == true)
        }
    }
}
