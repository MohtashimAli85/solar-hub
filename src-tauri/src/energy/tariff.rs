use chrono::{NaiveDate, NaiveDateTime};
use serde::ser::{SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};

use super::units::{per_meter, PerMeter, MAX_METERS};

/// IESCO A-1(a) residential, S.R.O. 279(I)/2026, for the house's two
/// single-phase connections. Checked against the Jul–Sep 2026 bills.
pub const SANCTIONED_LOAD_KW: f64 = 2.0;
pub const PROTECTED_LIMIT_UNITS: f64 = 200.0;
/// A meter keeps protected rates only while every one of the last six months
/// stayed within the limit.
pub const PROTECTED_MONTHS: usize = 6;
const ED_RATE: f64 = 0.015;
const GST_RATE: f64 = 0.18;

/// (slab ceiling in units, Rs per unit, fixed Rs per kW per month)
const PROTECTED_SLABS: [(f64, f64, f64); 2] = [(100.0, 10.54, 200.0), (200.0, 13.01, 300.0)];
const UNPROTECTED_SLABS: [(f64, f64, f64); 8] = [
    (100.0, 22.44, 275.0),
    (200.0, 28.91, 300.0),
    (300.0, 33.10, 350.0),
    (400.0, 36.46, 400.0),
    (500.0, 38.95, 500.0),
    (600.0, 40.22, 675.0),
    (700.0, 41.85, 675.0),
    (f64::INFINITY, 47.20, 675.0),
];

/// The per-unit charges that change from bill to bill, copied off the latest one.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BillRates {
    /// Fuel price adjustment, charged on the units of the bill two months back.
    pub fpa_per_unit: f64,
    pub qtr_per_unit: f64,
    pub adjustment_per_unit: f64,
    /// How far the printed bills run from the slab table above (subsidy
    /// changes, rounding in the tariff order), learned from the bills entered.
    #[serde(default = "no_scale")]
    pub scale: f64,
    /// The newer bills charge the fuel adjustment (FFCA) on this bill's own
    /// units rather than the units of two bills back.
    #[serde(default)]
    pub fpa_current: bool,
}

fn no_scale() -> f64 {
    1.0
}

impl Default for BillRates {
    /// From the Sep 2026 bills.
    fn default() -> Self {
        Self { fpa_per_unit: 2.0581, qtr_per_unit: 0.43, adjustment_per_unit: -0.3695, scale: 1.0, fpa_current: false }
    }
}

/// What one printed bill said, kept so the rates can be tuned to it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BillStatement {
    #[serde(default = "first_meter")]
    pub meter: u8,
    pub reading_date: NaiveDate,
    pub units: f64,
    pub protected: bool,
    /// Grand total, without arrears.
    pub total: f64,
    /// Fuel adjustment (FPA/FFCA) in rupees, with its taxes, and the units it was charged on.
    pub fpa: f64,
    pub fpa_units: f64,
}

fn first_meter() -> u8 {
    1
}

const SCALE_STATEMENTS: usize = 3;

impl BillStatement {
    fn modelled(&self, rates: &BillRates) -> f64 {
        meter_bill(self.units, 0.0, self.protected, &BillRates { scale: 1.0, ..*rates }).total
    }
}

