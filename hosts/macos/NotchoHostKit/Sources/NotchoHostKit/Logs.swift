import Foundation

/// The app's log folder, which the core's rotating log file is written in (spec §14.1).
public enum Logs {
    /// The current file; the core moves full ones aside as `notcho.1.log`, `notcho.2.log`.
    static let fileName = "notcho.log"

    /// Where Reveal Logs takes the user (spec §15.6).
    public enum Reveal: Equatable, Sendable {
        /// The log file, selected in Finder.
        case file(URL)
        /// Console, which has the system log, while there is no log file (a folder that can't be
        /// written has none).
        case console
    }

    public static func reveal(in folder: URL, exists: (String) -> Bool) -> Reveal {
        let file = folder.appendingPathComponent(fileName)
        return exists(file.path) ? .file(file) : .console
    }
}
