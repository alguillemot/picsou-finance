//! RecurringDetectionService: groups the member's recent rows by merchant identity and upserts a
//! series for every regular one, with a confidence score, silent auto-confirmation of a
//! high-confidence fixed amount, price-change tracking and transaction back-links. An IGNORED
//! series is never resurrected and auto-confirmation only promotes a SUGGESTED one. An income, or a
//! series the member follows, may stray from its rhythm or amount ([`Latitude`]). A payment made once a
//! year is looked for further back, and only suggested ([`analyse_yearly`]). A dividend is no recurring
//! payment, unless the member already has a series of it ([`without_new_dividends`]).
//!
//! Java computes the ratios and the score in double; they are computed here in Decimal, which
//! agrees except where a value lands within rounding noise of a threshold.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;
use std::ops::RangeInclusive;

use chrono::{Datelike, Days, Months, NaiveDate};
use rust_decimal::prelude::ToPrimitive;
use rust_decimal::{Decimal, RoundingStrategy};

use super::recurring::{self, RecurringStatus, Series};
use super::repo;
use crate::AppState;
use crate::db::{AsDbHandle, DbHandle};
use crate::error::AppResult;
use crate::ledger::model::{AccountType, RecurringCadence, Transaction, TransactionType};
use crate::ledger::sync_values::{java_is_blank, java_trim};
use crate::ledger::{accounts, members, merchants, transfers};

const MIN_OCCURRENCES: usize = 3;
const LOOKBACK_DAYS: u64 = 400;
/// Two years and a little more: a payment made once a year is seen with the two before it. Nothing older
/// is read.
pub const YEARLY_LOOKBACK_DAYS: u64 = 800;
/// How far from its date of the year before a yearly payment may come.
const YEARLY_SLACK_DAYS: i64 = 14;
const RECENT_WINDOW: usize = 4;
/// How far apart the due day typed by hand and the detected one may be.
const TYPED_DUE_DAYS: i64 = 3;
/// How far apart two connections may date the same payment.
const COPY_DAYS: i64 = 3;
const AUTO_CONFIRM_MIN_OCCURRENCES: usize = 3;
/// How many recent payments tell the usual day.
const USUAL_DAY_WINDOW: usize = 5;
/// Two payments at most this far apart in their period fall on the same usual day.
const SAME_DAY_DAYS: i64 = 2;
/// One payment in this many may be an extra one, beside the regular ones.
const PAYMENTS_PER_EXTRA: usize = 5;
/// How far from the usual gap a payment of any amount may come and still tell a rhythm by itself.
const CLOSE_DAYS: i64 = 10;

fn dec(text: &str) -> Decimal {
    text.parse().expect("a decimal literal")
}

/// Each gap must sit within this fraction of the median gap.
fn interval_tolerance() -> Decimal {
    dec("0.30")
}

fn fixed_tolerance() -> Decimal {
    dec("0.15")
}

fn variable_tolerance() -> Decimal {
    dec("0.40")
}

fn price_change_pct() -> Decimal {
    dec("0.05")
}

fn auto_confirm_confidence() -> Decimal {
    dec("0.80")
}

/// Lower case, trimmed, inner whitespace collapsed.
pub fn normalise(value: Option<&str>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let lowered = java_trim(value).to_lowercase();
    let mut out = String::with_capacity(lowered.len());
    let mut in_space = false;
    for c in lowered.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r') {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out
}

fn resolved_label(tx: &Transaction) -> Option<String> {
    if let Some(label) = tx.merchant_label.as_deref().filter(|s| !java_is_blank(s)) {
        return Some(java_trim(label).to_owned());
    }
    if let Some(counterparty) = tx.counterparty.as_deref().filter(|s| !java_is_blank(s)) {
        return Some(java_trim(counterparty).to_owned());
    }
    let cleaned = merchants::normalize(None, Some(&tx.description));
    (!java_is_blank(&cleaned)).then_some(cleaned)
}

/// The clean merchant label when present, else the raw counterparty, else the normalized
/// description.
pub fn identity_key(tx: &Transaction) -> String {
    normalise(resolved_label(tx).as_deref())
}

/// The label without the references of a payment known by its description only, else the usual one.
fn payee_label(tx: &Transaction) -> Option<String> {
    if tx.counterparty.as_deref().is_none_or(java_is_blank)
        && let Some(payee) = merchants::order_payee(&tx.description)
    {
        return Some(payee);
    }
    resolved_label(tx)
}

/// The items of each key, in the order the keys first come.
fn in_first_seen_order<K: Clone + Eq + Hash, T>(
    items: impl Iterator<Item = (K, T)>,
) -> Vec<(K, Vec<T>)> {
    let mut places: HashMap<K, usize> = HashMap::new();
    let mut groups: Vec<(K, Vec<T>)> = Vec::new();
    for (key, item) in items {
        let place = *places.entry(key.clone()).or_insert(groups.len());
        if place == groups.len() {
            groups.push((key, Vec::new()));
        }
        groups[place].1.push(item);
    }
    groups
}

/// Groups by identity in first-seen order, each group by date then id.
pub fn group_by_identity(transactions: Vec<Transaction>) -> Vec<Vec<Transaction>> {
    let keyed = transactions.into_iter().map(|tx| (identity_key(&tx), tx));
    let groups = in_first_seen_order(keyed.filter(|(key, _)| !key.is_empty()));
    let mut groups: Vec<Vec<Transaction>> = groups.into_iter().map(|(_, group)| group).collect();
    for group in &mut groups {
        group.sort_by_key(|t| (t.date, t.id));
    }
    groups
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmountClass {
    Fixed,
    Variable,
    Unstable,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub cadence: RecurringCadence,
    pub expected_amount: Decimal,
    pub amount_min: Decimal,
    pub amount_max: Decimal,
    pub is_variable: bool,
    /// A wage by the hour: its usual amount moves with every payment. Four close months do not make a
    /// steady one of it.
    pub is_varying_income: bool,
    pub confidence: Decimal,
    pub occurrences: usize,
    pub auto_confirm: bool,
    pub last_seen: NaiveDate,
    pub next_due: NaiveDate,
    pub due_margin_days: i32,
    pub label: String,
}

/// How far the payments of one payee may stray from a steady rhythm and amount and still be a series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latitude {
    /// Nothing else says it is one: every gap and every recent amount agree.
    Strict,
    /// The member follows it: one odd amount, one missed payment or a few extra ones do not end it.
    Followed,
    /// Money that comes in is regular by its dates alone: a wage follows the hours worked.
    Income,
}

/// A regular series with its payments, oldest first.
type Detected = (Candidate, Vec<Transaction>);

fn clamp01(v: Decimal) -> Decimal {
    v.clamp(Decimal::ZERO, Decimal::ONE)
}

/// RecurringCadence.fromMedianDays: the closest period, if within 25% of it.
pub fn cadence_from_median_days(median: Decimal) -> Option<RecurringCadence> {
    let periods = [
        (RecurringCadence::Weekly, 7),
        (RecurringCadence::Biweekly, 14),
        (RecurringCadence::Monthly, 30),
        (RecurringCadence::Quarterly, 91),
        (RecurringCadence::Yearly, 365),
    ];
    let mut best: Option<(RecurringCadence, Decimal)> = None;
    for (cadence, days) in periods {
        let days = Decimal::from(days);
        let ratio = (median - days).abs() / days;
        if best.is_none_or(|(_, r)| ratio < r) {
            best = Some((cadence, ratio));
        }
    }
    best.filter(|(_, r)| *r <= dec("0.25")).map(|(c, _)| c)
}

fn median_days(gaps: &[i64]) -> Decimal {
    let mut sorted = gaps.to_vec();
    sorted.sort_unstable();
    if sorted.is_empty() {
        return Decimal::ZERO;
    }
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        Decimal::from(sorted[mid])
    } else {
        Decimal::from(sorted[mid - 1] + sorted[mid]) / Decimal::TWO
    }
}

/// medianAmount: BigDecimal's exact divide by two keeps the sum's scale unless it needs one more.
pub fn median_amount(amounts: &[Decimal]) -> Decimal {
    let mut sorted = amounts.to_vec();
    sorted.sort();
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        return sorted[mid];
    }
    let sum = sorted[mid - 1] + sorted[mid];
    let mantissa = sum.mantissa();
    if mantissa % 2 == 0 {
        Decimal::from_i128_with_scale(mantissa / 2, sum.scale())
    } else {
        Decimal::from_i128_with_scale(mantissa * 5, sum.scale() + 1)
    }
}

fn day_gaps(txs: &[Transaction]) -> Vec<i64> {
    txs.windows(2)
        .map(|w| (w[1].date - w[0].date).num_days())
        .collect()
}

fn is_regular(gap: i64, period: Decimal) -> bool {
    (Decimal::from(gap) - period).abs() <= period * interval_tolerance()
}

/// How many periods each gap spans, when they are regular: one, or two around the one payment that
/// may be missing.
fn spans(gaps: &[i64], median: Decimal, latitude: Latitude) -> Option<Vec<u32>> {
    let tolerance = median * interval_tolerance();
    let spans = gaps
        .iter()
        .map(|gap| {
            let missed = (Decimal::from(*gap) - median * Decimal::TWO).abs() <= tolerance;
            match latitude {
                _ if is_regular(*gap, median) => Some(1),
                Latitude::Followed | Latitude::Income if missed => Some(2),
                _ => None,
            }
        })
        .collect::<Option<Vec<u32>>>()?;
    (spans.iter().filter(|span| **span > 1).count() <= 1).then_some(spans)
}

