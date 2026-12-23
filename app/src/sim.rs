//! A practice engine that behaves according to the tune, so the whole app can be
//! used without any hardware.

use crate::channels::{Ch, Sample};
use crate::tune::Tune;

/// The real engine under the bonnet. It never changes, whatever the tune says.
const TRUE_DISPLACEMENT: f32 = 1998.;
const TRUE_INJECTOR: f32 = 460.;
const TRUE_DEADTIME: f32 = 1.0;

fn true_ve(rpm: f32, load: f32) -> f32 {
    let peak = 1.0 - ((rpm - 4600.) / 6000.).powi(2);
    let ripple = 4.0 * (rpm / 750.).sin() + 3.0 * (load / 17.).cos();
    (28. + 60. * peak * (0.4 + 0.6 * (load / 100.).sqrt()) + ripple).clamp(25., 105.)
}

#[derive(Default)]
pub struct Flags {
    pub running: bool,
    pub cranking: bool,
    pub warmup: bool,
    pub accel: bool,
    pub rev_limit: bool,
    pub fan: bool,
    pub knock: bool,
    pub closed_loop: bool,
    /// The load the engine computer says it is looking its fuel table up with,
    /// if it reports that.
    pub table_load: Option<f32>,
    /// The same for its target mixture table.
    pub target_load: Option<f32>,
    /// The measured mixture as gasoline AFR (lambda × 14.7), the scale rusEFI's
    /// target table is written in.
    pub gasoline_afr: Option<f32>,
    /// How far the throttle has just moved, as the engine computer reports it.
    pub tps_change: Option<f32>,
    /// Which of a rusEFI definition's indicator lights could be worked out, and
    /// which of those are lit; bit `i` is its `i`th indicator.
    pub lamps_known: u128,
    pub lamps_lit: u128,
}

pub struct Sim {
    /// Ignition key.
    pub key_on: bool,
    /// The throttle pedal follows a scripted drive instead of the slider.
    pub auto_drive: bool,
    pub pedal: f32,
    pub flags: Flags,
    pub now: Sample,

    rpm: f32,
    tps: f32,
    map: f32,
    clt: f32,
    iat: f32,
    afr: f32,
    ego: f32,
    accel: f32,
    idle_air: f32,
    crank_time: f32,
    time: f32,
    drive_target: f32,
    drive_timer: f32,
    hill: f32,
    hill_target: f32,
    rng: u32,
}

impl Default for Sim {
    fn default() -> Self {
        Sim {
            key_on: true,
            auto_drive: true,
            pedal: 0.0,
            flags: Flags { running: true, ..Default::default() },
            now: Sample::default(),
            rpm: 900.,
            tps: 0.,
            map: 35.,
            clt: 68.,
            iat: 24.,
            afr: 14.7,
            ego: 100.,
            accel: 100.,
            idle_air: 0.018,
            crank_time: 0.,
            time: 0.,
            drive_target: 18.,
            drive_timer: 2.0,
            hill: 1.0,
            hill_target: 1.0,
            rng: 0x2545F491,
        }
    }
}

fn approach(cur: f32, target: f32, dt: f32, tau: f32) -> f32 {
    cur + (target - cur) * (1.0 - (-dt / tau).exp())
}

