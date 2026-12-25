import Testing

@testable import NotchoHostKit

@MainActor
private func onboarding() -> (Onboarding, () -> Int, () -> [CoreCommand]) {
    var shown = 0
    var sent: [CoreCommand] = []
    let model = Onboarding(show: { shown += 1 }, run: { sent.append($0) })
    return (model, { shown }, { sent })
}

@MainActor
@Test func theOnboardingShowsWhileTheUserIsNotOnboardedOncePerLaunch() throws {
    let (model, shown, _) = onboarding()
    let fresh = try #require(HostSettings(json: "{}"))
    model.reported(fresh)
    model.reported(fresh)
    #expect(shown() == 1, "each report doesn't show it again")
}

@MainActor
@Test func theOnboardingDoesNotShowOnceTheUserWasOnboarded() throws {
    let (model, shown, _) = onboarding()
    model.reported(try #require(HostSettings(json: #"{"onboarded":true}"#)))
    #expect(shown() == 0)
}

@MainActor
@Test func gotItRemembersTheUserWasOnboarded() {
    let (model, _, sent) = onboarding()
    model.gotIt()
    #expect(sent() == [.setSetting(key: "onboarded", value: "true")])
}
