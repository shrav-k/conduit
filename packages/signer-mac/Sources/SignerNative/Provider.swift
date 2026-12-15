import CryptoKit
import Foundation
import LocalAuthentication
import Security
import SignerCore

private typealias EnclaveKey = SecureEnclave.P256.Signing.PrivateKey

private func failure(_ error: Error, reopening: Bool = false) -> Failure {
    let native = error as NSError
    return .native(
        domain: native.domain, code: native.code,
        underlying: native.userInfo[NSUnderlyingErrorKey] as? NSError, reopening: reopening
    )
}

public struct EnclaveProvider: KeyProvider {
    public init() {}

    public func create() throws -> (point: Data, representation: Data) {
        guard SecureEnclave.isAvailable else { throw Failure.noEnclave }
        guard let acl = SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
            [.privateKeyUsage, .biometryAny, .or, .devicePasscode], nil
        ) else { throw Failure.unavailable }
        do {
            let key = try EnclaveKey(accessControl: acl)
            return (key.publicKey.x963Representation, key.dataRepresentation)
        } catch { throw failure(error) }
    }

    public func context(reason: String, reuse: TimeInterval) throws -> any SigningContext {
        guard SecureEnclave.isAvailable else { throw Failure.noEnclave }
        return Session(reason: reason, reuse: reuse)
    }
}

// The worker alone accesses key. The cancellation queue only calls invalidate()
// on the immutable context reference, including while signature(for:) is blocked.
private final class Session: SigningContext, @unchecked Sendable {
    private let context = LAContext()
    private var key: EnclaveKey?

    init(reason: String, reuse: TimeInterval) {
        context.interactionNotAllowed = true
        context.touchIDAuthenticationAllowableReuseDuration = reuse
        context.localizedReason = reason
    }

    func reopen(_ representation: Data) throws -> Data {
        do {
            let restored = try EnclaveKey(dataRepresentation: representation, authenticationContext: context)
            key = restored
            return restored.publicKey.x963Representation
        } catch { throw failure(error, reopening: true) }
    }

    func sign(_ message: Data) throws -> Data {
        guard let key else { throw Failure.invalidated }
        // Only after SignerCore compared the restored point with the expected one.
        context.interactionNotAllowed = false
        do { return try key.signature(for: message).derRepresentation }
        catch { throw failure(error) }
    }

    func invalidate() { context.invalidate() }
}
