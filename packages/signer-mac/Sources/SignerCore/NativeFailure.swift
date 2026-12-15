import Foundation

extension Failure {
    // LAPublicDefines.h, TKError.h and SecBase.h. Keep the domain with each
    // code: the frameworks assign different meanings to the same numbers.
    public static func native(
        domain: String, code: Int, underlying: NSError? = nil, reopening: Bool = false
    ) -> Failure {
        var current = (domain: domain, code: code)
        var next = underlying
        var visited = Set<ObjectIdentifier>()
        var fallback: Failure?

        // Prefer the first LocalAuthentication cause, even under a recognized
        // wrapper. Otherwise keep the outermost specific token or OS status.
        while true {
            if current.domain == "com.apple.LocalAuthentication" {
                switch current.code {
                case -1004: return .noSession
                case -2, -3, -4, -9: return .cancelled
                case -1: return .denied
                default: return .unavailable
                }
            }
            if fallback == nil {
                switch current {
                case ("CryptoTokenKit", -4), (NSOSStatusErrorDomain, -128):
                    fallback = .cancelled
                case ("CryptoTokenKit", -5), (NSOSStatusErrorDomain, -25293):
                    fallback = .denied
                case ("CryptoTokenKit", -9), (NSOSStatusErrorDomain, -25308):
                    fallback = .noSession
                case ("CryptoTokenKit", -3) where reopening:
                    fallback = .invalidated
                default: break
                }
            }
            guard let error = next, visited.insert(ObjectIdentifier(error)).inserted else { break }
            current = (error.domain, error.code)
            next = error.userInfo[NSUnderlyingErrorKey] as? NSError
        }
        return fallback ?? (reopening ? .invalidated : .unavailable)
    }
}
