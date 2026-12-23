//! The live values the engine computer reports.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ch {
    Rpm,
    Map,
    Tps,
    Afr,
    AfrTarget,
    Clt,
    Iat,
    Advance,
    Pw,
    Duty,
    Batt,
    Ve,
    Ego,
    Warmup,
    Accel,
    Dwell,
}

pub const COUNT: usize = 16;

pub const ALL: [Ch; COUNT] = [
    Ch::Rpm,
    Ch::Map,
    Ch::Tps,
    Ch::Afr,
    Ch::AfrTarget,
    Ch::Clt,
    Ch::Iat,
    Ch::Advance,
    Ch::Pw,
    Ch::Duty,
    Ch::Batt,
    Ch::Ve,
    Ch::Ego,
    Ch::Warmup,
    Ch::Accel,
    Ch::Dwell,
];

pub struct Spec {
    pub name: &'static str,
    pub short: &'static str,
    pub units: &'static str,
    pub min: f32,
    pub max: f32,
    pub decimals: usize,
    /// Low danger, low warning, high warning, high danger.
    pub zones: [f32; 4],
}

impl Ch {
    /// Ranges and zones follow the gauge list of the original's MS2/Extra
    /// definition file where it fixes them; see MECHANICS.md.
    pub fn spec(self) -> Spec {
        const NONE: [f32; 4] = [f32::MIN, f32::MIN, f32::MAX, f32::MAX];
        const DUTY: [f32; 4] = [f32::MIN, f32::MIN, 85., 90.];
        let s = |name, short, units, min, max, decimals, zones| Spec { name, short, units, min, max, decimals, zones };
        match self {
            Ch::Rpm => s("Engine speed", "RPM", "rpm", 0., 8000., 0, [300., 600., 6000., 6500.]),
            Ch::Map => s("Manifold pressure", "MAP", "kPa", 0., 120., 0, [0., 20., f32::MAX, f32::MAX]),
            Ch::Tps => s("Throttle position", "TPS", "%", 0., 100., 0, [-1., 1., 90., 100.]),
            Ch::Afr => s("Air/fuel ratio", "AFR", "", 10., 19.4, 2, [12., 13., 15., 16.]),
            Ch::AfrTarget => s("AFR target", "AFR TGT", "", 10., 19.4, 2, NONE),
            Ch::Clt => s("Coolant temp", "COOLANT", "°C", -40., 130., 0, [f32::MIN, f32::MIN, 95., 105.]),
            Ch::Iat => s("Intake air temp", "INTAKE", "°C", -40., 110., 0, [-15., 0., 95., 100.]),
            Ch::Advance => s("Ignition advance", "ADVANCE", "deg", 0., 50., 1, NONE),
            Ch::Pw => s("Pulse width", "PW", "ms", 0., 25.5, 3, [1.0, 1.2, 20., 25.]),
            Ch::Duty => s("Injector duty", "DUTY", "%", 0., 100., 1, DUTY),
            Ch::Batt => s("Battery", "BATTERY", "V", 7., 21., 2, [8., 9., 15., 16.]),
            Ch::Ve => s("VE in use", "VE", "%", 0., 120., 0, NONE),
            Ch::Ego => s("O2 correction", "O2 CORR", "%", 50., 150., 1, [90., 99., 101., 110.]),
            Ch::Warmup => s("Warmup enrichment", "WARMUP", "%", 100., 150., 0, [f32::MIN, f32::MIN, 101., 105.]),
            Ch::Accel => s("Accel enrichment", "ACCEL", "%", 50., 150., 0, NONE),
            Ch::Dwell => s("Dwell", "DWELL", "ms", 0., 10., 1, [0.5, 1.0, 6.0, 8.0]),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Sample(pub [f32; COUNT]);

impl Default for Sample {
    fn default() -> Self {
        Sample([0.0; COUNT])
    }
}

impl Sample {
    pub fn get(&self, c: Ch) -> f32 {
        self.0[c as usize]
    }
    pub fn set(&mut self, c: Ch, v: f32) {
        self.0[c as usize] = v;
    }
}
