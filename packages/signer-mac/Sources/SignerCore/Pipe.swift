import Darwin
import Dispatch
import Foundation

private func readRequest() -> Request? {
    var bytes = Data()
    var chunk = [UInt8](repeating: 0, count: 4096)
    while bytes.count <= Request.limit {
        let count = read(STDIN_FILENO, &chunk, min(chunk.count, Request.limit + 1 - bytes.count))
        if count == 0 { return Request(bytes) }
        if count < 0 {
            if errno == EINTR { continue }
            return nil
        }
        bytes.append(contentsOf: chunk.prefix(count))
    }
    return nil
}

// Install cancellation before accepting input. No native object exists until EOF
// and validation. Keep both dispatch sources alive through the blocking operation.
public func run(_ provider: () -> any KeyProvider) -> Never {
    let parent = getppid()
    guard parent > 1 else { _exit(1) }
    let call = Call()
    let terminate: @Sendable () -> Void = { call.terminate() }
    signal(SIGPIPE, SIG_IGN)
    signal(SIGTERM, SIG_IGN)
    let term = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .global())
    let orphan = DispatchSource.makeProcessSource(identifier: parent, eventMask: .exit, queue: .global())
    term.setEventHandler(handler: terminate)
    orphan.setEventHandler(handler: terminate)
    term.activate()
    orphan.activate()
    withExtendedLifetime((term, orphan)) { () -> Never in
        guard getppid() == parent, let request = readRequest(), getppid() == parent else { _exit(1) }
        let reply: Data
        do {
            let store = try Store(request)
            reply = call.handle(request, provider: provider(), store: store)
        } catch {
            reply = request.reply(.failure(.unsafeStore))
        }
        guard getppid() == parent else { _exit(1) }
        let sent = reply.withUnsafeBytes { write(STDOUT_FILENO, $0.baseAddress, $0.count) }
        _exit(sent == reply.count ? 0 : 1)
    }
}
