//! Watches the mixture while the engine runs and works out better fuel table
//! values. The rules are written down in MECHANICS.md under "Auto-tune".

use crate::channels::{Ch, Sample};
use crate::sim::Flags;
use crate::tune::{Table, N};
use std::collections::VecDeque;

/// How hard a cell is to move: the more weight the starting value carries, the
/// more evidence it takes.
pub struct Resistance {
    pub name: &'static str,
    /// Changes smaller than this leave the starting value in place.
    pub min_change: f32,
    /// Evidence a cell needs before it is changed at all.
    pub min_weight: f32,
    /// Weight the starting value carries in the running average.
    pub base_weight: f32,
}

const fn level(name: &'static str, min_change: f32, min_weight: f32, base_weight: f32) -> Resistance {
    Resistance { name, min_change, min_weight, base_weight }
}

pub const RESISTANCE: [Resistance; 5] = [
    level("Very Easy", 0.0, 0.0, 0.5),
    level("Easy", 0.0, 0.0, 3.0),
    level("Normal", 0.0, 0.0, 5.0),
    level("Hard", 1.0, 0.1, 20.0),
    level("Very Hard", 1.0, 0.25, 100.0),
];
const NORMAL: usize = 2;

/// Seconds between writing the worked-out values into the table.
const APPLY_EVERY: f32 = 15.0;
/// Seconds between looks at the engine.
const RECORD_EVERY: f32 = 0.1;
const MIN_RPM: f32 = 500.0;
const STOICH: f32 = 14.7;
/// How long readings stay distrusted after the sensor sticks at an end.
const DEAD_HOLD: f32 = 0.5;
/// How far the engine computer's own fuel value may be from the file's before
/// the two are taken to be different tables.
const SAME_TABLE: f32 = 5.0;
/// Seconds of table and O2 correction history kept for looking back.
const HISTORY: f32 = 2.0;

/// Milliseconds from injection to the sensor seeing it, at low, middle and high
/// engine speed (columns) and low, middle and high load (rows).
const DELAY_MS: [[f32; 3]; 3] = [[350., 300., 200.], [250., 150., 100.], [200., 70., 40.]];

/// The delay, in seconds, for an operating point on a table with these axes.
pub fn sensor_delay(t: &Table, rpm: f32, load: f32) -> f32 {
    let points = |bins: &[f32], middle: f32| {
        let (a, b) = (bins[0], bins[bins.len() - 1]);
        [a, (a + b) * middle, b]
    };
    let x = points(&t.x, 0.3);
    let y = points(&t.y, 0.35);
    let delays = Table { x: x.to_vec(), y: y.to_vec(), z: DELAY_MS.concat() };
    delays.lookup(rpm, load) / 1000.0
}

/// The fuel value one reading says a cell should have had.
pub fn wanted(cell: f32, at_point: f32, correction: f32, measured: f32, target: f32) -> f32 {
    // Some computers report the correction as a change from 100 %.
    let correction = if correction < 50.0 { correction + 100.0 } else { correction };
    (cell + at_point) / 2.0 * (correction / 100.0) * measured / target
}

/// What has been learnt about one cell.
#[derive(Clone, Copy)]
pub struct Cell {
    /// Running average of the wanted value; not a number until the first reading.
    average: f32,
    /// Starting weight plus the weight of every reading taken.
    total: f32,
    base: f32,
}

impl Cell {
    pub fn new(base: f32) -> Self {
        Cell { average: f32::NAN, total: base, base }
    }

    pub fn weight(&self) -> f32 {
        self.total - self.base
    }

    /// Take in one reading, unless it would carry the cell past the limits.
    pub fn add(&mut self, value: f32, weight: f32, start: f32, max_change: f32, max_percent: f32) -> bool {
        if weight <= 0.0 || !value.is_finite() {
            return false;
        }
        let average = if self.average.is_nan() {
            value
        } else {
            (self.average * (self.total + self.base) + value * weight) / (self.total + self.base + weight)
        };
        let change = (average - start).abs();
        if change > max_change || change / start > max_percent / 100.0 {
            return false;
        }
        self.average = average;
        self.total += weight;
        true
    }

