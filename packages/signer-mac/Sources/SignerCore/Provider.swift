import Foundation
import Darwin
import Synchronization

public enum Failure: String, Error, CaseIterable {
    case noEnclave = "no-enclave", noSession = "no-session", unsafeStore = "unsafe-store"
    case mismatch = "key-mismatch"
    case missing, invalidated, exists, cancelled, denied, unavailable, uncertain
}

public protocol KeyProvider {
    func create() throws -> (point: Data, representation: Data)
    func context(reason: String, reuse: TimeInterval) throws -> any SigningContext
}

// Only invalidate may run concurrently with the worker.
public protocol SigningContext: Sendable {
    func reopen(_ representation: Data) throws -> Data
    func sign(_ message: Data) throws -> Data
    func invalidate()
}

final class Call: Sendable {
    private let active = Mutex<(any SigningContext)?>(nil)

    // Keep the worker behind the lock until exit, even if invalidation wakes it.
    func terminate() -> Never {
        active.withLock { context -> Never in
            context?.invalidate()
            _exit(1)
        }
    }

    private func invalidate() {
        active.withLock { context in
            context?.invalidate()
            context = nil
        }
    }

    func handle(_ request: Request, provider: any KeyProvider, store: Store) -> Data {
        do {
            if let use = request.sign {
                let bytes = try store.read()
                let context = try provider.context(reason: use.reason, reuse: 0)
                active.withLock { $0 = context }
                defer { invalidate() }
                guard try context.reopen(bytes) == use.point else { throw Failure.mismatch }
                return request.reply(.success(try context.sign(use.message)))
            }
            let point = try store.create { try provider.create() }
            return request.reply(.success(point))
        } catch {
            return request.reply(.failure(error as? Failure ?? .unavailable))
        }
    }
}
