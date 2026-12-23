//! Required fuel, as the original's calculator and engine panel work it out
//! (see MECHANICS.md).

/// Injector open time for a full cylinder at 100 % VE, in milliseconds, for one
/// injection per engine cycle.
pub fn required_fuel(displacement_cc: f64, cylinders: f64, injector_cc_min: f64, afr: f64) -> Option<f64> {
    if displacement_cc <= 0.0 || cylinders <= 0.0 || injector_cc_min <= 0.0 || afr <= 0.0 {
        return None;
    }
    let cubic_inches = displacement_cc / 16.38706;
    let pounds_per_hour = injector_cc_min / 10.5;
    Some(36_000_000.0 * cubic_inches * 4.27793e-5 / (cylinders * afr * pounds_per_hour) / 10.0)
}

/// What the engine computer stores, from the figure shown to the person.
/// `alternate` is 0 for simultaneous and 1 for alternating injection.
pub fn stored(shown: f64, alternate: f64, divider: f64, injectors: f64) -> Option<f64> {
    (injectors > 0.0).then(|| shown * (alternate + 1.0) * divider / injectors)
}

/// The figure shown to the person, from the stored one.
pub fn shown(stored: f64, alternate: f64, divider: f64, injectors: f64) -> Option<f64> {
    let parts = (alternate + 1.0) * divider;
    (parts > 0.0).then(|| stored * injectors / parts)
}

/// Why this number of squirts per cycle does not suit the engine, if it does not.
pub fn squirt_problem(cylinders: u32, squirts: u32, alternate: bool) -> Option<&'static str> {
    if squirts == 0 || cylinders % squirts != 0 {
        Some("Cylinders divided by squirts per cycle must be a whole number.")
    } else if alternate && squirts % 2 != 0 {
        Some("With alternating injection, squirts per cycle must be even.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_calculator() {
        // 350 cubic inches, 8 cylinders, 30 lb/hr injectors at 14.7.
        let v = required_fuel(350.0 * 16.38706, 8.0, 315.0, 14.7).unwrap();
        assert!((v - 15.278).abs() < 0.001, "{v}");
        let s = stored(v, 1.0, 4.0, 8.0).unwrap();
        assert!((shown(s, 1.0, 4.0, 8.0).unwrap() - v).abs() < 1e-9);
        assert!(squirt_problem(8, 3, false).is_some());
        assert!(squirt_problem(8, 1, true).is_some());
        assert!(squirt_problem(8, 2, true).is_none());
    }
}
