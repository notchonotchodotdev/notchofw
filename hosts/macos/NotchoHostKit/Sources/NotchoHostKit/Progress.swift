extension Component.ProgressBar {
    /// How full the bar is, held within 0–1; `nil`: indeterminate (spec §10.5).
    public var fraction: Double? { value.map(clampedToUnit) }
}

extension Component.ProgressRing {
    /// How full the ring is, held within 0–1; `nil`: indeterminate (spec §10.5).
    public var fraction: Double? { value.map(clampedToUnit) }

    /// The share of the ring its arc covers: an indeterminate ring shows a spinning quarter, as the
    /// simulator does.
    public var arc: Double { fraction ?? 0.25 }
}

private func clampedToUnit(_ value: Double) -> Double {
    min(max(value, 0), 1)
}