/// The payments without the few that come beside the regular ones: a bonus or a refund of expenses
/// paid apart by the employer. Of two payments too close to each other, the extra one is that without
/// which the others are the most regular, else the one whose amount is the least usual.
fn without_extras(txs: &[Transaction]) -> Vec<Transaction> {
    let mut kept = txs.to_vec();
    let days = day_gaps(txs).iter().sum::<i64>().unsigned_abs();
    // Weekly payments and their extras are fewer than one every three days. A payee may have hundreds,
    // too many to try without each of them.
    if kept.len() as u64 > days / 3 + 2 {
        return kept;
    }
    for _ in 0..txs.len() / PAYMENTS_PER_EXTRA {
        let gaps = day_gaps(&kept);
        let median = median_days(&gaps);
        let too_close = |gap: &i64| !is_regular(*gap, median) && Decimal::from(*gap) < median;
        let close: Vec<bool> = gaps.iter().map(too_close).collect();
        let usual = median_amount(&kept.iter().map(|t| t.amount).collect::<Vec<_>>());
        let irregular_without = |i: usize| {
            let mut others = kept.clone();
            others.remove(i);
            let gaps = day_gaps(&others);
            let median = median_days(&gaps);
            gaps.iter().filter(|gap| !is_regular(**gap, median)).count()
        };
        let is_close = |i: usize| close.get(i).copied().unwrap_or(false);
        let extra = (0..kept.len())
            .filter(|i| is_close(*i) || i.checked_sub(1).is_some_and(is_close))
            .min_by_key(|i| {
                (
                    irregular_without(*i),
                    Reverse((kept[*i].amount - usual).abs()),
                )
            });
        match extra {
            Some(i) => kept.remove(i),
            None => break,
        };
    }
    kept
}

/// Whether the dates alone tell a rhythm, in money of any amount that the member did not say they follow.
/// A few repayments of a friend often look like one when an odd gap or an extra payment is let through.
fn dates_agree(regular: &[Transaction], extras: usize) -> bool {
    let gaps = day_gaps(regular);
    let median = median_days(&gaps);
    let is_odd = |gap: &&i64| (Decimal::from(**gap) - median).abs() > Decimal::from(CLOSE_DAYS);
    (gaps.iter().filter(is_odd).count() + extras) * PAYMENTS_PER_EXTRA <= regular.len()
}

/// The days a payment falls on some periods later if it keeps its day. The last day of a month leaves
/// a doubt: 28 February stands for the 28th as well as for the 31st.
fn kept_day(cadence: RecurringCadence, paid: NaiveDate, periods: u32) -> RangeInclusive<NaiveDate> {
    let last_of_month = |date: NaiveDate| {
        let next_month = date.with_day(1)?.checked_add_months(Months::new(1))?;
        next_month.pred_opt()
    };
    let day = recurring::after(cadence, paid, periods);
    let by_month = !matches!(
        cadence,
        RecurringCadence::Weekly | RecurringCadence::Biweekly
    );
    let latest = (by_month && last_of_month(paid) == Some(paid))
        .then(|| last_of_month(day))
        .flatten();
    day..=latest.unwrap_or(day)
}

/// How many days the earlier of two such days would have to move to meet the other.
fn days_apart(a: &RangeInclusive<NaiveDate>, b: &RangeInclusive<NaiveDate>) -> i64 {
    let gap = |from: &NaiveDate, to: &NaiveDate| (*to - *from).num_days();
    gap(a.end(), b.start()).max(gap(b.end(), a.start())).max(0)
}

/// Between the lowest and the highest.
fn spread(values: impl Iterator<Item = i64> + Clone) -> i64 {
    values.clone().max().unwrap_or(0) - values.min().unwrap_or(0)
}

/// The next due date, and how many days after it the payment may still come. Each recent payment tells
/// where the next one falls if it keeps its day. The due date is that of the latest payment whose day
/// another one shares, so a wage paid early before a holiday does not move the next one, while a new
/// day counts from its second payment on. Among the payments of that day, the most frequent date wins.
///
/// Payments without such a day are due one period after the last one. Those that count the days instead
/// (every 28 days, a month drifts away from the calendar) are due that many days after it, once three
/// gaps agree. So are those made twice a month, a little less often than every two weeks. The margin is
/// how late the recent payments came by the same rule, within what a regular gap allows: coming early
/// gives no more time.
fn next_due(
    txs: &[Transaction],
    spans: &[u32],
    cadence: RecurringCadence,
    median_gap: Decimal,
) -> Option<(NaiveDate, i32)> {
    let last = txs.last()?.date;
    let mut days = vec![kept_day(cadence, last, 1)];
    let mut gaps = Vec::new();
    let mut late = Vec::new();
    let mut periods = 1;
    for (pair, span) in txs.windows(2).zip(spans).rev().take(USUAL_DAY_WINDOW - 1) {
        periods += span;
        days.push(kept_day(cadence, pair[0].date, periods));
        if *span == 1 {
            gaps.push((pair[1].date - pair[0].date).num_days());
        }
        let expected = recurring::after(cadence, pair[0].date, *span);
        late.push((pair[1].date - expected).num_days());
    }
    let drift = spread(days.iter().map(|day| (*day.start() - last).num_days()));
    // The first and the fifteenth are often 14 days apart too: only the whole then shows the drift.
    let twice_a_month = cadence == RecurringCadence::Biweekly && {
        let first = recurring::after(cadence, txs.first()?.date, spans.iter().sum());
        median_gap != Decimal::from(14) || (last - first).num_days() > 7
    };
    let counts_days =
        twice_a_month || drift > SAME_DAY_DAYS && spread(gaps.iter().copied()) * 2 <= drift;
    let alike = |day: &RangeInclusive<NaiveDate>| {
        let near = days
            .iter()
            .filter(|other| days_apart(day, other) <= SAME_DAY_DAYS);
        near.map(|near| *near.start()).collect::<Vec<_>>()
    };
    let usual = days.iter().map(alike).find(|alike| alike.len() > 1);
    let usual = usual.filter(|_| !counts_days).and_then(|alike| {
        // `max_by_key` keeps the last of equals: reversed, the latest payment.
        let times = |due: &NaiveDate| days.iter().filter(|day| day.contains(due)).count();
        alike.into_iter().rev().max_by_key(times)
    });
    let mut due = usual.unwrap_or(*days[0].start());
    if usual.is_some() {
        late = days
            .iter()
            .map(|day| (*day.start() - due).num_days())
            .collect();
    } else if counts_days && gaps.len() > 2 {
        let period = median_days(&gaps).ceil().to_u64()?;
        due = last.checked_add_days(Days::new(period))?;
        late = gaps
            .iter()
            .map(|gap| gap - i64::try_from(period).unwrap_or(*gap))
            .collect();
    }
    let latest = late.into_iter().max()?.max(0);
    let allowed = (median_gap * interval_tolerance()).floor().to_i32()?;
    Some((due, i32::try_from(latest).ok()?.min(allowed)))
}

/// Whether an amount is no further out of the known ones, lowest and highest, than a series may vary.
fn in_line((lowest, highest): (Decimal, Decimal), amount: Decimal) -> bool {
    let (one, other) = (lowest.abs(), highest.abs());
    let margin = variable_tolerance();
    amount.is_sign_negative() == highest.is_sign_negative()
        && amount.abs() >= one.min(other) * (Decimal::ONE - margin)
        && amount.abs() <= one.max(other) * (Decimal::ONE + margin)
}

/// Without the latest payment when it may be something else than the regular one, which is still to come:
/// before the usual day, and of an amount out of line with the last ones, as expenses the employer pays
/// back. Once that day has passed without another payment, this one was it.
fn without_undecided(
    mut txs: Vec<Transaction>,
    latitude: Latitude,
    today: NaiveDate,
) -> Vec<Transaction> {
    let Some((last, before)) = txs.split_last() else {
        return txs;
    };
    let Some(usual) = analyse_with(before, latitude) else {
        return txs;
    };
    let recent = before.iter().rev().take(RECENT_WINDOW).map(|t| t.amount);
    let known = recent.clone().min().zip(recent.max());
    let early = last.date < usual.next_due;
    let to_come = recurring::awaited_until(usual.next_due, Some(usual.due_margin_days)) >= today;
    if early && to_come && !known.is_some_and(|known| in_line(known, last.amount)) {
        txs.pop();
    }
    txs
}

pub fn classify_amounts(amounts: &[Decimal], median: Decimal) -> AmountClass {
    let med = median.abs();
    if med.is_zero() {
        return AmountClass::Unstable;
    }
    let max_rel = amounts
        .iter()
        .map(|a| (a.abs() - med).abs() / med)
        .fold(Decimal::ZERO, Decimal::max);
    if max_rel <= fixed_tolerance() {
        AmountClass::Fixed
    } else if max_rel <= variable_tolerance() {
        AmountClass::Variable
    } else {
        AmountClass::Unstable
    }
}