    /// The value this cell should have now, if there is enough to say.
    pub fn proposed(&self, start: f32, level: &Resistance) -> Option<f32> {
        if level.min_change > (self.average - start).abs() {
            Some(start)
        } else if self.average.is_nan() || level.min_weight > self.total {
            None
        } else {
            Some(self.average)
        }
    }
}

/// Spots an O2 sensor sitting at one end of its range: a reading outside the
/// believable band that is a new extreme, or no better than the lowest yet.
#[derive(Clone, Copy)]
struct DeadSensor {
    lowest: f32,
    highest: f32,
    distrust_until: f32,
}

impl Default for DeadSensor {
    fn default() -> Self {
        DeadSensor { lowest: f32::MAX, highest: f32::MIN, distrust_until: 0.0 }
    }
}

impl DeadSensor {
    fn rejects(&mut self, afr: f32, now: f32) -> bool {
        if afr > 0.843 * STOICH && afr < 1.156 * STOICH {
            self.lowest = self.lowest.min(afr);
            self.highest = self.highest.max(afr);
            return false;
        }
        let stuck = if afr < self.lowest {
            self.lowest = afr;
            true
        } else if afr >= self.highest {
            self.highest = afr;
            true
        } else {
            afr <= self.lowest
        };
        if stuck {
            self.distrust_until = now + DEAD_HOLD;
        }
        stuck || now < self.distrust_until
    }
}

struct Past {
    time: f32,
    correction: f32,
    ve: Vec<f32>,
}

pub struct AutoTune {
    pub running: bool,
    /// Index into `RESISTANCE`.
    pub resistance: usize,
    /// Largest change allowed per cell, in VE and in percent of where it began.
    pub max_change: f32,
    pub max_percent: f32,
    pub min_clt: f32,
    /// VE values when the session began.
    pub start: Option<Vec<f32>>,
    /// Tuning a table the engine computer is only read from. It goes on using the
    /// starting values, so readings are judged against those.
    pub read_only: bool,
    /// Only for `read_only`: skip readings whose fuel value, as reported by the
    /// engine computer, does not match the starting table.
    pub check_ve: bool,
    /// Why the caller wants this moment left out, if it does.
    pub veto: Option<&'static str>,
    pub cells: Vec<Cell>,
    pub locked: Vec<bool>,
    pub status: &'static str,
    pub used: u32,
    history: VecDeque<Past>,
    sensor: DeadSensor,
    time: f32,
    timer: f32,
    since_apply: f32,
}

impl Default for AutoTune {
    fn default() -> Self {
        AutoTune {
            running: false,
            resistance: NORMAL,
            max_change: 50.0,
            max_percent: 50.0,
            min_clt: 71.0,
            start: None,
            read_only: false,
            check_ve: true,
            veto: None,
            cells: vec![Cell::new(RESISTANCE[NORMAL].base_weight); N * N],
            locked: vec![false; N * N],
            status: "Stopped",
            used: 0,
            history: VecDeque::new(),
            sensor: DeadSensor::default(),
            time: 0.0,
            timer: 0.0,
            since_apply: 0.0,
        }
    }
}

impl AutoTune {
    /// Start, or carry on with, a session on this table.
    pub fn begin(&mut self, ve: &Table, read_only: bool) {
        if self.start.as_ref().is_none_or(|s| s.len() != ve.z.len()) || self.read_only != read_only {
            self.start = Some(ve.z.clone());
            self.cells = vec![Cell::new(RESISTANCE[self.resistance].base_weight); ve.z.len()];
            self.used = 0;
        }
        if self.locked.len() != ve.z.len() {
            self.locked = vec![false; ve.z.len()];
        }
        self.read_only = read_only;
        self.history.clear();
        self.sensor = DeadSensor::default();
        self.since_apply = 0.0;
        self.running = true;
        self.status = "Waiting for data";
    }

    /// Stop, writing in whatever had been worked out since the last update.
    pub fn stop(&mut self, ve: &mut Table) {
        if self.running {
            self.write(ve);
        }
        self.running = false;
        self.status = "Stopped";
    }

    /// Forget the session (the table itself is left as it is).
    pub fn reset(&mut self) {
        self.running = false;
        self.read_only = false;
        self.start = None;
        self.cells = vec![Cell::new(RESISTANCE[self.resistance].base_weight); N * N];
        self.used = 0;
        self.status = "Stopped";
    }