/// Tunes `rates` to the bills entered (oldest first): the fuel adjustment from
/// the newest bill that has one, and the scale from the last few bills'
/// charges against what the slab table says.
pub fn calibrate(statements: &[BillStatement], rates: &BillRates) -> BillRates {
    let mut tuned = *rates;
    if let Some(bill) = statements.iter().rev().find(|bill| bill.fpa > 0.0 && bill.fpa_units > 0.0) {
        tuned.fpa_per_unit = bill.fpa / (bill.fpa_units * (1.0 + ED_RATE + GST_RATE));
        tuned.fpa_current = bill.fpa_units.round() == bill.units.round();
    }
    let scales: Vec<f64> = statements
        .iter()
        .rev()
        .take(SCALE_STATEMENTS)
        .filter(|bill| bill.units > 0.0)
        .filter_map(|bill| {
            let modelled = bill.modelled(rates);
            (modelled > 0.0 && bill.total > bill.fpa).then(|| (bill.total - bill.fpa) / modelled)
        })
        .collect();
    if !scales.is_empty() {
        tuned.scale = (scales.iter().sum::<f64>() / scales.len() as f64).clamp(0.5, 2.0);
    }
    tuned
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct MeterBill {
    pub units: f64,
    pub fpa_units: f64,
    pub protected: bool,
    pub energy: f64,
    pub fixed: f64,
    /// QTR surcharge plus the tariff adjustment.
    pub surcharges: f64,
    /// Electricity duty and GST on everything but the FPA.
    pub taxes: f64,
    /// FPA with its own duty and GST.
    pub fpa: f64,
    pub total: f64,
}

/// One connection's bill. Protected consumers get one previous slab's benefit:
/// the first 100 units stay at the first slab's rate. Unprotected consumers pay
/// every unit at the rate of the slab their total falls in.
pub fn meter_bill(units: f64, fpa_units: f64, protected: bool, rates: &BillRates) -> MeterBill {
    let units = units.max(0.0).round();
    let fpa_units = fpa_units.max(0.0).round();
    let protected = protected && units <= PROTECTED_LIMIT_UNITS;
    let (energy, fixed_per_kw) = if protected {
        let (first_ceiling, first_rate, first_fixed) = PROTECTED_SLABS[0];
        if units <= first_ceiling {
            (units * first_rate, first_fixed)
        } else {
            let (_, rate, fixed) = PROTECTED_SLABS[1];
            (first_ceiling * first_rate + (units - first_ceiling) * rate, fixed)
        }
    } else {
        let (_, rate, fixed) = UNPROTECTED_SLABS
            .iter()
            .copied()
            .find(|(ceiling, _, _)| units <= *ceiling)
            .unwrap_or(UNPROTECTED_SLABS[UNPROTECTED_SLABS.len() - 1]);
        (units * rate, fixed)
    };
    let (energy, fixed) = (energy * rates.scale, fixed_per_kw * SANCTIONED_LOAD_KW * rates.scale);
    let adjustment = units * rates.adjustment_per_unit;
    let surcharges = units * rates.qtr_per_unit + adjustment;
    let duty = (energy + adjustment) * ED_RATE;
    let gst = (energy + fixed + surcharges + duty) * GST_RATE;
    let fpa_base = fpa_units * rates.fpa_per_unit;
    let fpa = fpa_base * (1.0 + ED_RATE + GST_RATE);
    let taxes = duty + gst;
    MeterBill {
        units,
        fpa_units,
        protected,
        energy,
        fixed,
        surcharges,
        taxes,
        fpa,
        total: energy + fixed + surcharges + taxes + fpa,
    }
}

/// One bill period's use, per meter as billed (or as counted when the bill
/// isn't in yet), plus what the house used in all.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PeriodUsage {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub partial: bool,
    pub billed: bool,
    pub units: PerMeter,
    pub house_kwh: f64,
    pub grid_kwh: f64,
    pub coverage: f64,
}