/// 0.45 regularity + 0.35 amount stability + 0.20 volume, rounded half-up to 3 decimals.
pub fn confidence(
    gaps: &[i64],
    median_gap: Decimal,
    recent: &[Decimal],
    median_amount: Decimal,
    occurrences: usize,
) -> Decimal {
    let mean_rel_gap = if gaps.is_empty() {
        Decimal::ZERO
    } else {
        gaps.iter()
            .map(|g| (Decimal::from(*g) - median_gap).abs() / median_gap)
            .sum::<Decimal>()
            / Decimal::from(gaps.len())
    };
    let regularity = clamp01(Decimal::ONE - mean_rel_gap / interval_tolerance());
    let med = median_amount.abs();
    let max_rel_amount = if med.is_zero() {
        Decimal::ONE
    } else {
        recent
            .iter()
            .map(|a| (a.abs() - med).abs() / med)
            .fold(Decimal::ZERO, Decimal::max)
    };
    let stability = clamp01(Decimal::ONE - max_rel_amount / variable_tolerance());
    let extra = Decimal::from(i64::try_from(occurrences).unwrap_or(i64::MAX) - 3);
    let volume = dec("0.4") + dec("0.6") * clamp01(extra / Decimal::from(3));
    let score = dec("0.45") * regularity + dec("0.35") * stability + dec("0.20") * volume;
    let mut rounded = score.round_dp_with_strategy(3, RoundingStrategy::MidpointAwayFromZero);
    rounded.rescale(3);
    rounded
}

fn clean_label(tx: &Transaction) -> String {
    resolved_label(tx).unwrap_or_default()
}

/// A step above 5% (and at least a cent) is a price change.
pub fn is_price_change(previous: Option<Decimal>, current: Decimal) -> bool {
    let Some(previous) = previous.filter(|p| !p.is_zero()) else {
        return false;
    };
    let diff = (current - previous).abs();
    if diff < dec("0.01") {
        return false;
    }
    diff / previous.abs() > price_change_pct()
}

/// Whether the group forms a regular series (fixed or variable amount).
pub fn analyse(txs: &[Transaction]) -> Option<Candidate> {
    analyse_with(txs, Latitude::Strict)
}

/// The amounts without the one furthest from the median.
fn without_the_oddest(amounts: &[Decimal], median: Decimal) -> Vec<Decimal> {
    let mut amounts = amounts.to_vec();
    amounts.sort_by_key(|a| (*a - median).abs());
    amounts.pop();
    amounts
}

fn analyse_with(txs: &[Transaction], latitude: Latitude) -> Option<Candidate> {
    if txs.len() < MIN_OCCURRENCES {
        return None;
    }
    let gaps = day_gaps(txs);
    let median_gap = median_days(&gaps);
    if median_gap <= Decimal::ZERO {
        return None;
    }
    let spans = spans(&gaps, median_gap, latitude)?;
    let cadence = cadence_from_median_days(median_gap)?;
    candidate(txs, latitude, cadence, median_gap, &spans)
}

/// How many days a payment comes after its date one year after another one.
fn days_past_a_year(before: NaiveDate, date: NaiveDate) -> i64 {
    (date - recurring::next(RecurringCadence::Yearly, before)).num_days()
}

/// Whether payments the member does not follow are made once a year. Three of them take two years to
/// come, so two are enough, but they say less: both amounts must be close, whatever the direction. The
/// payee has no other payment.
fn is_once_a_year(txs: &[Transaction]) -> bool {
    let amounts: Vec<Decimal> = txs.iter().map(|t| t.amount).collect();
    let close = || classify_amounts(&amounts, median_amount(&amounts)) == AmountClass::Fixed;
    let mut pairs = txs.windows(2);
    pairs.all(|pair| days_past_a_year(pair[0].date, pair[1].date).abs() <= YEARLY_SLACK_DAYS)
        && (txs.len() >= MIN_OCCURRENCES || close())
}

/// The payments of a yearly series the member follows: from one it already counts, the one that comes
/// closest to its date each year, and nothing the payee is paid in between. Like any followed series, it
/// may stray by 30% of its period, but so far from its date only the usual amount tells it from a fee.
fn year_after_year(payments: &[Transaction], series: i64) -> Vec<Transaction> {
    let allowed = Decimal::from(365) * interval_tolerance();
    let from = |first: &Transaction| {
        let mut kept = vec![first.clone()];
        while let Some(last) = kept.last() {
            let days_off = |t: &Transaction| days_past_a_year(last.date, t.date).abs();
            let stands_for_it = |t: &&Transaction| {
                days_off(t) <= YEARLY_SLACK_DAYS
                    || Decimal::from(days_off(t)) <= allowed
                        && in_line((last.amount, last.amount), t.amount)
            };
            let next = payments.iter().filter(stands_for_it);
            let Some(next) = next.min_by_key(|t| days_off(t)).cloned() else {
                break;
            };
            kept.push(next);
        }
        kept
    };
    let counted = payments
        .iter()
        .filter(|t| t.recurring_series_id == Some(series));
    // Of equals, the one that starts from the latest payment counted.
    counted.map(from).max_by_key(Vec::len).unwrap_or_default()
}

/// The yearly series these payments form. The last one is not over a year old, or it stopped.
fn analyse_yearly(txs: &[Transaction], latitude: Latitude, today: NaiveDate) -> Option<Candidate> {
    let stopped = days_past_a_year(txs.last()?.date, today) > YEARLY_SLACK_DAYS;
    if txs.len() < 2 || stopped {
        return None;
    }
    let spans = vec![1; txs.len() - 1];
    let year = Decimal::from(365);
    candidate(txs, latitude, RecurringCadence::Yearly, year, &spans)
}

/// The series of payments whose dates are regular, unless their amounts are not.
fn candidate(
    txs: &[Transaction],
    latitude: Latitude,
    cadence: RecurringCadence,
    median_gap: Decimal,
    spans: &[u32],
) -> Option<Candidate> {
    let amounts: Vec<Decimal> = txs.iter().map(|t| t.amount).collect();
    let recent = &amounts[amounts.len().saturating_sub(RECENT_WINDOW)..];
    let expected = median_amount(recent);
    let variable = match classify_amounts(recent, expected) {
        AmountClass::Fixed => false,
        AmountClass::Variable => true,
        AmountClass::Unstable => {
            let usual = without_the_oddest(recent, expected);
            let accepted = match latitude {
                Latitude::Strict => false,
                Latitude::Followed => classify_amounts(&usual, expected) != AmountClass::Unstable,
                Latitude::Income => !expected.is_zero(),
            };
            if !accepted {
                return None;
            }
            true
        }
    };
    let min = amounts.iter().copied().min().unwrap_or(expected);
    let max = amounts.iter().copied().max().unwrap_or(expected);
    let confidence = confidence(&day_gaps(txs), median_gap, recent, expected, txs.len());
    let is_varying_income =
        expected.is_sign_positive() && classify_amounts(&amounts, expected) != AmountClass::Fixed;
    let auto_confirm = !variable
        && !is_varying_income
        && latitude == Latitude::Strict
        && cadence != RecurringCadence::Yearly
        && txs.len() >= AUTO_CONFIRM_MIN_OCCURRENCES
        && confidence >= auto_confirm_confidence();
    let last = txs.last()?;
    let (next_due, due_margin_days) = next_due(txs, spans, cadence, median_gap)?;
    // A median follows a new price after a few payments: years, when there is one a year.
    let follows_price = cadence == RecurringCadence::Yearly
        && classify_amounts(recent, expected) != AmountClass::Unstable;
    let expected = if follows_price { last.amount } else { expected };
    // As the columns keep them: the calendar shows them without storing them.
    let cents = |v: Decimal| v.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    Some(Candidate {
        cadence,
        expected_amount: cents(expected),
        amount_min: cents(min),
        amount_max: cents(max),
        is_variable: variable,
        is_varying_income,
        confidence,
        occurrences: txs.len(),
        auto_confirm,
        last_seen: last.date,
        next_due,
        due_margin_days,
        label: clean_label(last),
    })
}

/// The rows of a transfer category, and those without a category whose other leg is in another
/// account: a first import is detected before its transfers are categorised. That leg has no category
/// either, or a transfer one when the money comes in, since a false income costs more than a missed
/// bill. A loan's side of a repayment is no other leg, as when transfers are paired.
fn internal_transfers(
    transactions: &[Transaction],
    categories: &HashSet<i64>,
    loans: &HashSet<i64>,
) -> HashSet<i64> {
    let mut legs: HashMap<Decimal, Vec<&Transaction>> = HashMap::new();
    for t in transactions {
        let candidate = t.category_id.is_none_or(|id| categories.contains(&id));
        if candidate && !loans.contains(&t.account_id) {
            legs.entry(t.amount).or_default().push(t);
        }
    }
    let has_other_leg = |t: &Transaction| {
        legs.get(&-t.amount).is_some_and(|legs| {
            legs.iter().any(|leg| {
                leg.account_id != t.account_id
                    && (leg.category_id.is_none() || t.amount.is_sign_positive())
                    && (leg.date - t.date).num_days().unsigned_abs() <= transfers::MAX_DAY_GAP
            })
        })
    };
    transactions
        .iter()
        .filter(|t| match t.category_id {
            Some(id) => categories.contains(&id),
            None => has_other_leg(t),
        })
        .map(|t| t.id)
        .collect()
}

/// What the detection knows of the payments beside their dates and amounts.
struct Context {
    /// The payments that only move money between two accounts of the member.
    transfers: HashSet<i64>,
    /// The accounts whose money in pays a debt back.
    paid_back: HashSet<i64>,
    /// The series the member follows, and how often each is paid.
    followed: HashMap<i64, RecurringCadence>,
    today: NaiveDate,
}