    /// The readings stopped arriving, so what came before is no longer "a moment ago".
    pub fn interrupt(&mut self) {
        self.history.clear();
        if self.running {
            self.status = "Waiting for data";
        }
    }

    pub fn seconds_to_update(&self) -> f32 {
        (APPLY_EVERY - self.since_apply).max(0.0)
    }

    fn write(&self, ve: &mut Table) {
        let Some(start) = &self.start else { return };
        let level = &RESISTANCE[self.resistance];
        for (i, cell) in self.cells.iter().enumerate() {
            if i >= ve.z.len() || self.locked[i] || cell.weight() <= 0.0 {
                continue;
            }
            if let Some(v) = cell.proposed(start[i], level) {
                // The practice table holds whole numbers; a tune file rounds to
                // whatever its own table holds.
                ve.z[i] = if self.read_only { v } else { v.round() };
            }
        }
    }

    pub fn step(&mut self, dt: f32, ve: &mut Table, s: &Sample, f: &Flags) {
        if !self.running {
            return;
        }
        self.time += dt;
        self.since_apply += dt;
        if self.since_apply >= APPLY_EVERY {
            self.since_apply = 0.0;
            self.write(ve);
        }
        self.timer += dt;
        if self.timer < RECORD_EVERY - 1e-4 {
            return;
        }
        self.timer = 0.0;
        self.record(ve, s, f);
    }

    fn record(&mut self, ve: &Table, s: &Sample, f: &Flags) {
        let Some(start) = &self.start else { return };
        // The table the engine is running on.
        let running = if self.read_only { start.clone() } else { ve.z.clone() };
        self.history.push_back(Past { time: self.time, correction: s.get(Ch::Ego), ve: running });
        while self.history.front().is_some_and(|p| p.time < self.time - HISTORY) {
            self.history.pop_front();
        }
        let dead = self.sensor.rejects(s.get(Ch::Afr), self.time);
        let needed = [Ch::Rpm, Ch::Map, Ch::Afr, Ch::AfrTarget, Ch::Ego];
        let reported = s.get(Ch::Ve);
        let other_table = self.read_only
            && self.check_ve
            && reported > 0.0
            && (reported - Table { x: ve.x.clone(), y: ve.y.clone(), z: start.clone() }.lookup(s.get(Ch::Rpm), s.get(Ch::Map))).abs()
                > SAME_TABLE;
        let blocked = if needed.iter().any(|c| !s.get(*c).is_finite()) || s.get(Ch::AfrTarget) <= 0.0 {
            Some("Filtered: a needed reading is missing")
        } else if !f.running || s.get(Ch::Rpm) < MIN_RPM {
            Some("Filtered: engine speed too low")
        } else if s.get(Ch::Clt) < self.min_clt {
            Some("Filtered: coolant below the minimum")
        } else if f.accel {
            Some("Filtered: acceleration enrichment")
        } else if f.rev_limit {
            Some("Filtered: rev limiter")
        } else if s.get(Ch::Pw) <= 0.0 {
            Some("Filtered: overrun fuel cut")
        } else if dead {
            Some("Filtered: O2 reading out of range")
        } else if other_table {
            Some("Filtered: the engine's own fuel value does not match this table")
        } else {
            self.veto
        };
        if let Some(why) = blocked {
            self.status = why;
            return;
        }
        let (rpm, load) = (s.get(Ch::Rpm), s.get(Ch::Map));
        let then = self.time - sensor_delay(ve, rpm, load);
        let Some(past) = self.history.iter().rev().find(|p| p.time <= then + 1e-4) else {
            self.status = "Filtered: no history that far back yet";
            return;
        };
        let table = Table { x: ve.x.clone(), y: ve.y.clone(), z: past.ve.clone() };
        let at_point = table.lookup(rpm, load);
        for (c, r, weight) in table.weights(rpm, load) {
            let i = r * ve.nx() + c;
            if weight <= 0.0 || self.locked[i] {
                continue;
            }
            let value = wanted(table.get(c, r), at_point, past.correction, s.get(Ch::Afr), s.get(Ch::AfrTarget));
            self.cells[i].add(value, weight, start[i], self.max_change, self.max_percent);
        }
        self.used += 1;
        self.status = "Tuning";
    }

