import Darwin
import Foundation
import Testing
@testable import SignerCore

let blob = Data("synthetic representation".utf8)

private func requireMode(_ path: String, _ mode: mode_t) throws {
    var info = stat()
    try #require(lstat(path, &info) == 0)
    try #require(info.st_mode == mode)
}

func scratch(_ body: (String) throws -> Void) throws {
    // Store opens with O_NOFOLLOW_ANY. Keep the physical path even for /var aliases.
    let root = try #require(realpath(FileManager.default.temporaryDirectory.path, nil))
    defer { free(root) }
    let path = String(cString: root) + "/" + UUID().uuidString
    try #require(mkdir(path, 0o700) == 0)
    defer { try? FileManager.default.removeItem(atPath: path) }
    try #require(chmod(path, 0o700) == 0)
    try requireMode(path, S_IFDIR | 0o700)
    try body(path)
}

@Test func storageWithPermissiveUmask() async {
    // umask is process-wide. Only change it in Swift Testing's child process.
    await #expect(processExitsWith: .success) {
        _ = umask(0o022)
        try scratch { path in
            let request = try #require(Request(frame()))
            _ = try Store(request, at: path).create { (point, blob) }
            try requireMode(path + "/" + slot + ".se-key", S_IFREG | 0o600)
            try #require(try Store(request, at: path).read() == blob)
        }
    }
}

@Test func storage() throws {
    try scratch { path in
        let request = try #require(Request(frame()))
        let saved = try Store(request, at: path).create { (point, blob) }
        #expect(saved == point)
        #expect(try Store(request, at: path).read() == blob)
    }
}

@Test func durableTransitions() throws {
    let request = try #require(Request(frame()))
    for fault in Store.Step.allCases {
        try scratch { path in
            let store = try Store(request, at: path) { step in
                if step == fault { throw Failure.unsafeStore }
            }
            let expected: Failure = fault == .reserve ? .unsafeStore : .uncertain
            #expect(throws: expected) { try store.create { (point, blob) } }
            let reopened = try Store(request, at: path)
            let files = try FileManager.default.contentsOfDirectory(atPath: path)
            switch fault {
            case .reserve: #expect(files.isEmpty)
            case .directorySync:
                #expect(try reopened.read() == blob)
                #expect(throws: Failure.exists) { try reopened.create { (point, blob) } }
            default:
                #expect(files == [slot + ".se-key.tmp"])
                #expect(throws: Failure.uncertain) { try reopened.create { (point, blob) } }
                #expect(throws: Failure.uncertain) { try reopened.read() }
            }
        }
    }
}

@Test func publicationCannotReplace() throws {
    try scratch { path in
        let file = path + "/" + slot + ".se-key"
        let store = try Store(#require(Request(frame())), at: path) { step in
            if step == .publish {
                let fd = open(file, O_WRONLY | O_CREAT | O_EXCL, 0o600)
                try #require(fd >= 0)
                defer { close(fd) }
                try #require(fchmod(fd, 0o600) == 0)
                try #require(write(fd, "winner", 6) == 6)
            }
        }
        #expect(throws: Failure.uncertain) { try store.create { (point, blob) } }
        try requireMode(file, S_IFREG | 0o600)
        #expect(try Data(contentsOf: URL(fileURLWithPath: file)) == Data("winner".utf8))
    }
}

@Test func refuseUnsafeStore() throws {
    let request = try #require(Request(frame()))
    try scratch { path in
        let linkPath = path + "/alias"
        try #require(symlink(path, linkPath) == 0)
        #expect(throws: Failure.unsafeStore) { try Store(request, at: linkPath + "/.") }
        try #require(chmod(path, 0o750) == 0)
        try requireMode(path, S_IFDIR | 0o750)
        #expect(throws: Failure.unsafeStore) { try Store(request, at: path) }
        try #require(chmod(path, 0o700) == 0)
        try requireMode(path, S_IFDIR | 0o700)
        let store = try Store(request, at: path)
        let file = path + "/" + slot + ".se-key"
        _ = try store.create { (point, blob) }
        try #require(chmod(file, 0o640) == 0)
        #expect(throws: Failure.unsafeStore) { try store.read() }
        try #require(chmod(file, 0o600) == 0)
        try #require(link(file, file + ".other") == 0)
        #expect(throws: Failure.unsafeStore) { try store.read() }
        try #require(unlink(file + ".other") == 0)
        try #require(truncate(file, 0) == 0)
        #expect(throws: Failure.invalidated) { try store.read() }
        try #require(unlink(file) == 0 && symlink(linkPath, file) == 0)
        #expect(throws: Failure.unsafeStore) { try store.read() }
        #expect(throws: Failure.unsafeStore) { try store.create { (point, blob) } }
        try #require(unlink(file) == 0 && mkfifo(file, 0o600) == 0)
        #expect(throws: Failure.unsafeStore) { try store.read() }
        try #require(unlink(file) == 0 && symlink(linkPath, file + ".tmp") == 0)
        #expect(throws: Failure.unsafeStore) { try store.create { (point, blob) } }
    }
}

@Test func rejectExtendedACL() throws {
    try scratch { path in
        let fd = open(path, O_DIRECTORY | O_RDONLY)
        try #require(fd >= 0)
        defer { close(fd) }
        var acl: acl_t? = acl_init(1)
        defer { acl_free(UnsafeMutableRawPointer(acl)) }
        var entry: acl_entry_t?
        var id = UUID().uuid
        try #require(acl_create_entry(&acl, &entry) == 0)
        try #require(acl_set_tag_type(entry, ACL_EXTENDED_ALLOW) == 0)
        try #require(acl_set_qualifier(entry, &id) == 0)
        try #require(acl_set_permset_mask_np(entry, UInt64(ACL_READ_DATA.rawValue)) == 0)
        try #require(acl_set_fd_np(fd, acl, ACL_TYPE_EXTENDED) == 0)
        let request = try #require(Request(frame()))
        #expect(throws: Failure.unsafeStore) { try Store(request, at: path) }
    }
}

@Test func wrongOwnerAndDevice() throws {
    var info = stat()
    info.st_mode = S_IFREG | 0o600
    info.st_nlink = 1
    info.st_uid = geteuid()
    info.st_dev = 1
    try Store.validate(info, directory: false, device: 1)
    #expect(throws: Failure.unsafeStore) { try Store.validate(info, directory: false, device: 2) }
    info.st_uid &+= 1
    #expect(throws: Failure.unsafeStore) { try Store.validate(info, directory: false, device: 1) }
    info.st_mode = S_IFDIR | 0o700
    #expect(throws: Failure.unsafeStore) { try Store.validate(info, directory: true, device: nil) }
}
