import Darwin
import Foundation

// The client has already selected the installation directory. Production opens
// only "." and uses the resulting descriptor for every slot operation.
final class Store {
    enum Step: CaseIterable { case reserve, partialWrite, fileSync, publish, directorySync }
    private let directory: Int32
    private let device: dev_t
    private let url: URL
    private let name: String
    private let checkpoint: (Step) throws -> Void
    private var temporary: String { name + ".tmp" }

    init(_ request: Request, at path: String = ".", checkpoint: @escaping (Step) throws -> Void = { _ in }) throws {
        let fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW_ANY | O_CLOEXEC)
        guard fd >= 0 else { throw Failure.unsafeStore }
        do {
            device = try Self.checked(fd, directory: true).st_dev
        } catch {
            close(fd)
            throw error
        }
        directory = fd
        name = request.slot + ".se-key"
        url = URL(fileURLWithPath: path, isDirectory: true)
        self.checkpoint = checkpoint
    }

    deinit { close(directory) }

    // On macOS the URL getter can report false even after setting the value.
    // Check the Time Machine metadata on the opened directory itself.
    private func verifyExclusion() throws {
        var data = Data(count: 1024)
        let size = data.withUnsafeMutableBytes {
            fgetxattr(directory, "com.apple.metadata:com_apple_backup_excludeItem", $0.baseAddress, $0.count, 0, 0)
        }
        guard size > 0, size <= data.count,
              let marker = try? PropertyListSerialization.propertyList(from: data.prefix(size), format: nil) as? String,
              marker == "com.apple.backupd" else { throw Failure.unsafeStore }
    }

    static func validate(_ info: stat, directory: Bool, device: dev_t?) throws {
        let mode = directory ? S_IFDIR | 0o700 : S_IFREG | 0o600
        guard info.st_uid == geteuid(), info.st_mode == mode,
              directory || (info.st_nlink == 1 && info.st_dev == device) else { throw Failure.unsafeStore }
    }

    private static func checked(_ fd: Int32, directory: Bool = false, device: dev_t? = nil) throws -> stat {
        var info = stat()
        guard fstat(fd, &info) == 0 else { throw Failure.unsafeStore }
        try validate(info, directory: directory, device: device)
        // Darwin returns ENOENT for a descriptor with no extended ACL.
        if let acl = acl_get_fd_np(fd, ACL_TYPE_EXTENDED) {
            defer { acl_free(UnsafeMutableRawPointer(acl)) }
            var entry: acl_entry_t?
            guard acl_get_entry(acl, ACL_FIRST_ENTRY.rawValue, &entry) == -1, errno == EINVAL
            else { throw Failure.unsafeStore }
        } else if errno != ENOENT { throw Failure.unsafeStore }
        return info
    }

    private func verify(_ fd: Int32, named component: String) throws -> off_t {
        let info = try Self.checked(fd, device: device)
        var linked = stat()
        guard fstatat(directory, component, &linked, AT_SYMLINK_NOFOLLOW) == 0,
              linked.st_dev == device, linked.st_ino == info.st_ino
        else { throw Failure.unsafeStore }
        return info.st_size
    }

    private func excludeBackup() throws {
        var location = url
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        do {
            try location.setResourceValues(values)
            try verifyExclusion()
        } catch { throw Failure.unsafeStore }
    }

    private func present(_ component: String) throws -> Bool {
        var info = stat()
        guard fstatat(directory, component, &info, AT_SYMLINK_NOFOLLOW) == 0 else {
            if errno == ENOENT { return false }
            throw Failure.unsafeStore
        }
        try Self.validate(info, directory: false, device: device)
        return true
    }

    func read() throws -> Data {
        guard try present(name) else {
            throw try present(temporary) ? Failure.uncertain : Failure.missing
        }
        let fd = openat(directory, name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard fd >= 0 else { throw Failure.unsafeStore }
        defer { close(fd) }
        let size = try verify(fd, named: name)
        try verifyExclusion()
        guard (1...65536).contains(size) else { throw Failure.invalidated }
        var data = Data(count: Int(size) + 1)
        let count = data.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress, $0.count) }
        guard count == size, try verify(fd, named: name) == size else { throw Failure.invalidated }
        data.removeLast()
        return data
    }

    private func requireVacant() throws {
        guard try !present(name) else { throw Failure.exists }
    }

    func create(_ generate: () throws -> (point: Data, representation: Data)) throws -> Data {
        try requireVacant()
        try excludeBackup()
        try checkpoint(.reserve)
        let fd = openat(directory, temporary, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
        guard fd >= 0 else {
            guard errno == EEXIST else { throw Failure.unsafeStore }
            _ = try present(temporary) // A racing publication can already have moved it.
            throw Failure.uncertain
        }
        defer { close(fd) }
        guard try verify(fd, named: temporary) == 0 else { throw Failure.unsafeStore }
        let key: (point: Data, representation: Data)
        do {
            try requireVacant()
            key = try generate()
            guard (1...65536).contains(key.representation.count) else { throw Failure.unavailable }
        } catch {
            if (try? verify(fd, named: temporary)) == 0 { unlinkat(directory, temporary, 0) }
            throw error
        }

        // From the first write on, preserve the evidence of any uncertain result.
        do {
            try key.representation.withUnsafeBytes { bytes in
                let first = bytes.count / 2
                guard write(fd, bytes.baseAddress, first) == first else { throw Failure.uncertain }
                try checkpoint(.partialWrite)
                let rest = bytes.count - first
                guard write(fd, bytes.baseAddress?.advanced(by: first), rest) == rest else { throw Failure.uncertain }
            }
            try checkpoint(.fileSync)
            guard fcntl(fd, F_FULLFSYNC) == 0 else { throw Failure.uncertain }
            try checkpoint(.publish)
            guard try verify(fd, named: temporary) == key.representation.count,
                  renameatx_np(directory, temporary, directory, name, UInt32(RENAME_EXCL)) == 0
            else { throw Failure.uncertain }
            try checkpoint(.directorySync)
            guard fcntl(directory, F_FULLFSYNC) == 0,
                  try verify(fd, named: name) == key.representation.count else { throw Failure.uncertain }
        } catch { throw Failure.uncertain }
        return key.point
    }
}