    pub fn cells_changed(&self, ve: &Table) -> usize {
        match &self.start {
            Some(s) => ve.z.iter().zip(s).filter(|(a, b)| (**a - **b).abs() > 0.05).count(),
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table() -> Table {
        Table { x: vec![1000., 7000.], y: vec![20., 100.], z: vec![50.; 4] }
    }

    #[test]
    fn delay_comes_from_the_three_by_three_table() {
        let t = table();
        assert!((sensor_delay(&t, 1000., 20.) - 0.350).abs() < 1e-6);
        assert!((sensor_delay(&t, 7000., 100.) - 0.040).abs() < 1e-6);
        // Middle points are 0.3 and 0.35 of the two ends added together.
        assert!((sensor_delay(&t, 2400., 42.) - 0.150).abs() < 1e-6);
    }

    #[test]
    fn a_lean_reading_asks_for_more_fuel() {
        assert!((wanted(50., 60., 100., 15.4, 14.0) - 60.5).abs() < 1e-4);
        assert!((wanted(50., 50., 110., 14.7, 14.7) - 55.0).abs() < 1e-4);
        assert!((wanted(50., 50., 10., 14.7, 14.7) - 55.0).abs() < 1e-4);
    }

    #[test]
    fn the_average_starts_heavy_and_stays_inside_the_limits() {
        let normal = &RESISTANCE[NORMAL];
        let mut cell = Cell::new(normal.base_weight);
        assert!(cell.proposed(50., normal).is_none());
        assert!(cell.add(60., 1.0, 50., 50., 50.));
        assert_eq!(cell.proposed(50., normal), Some(60.));
        // (60 * (6 + 5) + 82 * 1) / 12 = 61.83
        assert!(cell.add(82., 1.0, 50., 50., 50.));
        assert!((cell.proposed(50., normal).unwrap() - 61.833).abs() < 0.001);
        assert!(!cell.add(1000., 5.0, 50., 50., 50.), "past the limit");
        assert!((cell.weight() - 2.0).abs() < 1e-6);
    }

    fn lean_reading(ve: f32) -> (Sample, Flags) {
        let mut s = Sample::default();
        for (c, v) in [
            (Ch::Rpm, 4000.),
            (Ch::Map, 60.),
            (Ch::Clt, 85.),
            (Ch::Pw, 5.),
            (Ch::Afr, 15.4),
            (Ch::AfrTarget, 14.0),
            (Ch::Ego, 100.),
            (Ch::Ve, ve),
        ] {
            s.set(c, v);
        }
        (s, Flags { running: true, ..Flags::default() })
    }

    fn run(auto: &mut AutoTune, ve: &mut Table, seconds: f32, reading: &(Sample, Flags)) {
        for _ in 0..(seconds * 10.0) as u32 {
            auto.step(0.1, ve, &reading.0, &reading.1);
        }
    }

    /// An engine that is not being written to keeps its old table, so the same
    /// lean reading must not keep adding fuel update after update.
    #[test]
    fn a_read_only_engine_is_corrected_once_not_again_and_again() {
        let mut ve = table();
        let mut auto = AutoTune::default();
        auto.begin(&ve, true);
        run(&mut auto, &mut ve, 61.0, &lean_reading(50.));
        for v in &ve.z {
            assert!((v - 55.0).abs() < 0.01, "{v}");
        }
    }

    #[test]
    fn readings_from_another_table_are_not_used() {
        let mut ve = table();
        let mut auto = AutoTune::default();
        auto.begin(&ve, true);
        run(&mut auto, &mut ve, 20.0, &lean_reading(70.));
        assert_eq!((auto.used, ve.z.clone()), (0, vec![50.; 4]));
        assert!(auto.status.contains("does not match"));
    }

    #[test]
    fn a_stuck_sensor_is_ignored_for_half_a_second() {
        let mut sensor = DeadSensor::default();
        assert!(!sensor.rejects(14.7, 0.0));
        assert!(sensor.rejects(10.0, 1.0));
        assert!(sensor.rejects(14.7 * 1.2, 2.0));
        assert!(!sensor.rejects(14.7, 3.0));
    }
}
