import Testing

@testable import NotchoHostKit

/// The page dots (spec §9.2): one per page, the visible one current; none for a single page.
@Test func pageDotsMarkTheVisiblePage() throws {
    let dots = try #require(PageDots(pages: ["a", "b", "c"], page: "b"))
    #expect(dots.pages == ["a", "b", "c"])
    #expect(dots.current == 1)
}

@Test(arguments: [
    (["a"], "a"),
    ([], nil),
    (["a", "b"], nil),
    // A page the list no longer has, as a frame from an older core says none.
    (["a", "b"], "gone"),
])
func noDotsWithoutAPageAmongTwoOrMore(pages: [String], page: String?) {
    #expect(PageDots(pages: pages, page: page) == nil)
}

@Test func aDotNamesItsPageToTheCore() throws {
    let dots = try #require(PageDots(pages: ["a", "b"], page: "a"))
    #expect(dots.select(1) == HostEvents.selectPage(plugin: "b"))
    // The visible page's dot too: the core changes nothing for it.
    #expect(dots.select(0) == HostEvents.selectPage(plugin: "a"))
}

@Test func eachDotIsLabelledWithItsPlace() throws {
    let dots = try #require(PageDots(pages: ["a", "b"], page: "a"))
    #expect([dots.label(0), dots.label(1)] == ["Page 1 of 2", "Page 2 of 2"])
}