impl Context {
    fn is_transfer(&self, t: &Transaction) -> bool {
        self.transfers.contains(&t.id)
    }

    /// The series of the group, when the member follows it.
    fn followed_series(&self, group: &[Transaction]) -> Option<(i64, RecurringCadence)> {
        let series = group.iter().rev().find_map(|t| t.recurring_series_id)?;
        Some((series, *self.followed.get(&series)?))
    }

    /// Whether the series the member follows is an expense, when the group is one. Its payee may pay it
    /// back, however often: the payments already counted tell the direction.
    fn followed_expense(&self, group: &[Transaction]) -> Option<bool> {
        let (series, _) = self.followed_series(group)?;
        let counted = group
            .iter()
            .filter(|t| t.recurring_series_id == Some(series));
        let counted: Vec<Decimal> = counted.map(|t| t.amount).collect();
        Some(median_amount(&counted).is_sign_negative())
    }

    /// The payments of the series the member follows, when the group is one, and how far they may stray.
    fn followed_payments(&self, group: &[Transaction]) -> Option<(Latitude, Vec<Transaction>)> {
        let expense = self.followed_expense(group)?;
        let same_way = group
            .iter()
            .filter(|t| t.amount.is_sign_negative() == expense);
        let latitude = if expense {
            Latitude::Followed
        } else {
            Latitude::Income
        };
        Some((latitude, same_way.cloned().collect()))
    }

    /// The group when it is an income: money moved between two accounts of the member is none, unless they
    /// said it is one.
    fn income(&self, group: &[Transaction]) -> Option<(Latitude, Vec<Transaction>)> {
        let is_income = |t: &Transaction| {
            t.amount > Decimal::ZERO
                && !self.is_transfer(t)
                && !self.paid_back.contains(&t.account_id)
        };
        let all = group.iter().all(is_income);
        all.then(|| (Latitude::Income, group.to_vec()))
    }

    /// Whether the payments go one way. A followed series leaves out what goes the other way by itself.
    fn fit_in_one(&self, all: &[Transaction]) -> bool {
        let is_expense = |t: &Transaction| t.amount.is_sign_negative();
        self.followed_expense(all).is_some()
            || all.iter().all(is_expense)
            || !all.iter().any(is_expense)
    }

    /// The identities of each payee, in first-seen order. Paid and paying, it counts as two.
    fn by_payee(&self, transactions: Vec<Transaction>) -> Vec<Vec<Vec<Transaction>>> {
        let groups = group_by_identity(transactions).into_iter();
        let keyed = groups.filter_map(|group| {
            let latest = group.last()?;
            let expense = self.followed_expense(&group);
            let expense = expense.unwrap_or(latest.amount.is_sign_negative());
            let name = normalise(payee_label(latest).as_deref());
            Some(((expense, name), group))
        });
        let payees = in_first_seen_order(keyed).into_iter();
        payees.map(|(_, groups)| groups).collect()
    }
}

/// The payments made once a year, among those that belong to no series found in the recent ones. Money
/// that moves once a year between two accounts of the member, or pays a debt back, is a coincidence
/// unless they follow it.
fn yearly(transactions: &[Transaction], found: &[Detected], context: &Context) -> Vec<Detected> {
    let regular: HashSet<i64> = found
        .iter()
        .flat_map(|(_, group)| group)
        .map(|t| t.id)
        .collect();
    let others = transactions.iter().filter(|t| !regular.contains(&t.id));
    let is_bill = |t: &Transaction| t.amount.is_sign_negative() && !context.is_transfer(t);
    let once_a_year = |group: &[Transaction]| {
        let (latitude, kept) = match context.followed_series(group) {
            Some((series, RecurringCadence::Yearly)) => {
                let (latitude, payments) = context.followed_payments(group)?;
                (latitude, year_after_year(&payments, series))
            }
            // What is left of a series paid more often does not make it a yearly one.
            Some(_) => return None,
            None if !is_once_a_year(group) => return None,
            None => context.income(group).or_else(|| {
                let bills = group.iter().all(is_bill);
                bills.then(|| (Latitude::Strict, group.to_vec()))
            })?,
        };
        let candidate = analyse_yearly(&kept, latitude, context.today)?;
        Some((candidate, kept))
    };
    let mut yearly = Vec::new();
    for groups in context.by_payee(others.cloned().collect()) {
        let (one, alone) = series_of_payee(&groups, context, &once_a_year);
        yearly.extend(one.map_or(alone, |one| vec![one]));
    }
    yearly.retain(|(c, _)| !java_is_blank(&c.label));
    yearly
}

/// The regular series among the transactions. Identities that differ only by their references are one
/// series when their payments in one direction, taken together, are regular, unless two of them are
/// regular alone, or one at another cadence, or they already belong to two series. Those are contracts
/// with one payee, and each identity stands for itself. Internal transfers are not joined: both legs
/// bear the member's name, and one would be an income. A series that joins an identity regular alone
/// keeps the label of that one. Identities regular alone come first, then the income.
///
/// What is not regular that way is looked at again with the [`Latitude`] an income or a followed series
/// has. It comes last, so that it never takes the name of a regular one.
fn candidates(transactions: Vec<Transaction>, context: &Context) -> Vec<Detected> {
    let today = context.today;
    let whole = |group: &[Transaction]| Some((analyse(group)?, group.to_vec()));
    let strict = |group: &[Transaction]| {
        let Some((_, kept)) = context.followed_payments(group) else {
            return whole(group);
        };
        let candidate = analyse(&kept)?;
        // It has ended, and the payee may go on the other way.
        let ended = recurring::is_stale(Some(candidate.next_due), Some(today), candidate.cadence);
        let other_way = || whole(group).filter(|_| ended);
        other_way().or(Some((candidate, kept)))
    };
    let loose = |group: &[Transaction]| {
        strict(group)
            .or_else(|| {
                let followed = context.followed_payments(group);
                let is_new = followed.is_none();
                let (latitude, all) = followed.or_else(|| context.income(group))?;
                let regular = without_extras(&all);
                if is_new && !dates_agree(&regular, all.len() - regular.len()) {
                    return None;
                }
                let kept = without_undecided(regular, latitude, today);
                Some((analyse_with(&kept, latitude)?, kept))
            })
            // Followed, it may be regular only with what the payee paid back.
            .or_else(|| whole(group))
    };
    let mut found = Vec::new();
    let mut joined = Vec::new();
    let mut strayed = Vec::new();
    for groups in context.by_payee(transactions) {
        match series_of_payee(&groups, context, &strict) {
            (Some(one), _) => joined.push(one),
            (None, alone) if alone.is_empty() => {
                let (one, alone) = series_of_payee(&groups, context, &loose);
                strayed.extend(one.map_or(alone, |one| vec![one]));
            }
            (None, alone) => {
                // The bank may start to change the references of a payee whose amounts or days vary too:
                // together, its payments then go on after the ones regular alone.
                let (one, _) = series_of_payee(&groups, context, &loose);
                let last_alone = alone.iter().map(|(c, _)| c.last_seen).max();
                if let Some(one) = one.filter(|(one, _)| Some(one.last_seen) > last_alone) {
                    strayed.push(one);
                    continue;
                }
                let regular: HashSet<i64> =
                    alone.iter().flat_map(|(_, g)| g).map(|t| t.id).collect();
                let others = groups
                    .iter()
                    .filter(|g| g.iter().all(|t| !regular.contains(&t.id)));
                strayed.extend(others.filter_map(|g| loose(g)));
                found.extend(alone);
            }
        }
    }
    for series in [&mut joined, &mut strayed] {
        series.sort_by_key(|(c, _): &Detected| c.expected_amount.is_sign_negative());
    }
    found.extend(joined);
    found.extend(strayed);
    found.retain(|(c, _)| !java_is_blank(&c.label));
    found
}

/// The series one payee's identities form together, when they go one way, or else those each forms alone.
fn series_of_payee(
    groups: &[Vec<Transaction>],
    context: &Context,
    analyse: &dyn Fn(&[Transaction]) -> Option<Detected>,
) -> (Option<Detected>, Vec<Detected>) {
    let is_transfer = |t: &Transaction| context.is_transfer(t);
    let merged = (groups.len() > 1).then(|| {
        let mut all = groups.concat();
        all.sort_by_key(|t| (t.date, t.id));
        all
    });
    // The latest payment decides for the payee: older transfers may show no other leg.
    let merged = merged.filter(|all| !all.last().is_some_and(is_transfer));
    let merged = merged.map(|mut all| {
        all.retain(|t| !is_transfer(t));
        all
    });
    let alone: Vec<Detected> = groups.iter().filter_map(|group| analyse(group)).collect();
    let one_contract = |all: &Vec<Transaction>| {
        let series: HashSet<i64> = all.iter().filter_map(|t| t.recurring_series_id).collect();
        alone.len() < 2
            && series.len() < 2
            && !alone.iter().any(|(_, group)| group.iter().any(is_transfer))
            && context.fit_in_one(all)
    };
    let together = merged.filter(one_contract).and_then(|all| {
        let (mut candidate, all) = analyse(&all)?;
        // An odd payment under an older reference does not take back what this one had earned, unless
        // it makes a varying income of it.
        candidate.auto_confirm |=
            !candidate.is_varying_income && alone.first().is_some_and(|(c, _)| c.auto_confirm);
        candidate.label = match alone.first() {
            Some((c, _)) => c.label.clone(),
            None => all.last().and_then(payee_label)?,
        };
        alone
            .iter()
            .all(|(c, _)| c.cadence == candidate.cadence)
            .then_some((candidate, all))
    });
    (together, alone)
}

