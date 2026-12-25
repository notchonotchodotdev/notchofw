/// The page dots under the open panel (spec §9.2): one per page, in the core's order, the visible
/// page's current. A click names its page to the core, which shows it if it is still a page.
public struct PageDots: Sendable, Equatable {
    public let pages: [String]
    /// The visible page's place in `pages`.
    public let current: Int

    /// `nil` for a single page or none, and when `page` isn't among `pages`.
    public init?(pages: [String], page: String?) {
        guard pages.count > 1, let current = pages.firstIndex(where: { $0 == page }) else { return nil }
        (self.pages, self.current) = (pages, current)
    }

    /// What clicking dot `index` sends the core.
    public func select(_ index: Int) -> String {
        HostEvents.selectPage(plugin: pages[index])
    }

    /// What VoiceOver reads for dot `index`.
    public func label(_ index: Int) -> String {
        String(localized: "Page \(index + 1) of \(pages.count)", bundle: .module)
    }
}
