//! The tune: everything that would be stored on the engine computer.

use crate::lang::{tr, trf};
use serde::{Deserialize, Serialize};

pub const N: usize = 16;

pub const RPM_BINS: [f32; N] = [
    500., 800., 1100., 1400., 1700., 2000., 2400., 2800., 3200., 3600., 4100., 4600., 5100., 5700., 6300., 7000.,
];
pub const LOAD_BINS: [f32; N] = [
    20., 26., 32., 38., 44., 50., 56., 62., 68., 74., 80., 85., 90., 94., 98., 102.,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum TableId {
    Ve,
    Spark,
    Afr,
}

impl TableId {
    pub fn title(self) -> &'static str {
        match self {
            TableId::Ve => "Fuel (VE) table",
            TableId::Spark => "Ignition advance table",
            TableId::Afr => "Target air/fuel ratio table",
        }
    }
    pub fn spec(self) -> crate::table::Spec {
        let (lo, hi) = self.limits();
        crate::table::Spec { lo, hi, step: self.step(), decimals: self.decimals() }
    }
    pub fn units(self) -> &'static str {
        match self {
            TableId::Ve => "VE %",
            TableId::Spark => "deg BTDC",
            TableId::Afr => "AFR",
        }
    }
    pub fn decimals(self) -> usize {
        match self {
            TableId::Ve => 0,
            TableId::Spark => 1,
            TableId::Afr => 1,
        }
    }
    pub fn step(self) -> f32 {
        match self {
            TableId::Ve => 1.0,
            TableId::Spark => 0.1,
            TableId::Afr => 0.1,
        }
    }
    pub fn limits(self) -> (f32, f32) {
        match self {
            TableId::Ve => (0., 200.),
            TableId::Spark => (-10., 55.),
            TableId::Afr => (9., 20.),
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    /// Row-major, row 0 is the lowest load.
    pub z: Vec<f32>,
}

/// Position of `v` on an axis: lower index and fraction towards the next one.
pub fn axis_pos(bins: &[f32], v: f32) -> (usize, f32) {
    let last = bins.len() - 1;
    if v <= bins[0] {
        return (0, 0.0);
    }
    if v >= bins[last] {
        return (last - 1, 1.0);
    }
    let mut i = 0;
    while v > bins[i + 1] {
        i += 1;
    }
    (i, (v - bins[i]) / (bins[i + 1] - bins[i]))
}

impl Table {
    pub fn from_fn(f: impl Fn(f32, f32) -> f32) -> Self {
        let mut z = Vec::with_capacity(N * N);
        for &load in &LOAD_BINS {
            for &rpm in &RPM_BINS {
                z.push(f(rpm, load));
            }
        }
        Table { x: RPM_BINS.to_vec(), y: LOAD_BINS.to_vec(), z }
    }

    pub fn nx(&self) -> usize {
        self.x.len()
    }
    pub fn ny(&self) -> usize {
        self.y.len()
    }
    pub fn get(&self, col: usize, row: usize) -> f32 {
        self.z[row * self.nx() + col]
    }
    pub fn set(&mut self, col: usize, row: usize, v: f32) {
        let i = row * self.nx() + col;
        self.z[i] = v;
    }

    /// The four cells used at this operating point, with their weights.
    pub fn weights(&self, rpm: f32, load: f32) -> [(usize, usize, f32); 4] {
        let (c, fx) = axis_pos(&self.x, rpm);
        let (r, fy) = axis_pos(&self.y, load);
        [
            (c, r, (1. - fx) * (1. - fy)),
            (c + 1, r, fx * (1. - fy)),
            (c, r + 1, (1. - fx) * fy),
            (c + 1, r + 1, fx * fy),
        ]
    }

    pub fn lookup(&self, rpm: f32, load: f32) -> f32 {
        self.weights(rpm, load).iter().map(|&(c, r, w)| self.get(c, r) * w).sum()
    }

    pub fn range(&self) -> (f32, f32) {
        let lo = self.z.iter().copied().fold(f32::MAX, f32::min);
        let hi = self.z.iter().copied().fold(f32::MIN, f32::max);
        (lo, hi)
    }

    fn valid(&self) -> bool {
        self.x.len() == N
            && self.y.len() == N
            && self.z.len() == N * N
            && self.x.windows(2).all(|w| w[0] < w[1])
            && self.y.windows(2).all(|w| w[0] < w[1])
            && self.z.iter().all(|v| v.is_finite())
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
}

impl Curve {
    pub fn lookup(&self, v: f32) -> f32 {
        let (i, f) = axis_pos(&self.x, v);
        self.y[i] + (self.y[i + 1] - self.y[i]) * f
    }
    fn valid(&self) -> bool {
        self.x.len() >= 2
            && self.x.len() == self.y.len()
            && self.x.windows(2).all(|w| w[0] < w[1])
            && self.y.iter().all(|v| v.is_finite())
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub cylinders: u32,
    pub displacement_cc: f32,
    pub injector_cc_min: f32,
    pub stoich: f32,
    pub req_fuel_ms: f32,
    pub squirts: u32,
    pub deadtime_ms: f32,
    pub redline_rpm: f32,
    pub rev_limit_rpm: f32,
    pub soft_limit_rpm: f32,
    pub soft_limit_retard: f32,
    pub ego_enabled: bool,
    pub ego_authority_pct: f32,
    pub ego_min_clt: f32,
    pub fan_on_c: f32,
    pub fan_off_c: f32,
    pub accel_enrich_pct: f32,
    pub accel_threshold: f32,
}

impl Settings {
    /// Injector open time needed to fill one cylinder at 100 % VE and 100 kPa.
    pub fn calculated_req_fuel(&self) -> f32 {
        let air_g = self.displacement_cc / self.cylinders.max(1) as f32 * 0.001204;
        let fuel_g = air_g / self.stoich;
        let flow_g_s = self.injector_cc_min.max(1.0) * 0.745 / 60.0;
        fuel_g / flow_g_s * 1000.0 / self.squirts.max(1) as f32
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Tune {
    pub name: String,
    pub ve: Table,
    pub spark: Table,
    pub afr: Table,
    pub settings: Settings,
    /// Coolant °C to fuel %.
    pub warmup: Curve,
    /// Coolant °C to injector ms while cranking.
    pub cranking: Curve,
    /// Coolant °C to idle target rpm.
    pub idle: Curve,
}

impl Default for Tune {
    fn default() -> Self {
        // A rough first guess for a 2.0 litre engine: deliberately a bit off, so
        // that auto-tune has something to correct.
        let ve = Table::from_fn(|rpm, load| {
            let peak = 1.0 - ((rpm - 4300.) / 6500.).powi(2);
            (30. + 55. * peak * (0.45 + 0.55 * (load / 100.).sqrt())).round()
        });
        let spark = Table::from_fn(|rpm, load| {
            let by_rpm = 10. + 24. * ((rpm - 500.) / 3000.).clamp(0., 1.);
            let by_load = 12. * ((100. - load) / 70.).clamp(0., 1.) - 6. * ((load - 70.) / 30.).clamp(0., 1.);
            ((by_rpm + by_load) * 2.).round() / 2.
        });
        let afr = Table::from_fn(|rpm, load| {
            let mut t = if load < 70. { 14.7 } else { 14.7 - (load - 70.) / 30. * 2.0 };
            if rpm > 4500. && load > 55. {
                t -= ((rpm - 4500.) / 2500.).min(1.) * 0.4;
            }
            (t.max(12.5) * 10.).round() / 10.
        });
        let mut settings = Settings {
            cylinders: 4,
            displacement_cc: 1998.,
            injector_cc_min: 460.,
            stoich: 14.7,
            req_fuel_ms: 0.0,
            squirts: 2,
            deadtime_ms: 1.0,
            redline_rpm: 6500.,
            rev_limit_rpm: 6800.,
            soft_limit_rpm: 6600.,
            soft_limit_retard: 10.,
            ego_enabled: true,
            ego_authority_pct: 10.,
            ego_min_clt: 65.,
            fan_on_c: 93.,
            fan_off_c: 88.,
            accel_enrich_pct: 25.,
            accel_threshold: 40.,
        };
        settings.req_fuel_ms = (settings.calculated_req_fuel() * 10.).round() / 10.;
        Tune {
            name: "Untitled tune".into(),
            ve,
            spark,
            afr,
            settings,
            warmup: Curve {
                x: vec![-40., -20., 0., 15., 30., 45., 60., 75.],
                y: vec![180., 160., 142., 130., 120., 112., 105., 100.],
            },
            cranking: Curve { x: vec![-40., -10., 20., 50., 80.], y: vec![18., 12., 7., 4.5, 3.5] },
            idle: Curve { x: vec![-20., 0., 30., 60., 80.], y: vec![1500., 1350., 1100., 900., 850.] },
        }
    }
}

impl Tune {
    pub fn table(&self, id: TableId) -> &Table {
        match id {
            TableId::Ve => &self.ve,
            TableId::Spark => &self.spark,
            TableId::Afr => &self.afr,
        }
    }
    pub fn table_mut(&mut self, id: TableId) -> &mut Table {
        match id {
            TableId::Ve => &mut self.ve,
            TableId::Spark => &mut self.spark,
            TableId::Afr => &mut self.afr,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a tune is always serialisable")
    }

    pub fn from_json(s: &str) -> Result<Tune, String> {
        let t: Tune = serde_json::from_str(s).map_err(|e| trf("This is not a tune file ({}).", &[&e]))?;
        if t.ve.valid() && t.spark.valid() && t.afr.valid() && t.warmup.valid() && t.cranking.valid() && t.idle.valid() {
            Ok(t)
        } else {
            Err(tr("The tune file is damaged: a table or curve has the wrong shape.").into())
        }
    }
}