/// What the payments say, before anything is written.
struct Findings {
    candidates: Vec<Detected>,
    /// The [`unlinked_copies`] that are in no candidate.
    copies: BTreeMap<i64, i64>,
    /// The series with a payment that was not read: a dividend, or one whose rate is not known yet.
    left_out_of: HashSet<i64>,
    /// The date of the last dividend, by account and payee.
    last_dividends: HashMap<(i64, String), NaiveDate>,
}

impl Findings {
    /// The payment left out may be the last one the series had: it is still paid.
    fn lack_the_last_of(&self, series: &Series, c: &Candidate) -> bool {
        self.left_out_of.contains(&series.id) && series.last_seen_date > Some(c.last_seen)
    }

    /// Dividends start no series. Neither does the older income of a payee whose last payment is a
    /// dividend in the same account: only the recent dividends are recognised, so it most likely is one
    /// too, unless its type says otherwise. A wage of that payee comes in another account.
    fn are_dividends(&self, group: &[Transaction]) -> bool {
        let before_a_dividend = |t: &Transaction| {
            let last = |name| self.last_dividends.get(&(t.account_id, name));
            names(t)
                .into_iter()
                .filter_map(last)
                .any(|date| *date >= t.date)
        };
        group.iter().all(is_dividend)
            || group.iter().all(may_be_dividend) && group.last().is_some_and(before_a_dividend)
    }
}

fn is_dividend(t: &Transaction) -> bool {
    t.tx_type == Some(TransactionType::Dividend)
}

/// A dividend, or a credit that may be one nobody recognised.
fn may_be_dividend(t: &Transaction) -> bool {
    let untold = matches!(t.tx_type, None | Some(TransactionType::Deposit));
    is_dividend(t) || untold && t.amount.is_sign_positive()
}

/// The names a payment's series may bear.
fn names(t: &Transaction) -> [String; 2] {
    [identity_key(t), normalise(payee_label(t).as_deref())]
}

/// The dividend calendar already announces the dividends, from the shares held. Only those of a payee
/// the member has a series of (`answered`, labels by id) are read, so that it still follows them. Its
/// payments tell: a fee or an interest of the same payee is another series, which the dividends would
/// make irregular. Without any, as when it was typed by hand, its label does.
fn without_new_dividends(
    transactions: Vec<Transaction>,
    mut answered: HashMap<i64, String>,
) -> Vec<Transaction> {
    let mut followed = HashSet::new();
    let mut paid = HashSet::new();
    for t in &transactions {
        if let Some(id) = t.recurring_series_id.filter(|id| answered.contains_key(id)) {
            paid.insert(id);
            if may_be_dividend(t) {
                followed.extend(names(t));
            }
        }
    }
    answered.retain(|id, _| !paid.contains(id));
    followed.extend(answered.values().map(|label| normalise(Some(label))));
    followed.remove("");
    transactions
        .into_iter()
        .filter(|t| !is_dividend(t) || names(t).iter().any(|n| followed.contains(n)))
        .collect()
}

/// Looks at the last 400 days, and 800 for what is paid once a year.
async fn find(state: &AppState, member_id: i64, today: NaiveDate) -> AppResult<Findings> {
    let days_ago = |days: u64| {
        let day = today.checked_sub_days(Days::new(days));
        day.unwrap_or(NaiveDate::MIN)
    };
    let from = days_ago(YEARLY_LOOKBACK_DAYS);
    let transactions = repo::member_between(&state.db, member_id, from, today).await?;
    // A series keeps its amount in euros: a payment without a rate waits for a later run.
    let booked: Vec<(i64, Option<i64>)> = transactions
        .iter()
        .map(|t| (t.id, t.recurring_series_id))
        .collect();
    let transactions = repo::known_in_eur(&*state.ledger.prices, today, transactions).await;
    let categories: Vec<i64> = transactions.iter().filter_map(|t| t.category_id).collect();
    let categories = transfers::transfer_category_ids(&state.db, &categories).await?;
    let visible = accounts::find_visible_by_member(&state.db, member_id).await?;
    let of_type = |types: &[AccountType]| -> HashSet<i64> {
        let accounts = visible.iter().filter(|a| types.contains(&a.account_type));
        accounts.map(|a| a.id).collect()
    };
    let loans = of_type(&[AccountType::Loan, AccountType::PeerLoan]);
    let paid_back = of_type(&[
        AccountType::Loan,
        AccountType::PeerLoan,
        AccountType::CreditCard,
    ]);
    // With the dividends: one may be the other leg of a transfer.
    let transfers = internal_transfers(&transactions, &categories, &loans);
    let answered = recurring::answered(&state.db, member_id).await?;
    let mut last_dividends = HashMap::new();
    for t in transactions.iter().filter(|t| is_dividend(t)) {
        // By date, so the last one stays.
        last_dividends.extend(names(t).map(|name| ((t.account_id, name), t.date)));
    }
    let transactions = without_new_dividends(transactions, answered);
    let known: HashSet<i64> = transactions.iter().map(|t| t.id).collect();
    let left_out_of: HashSet<i64> = booked
        .into_iter()
        .filter(|(id, _)| !known.contains(id))
        .filter_map(|(_, series)| series)
        .collect();
    let context = Context {
        transfers,
        paid_back,
        followed: recurring::followed(&state.db, member_id).await?,
        today,
    };
    let mut copies = unlinked_copies(&transactions);
    let recent = transactions
        .iter()
        .filter(|t| t.date >= days_ago(LOOKBACK_DAYS));
    let mut candidates = candidates(recent.cloned().collect(), &context);
    candidates.extend(yearly(&transactions, &candidates, &context));
    for t in candidates.iter().flat_map(|(_, group)| group) {
        copies.remove(&t.id);
    }
    Ok(Findings {
        candidates,
        copies,
        left_out_of,
        last_dividends,
    })
}

/// Upserts the detected series; returns how many were written.
pub async fn detect(state: &AppState, member_id: i64, today: NaiveDate) -> AppResult<i32> {
    // The grouping and the analysis are CPU only: done before the write transaction, so
    // SQLite's writer is held for the writes alone.
    let findings = find(state, member_id, today).await?;
    let candidates = &findings.candidates;
    if candidates.is_empty()
        && findings.copies.is_empty()
        && !recurring::has_dividend_suggestions(&state.db, member_id).await?
    {
        return Ok(0);
    }
    let mut upserted = 0;
    let mut conn = state.db.begin().await?;
    // Before any row: a sync takes the member first, and a new series needs them after the rows of
    // the others are linked. Two detections at once would also start the same series twice.
    members::lock_no_key(&mut conn, member_id).await?;
    let mut series = recurring::lock_by_label(&mut conn.as_handle(), member_id).await?;
    let deleted = recurring::delete_dividend_suggestions(&mut conn.as_handle(), member_id).await?;
    series.retain(|_, s| !deleted.contains(&s.id));
    let mut labels: HashSet<String> = series.keys().cloned().collect();
    let stored: HashSet<i64> = series.values().map(|s| s.id).collect();
    let existing = assign(&mut series, candidates, today);
    // One label is one series: a second candidate cannot start another under the same name.
    let detected: Vec<_> = candidates
        .iter()
        .zip(existing)
        .filter(|((c, group), existing)| {
            existing.is_some()
                || !findings.are_dividends(group) && labels.insert(recurring::label_key(&c.label))
        })
        .collect();
    let held = held_back(&series, &detected, today);
    for (i, ((candidate, group), existing)) in detected.into_iter().enumerate() {
        let known = existing.as_ref();
        if known.is_some_and(|s| findings.lack_the_last_of(s, candidate)) {
            continue;
        }
        // What the member typed already counts this payment: they decide which one to keep.
        let suggested = existing
            .as_ref()
            .is_none_or(|s| s.status == RecurringStatus::Suggested);
        let auto_confirm = suggested
            && candidate.auto_confirm
            && !held.contains(&i)
            && !findings.are_dividends(group);
        if upsert(
            state,
            &mut conn.as_handle(),
            existing,
            member_id,
            candidate,
            group,
            auto_confirm,
        )
        .await?
        {
            upserted += 1;
        }
    }
    // The member may have deleted a series since its payments were read.
    let copies = findings.copies.into_iter();
    for (row, series) in copies.filter(|(_, s)| stored.contains(s)) {
        link(&mut conn.as_handle(), series, &[row]).await?;
    }
    conn.commit().await?;
    Ok(upserted)
}

/// The followed series as a detection would leave them now. Not every sync runs one, and a payment that
/// already came is no longer due. Nothing is written.
pub async fn followed_today(
    state: &AppState,
    member_id: i64,
    today: NaiveDate,
) -> AppResult<Vec<Series>> {
    let findings = find(state, member_id, today).await?;
    let mut series = recurring::series_of_member(&state.db, member_id, None).await?;
    let mut by_label: HashMap<String, Series> = series
        .iter()
        .map(|s| (recurring::label_key(&s.label), s.clone()))
        .collect();
    let existing = assign(&mut by_label, &findings.candidates, today);
    for ((candidate, group), existing) in findings.candidates.iter().zip(existing) {
        let known = series
            .iter_mut()
            .find(|s| existing.as_ref().is_some_and(|e| e.id == s.id));
        if let Some(s) = known.filter(|s| !findings.lack_the_last_of(s, candidate)) {
            bring_up_to_date(s, candidate, group);
        }
    }
    series.retain(|s| s.status == RecurringStatus::Confirmed);
    Ok(series)
}

