import Foundation
import Testing
@testable import SignerCore

private let local = "com.apple.LocalAuthentication"
private let token = "CryptoTokenKit"

@Test func nativeDomainAndCode() {
    for code in [-2, -3, -4, -9] {
        #expect(Failure.native(domain: local, code: code) == .cancelled)
    }
    #expect(Failure.native(domain: local, code: -1004) == .noSession)
    #expect(Failure.native(domain: local, code: -1) == .denied)
    #expect(Failure.native(domain: token, code: -4) == .cancelled)
    #expect(Failure.native(domain: token, code: -5) == .denied)
    #expect(Failure.native(domain: token, code: -9) == .noSession)
    #expect(Failure.native(domain: token, code: -3, reopening: true) == .invalidated)
    #expect(Failure.native(domain: token, code: -3) == .unavailable)
    #expect(Failure.native(domain: NSOSStatusErrorDomain, code: -128) == .cancelled)
    #expect(Failure.native(domain: NSOSStatusErrorDomain, code: -25293) == .denied)
    #expect(Failure.native(domain: NSOSStatusErrorDomain, code: -25308) == .noSession)
    #expect(Failure.native(domain: "CryptoKit.CryptoKitError", code: 2) == .unavailable)
    #expect(Failure.native(domain: "unknown", code: -4) == .unavailable)
    #expect(Failure.native(domain: "unknown", code: -4, reopening: true) == .invalidated)
}

@Test func firstLocalAuthenticationErrorWins() {
    let denied = NSError(domain: local, code: -1)
    let cancel = NSError(domain: local, code: -9, userInfo: [NSUnderlyingErrorKey: denied])
    let wrapper = NSError(domain: token, code: -5, userInfo: [NSUnderlyingErrorKey: cancel])
    #expect(Failure.native(domain: NSOSStatusErrorDomain, code: -25308, underlying: wrapper) == .cancelled)
    #expect(Failure.native(domain: local, code: -1, underlying: cancel) == .denied)
    #expect(Failure.native(domain: local, code: -99, underlying: cancel) == .unavailable)
    #expect(Failure.native(domain: token, code: -3, underlying: cancel, reopening: true) == .cancelled)
    let needed = NSError(domain: token, code: -9)
    #expect(Failure.native(domain: "unknown", code: 0, underlying: needed) == .noSession)
}
