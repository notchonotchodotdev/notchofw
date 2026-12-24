import CoreGraphics
import Foundation
import Observation
import Testing

@testable import NotchoHostKit

/// A `width` × `height` image of RGBA bytes, `rgba` repeated.
private func pixels(_ width: Int, _ height: Int, _ rgba: [UInt8] = [1, 2, 3, 255]) -> CGImage {
    ImageStore.pixels(width: width, height: height, rgba: Data(Array(repeating: rgba, count: width * height).joined()))!
}

@Test func pixelsBecomeAnImageOfTheirSizeRowByRow() throws {
    let image = try #require(ImageStore.pixels(width: 2, height: 1, rgba: Data([255, 0, 0, 255, 0, 0, 255, 128])))
    #expect((image.width, image.height) == (2, 1))
    let bytes = try #require(image.dataProvider?.data as Data?)
    #expect(Array(bytes) == [255, 0, 0, 255, 0, 0, 255, 128], "RGBA, not premultiplied, as the core decodes it")
}

/// The core sends whole images; anything else is refused, never drawn out of bounds.
@Test(arguments: [(0, 1, 0), (1, 0, 0), (2, 2, 15), (2, 2, 17), (-1, -4, 16), (Int.max, 2, 8)])
func pixelsOfTheWrongSizeAreRefused(width: Int, height: Int, bytes: Int) {
    #expect(ImageStore.pixels(width: width, height: height, rgba: Data(count: bytes)) == nil)
}

@MainActor @Test func anImageIsFoundByItsPluginAndSource() {
    let store = ImageStore()
    let image = pixels(1, 1)
    store.put(image, plugin: "p", src: "assets/a.png")
    #expect(store.image(plugin: "p", src: "assets/a.png") === image)
    #expect(store.image(plugin: "q", src: "assets/a.png") == nil, "plugins never see each other's")
    #expect(store.image(plugin: "p", src: "assets/b.png") == nil)
}

@MainActor @Test func aNewerImageForTheSameSourceReplacesTheOlder() {
    let store = ImageStore(budget: 8)
    let newer = pixels(1, 1, [9, 9, 9, 9])
    store.put(pixels(1, 1), plugin: "p", src: "a")
    store.put(newer, plugin: "p", src: "a")
    store.put(pixels(1, 1), plugin: "p", src: "b")
    #expect(store.image(plugin: "p", src: "a") === newer, "the replaced one no longer counts against the budget")
    #expect(store.image(plugin: "p", src: "b") != nil)
}

/// Within the core's budget (spec §10.5, §20): the least recently put or shown goes first, as the
/// core's cache evicts, so the host keeps what the core won't send again.
@MainActor @Test func theStoreKeepsTheCoresBudgetLeastRecentlyUsedFirst() {
    #expect(ImageStore.budget == 24 * 1024 * 1024)
    let store = ImageStore(budget: 12)
    store.put(pixels(1, 1), plugin: "p", src: "a")
    store.put(pixels(1, 1), plugin: "p", src: "b")
    store.put(pixels(1, 1), plugin: "q", src: "c")
    store.shown(plugin: "p", srcs: ["a", "unknown"])
    store.put(pixels(1, 1), plugin: "p", src: "d")
    #expect(store.image(plugin: "p", src: "b") == nil, "b was the least recently used")
    #expect(["a", "d"].allSatisfy { store.image(plugin: "p", src: $0) != nil })
    #expect(store.image(plugin: "q", src: "c") != nil)
    store.put(pixels(2, 1), plugin: "p", src: "e")
    #expect(store.image(plugin: "q", src: "c") == nil)
    #expect(store.image(plugin: "p", src: "a") == nil)
    #expect(store.image(plugin: "p", src: "d") != nil)
}

@MainActor @Test func anImageLargerThanTheWholeBudgetIsNotKept() {
    let store = ImageStore(budget: 4)
    store.put(pixels(1, 1), plugin: "p", src: "a")
    store.put(pixels(2, 1), plugin: "p", src: "a")
    #expect(store.image(plugin: "p", src: "a") == nil, "nor is the older one it replaces drawn")
    store.put(pixels(1, 1), plugin: "p", src: "b")
    #expect(store.image(plugin: "p", src: "b") != nil, "the budget is free again")
}

/// For the core's call when a plugin unloads (NOT-290): an update never shows the old pixels.
@MainActor @Test func forgettingAPluginDropsOnlyItsImagesAndFreesTheirBytes() {
    let store = ImageStore(budget: 8)
    store.put(pixels(1, 1), plugin: "p", src: "a")
    store.put(pixels(1, 1), plugin: "q", src: "a")
    store.forget(plugin: "p")
    #expect(store.image(plugin: "p", src: "a") == nil)
    store.put(pixels(1, 1), plugin: "p", src: "b")
    #expect(store.image(plugin: "q", src: "a") != nil)
    #expect(store.image(plugin: "p", src: "b") != nil)
}

/// Views redraw when an image arrives or goes, not when one is only marked shown.
@MainActor @Test func viewsAreToldWhenImagesChangeOnly() {
    let store = ImageStore()
    final class Count: @unchecked Sendable { var changes = 0 }
    let count = Count()
    func watch() {
        withObservationTracking {
            _ = store.image(plugin: "p", src: "a")
        } onChange: {
            count.changes += 1
        }
    }
    watch()
    store.shown(plugin: "p", srcs: ["a"])
    #expect(count.changes == 0)
    store.put(pixels(1, 1), plugin: "p", src: "a")
    #expect(count.changes == 1)
    watch()
    store.forget(plugin: "p")
    #expect(count.changes == 2)
}