/// Detects again around an account leaving the budget: before, so that the payments of another copy
/// join their series, and after, since what is left may be regular on its own now. A failure is
/// logged: it must not keep the member from hiding or deleting the account.
pub async fn refresh(state: &AppState, member_id: i64) {
    if let Err(e) = detect(state, member_id, state.clock.today()).await {
        tracing::warn!("Recurring detection skipped for member {member_id}: {e}");
    }
}

/// A second connection doubles each payment, so the payee is no longer regular. The copies of the
/// payments of a series belong to it too, and keep it when the first account is hidden: the series of
/// each copy, by row. A copy is in another account, with the same amount within [`COPY_DAYS`], under
/// the same identity, or else for the same payee, since a reference may change with each payment.
/// When the payments it may copy belong to several series, it joins none.
fn unlinked_copies(transactions: &[Transaction]) -> BTreeMap<i64, i64> {
    let mut linked: HashMap<Decimal, Vec<(&Transaction, i64)>> = HashMap::new();
    for t in transactions {
        if let Some(series) = t.recurring_series_id {
            linked.entry(t.amount).or_default().push((t, series));
        }
    }
    let copied = |t: &Transaction, name: &dyn Fn(&Transaction) -> String| {
        let key = name(t);
        linked
            .get(&t.amount)
            .into_iter()
            .flatten()
            .filter(|(l, _)| {
                !key.is_empty()
                    && l.account_id != t.account_id
                    && (l.date - t.date).num_days().abs() <= COPY_DAYS
                    && name(l) == key
            })
            .map(|(_, series)| *series)
            .collect::<HashSet<i64>>()
    };
    transactions
        .iter()
        .filter(|t| t.recurring_series_id.is_none())
        .filter_map(|t| {
            let mut series = copied(t, &identity_key);
            if series.is_empty() {
                series = copied(t, &|t| normalise(payee_label(t).as_deref()));
            }
            match Vec::from_iter(series)[..] {
                [one] => Some((t.id, one)),
                _ => None,
            }
        })
        .collect()
}

/// The series each candidate continues; one series goes to one candidate at most. In order: the one
/// with its label its payments are linked to, the one they are linked to, the one with its label and
/// direction, and the one with its label in the other direction, when it was typed by hand with the
/// wrong sign or has ended. The links come before the label because the label may be another payee's:
/// the member can rename a series, and both directions of one payee share a name. Payments that ended
/// still give way to a payee with that label, which could not be listed otherwise.
fn assign(
    series: &mut HashMap<String, Series>,
    candidates: &[(Candidate, Vec<Transaction>)],
    today: NaiveDate,
) -> Vec<Option<Series>> {
    type Take<'a> =
        &'a dyn Fn(&mut HashMap<String, Series>, &Candidate, &[Transaction]) -> Option<Series>;
    let labels: HashSet<String> = candidates
        .iter()
        .map(|(c, _)| recurring::label_key(&c.label))
        .collect();
    let ended = |c: &Candidate| recurring::is_stale(Some(c.next_due), Some(today), c.cadence);
    let rules: [Take; 4] = [
        &|series, c, group| {
            labelled(series, c, |s| {
                group.iter().any(|t| t.recurring_series_id == Some(s.id))
            })
        },
        &|series, c, group| continued(series, group, |label| !(ended(c) && labels.contains(label))),
        &|series, c, _| labelled(series, c, |s| same_direction(s, c)),
        &|series, c, _| {
            labelled(series, c, |s| {
                // An amount typed from memory is near, not exact.
                let gap = (s.expected_amount.abs() - c.expected_amount.abs()).abs();
                let wrong_sign = gap <= s.expected_amount.abs() * variable_tolerance();
                // Only a detected series ends: the due date of a typed one never moves.
                let ended = s.status != RecurringStatus::Ignored
                    && recurring::is_stale(s.next_due_date, Some(today), s.cadence);
                if s.confidence.is_none() {
                    wrong_sign
                } else {
                    ended
                }
            })
        },
    ];
    let mut existing = vec![None; candidates.len()];
    for take in rules {
        for (slot, (c, group)) in existing.iter_mut().zip(candidates) {
            if slot.is_none() {
                *slot = take(series, c, group);
            }
        }
    }
    existing
}

/// Takes the series with the candidate's label when it fits. Two payments a year apart do not change
/// the cadence of a series the member follows.
fn labelled(
    series: &mut HashMap<String, Series>,
    c: &Candidate,
    fits: impl Fn(&Series) -> bool,
) -> Option<Series> {
    let key = recurring::label_key(&c.label);
    let keeps_cadence = |s: &Series| {
        c.cadence != RecurringCadence::Yearly
            || s.cadence == c.cadence
            || s.status != RecurringStatus::Confirmed
    };
    if series
        .get(&key)
        .is_some_and(|s| fits(s) && keeps_cadence(s))
    {
        series.remove(&key)
    } else {
        None
    }
}

fn same_direction(s: &Series, c: &Candidate) -> bool {
    s.expected_amount.is_sign_negative() == c.expected_amount.is_sign_negative()
}

/// The detected payments that a series typed by hand under another name already counts, by index.
/// Each typed series holds back one: the payment it already does, else the one of the payee it was
/// typed for, else the closest amount. On a tie, the last one: the payments whose references change
/// come after the others, and those are the ones the member had to type. A payment ignored after the
/// series was typed still counts as held back, since the member kept the typed one instead. One
/// ignored before says nothing about it.
fn held_back(
    series: &HashMap<String, Series>,
    detected: &[(&Detected, Option<Series>)],
    today: NaiveDate,
) -> HashSet<usize> {
    let mut claims = Vec::new();
    for (i, ((c, group), existing)) in detected.iter().enumerate() {
        if !c.auto_confirm {
            continue;
        }
        for s in series.values().filter(|s| typed_alike(s, c, group, today)) {
            let already = match existing {
                None => false,
                Some(e) if e.status == RecurringStatus::Suggested => true,
                Some(e) if e.status == RecurringStatus::Ignored && e.id > s.id => true,
                Some(_) => continue,
            };
            let gap = (s.expected_amount - c.expected_amount).abs();
            claims.push((!already, s.counterparty.is_none(), gap, s.id, Reverse(i)));
        }
    }
    claims.sort_unstable();
    let mut taken = HashSet::new();
    let mut held = HashSet::new();
    for (.., typed, Reverse(i)) in claims {
        if !held.contains(&i) && taken.insert(typed) {
            held.insert(i);
        }
    }
    held
}

/// Never detected, not for another counterparty, same direction, cadence and amount, due the same
/// day give or take [`TYPED_DUE_DAYS`] when the member typed one, and both still going on. One recent
/// payment on that day is enough: a salary comes early before a holiday, and the member may type the
/// usual day as well as the last one. Another bill paid once near that day waits a little longer.
fn typed_alike(s: &Series, c: &Candidate, group: &[Transaction], today: NaiveDate) -> bool {
    let stale = |due: NaiveDate| recurring::is_stale(Some(due), Some(today), c.cadence);
    let same_day = |typed: NaiveDate| {
        group.iter().rev().take(RECENT_WINDOW).any(|t| {
            let due = recurring::next(c.cadence, t.date);
            let (mut early, late) = (typed.min(due), typed.max(due));
            while (late - early).num_days() > TYPED_DUE_DAYS {
                early = recurring::next(c.cadence, early);
            }
            (early - late).num_days() <= TYPED_DUE_DAYS
        })
    };
    let same_payee = |typed: &String| {
        let key = |name: &str| merchants::match_key(&merchants::normalize(Some(name), None));
        let (typed, found) = (key(typed), key(&c.label));
        found.contains(&typed) || typed.contains(&found)
    };
    s.confidence.is_none()
        && s.status == RecurringStatus::Confirmed
        && s.cadence == c.cadence
        && same_direction(s, c)
        && !is_price_change(Some(s.expected_amount), c.expected_amount)
        && s.counterparty.as_ref().is_none_or(same_payee)
        && !stale(c.next_due)
        && s.next_due_date
            .is_none_or(|due| !stale(due) && same_day(due))
}

/// Takes the series the group's payments already belong to, when it bears another label: the member
/// renamed it, or the bank started or stopped changing the reference. The latest linked payment
/// decides.
fn continued(
    series: &mut HashMap<String, Series>,
    group: &[Transaction],
    fits: impl Fn(&str) -> bool,
) -> Option<Series> {
    let label = group
        .iter()
        .rev()
        .filter_map(|t| t.recurring_series_id)
        .find_map(|id| series.iter().find(|(_, s)| s.id == id))
        .map(|(label, _)| label.clone())
        .filter(|label| fits(label))?;
    series.remove(&label)
}

/// Whether the group has a payment the series does not know. One the bank books on another day, or that a
/// second connection also brings, is linked to it already.
fn brings_new(series: &Series, group: &[Transaction]) -> bool {
    let is_new = |t: &Transaction| {
        t.recurring_series_id != Some(series.id) && Some(t.date) > series.last_seen_date
    };
    group.iter().any(is_new)
}

