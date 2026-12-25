import Testing

@testable import NotchoHostKit

@MainActor
private final class Recorded {
    var shown = 0
    var sent: [CoreCommand] = []
    var done = 0
}

@MainActor
private func onboarding() -> (Onboarding, Recorded) {
    let recorded = Recorded()
    let model = Onboarding(
        show: { recorded.shown += 1 }, run: { recorded.sent.append($0) }, done: { recorded.done += 1 })
    return (model, recorded)
}

@MainActor
@Test func theOnboardingShowsWhileTheUserIsNotOnboardedOncePerLaunch() throws {
    let (model, recorded) = onboarding()
    let fresh = try #require(HostSettings(json: "{}"))
    model.reported(fresh)
    model.reported(fresh)
    #expect(recorded.shown == 1, "each report doesn't show it again")
    #expect(recorded.done == 0, "the bundled plugins wait for Got it")
}

@MainActor
@Test func theOnboardingDoesNotShowOnceTheUserWasOnboardedAndIsDoneOnce() throws {
    let (model, recorded) = onboarding()
    let onboarded = try #require(HostSettings(json: #"{"onboarded":true}"#))
    model.reported(onboarded)
    model.reported(onboarded)
    #expect(recorded.shown == 0)
    #expect(recorded.done == 1)
}

@MainActor
@Test func gotItRemembersTheUserWasOnboardedAndIsDoneOnce() throws {
    let (model, recorded) = onboarding()
    model.reported(try #require(HostSettings(json: "{}")))
    model.gotIt()
    model.reported(try #require(HostSettings(json: #"{"onboarded":true}"#)))
    #expect(recorded.sent == [.setSetting(key: "onboarded", value: "true")])
    #expect(recorded.done == 1, "the report that follows Got it isn't a second time")
}
