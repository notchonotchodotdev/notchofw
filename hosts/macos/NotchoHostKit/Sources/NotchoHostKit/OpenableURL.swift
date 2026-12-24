import Foundation

/// The URLs the URL opener opens: `https:` and `mailto:` only. The core checked each one already
/// (spec §13.1); the host checks the scheme again, as defence in depth.
public enum OpenableURL {
    public static func parse(_ string: String) -> URL? {
        guard let url = URL(string: string) else { return nil }
        switch url.scheme?.lowercased() {
        case "https": return url.host?.isEmpty == false ? url : nil
        case "mailto": return url
        default: return nil
        }
    }
}