async fn upsert(
    state: &AppState,
    conn: &mut DbHandle<'_>,
    existing: Option<Series>,
    member_id: i64,
    c: &Candidate,
    group: &[Transaction],
    auto_confirm: bool,
) -> AppResult<bool> {
    if let Some(ignored) = existing
        .as_ref()
        .filter(|s| s.status == RecurringStatus::Ignored)
    {
        // Linked, the payment is no longer new once the member follows the series again: what they
        // had typed ends here, or it would stand until the one after.
        if ignored.edited && brings_new(ignored, group) {
            recurring::end_edit(&mut *conn, ignored.id).await?;
        }
        link(conn, ignored.id, &unlinked(group, ignored.id)).await?;
        return Ok(false);
    }
    let mut series = existing.unwrap_or_else(|| Series {
        id: 0,
        label: c.label.clone(),
        counterparty: None,
        expected_amount: c.expected_amount,
        cadence: c.cadence,
        status: RecurringStatus::Suggested,
        next_due_date: None,
        last_seen_date: None,
        category_id: None,
        category_name: None,
        category_color: None,
        category_icon: None,
        confidence: None,
        amount_min: None,
        amount_max: None,
        is_variable: false,
        previous_amount: None,
        price_changed_at: None,
        auto_confirmed: false,
        edited: false,
        amount_typed: false,
        due_margin_days: None,
    });
    bring_up_to_date(&mut series, c, group);
    if auto_confirm {
        series.status = RecurringStatus::Confirmed;
        series.auto_confirmed = true;
    }
    let id = recurring::save(&mut *conn, member_id, &series, state.clock.now()).await?;
    link(conn, id, &unlinked(group, id)).await?;
    Ok(true)
}

/// What the payments change in a series, apart from its silent confirmation.
fn bring_up_to_date(series: &mut Series, c: &Candidate, group: &[Transaction]) {
    // The member followed what they paid, not what the payee now pays them. A series they typed is
    // theirs, whatever sign they gave it.
    if c.is_varying_income && !same_direction(series, c) && series.confidence.is_some() {
        series.status = RecurringStatus::Suggested;
        series.auto_confirmed = false;
    }
    // What the member typed stays until there is a new payment, however often the detection runs.
    if !series.edited || brings_new(series, group) {
        observe(series, c, group);
    }
}

fn observe(series: &mut Series, c: &Candidate, group: &[Transaction]) {
    let latest = group.last().expect("a detected group is never empty");
    series.counterparty.clone_from(&latest.counterparty);
    if !typed_and_paid(series, c, latest.amount) {
        // From an amount the member typed, it is no change of what the payee asks. Nor is it one in an
        // income that varies.
        if !series.amount_typed
            && !c.is_varying_income
            && is_price_change(Some(series.expected_amount), c.expected_amount)
        {
            series.previous_amount = Some(series.expected_amount);
            series.price_changed_at = Some(c.last_seen);
        }
        series.expected_amount = c.expected_amount;
        series.amount_typed = false;
    }
    // No margin: the date is the member's, or follows from theirs. It stands until a new payment.
    let theirs = series.due_margin_days.is_none();
    let paid_since = series.last_seen_date != Some(c.last_seen) || series.cadence != c.cadence;
    let first = series.confidence.is_none();
    let typed = series.edited || first;
    let days_after_last = |due: NaiveDate| Decimal::from((due - c.last_seen).num_days());
    // Nearer to the last payment than a regular gap allows, it was that of this one.
    let earliest = days_after_last(c.next_due) * interval_tolerance();
    let mut still_typed = false;
    match series.next_due_date.filter(|_| theirs) {
        Some(_) if !typed && !paid_since => {}
        // A payment on the day the member typed says they are right: the older ones no longer count.
        Some(due) if typed && (due - c.last_seen).num_days().abs() <= SAME_DAY_DAYS => {
            series.next_due_date = Some(recurring::next(c.cadence, due));
        }
        // Typed for a series not detected until now, it is that of the payment to come. Like an edit,
        // it stands until then.
        Some(due) if first && due != c.next_due && days_after_last(due) > earliest => {
            still_typed = true;
        }
        _ => {
            series.next_due_date = Some(c.next_due);
            series.due_margin_days = Some(c.due_margin_days);
        }
    }
    series.edited = still_typed;
    series.amount_min = Some(c.amount_min);
    series.amount_max = Some(c.amount_max);
    series.is_variable = c.is_variable;
    series.confidence = Some(c.confidence);
    series.cadence = c.cadence;
    series.last_seen_date = Some(c.last_seen);
}

/// The detected amount is a median, which a new price moves only once paid several times. A member
/// who typed that price beforehand is right from its first payment on, as long as the last payment
/// is nearer to the typed amount than to the median.
fn typed_and_paid(series: &Series, c: &Candidate, latest: Decimal) -> bool {
    let gap = |amount: Decimal| (latest - amount).abs();
    series.amount_typed
        && !is_price_change(Some(series.expected_amount), latest)
        && gap(series.expected_amount) < gap(c.expected_amount)
}

/// The rows of the group that are not linked to the series yet.
fn unlinked(group: &[Transaction], series: i64) -> Vec<i64> {
    group
        .iter()
        .filter(|t| t.recurring_series_id != Some(series))
        .map(|t| t.id)
        .collect()
}

