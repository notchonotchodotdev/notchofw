//! The curated icons (spec §10.5) as Windows draws them: glyphs of Segoe Fluent Icons, the
//! Windows 11 icon font (ADR 0025), by the code points Microsoft Learn lists. Where the font has no
//! glyph for an icon, the closest one stands in, marked so.

/// Each icon's glyph, sorted by name.
const GLYPHS: [(&str, char); 125] = [
    ("activity", '\u{E95E}'),         // Health, the closest
    ("alarm", '\u{F4BD}'),            // Snooze, the closest
    ("alert", '\u{F736}'),            // WarningSolid
    ("alert-circle", '\u{F13C}'),     // StatusCircleExclamation
    ("arrow-down", '\u{E74B}'),       // Down
    ("arrow-left", '\u{E72B}'),       // Back
    ("arrow-right", '\u{E72A}'),      // Forward
    ("arrow-up", '\u{E74A}'),         // Up
    ("at-sign", '\u{E715}'),          // Mail, the closest
    ("bar-chart", '\u{E9D2}'),        // AreaChart, the closest
    ("battery", '\u{E83F}'),          // Battery10
    ("battery-charging", '\u{EA93}'), // BatteryCharging10
    ("battery-low", '\u{E852}'),      // Battery2
    ("bell", '\u{EA8F}'),             // Ringer
    ("bell-off", '\u{E7ED}'),         // RingerSilent
    ("bluetooth", '\u{E702}'),        // Bluetooth
    ("bookmark", '\u{E8A4}'),         // Bookmarks
    ("calendar", '\u{E787}'),         // Calendar
    ("camera", '\u{E722}'),           // Camera
    ("cart", '\u{E7BF}'),             // ShoppingCart
    ("check", '\u{E73E}'),            // CheckMark
    ("check-circle", '\u{F13E}'),     // StatusCircleCheckmark
    ("chevron-down", '\u{E70D}'),     // ChevronDown
    ("chevron-left", '\u{E76B}'),     // ChevronLeft
    ("chevron-right", '\u{E76C}'),    // ChevronRight
    ("chevron-up", '\u{E70E}'),       // ChevronUp
    ("circle", '\u{EA3A}'),           // CircleRing
    ("circle-filled", '\u{EA3B}'),    // CircleFill
    ("clipboard", '\u{E77F}'),        // Paste
    ("clock", '\u{E917}'),            // Clock
    ("cloud", '\u{E753}'),            // Cloud
    ("cloud-lightning", '\u{E945}'),  // LightningBolt, the closest
    ("cloud-rain", '\u{EB42}'),       // Drop, the closest
    ("cloud-snow", '\u{E9CA}'),       // Frigid, the closest
    ("code", '\u{E943}'),             // Code
    ("coffee", '\u{EC32}'),           // Cafe
    ("copy", '\u{E8C8}'),             // Copy
    ("cpu", '\u{EEA1}'),              // CPU
    ("dollar", '\u{E8C7}'),           // PaymentCard, the closest
    ("download", '\u{E896}'),         // Download
    ("droplet", '\u{EB42}'),          // Drop
    ("edit", '\u{E70F}'),             // Edit
    ("external-link", '\u{E8A7}'),    // OpenInNewWindow
    ("eye", '\u{E890}'),              // View
    ("eye-off", '\u{ED1A}'),          // Hide
    ("fast-forward", '\u{EB9D}'),     // FastForward
    ("file", '\u{E8A5}'),             // Document
    ("filter", '\u{E71C}'),           // Filter
    ("flag", '\u{E7C1}'),             // Flag
    ("flame", '\u{ECAD}'),            // Calories, the closest
    ("folder", '\u{E8D5}'),           // FolderFill
    ("gift", '\u{F133}'),             // GiftboxOpen
    ("git-branch", '\u{F003}'),       // Relationship, the closest
    ("globe", '\u{E774}'),            // Globe
    ("hard-drive", '\u{EDA2}'),       // HardDrive
    ("headphones", '\u{E7F6}'),       // Headphone
    ("heart", '\u{EB52}'),            // HeartFill
    ("help", '\u{E897}'),             // Help
    ("home", '\u{EA8A}'),             // HomeSolid
    ("hourglass", '\u{E9F5}'),        // Processing, the closest
    ("image", '\u{E8B9}'),            // Picture
    ("info", '\u{E946}'),             // Info
    ("key", '\u{E9A8}'),              // PasswordKeyShow, the closest
    ("keyboard", '\u{E92E}'),         // KeyboardStandard
    ("laptop", '\u{E7F8}'),           // DeviceLaptopNoPic
    ("link", '\u{E71B}'),             // Link
    ("lock", '\u{E72E}'),             // Lock
    ("mail", '\u{E8A8}'),             // MailFill
    ("map-pin", '\u{E707}'),          // MapPin
    ("menu", '\u{E700}'),             // GlobalNavButton
    ("message", '\u{E8BD}'),          // Message
    ("mic", '\u{E720}'),              // Microphone
    ("mic-off", '\u{EC54}'),          // MicOff
    ("minus", '\u{E738}'),            // Remove
    ("monitor", '\u{E7F4}'),          // TVMonitor
    ("moon", '\u{E708}'),             // QuietHours, the closest
    ("more-horizontal", '\u{E712}'),  // More
    ("mouse", '\u{E962}'),            // Mouse
    ("music", '\u{EC4F}'),            // MusicNote
    ("navigation", '\u{E81D}'),       // Location
    ("pause", '\u{E769}'),            // Pause
    ("phone", '\u{E717}'),            // Phone
    ("phone-off", '\u{E778}'),        // HangUp
    ("pin", '\u{E841}'),              // PinFill
    ("play", '\u{F5B0}'),             // PlaySolid
    ("plus", '\u{E710}'),             // Add
    ("power", '\u{E7E8}'),            // PowerButton
    ("radio", '\u{E93E}'),            // Streaming, the closest
    ("refresh", '\u{E72C}'),          // Refresh
    ("repeat", '\u{E8EE}'),           // RepeatAll
    ("rewind", '\u{EB9E}'),           // Rewind
    ("search", '\u{E721}'),           // Search
    ("send", '\u{E725}'),             // SendFill
    ("settings", '\u{E713}'),         // Settings
    ("share", '\u{E72D}'),            // Share
    ("shield", '\u{EA18}'),           // Shield
    ("shuffle", '\u{E8B1}'),          // Shuffle
    ("skip-back", '\u{E892}'),        // Previous
    ("skip-forward", '\u{E893}'),     // Next
    ("sliders", '\u{E9E9}'),          // Equalizer, the closest
    ("star", '\u{E735}'),             // FavoriteStarFill
    ("stop", '\u{EE95}'),             // StopSolid
    ("stopwatch", '\u{E916}'),        // Stopwatch
    ("sun", '\u{E706}'),              // Brightness
    ("terminal", '\u{E756}'),         // CommandPrompt
    ("thermometer", '\u{E957}'),      // Sensor, the closest
    ("timer", '\u{E917}'),            // Clock, the closest
    ("trash", '\u{E74D}'),            // Delete
    ("trending-down", '\u{EB0F}'),    // StockDown
    ("trending-up", '\u{EB11}'),      // StockUp
    ("umbrella", '\u{EB42}'),         // Drop, the closest
    ("unlock", '\u{E785}'),           // Unlock
    ("upload", '\u{E898}'),           // Upload
    ("user", '\u{E77B}'),             // Contact
    ("users", '\u{E716}'),            // People
    ("video", '\u{EA0C}'),            // VideoSolid
    ("volume", '\u{E995}'),           // Volume3
    ("volume-low", '\u{E993}'),       // Volume1
    ("volume-off", '\u{E74F}'),       // Mute
    ("wifi", '\u{E701}'),             // Wifi
    ("wifi-off", '\u{EB5A}'),         // WifiError0, the closest
    ("wind", '\u{EBE6}'),             // WindDirection, the closest
    ("x", '\u{E711}'),                // Cancel
    ("x-circle", '\u{F13D}'),         // StatusCircleErrorX
    ("zap", '\u{E945}'),              // LightningBolt
];

/// The font the glyphs are in.
pub const FONT: &str = "Segoe Fluent Icons";

/// `name`'s glyph; `None` for a name the curated set doesn't have.
pub fn glyph(name: &str) -> Option<char> {
    GLYPHS
        .binary_search_by(|(n, _)| n.cmp(&name))
        .ok()
        .map(|i| GLYPHS[i].1)
}