impl PeriodUsage {
    /// What the meters would have read with no solar or battery: the whole house
    /// load from the grid, split between the meters as it really was.
    fn without_solar(&self, meters: &[u8]) -> PerMeter {
        let covered = (self.house_kwh - self.grid_kwh).max(0.0);
        let total = meters.iter().fold(0.0, |total, id| total + per_meter(&self.units, *id));
        let mut without = self.units;
        let mut left = 1.0;
        for (position, id) in meters.iter().enumerate() {
            let Some(index) = id.checked_sub(1).map(usize::from).filter(|index| *index < MAX_METERS) else { continue };
            let share = if position + 1 == meters.len() {
                left
            } else if total > 0.0 {
                self.units[index] / total
            } else {
                1.0 / meters.len() as f64
            };
            left -= share;
            without[index] = self.units[index] + covered * share;
        }
        without
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PeriodSavings {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub partial: bool,
    pub billed: bool,
    /// Share of the period the inverter's log covers.
    pub coverage: f64,
    pub units: f64,
    pub units_without: f64,
    pub bill: f64,
    pub bill_without: f64,
    pub saved: f64,
}

fn protected_at(units: &[PerMeter], index: usize, meter: u8) -> bool {
    let from = index.saturating_sub(PROTECTED_MONTHS - 1);
    units[from..=index].iter().all(|period| per_meter(period, meter) <= PROTECTED_LIMIT_UNITS)
}

/// The units the fuel adjustment is charged on for the period at `index`.
fn fpa_basis(units: &[PerMeter], index: usize, rates: &BillRates) -> PerMeter {
    let back = if rates.fpa_current { Some(index) } else { index.checked_sub(2) };
    back.map_or([0.0; MAX_METERS], |back| units[back])
}

fn bills_for(units: &[PerMeter], index: usize, meters: &[u8], rates: &BillRates) -> f64 {
    let fpa = fpa_basis(units, index, rates);
    meters.iter().fold(0.0, |total, id| {
        total + meter_bill(per_meter(&units[index], *id), per_meter(&fpa, *id), protected_at(units, index, *id), rates).total
    })
}

/// Every meter's bills each period, as they were and as they would have been
/// without solar and the battery. `periods` runs oldest first; the FPA and the
/// protected check look back over the periods before.
pub fn savings(periods: &[PeriodUsage], meters: &[u8], rates: &BillRates) -> Vec<PeriodSavings> {
    let actual: Vec<PerMeter> = periods.iter().map(|period| period.units).collect();
    let without: Vec<PerMeter> = periods.iter().map(|period| period.without_solar(meters)).collect();
    periods
        .iter()
        .enumerate()
        .map(|(index, period)| {
            let bill = bills_for(&actual, index, meters, rates);
            let bill_without = bills_for(&without, index, meters, rates);
            PeriodSavings {
                start: period.start,
                end: period.end,
                partial: period.partial,
                billed: period.billed,
                coverage: period.coverage,
                units: meters.iter().fold(0.0, |total, id| total + per_meter(&actual[index], *id)),
                units_without: meters.iter().fold(0.0, |total, id| total + per_meter(&without[index], *id)),
                bill,
                bill_without,
                saved: bill_without - bill,
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct BillEstimate {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    /// "plan" when the units assume the switch plan is followed, else "pace".
    pub basis: &'static str,
    pub bills: Vec<(u8, MeterBill)>,
    pub total: f64,
}

impl BillEstimate {
    pub fn meter(&self, id: u8) -> MeterBill {
        self.bills.iter().find(|(meter, _)| *meter == id).map(|(_, bill)| *bill).unwrap_or_default()
    }
}

#[derive(Serialize)]
struct MeterBillOf<'a> {
    id: u8,
    bill: &'a MeterBill,
}

impl Serialize for BillEstimate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("BillEstimate", 7)?;
        out.serialize_field("start", &self.start)?;
        out.serialize_field("end", &self.end)?;
        out.serialize_field("basis", self.basis)?;
        out.serialize_field("meter1", &self.meter(1))?;
        out.serialize_field("meter2", &self.meter(2))?;
        out.serialize_field("total", &self.total)?;
        let meters: Vec<MeterBillOf> = self.bills.iter().map(|(id, bill)| MeterBillOf { id: *id, bill }).collect();
        out.serialize_field("meters", &meters)?;
        out.end()
    }
}

/// The running bill's expected amount from each meter's expected units, with
/// the FPA on the bill two periods back. `history` runs oldest first and ends
/// with the running period.
pub fn expected_bill(
    history: &[PeriodUsage],
    meters: &[u8],
    expected: PerMeter,
    basis: &'static str,
    rates: &BillRates,
) -> Option<BillEstimate> {
    let current = history.last()?;
    let mut units: Vec<PerMeter> = history.iter().map(|period| period.units).collect();
    let index = units.len() - 1;
    units[index] = expected;
    let fpa = fpa_basis(&units, index, rates);
    let bills: Vec<(u8, MeterBill)> = meters
        .iter()
        .map(|id| (*id, meter_bill(per_meter(&expected, *id), per_meter(&fpa, *id), protected_at(&units, index, *id), rates)))
        .collect();
    let total = bills.iter().fold(0.0, |total, (_, bill)| total + bill.total);
    Some(BillEstimate { start: current.start, end: current.end, basis, bills, total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn near(a: f64, b: f64, within: f64) -> bool {
        (a - b).abs() <= within
    }

    #[test]
    fn matches_the_sep_2026_bills() {
        let rates = BillRates::default();
        let meter1 = meter_bill(78.0, 104.0, true, &rates);
        assert!(near(meter1.energy, 822.12, 0.01));
        assert!(near(meter1.fixed, 400.0, 0.01));
        assert!(near(meter1.surcharges, 33.54 - 28.82, 0.01));
        assert!(near(meter1.taxes, 11.90 + 223.0, 0.5));
        assert!(near(meter1.total, 1719.0, 2.0), "bill says 1719, got {}", meter1.total);
        let meter2 = meter_bill(57.0, 86.0, true, &rates);
        assert!(near(meter2.total, 1407.0, 1.0), "bill says 1407, got {}", meter2.total);
    }

    #[test]
    fn matches_the_jul_2026_bill_above_100_units() {
        let rates = BillRates { fpa_per_unit: 0.3364, qtr_per_unit: 0.43, adjustment_per_unit: -206.51 / 104.0, ..BillRates::default() };
        let bill = meter_bill(104.0, 63.0, true, &rates);
        assert!(near(bill.energy, 1106.04, 0.01), "first 100 units keep the 10.54 rate");
        assert!(near(bill.fixed, 600.0, 0.01));
        assert!(near(bill.total, 1863.0, 1.0), "bill says 1863, got {}", bill.total);
    }

    fn statement(month: u32, units: f64, total: f64, fpa: f64, fpa_units: f64) -> BillStatement {
        let reading_date = NaiveDate::from_ymd_opt(2026, month, 13).unwrap();
        BillStatement { meter: 1, reading_date, units, protected: false, total, fpa, fpa_units }
    }

    #[test]
    fn calibrated_rates_predict_the_nov_and_dec_2026_bills_within_5_percent() {
        let nov = statement(11, 61.0, 2708.0, 258.65, 91.0);
        let dec = statement(12, 41.0, 1976.0, 140.02, 41.0);
        let rates = calibrate(&[nov, dec], &BillRates::default());
        assert!(rates.fpa_current, "the Dec bill charges the FFCA on its own 41 units");
        let guess = |units: f64, fpa_units: f64| meter_bill(units, fpa_units, false, &rates).total;
        for (bill, fpa_units) in [(nov, 91.0), (dec, 41.0)] {
            let guess = guess(bill.units, fpa_units);
            assert!((guess - bill.total).abs() / bill.total < 0.05, "{} units: bill says {}, got {guess}", bill.units, bill.total);
        }
    }

    #[test]
    fn one_bill_is_enough_to_tune_the_slab_table_for_the_next() {
        let rates = calibrate(&[statement(11, 61.0, 2708.0, 258.65, 91.0)], &BillRates::default());
        assert!(!rates.fpa_current);
        let dec = meter_bill(41.0, 0.0, false, &rates).total + 140.02;
        assert!((dec - 1976.0).abs() / 1976.0 < 0.05, "Dec bill says 1976, got {dec}");
    }

    #[test]
    fn fpa_follows_the_bills_own_units_once_the_bill_says_so() {
        let current = BillRates { fpa_current: true, ..BillRates::default() };
        let units = [[10.0, 0.0, 0.0, 0.0], [20.0, 0.0, 0.0, 0.0], [30.0, 0.0, 0.0, 0.0]];
        assert_eq!(fpa_basis(&units, 2, &current)[0], 30.0);
        assert_eq!(fpa_basis(&units, 2, &BillRates::default())[0], 10.0);
    }

    #[test]
    fn going_over_200_loses_protected_rates() {
        let rates = BillRates::default();
        let bill = meter_bill(201.0, 0.0, true, &rates);
        assert!(!bill.protected);
        assert!(near(bill.energy, 201.0 * 33.10, 0.01));
        assert!(near(bill.fixed, 700.0, 0.01));
    }

    fn period(month: u32, meter1: f64, meter2: f64, house: f64, grid: f64) -> PeriodUsage {
        let start = NaiveDate::from_ymd_opt(2026, month, 21).unwrap().and_hms_opt(11, 57, 0).unwrap();
        PeriodUsage {
            start,
            end: start,
            partial: false,
            billed: true,
            units: [meter1, meter2, 0.0, 0.0],
            house_kwh: house,
            grid_kwh: grid,
            coverage: 1.0,
        }
    }

    #[test]
    fn savings_put_the_covered_units_back_on_the_meters() {
        let rates = BillRates::default();
        let periods = [period(7, 78.0, 57.0, 400.0, 135.0)];
        let result = savings(&periods, &[1, 2], &rates);
        assert!(near(result[0].units_without, 400.0, 1e-9));
        assert!(near(result[0].bill, meter_bill(78.0, 0.0, true, &rates).total + meter_bill(57.0, 0.0, true, &rates).total, 1e-6));
        let without1 = 78.0 + 265.0 * 78.0 / 135.0;
        assert!(!meter_bill(without1, 0.0, true, &rates).protected, "meter 1 would have gone over 200");
        assert!(result[0].saved > 0.0);
    }

    #[test]
    fn a_month_over_200_keeps_the_meter_unprotected_for_six_months() {
        let units = [[250.0, 50.0, 0.0, 0.0], [50.0, 50.0, 0.0, 0.0], [50.0, 50.0, 0.0, 0.0], [50.0, 50.0, 0.0, 0.0], [50.0, 50.0, 0.0, 0.0], [50.0, 50.0, 0.0, 0.0], [50.0, 50.0, 0.0, 0.0]];
        assert!(!protected_at(&units, 5, 1));
        assert!(protected_at(&units, 6, 1));
        assert!(protected_at(&units, 5, 2));
    }

    #[test]
    fn one_meter_makes_one_bill() {
        let rates = BillRates::default();
        let mut one = period(7, 78.0, 0.0, 400.0, 135.0);
        one.units = [135.0, 0.0, 0.0, 0.0];
        let result = savings(&[one], &[1], &rates);
        assert!(near(result[0].bill, meter_bill(135.0, 0.0, true, &rates).total, 1e-9));
        assert!(near(result[0].units, 135.0, 1e-9));
        assert!(near(result[0].units_without, 400.0, 1e-9));
        let estimate = expected_bill(&[one], &[1], [90.0, 0.0, 0.0, 0.0], "pace", &rates).unwrap();
        assert_eq!(estimate.bills.len(), 1);
        assert!(near(estimate.total, meter_bill(90.0, 0.0, true, &rates).total, 1e-9));
    }

    #[test]
    fn three_meters_are_billed_and_summed_separately() {
        let rates = BillRates::default();
        let mut three = period(7, 0.0, 0.0, 600.0, 240.0);
        three.units = [60.0, 90.0, 90.0, 0.0];
        let result = savings(&[three], &[1, 2, 3], &rates);
        let each: f64 = [60.0, 90.0, 90.0].iter().map(|units| meter_bill(*units, 0.0, true, &rates).total).sum();
        assert!(near(result[0].bill, each, 1e-6));
        assert!(near(result[0].units, 240.0, 1e-9));
        assert!(near(result[0].units_without, 600.0, 1e-9));
        assert!(result[0].saved > 0.0);
        let estimate = expected_bill(&[three], &[1, 2, 3], [100.0, 100.0, 100.0, 0.0], "plan", &rates).unwrap();
        assert!(near(estimate.total, 3.0 * meter_bill(100.0, 0.0, true, &rates).total, 1e-6));
        assert!(near(estimate.meter(3).units, 100.0, 1e-9));
    }
}