async fn link(conn: &mut DbHandle<'_>, series: i64, rows: &[i64]) -> AppResult<()> {
    if !rows.is_empty() {
        crate::db::query("UPDATE \"transaction\" SET recurring_series_id = $1 WHERE id = ANY($2)")
            .bind(series)
            .bind(rows)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_amount_divides_like_big_decimal() {
        assert_eq!(
            median_amount(&[dec("-9.99"), dec("-10.00")]).to_string(),
            "-9.995"
        );
        assert_eq!(
            median_amount(&[dec("-10.00"), dec("-12.00")]).to_string(),
            "-11.00"
        );
        assert_eq!(
            median_amount(&[dec("1"), dec("2"), dec("9")]).to_string(),
            "2"
        );
    }

    #[test]
    fn normalise_collapses_case_and_whitespace() {
        assert_eq!(normalise(Some("  NETFLIX   EU \t")), "netflix eu");
        assert_eq!(normalise(None), "");
    }

    #[test]
    fn price_change_needs_more_than_five_percent_and_a_cent() {
        assert!(is_price_change(Some(dec("-10.00")), dec("-11.00")));
        assert!(!is_price_change(Some(dec("-10.00")), dec("-10.40")));
        assert!(!is_price_change(Some(dec("0.10")), dec("0.105")));
        assert!(!is_price_change(None, dec("-11.00")));
        assert!(!is_price_change(Some(Decimal::ZERO), dec("-11.00")));
    }

    #[test]
    fn cadence_matches_the_closest_period_within_a_quarter() {
        assert_eq!(
            cadence_from_median_days(dec("31")),
            Some(RecurringCadence::Monthly)
        );
        assert_eq!(
            cadence_from_median_days(dec("7")),
            Some(RecurringCadence::Weekly)
        );
        assert_eq!(cadence_from_median_days(dec("200")), None);
    }

    fn day(text: &str) -> NaiveDate {
        text.parse().expect("a date literal")
    }

    fn make_tx(
        id: i64,
        date: &str,
        description: &str,
        counterparty: Option<&str>,
        merchant_label: Option<&str>,
    ) -> Transaction {
        Transaction {
            id,
            account_id: 1,
            date: day(date),
            description: description.to_owned(),
            amount: dec("-19.99"),
            kind: None,
            category: None,
            category_id: None,
            category_manual: false,
            counterparty: counterparty.map(str::to_owned),
            merchant_label: merchant_label.map(str::to_owned),
            merchant_brand_id: None,
            ai_suggested_category_id: None,
            ai_confidence: None,
            external_id: None,
            recurring_series_id: None,
            native_currency: "EUR".to_owned(),
            created_at: chrono::DateTime::<chrono::Utc>::default(),
            is_manual: false,
            budget_neutral: false,
            external_transaction_id: None,
            tx_type: None,
            ticker: None,
            name: None,
            quantity: None,
            price_per_unit: None,
            fees: None,
        }
    }

    #[test]
    fn identity_and_label_fall_back_to_normalized_description_without_merchant_or_counterparty() {
        let sepa = make_tx(
            1,
            "2026-02-01",
            "  PRLV SEPA FREE MOBILE 01/02/2026 987654  ",
            None,
            None,
        );
        assert_eq!(identity_key(&sepa), "free mobile");
        assert_eq!(clean_label(&sepa), "Free Mobile");

        let card = make_tx(
            2,
            "2026-01-05",
            "CB NETFLIX.COM 05/01/2026 123456******7",
            Some("\t "),
            Some("   "),
        );
        assert_eq!(identity_key(&card), "netflix.com");
        assert_eq!(clean_label(&card), "Netflix.com");

        let blank = make_tx(3, "2026-01-05", "   \t  ", None, None);
        assert_eq!(identity_key(&blank), "");
        assert_eq!(clean_label(&blank), "");
    }

    #[test]
    fn identity_key_precedence_keeps_merchant_label_then_counterparty_before_description() {
        let with_label = make_tx(
            1,
            "2026-01-05",
            "PRLV SEPA OTHER 05/01/2026 1001",
            Some("SPOTIFY AB"),
            Some("  Spotify  "),
        );
        assert_eq!(identity_key(&with_label), "spotify");
        assert_eq!(clean_label(&with_label), "Spotify");

        let with_counterparty = make_tx(
            2,
            "2026-01-05",
            "PRLV SEPA OTHER 05/01/2026 1002",
            Some("  EDF   SA "),
            Some("   "),
        );
        assert_eq!(identity_key(&with_counterparty), "edf sa");
        assert_eq!(clean_label(&with_counterparty), "EDF   SA");

        let from_description = make_tx(
            3,
            "2026-01-05",
            "PRLV SEPA NAVIGO 05/10/2025 1001",
            Some("   "),
            None,
        );
        assert_eq!(identity_key(&from_description), "navigo");
        assert_eq!(clean_label(&from_description), "Navigo");
    }

    #[test]
    fn group_by_identity_merges_unenriched_descriptions_with_varying_dates_and_enriched_rows() {
        let txs = vec![
            make_tx(
                3,
                "2025-12-05",
                "PRLV SEPA NAVIGO 05/12/2025 1003",
                None,
                None,
            ),
            make_tx(
                1,
                "2025-10-05",
                "PRLV SEPA NAVIGO 05/10/2025 1001",
                None,
                None,
            ),
            make_tx(
                4,
                "2026-01-05",
                "NAVIGO PASS JANVIER",
                Some("IDF MOBILITES"),
                Some("Navigo"),
            ),
            make_tx(
                2,
                "2025-11-05",
                "PRLV SEPA NAVIGO 05/11/2025 1002",
                None,
                None,
            ),
        ];

        let groups = group_by_identity(txs);
        assert_eq!(groups.len(), 1);
        let ids: Vec<i64> = groups[0].iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![1, 2, 3, 4]);

        let candidate = analyse(&groups[0]).expect("expected recurring candidate");
        assert_eq!(candidate.label, "Navigo");
        assert_eq!(candidate.cadence, RecurringCadence::Monthly);
        assert_eq!(candidate.occurrences, 4);
        assert!(candidate.auto_confirm);
    }

    #[test]
    fn group_by_identity_skips_blank_descriptions_and_keeps_opaque_dated_rows_separate() {
        let opaque_oct = make_tx(3, "2025-10-05", "CB 05/10/2025 123456******7", None, None);
        assert_eq!(identity_key(&opaque_oct), "cb 05/10/2025 123456******7");
        assert_eq!(clean_label(&opaque_oct), "Cb 05/10/2025 123456******7");

        let txs = vec![
            make_tx(1, "2025-10-05", "", None, None),
            make_tx(2, "2025-11-05", "   \t  ", Some(" "), Some("")),
            opaque_oct,
            make_tx(4, "2025-11-05", "CB 05/11/2025 123456******7", None, None),
            make_tx(5, "2025-12-05", "CB 05/12/2025 123456******7", None, None),
        ];

        let groups = group_by_identity(txs);
        assert_eq!(groups.len(), 3);
        assert!(groups.iter().all(|g| g.len() == 1));
        assert!(groups.iter().all(|g| analyse(g).is_none()));
    }

    fn paid_on(dates: &[&str]) -> Vec<Transaction> {
        let paid = |(id, date): (i64, &&str)| make_tx(id, date, "ACME PAYROLL", None, None);
        (1..).zip(dates).map(paid).collect()
    }

    #[test]
    fn the_next_payment_is_due_on_the_usual_day() {
        for (name, dates, due, margin) in [
            (
                "always the same day",
                vec!["2025-10-05", "2025-11-05", "2025-12-05"],
                "2026-01-05",
                0,
            ),
            (
                "the first of the month, once the day before",
                vec![
                    "2025-09-01",
                    "2025-10-01",
                    "2025-11-01",
                    "2025-12-01",
                    "2025-12-31",
                ],
                "2026-02-01",
                0,
            ),
            (
                "the last day, a short month in between",
                vec!["2025-12-31", "2026-01-31", "2026-02-28", "2026-03-31"],
                "2026-04-30",
                0,
            ),
            (
                "the last day, seen from February",
                vec!["2025-11-30", "2025-12-31", "2026-01-31", "2026-02-28"],
                "2026-03-31",
                0,
            ),
            (
                "the 30th, seen from February",
                vec!["2025-11-30", "2025-12-30", "2026-01-30", "2026-02-28"],
                "2026-03-30",
                0,
            ),
            (
                "the 28th, seen from February",
                vec!["2025-11-28", "2025-12-28", "2026-01-28", "2026-02-28"],
                "2026-03-28",
                0,
            ),
            (
                "every 28 days",
                vec![
                    "2025-09-20",
                    "2025-10-18",
                    "2025-11-15",
                    "2025-12-13",
                    "2026-01-10",
                ],
                "2026-02-07",
                0,
            ),
            (
                "every other Friday, once on Wednesday",
                vec!["2025-10-17", "2025-10-31", "2025-11-14", "2025-11-26"],
                "2025-12-12",
                0,
            ),
            (
                "a new day, paid once",
                vec!["2025-09-26", "2025-10-26", "2025-11-26", "2026-01-02"],
                "2026-01-26",
                7,
            ),
            (
                "a new day, paid twice",
                vec![
                    "2025-09-26",
                    "2025-10-26",
                    "2025-11-26",
                    "2026-01-02",
                    "2026-02-02",
                ],
                "2026-03-02",
                0,
            ),
            (
                "a margin no longer than a regular gap allows",
                vec![
                    "2025-09-01",
                    "2025-10-01",
                    "2025-11-01",
                    "2025-12-09",
                    "2026-01-16",
                ],
                "2026-02-01",
                10,
            ),
            (
                "a day or two apart, once much later",
                vec!["2025-09-11", "2025-10-10", "2025-11-12", "2025-12-22"],
                "2026-01-12",
                9,
            ),
            (
                "the 15th and the last day",
                vec![
                    "2025-10-15",
                    "2025-10-31",
                    "2025-11-15",
                    "2025-11-30",
                    "2025-12-15",
                    "2025-12-31",
                ],
                "2026-01-15",
                1,
            ),
            (
                "the first and the 15th",
                vec![
                    "2025-09-01",
                    "2025-09-15",
                    "2025-10-01",
                    "2025-10-15",
                    "2025-11-01",
                    "2025-11-15",
                    "2025-12-01",
                    "2025-12-15",
                    "2026-01-01",
                ],
                "2026-01-16",
                2,
            ),
            (
                "no usual day",
                vec!["2025-10-02", "2025-11-08", "2025-12-14"],
                "2026-01-14",
                6,
            ),
        ] {
            let found = analyse(&paid_on(&dates)).expect(name);
            assert_eq!(
                (found.next_due, found.due_margin_days),
                (day(due), margin),
                "{name}"
            );
        }
    }

    #[test]
    fn periods_are_counted_from_the_date_itself() {
        let end = day("2026-01-31");
        assert_eq!(
            recurring::after(RecurringCadence::Monthly, end, 2),
            day("2026-03-31")
        );
        assert_eq!(
            recurring::after(RecurringCadence::Biweekly, end, 2),
            day("2026-02-28")
        );
    }

    #[test]
    fn the_extra_payment_is_the_one_out_of_rhythm() {
        let wages = [
            "2025-08-20",
            "2025-09-20",
            "2025-10-20",
            "2025-11-20",
            "2025-12-20",
        ];
        let mut paid = wages.to_vec();
        paid.insert(4, "2025-12-02");
        let kept = without_extras(&paid_on(&paid));
        assert_eq!(
            kept.iter().map(|t| t.date).collect::<Vec<_>>(),
            wages.map(day)
        );
    }

    /// Beside three or four wages only, an extra payment weighs on the usual gap itself.
    #[test]
    fn the_extra_payment_of_a_young_series_is_found_whatever_its_day() {
        let wages = ["2025-10-20", "2025-11-20", "2025-12-20", "2026-01-20"];
        for extra in (1..30).map(|days| day("2025-12-20") + Days::new(days)) {
            let mut paid = paid_on(&wages);
            paid[..].iter_mut().for_each(|t| t.amount = dec("2000"));
            let mut refund = paid[2].clone();
            (refund.date, refund.amount) = (extra, dec("45"));
            paid.insert(3, refund);
            let kept = without_extras(&paid);
            let dates: Vec<_> = kept.iter().map(|t| t.date).collect();
            assert_eq!(dates, wages.map(day), "{extra}");
        }
    }

    /// One a day, and a fifth one on the day of the fourth: trying without each of them in turn is slow.
    #[test]
    fn hundreds_of_payments_are_not_searched_for_an_extra_one() {
        let mut paid = paid_on(&["2025-01-01"; 500]);
        for (nth, t) in (0..).zip(&mut paid) {
            t.date = t.date + Days::new(nth - nth / 5);
        }
        assert_eq!(without_extras(&paid).len(), paid.len());
    }

    #[test]
    fn a_payee_that_often_pays_twice_a_month_has_no_monthly_rhythm() {
        let mut paid = vec![
            "2025-08-20",
            "2025-09-20",
            "2025-10-20",
            "2025-11-20",
            "2025-12-20",
        ];
        paid.extend(["2025-09-02", "2025-10-02", "2025-11-02"]);
        paid.sort_unstable();
        let kept = without_extras(&paid_on(&paid));
        assert_eq!(analyse_with(&kept, Latitude::Income), None);
    }
}