impl Sim {
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng % 10_000) as f32 / 10_000.
    }

    pub fn set_key(&mut self, on: bool) {
        if on && !self.key_on {
            self.crank_time = 1.4;
        }
        self.key_on = on;
    }

    fn drive(&mut self, dt: f32) {
        self.drive_timer -= dt;
        if self.drive_timer <= 0.0 {
            let pick = self.rand();
            self.drive_target = if pick < 0.15 {
                0.0
            } else if pick < 0.85 {
                8. + self.rand() * 40.
            } else {
                60. + self.rand() * 40.
            };
            self.drive_timer = 1.5 + self.rand() * 4.0;
            self.hill_target = 0.6 + self.rand() * 1.6;
        }
        self.pedal = approach(self.pedal, self.drive_target, dt, 0.35);
    }

    pub fn step(&mut self, dt: f32, tune: &Tune) {
        let s = &tune.settings;
        self.time += dt;
        if self.auto_drive {
            self.drive(dt);
        } else {
            self.hill_target = 1.0;
        }
        self.hill = approach(self.hill, self.hill_target, dt, 1.5);

        let old_tps = self.tps;
        self.tps = approach(self.tps, self.pedal.clamp(0., 100.), dt, 0.06);
        let tps_dot = (self.tps - old_tps) / dt.max(1e-3);

        let cranking = self.key_on && self.crank_time > 0.0;
        self.crank_time = (self.crank_time - dt).max(0.0);
        let running = self.key_on && !cranking;

        let ambient = 22.0;
        let fan = self.key_on && (self.clt >= s.fan_on_c || (self.flags.fan && self.clt > s.fan_off_c));
        if running {
            let heat = 0.35 + 0.9 * (self.map / 100.) * (self.rpm / 6000.);
            let cooling = if self.clt > 85. { (self.clt - 85.) * 0.05 } else { 0.0 } + if fan { 0.9 } else { 0.0 };
            self.clt += (heat - cooling) * dt;
        } else {
            self.clt = approach(self.clt, ambient, dt, 300.);
        }
        self.iat = approach(self.iat, ambient + 6. + (self.clt - ambient) * 0.12 - self.rpm / 1500., dt, 8.);

        // Manifold pressure from how open the throttle is and how fast the engine pumps.
        let area = self.idle_air + (self.tps / 100.).powi(2) * 5.0;
        let map_target = if self.key_on && self.rpm > 50. {
            (101. * area / (area + self.rpm * 4.0e-5)).clamp(18., 101.)
        } else {
            101.
        };
        self.map = approach(self.map, map_target, dt, 0.12);

        // Warmup need of the real engine versus what the tune adds.
        let cold_need = 1.0 + ((75. - self.clt) / 75.).clamp(0., 1.5) * 0.42;
        let warmup_pct = tune.warmup.lookup(self.clt);

        if tps_dot > s.accel_threshold && running {
            self.accel = self.accel.max(100. + s.accel_enrich_pct * (tps_dot / 200.).min(1.0));
        }
        self.accel = approach(self.accel, 100., dt, 0.3);
        let accel_active = self.accel > 102.;
        // Opening the throttle briefly leans the mixture unless fuel is added.
        let accel_need = 1.0 + (tps_dot / 200.).clamp(0., 1.) * 0.2;

        let target = tune.afr.lookup(self.rpm, self.map);
        let ve = tune.ve.lookup(self.rpm, self.map);
        let overrun = self.tps < 1.0 && self.rpm > 1700.;
        let hard_cut = self.rpm >= s.rev_limit_rpm;

        let pw = if cranking {
            tune.cranking.lookup(self.clt)
        } else if running && !hard_cut && !overrun {
            s.req_fuel_ms * (self.map / 100.) * (ve / 100.) * (s.stoich / target)
                * (warmup_pct / 100.)
                * (self.accel / 100.)
                * (self.ego / 100.)
                + s.deadtime_ms
        } else {
            0.0
        };

        // Resulting mixture.
        let true_req = {
            let mut t = s.clone();
            t.displacement_cc = TRUE_DISPLACEMENT;
            t.injector_cc_min = TRUE_INJECTOR;
            t.cylinders = 4;
            t.stoich = 14.7;
            t.squirts = 1;
            t.calculated_req_fuel()
        };
        let need = true_req * (self.map / 100.) * (true_ve(self.rpm, self.map) / 100.) * cold_need * accel_need;
        let delivered = (pw - TRUE_DEADTIME).max(0.0) * s.squirts as f32;
        let afr_now = if running && delivered > 0.01 { (14.7 * need / delivered).clamp(8., 22.) } else { 20.0 };
        let noise = (self.rand() - 0.5) * 0.12;
        self.afr = approach(self.afr, afr_now + noise, dt, 0.12);

        let closed_loop = running && s.ego_enabled && self.clt >= s.ego_min_clt && !accel_active && !overrun && self.map < 75.;
        if closed_loop {
            let lim = s.ego_authority_pct;
            self.ego = (self.ego + (self.afr - target).clamp(-1.5, 1.5) * 3.0 * dt).clamp(100. - lim, 100. + lim);
        } else {
            self.ego = approach(self.ego, 100., dt, 0.5);
        }

        // Ignition, soft limiter and knock.
        let mut advance = tune.spark.lookup(self.rpm, self.map);
        let soft = self.rpm >= s.soft_limit_rpm;
        if soft {
            advance -= s.soft_limit_retard;
        }
        if cranking {
            advance = 10.0;
        }
        if !self.key_on {
            advance = 0.0;
        }
        let knock_limit = 24. + (self.rpm / 7000.) * 14. + (100. - self.map).max(0.) * 0.3;
        let knock = running && self.map > 60. && advance > knock_limit;

        // Crankshaft speed.
        if cranking {
            self.rpm = approach(self.rpm, 230. + (self.time * 30.).sin() * 25., dt, 0.1);
        } else if running {
            let mixture = (1.0 - ((self.afr - 13.2) / 6.0).powi(2)).clamp(0.0, 1.0);
            let best = 16. + (self.rpm / 7000.) * 18. + (100. - self.map).max(0.) * 0.2;
            let timing = (1.0 - ((advance - best) / 50.).powi(2)).clamp(0.3, 1.0);
            let fired = if delivered > 0.01 { 1.0 } else { 0.0 };
            let torque = (self.map - 25.) * true_ve(self.rpm, self.map) / 100. * mixture * timing * fired;
            let r = self.rpm / 1000.;
            let load = 4.0 + (2.0 * r + 1.2 * r * r) * self.hill.max(0.6);
            self.rpm += (torque - load) * 55. * dt;

            // Idle air valve holds the target when the pedal is up.
            let idle_target = tune.idle.lookup(self.clt);
            if self.tps < 2.0 && self.rpm < idle_target + 700. {
                self.idle_air = (self.idle_air + (idle_target - self.rpm) * 2.0e-5 * dt).clamp(0.006, 0.09);
                if self.rpm < idle_target {
                    self.rpm += (idle_target - self.rpm) * 1.5 * dt;
                }
            }
            self.rpm = self.rpm.clamp(350., 7600.);
        } else {
            self.rpm = approach(self.rpm, 0., dt, 0.35);
        }

        let period_ms = 120_000. / self.rpm.max(100.);
        let duty = (pw * s.squirts as f32 / period_ms * 100.).clamp(0., 100.);
        let batt = if cranking { 10.4 } else if running { 14.1 } else if self.key_on { 12.5 } else { 12.3 };
        let jitter = (self.rand() - 0.5) * 0.06;

        self.flags = Flags {
            running,
            cranking,
            warmup: running && warmup_pct > 100.5,
            accel: accel_active,
            rev_limit: running && (hard_cut || soft),
            fan,
            knock,
            closed_loop,
            table_load: None,
            target_load: None,
            gasoline_afr: None,
            tps_change: None,
            lamps_known: 0,
            lamps_lit: 0,
        };

        let n = &mut self.now;
        n.set(Ch::Rpm, if self.rpm < 5. { 0. } else { self.rpm });
        n.set(Ch::Map, self.map);
        n.set(Ch::Tps, self.tps);
        n.set(Ch::Afr, self.afr);
        n.set(Ch::AfrTarget, target);
        n.set(Ch::Clt, self.clt);
        n.set(Ch::Iat, self.iat);
        n.set(Ch::Advance, advance);
        n.set(Ch::Pw, pw);
        n.set(Ch::Duty, duty);
        n.set(Ch::Batt, batt + jitter);
        // Practice coil: charged longer when the battery is low.
        n.set(Ch::Dwell, if self.rpm > 0.0 { 3.0 * 14.0 / batt.max(8.0) } else { 0.0 });
        n.set(Ch::Ve, ve);
        n.set(Ch::Ego, self.ego);
        n.set(Ch::Warmup, warmup_pct);
        n.set(Ch::Accel, self.accel);
    }
}
