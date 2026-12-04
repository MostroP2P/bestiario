//! A snapshot in one pass — `docs/NOSTR-PUBLICATION.md` §5–§7.
//!
//! Every document of a publication run, computed from one reading of the
//! archive and sharing one `snapshot_id`: the window documents of §6.1,
//! carrying the SPEC §10 metric records verbatim; the per-instance `orders`
//! documents of §6.1.1, which are window documents narrowed to one scope;
//! and the series partitions of §6.2 in their columnar form. Each comes
//! with the hash of §5, taken over its `payload` alone — the figures, never
//! the clock around them — so that "did this document change" is a question
//! about the answer.
//!
//! # One aggregation, not two
//!
//! A series partition is a series. It goes through [`crate::series`] for
//! every column rather than through a second implementation here, because
//! two ways of computing the same figure are two answers under one heading
//! the moment they drift. What this module adds is the *shape*: the
//! columns declared once, the rows one per bucket, and the absence rule.
//!
//! # Absence
//!
//! `null` is absence and never zero (§6.3). A bucket the archive can speak
//! for that saw nothing has real zeros for its counts and `null` for its
//! rates, exactly as the daily reports print `0` and `—`. A bucket outside
//! coverage is `null` in every column, counts included: a relay keeps
//! orders for about a fortnight, and a series that reached back before the
//! first backfill would otherwise draw a flat line at zero across a period
//! the network was trading — the single most misleading thing this system
//! could publish. A partition entirely outside coverage is no document.
//!
//! The same rule applies at the other end, twice over. A partition spans a
//! whole calendar month or year, so the last one has buckets that have not
//! happened yet, and — when the archive's extent was read — buckets past
//! its last stored event; both are `null` in every column, and a partition
//! wholly past the ceiling is no document at all. Publishing zeros for
//! tomorrow would draw the same flat line as publishing zeros for a period
//! nobody indexed, and a chart that dips to zero for the rest of the month
//! is the more convincing of the two lies. It would also contradict the
//! `coverage` block of §5, which is the one thing telling a client what
//! the zeros mean.

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::activity::{self, Order};
use crate::bucket::Coverage;
use crate::metric::{Metric, MetricKind, Value};
use crate::series::{self, Data};
use crate::window::{Period, Window};
use crate::{compare, instances, market, summary, timing};

use super::address::{
    Address, Bucket, Partition as Slot, Report, Resolution, Scope, Window as Span,
};
use super::document::{Envelope, Run, rfc3339};

/// A half-open span as the documents write it: RFC 3339, UTC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Range {
    pub from: String,
    pub until: String,
}

impl Range {
    fn of(window: Window) -> Self {
        Self {
            from: rfc3339(window.from),
            until: rfc3339(window.until),
        }
    }
}

/// The `payload` of a window document (§6.1): the SPEC §10 envelope minus
/// its `generated_at`, which belongs to the run.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WindowPayload {
    pub range: Range,
    pub metrics: Vec<Metric>,
}

/// The payload of a window document over `window`.
pub fn window_payload(window: Window, metrics: &[Metric]) -> WindowPayload {
    WindowPayload {
        range: Range::of(window),
        metrics: metrics.to_vec(),
    }
}

/// One column of a series partition: its name and, declared once rather
/// than once per cell, what kind of figure it is.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<MetricKind>,
    pub unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The `payload` of a series partition (§6.2).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeriesPayload {
    pub period: Range,
    pub resolution: String,
    pub columns: Vec<Column>,
    /// One row per bucket of the period, ascending, none skipped; the
    /// first cell is the bucket's key.
    pub rows: Vec<Vec<serde_json::Value>>,
}

/// A computed series partition: its payload and the hash of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Partition {
    pub address: Address,
    pub period: Window,
    pub payload: SeriesPayload,
    pub hash: String,
}

/// The lowercase hex SHA-256 of `payload`'s deterministic serialisation.
///
/// Deterministic because serde writes struct fields in declaration order
/// and `serde_json` renders every float the shortest way that round-trips,
/// which is also how the SPEC §10 report renders it: the same figures give
/// the same bytes whichever run produced them.
pub fn hash_of(payload: &impl Serialize) -> String {
    let bytes = serde_json::to_vec(payload).expect("a payload of plain data serialises");
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A report's figures over `window`, whatever it is computed from.
///
/// The four families go through [`series::block_of`], so a window figure
/// and the same figure in a series come from one aggregation. The other
/// four are views over the same archive and have their own entry points —
/// no shape over time (§6.2 plots none of them), but a window all the
/// same. A client constructing `instances:30d` from the grammar of §3 must
/// not get a miss because the document happens to have no series.
fn window_metrics(report: Report, data: &Data, window: Window, now: i64) -> Vec<Metric> {
    match report {
        // The only report whose window document carries more than its
        // family's block: the network's mix by currency (§6.1.1), which is
        // added here and not in `series::Family::Activity` so that it
        // reaches this document and not the series. A column per currency
        // per bucket would put the size problem of §9.1 in the one shape
        // that already repeats a row per day.
        //
        // And SPEC §6.4: how long each stage of an order takes, dated by
        // the version that ends it — the records `stats timing` prints,
        // through the same aggregation. Only the durations: the book is a
        // figure about the clock and would restate these five documents on
        // every run (§6.1).
        Report::Orders => {
            let mut metrics = series::block_of(series::Family::Activity, data, window, now);
            metrics.extend(fiat_counts(&data.orders, window, now));
            metrics.extend(timing::durations(
                "timing",
                &timing::summarise(&data.orders, window, now),
            ));
            metrics
        }
        Report::Volume => series::block_of(series::Family::Volume, data, window, now),
        Report::DevFees => series::block_of(series::Family::DevFees, data, window, now),
        Report::Disputes => series::block_of(series::Family::Disputes, data, window, now),
        Report::Summary => summary::report(&data.orders, Some(&data.disputes), window, now),
        Report::Market => market::report(&data.orders, window, None),
        Report::Instances => instances::list(&data.profiles, &data.orders, window, now),
        Report::Compare => compare::report(
            &data.profiles,
            &data.orders,
            &data.fees,
            Some(&data.disputes),
            window,
            now,
        ),
    }
}

/// The network's orders by currency: four counts per currency traded in
/// the window, under `orders.<CODE>.created`, `.completed`, `.canceled`
/// and `.open_now`.
///
/// # Four figures and not nine
///
/// The instance-scoped documents carry the whole §6.1 block per currency
/// ([`instance_metrics`]) because an instance's currencies are the handful
/// it lists in its 38385. The network's are every code any instance ever
/// published, and that list has no ceiling while §9.1 does — at roughly
/// eighty-five bytes a metric, nine figures over a hundred codes is some
/// seventy-six kilobytes and past the default limit, where the failure
/// mode is a run that publishes nothing at all. Four is a quarter of that
/// and leaves the largest document in the snapshot with room.
///
/// Which four is not arbitrary. They are the figures that *sum*: an order
/// names one currency, so the blocks partition the window's orders and a
/// client may add them up or compare them against the whole-network row
/// above. The rates and the deltas do not sum — a completion rate is not
/// the sum of completion rates — and `completion_rate` is anyway
/// `completed / (completed + canceled)`, which a client derives from two
/// of these. What is left, the other rates and the deltas, is in the
/// scoped documents for whoever wants it per instance.
///
/// `untaken`, `not_completed` and `unclassified` sum across currencies
/// too, but they are a breakdown of `canceled` rather than a figure of
/// their own: three more per currency would put the block at seven, most
/// of the way back to the size this one was cut down from, to split a
/// count the document already carries.
pub fn fiat_counts(orders: &[Order], window: Window, now: i64) -> Vec<Metric> {
    activity::slice(orders, activity::Dimension::Fiat)
        .into_iter()
        .flat_map(|(code, group)| {
            let group: Vec<Order> = group.into_iter().cloned().collect();
            let activity = activity::summarise(&group, window, now);
            let counts = [
                ("created", activity.created),
                ("completed", activity.completed),
                ("canceled", activity.canceled),
                ("open_now", activity.open_now),
            ];
            if !traded(counts.iter().map(|(_, count)| *count)) {
                return Vec::new();
            }
            counts
                .into_iter()
                .map(|(name, count)| {
                    Metric::observed(format!("orders.{code}.{name}"), Value::Count(count as i64))
                })
                .collect()
        })
        .collect()
}

/// Whether a currency's block is published at all: whether any figure in
/// it is above zero.
///
/// [`activity::slice`] groups the whole archive in scope and not the
/// window's orders — the deltas need the period before it and the `_now`
/// counts need every live order — so a currency whose every order is older
/// than the window still reaches the grouping. Publishing that group would
/// put a block of zeros in the document, which is the §6.3 absence rule
/// broken in the one place it costs the most: `orders:24h` would carry a
/// block for every code the network has ever traded, growing forever,
/// which is precisely the size argument these blocks are published under.
///
/// The counts handed in are the ones *that document* publishes, so the
/// question is always "did this currency contribute anything to what is
/// about to be written" and never a figure the reader cannot see. A
/// currency the network is trading right now is not zero in `open_now`,
/// so nothing live is dropped.
fn traded(counts: impl IntoIterator<Item = u64>) -> bool {
    counts.into_iter().any(|count| count > 0)
}

/// The reports published narrowed to one instance (§3 `scope`).
///
/// Only `orders`, and the restraint is the point. The address grammar
/// admits a scope on every report, so the cross product of report ×
/// window × instance is available and is exactly what §13.4 warns about:
/// eight reports over five windows is forty documents *per instance*,
/// for figures that are mostly already published one row per instance in
/// `compare` and `instances`. What those two cannot carry is the cross of
/// instance against currency — a block per currency per instance would be
/// a document of its own inside a network-wide one — and that is the gap
/// these documents fill.
pub const SCOPED_REPORTS: [Report; 1] = [Report::Orders];

/// The figures of an instance-scoped `orders` document (§6.1.1): the
/// instance's own activity block, and one such block per currency it
/// traded in the window.
///
/// The whole-scope block comes first and is the same nine figures the
/// network-wide document carries, so a client reads `orders.created` the
/// same way whatever the scope; the per-currency blocks add the segment
/// the slice is named by — `orders.ARS.created` — exactly as
/// `stats orders --by fiat` names them.
///
/// # Why the currency blocks are here and not in the network document
///
/// An order names exactly one currency and belongs to exactly one
/// instance, so the currency blocks *partition* the instance's orders and
/// a client may sum them: across currencies for the instance's total,
/// across instances for the network's. Nothing is attributed twice, which
/// is not true of payment methods (see [`crate::market`]) and is why they
/// get no such treatment.
///
/// That is also the answer to the obvious question — why the network-wide
/// `orders:<window>` document carries no currency blocks. It could, and
/// the figures would be the sum of these; what it cannot carry is a
/// bounded number of them. An instance's currencies are the handful it
/// lists in its 38385, while the network's are every code any instance
/// ever published, and nine figures per code over a hundred codes is the
/// largest document in the snapshot walking into the ceiling of §9.1 —
/// where the failure mode is a publication run that refuses to publish
/// anything at all. Summing the per-instance documents gives the client
/// the same answer with no such cliff.
/// `own` is that instance's orders and nothing else — the whole history in
/// scope, not the window's, since the deltas need the period before and
/// the `_now` counts need every live order. Taken as a slice rather than
/// filtered here because the five windows of one instance are five calls
/// over the same orders, and re-selecting them per window would walk the
/// network's whole order list five times per instance for an answer that
/// does not depend on the window at all.
pub fn instance_metrics(own: &[Order], window: Window, now: i64) -> Vec<Metric> {
    let mut metrics = activity::metrics("orders", &activity::summarise(own, window, now));

    // Sliced here rather than through `activity::report`, which is the
    // command's entry point and lists every currency in scope — a table an
    // operator asked for says "ARS: nothing this week" rather than leaving
    // the row out. A document is under the opposite rule; see [`traded`].
    metrics.extend(
        activity::slice(own, activity::Dimension::Fiat)
            .into_iter()
            .flat_map(|(code, group)| {
                let group: Vec<Order> = group.into_iter().cloned().collect();
                let activity = activity::summarise(&group, window, now);
                if !traded([
                    activity.created,
                    activity.completed,
                    activity.canceled,
                    activity.open_now,
                    activity.in_progress_now,
                ]) {
                    return Vec::new();
                }
                activity::metrics(&format!("orders.{code}"), &activity)
            }),
    );

    metrics
}

/// The series family behind a report, for the reports that have one.
fn family_of(report: Report) -> Option<series::Family> {
    match report {
        Report::Orders => Some(series::Family::Activity),
        Report::Volume => Some(series::Family::Volume),
        Report::DevFees => Some(series::Family::DevFees),
        Report::Disputes => Some(series::Family::Disputes),
        // Views, and figures without a window shape: no series.
        Report::Summary | Report::Market | Report::Instances | Report::Compare => None,
    }
}

/// The partition of `report` at `resolution` over `bucket`, or `None` when
/// the archive can speak for none of it (§6.3).
pub fn partition(
    data: &Data,
    report: Report,
    resolution: Resolution,
    bucket: Bucket,
    coverage: Coverage,
    now: i64,
) -> Option<Partition> {
    let family = family_of(report)?;
    // The pair is validated once, here: a daily partition of a whole year
    // is not a document, and the address type refuses to name one.
    let slot = Slot::new(resolution, bucket)?;
    let span = slot.window();
    if !coverage.covers(span) {
        return None;
    }

    // The columns are what the family reports over the whole span, minus
    // the figures that have no shape over time — the same rule `series`
    // applies to what it will plot. Taken over the span rather than over
    // one bucket so a column present in some buckets and not others (a
    // currency traded only some days) is declared for all of them.
    let catalogue = series::catalogue_of(family, data, span, now);
    let prefix = format!("{}.", family.prefix());
    let declared = catalogue.iter().map(|name| {
        let sample = series::measure(data, span, now, name);
        Column {
            name: name.strip_prefix(&prefix).unwrap_or(name).to_string(),
            kind: sample.as_ref().map(Metric::kind),
            unit: sample
                .as_ref()
                .map_or_else(|| "missing".to_string(), |metric| unit_of(&metric.value)),
            error: sample
                .as_ref()
                .and_then(|metric| metric.error().map(str::to_string)),
        }
    });
    let columns: Vec<Column> = std::iter::once(Column {
        name: "date".to_string(),
        kind: None,
        unit: "date".to_string(),
        error: None,
    })
    .chain(declared)
    .collect();

    let rows = rows_of(resolution, span)
        .into_iter()
        .map(|(key, slot)| {
            let mut row = Vec::with_capacity(columns.len());
            row.push(serde_json::Value::String(key));
            row.extend(catalogue.iter().map(|name| {
                if !coverage.covers(slot) || slot.from >= now {
                    return serde_json::Value::Null;
                }
                series::measure(data, slot, now, name)
                    .map_or(serde_json::Value::Null, |metric| cell(&metric.value))
            }));
            row
        })
        .collect();

    let payload = SeriesPayload {
        period: Range::of(span),
        resolution: resolution.as_str().to_string(),
        columns,
        rows,
    };
    let hash = hash_of(&payload);

    Some(Partition {
        address: Address::Series {
            report,
            partition: slot,
            scope: None,
        },
        period: span,
        payload,
        hash,
    })
}

/// The buckets a partition has a row for.
///
/// Days and months are the calendar buckets of the span, clipped to it as
/// every report clips them. Weeks are not: a week that straddles a month
/// boundary is filed under the month its first day falls in (§3, and
/// `Bucket::for_week_starting`), so the rows of a weekly partition are the
/// *whole* weeks whose Monday falls inside the month — never clipped, and
/// never repeated in the neighbouring partition.
///
/// Clipping them instead would put `2026-W31` in July's partition as
/// Jul 27–Aug 1 and again in August's as Aug 1–3: one ISO week, one key,
/// two different sets of figures, and a client stitching the months
/// together would double-count the days in between or pick whichever it
/// read last. The cost is that a weekly partition's last row can run a few
/// days past the month it is addressed by, which is what filing a week
/// under one month means.
fn rows_of(resolution: Resolution, span: Window) -> Vec<(String, Window)> {
    let period = match resolution {
        Resolution::Daily => Period::Day,
        Resolution::Monthly => Period::Month,
        Resolution::Weekly => return weeks_of(span),
    };
    span.buckets(period)
}

/// The whole weeks that open inside `span`.
fn weeks_of(span: Window) -> Vec<(String, Window)> {
    // A UTC week is exactly seven days of seconds — there is no daylight
    // saving here to shorten one — so the weeks are stepped as integers
    // and every one of them is representable by construction, with no
    // arithmetic that can fail and no branch for it that no test could
    // reach. 1970-01-01 was a Thursday, so the Monday of its week is
    // three days before the epoch — the shift that puts Mondays on
    // multiples of a week.
    const WEEK: i64 = 7 * 86_400;
    const EPOCH_TO_MONDAY: i64 = 3 * 86_400;

    let monday_of = |at: i64| (at + EPOCH_TO_MONDAY).div_euclid(WEEK) * WEEK - EPOCH_TO_MONDAY;
    let mut monday = monday_of(span.from);
    if monday < span.from {
        // The week the month opens in began in the month before, whose
        // partition already carries it.
        monday += WEEK;
    }

    let mut weeks = Vec::new();
    while monday < span.until {
        let week = Window::new(monday, monday.saturating_add(WEEK));
        // The ISO key is the week's own, spelled by the one place that
        // spells it; a week no calendar can name has no row.
        weeks.extend(week.weeks().into_iter().next().map(|(key, _)| (key, week)));
        monday = monday.saturating_add(WEEK);
    }
    weeks
}

/// The `unit` a column declares, from a sample of its figure — the same
/// word the SPEC §10 record carries.
fn unit_of(value: &Value) -> String {
    match value.normalised() {
        Value::Count(_) => "count",
        Value::Sats(_) => "sats",
        Value::Ratio(_) => "ratio",
        Value::Seconds(_) => "seconds",
        Value::Fiat { .. } => "fiat",
        Value::Text(_) => "text",
        Value::Missing => "missing",
    }
    .to_string()
}

/// One cell of a row: the figure alone, its unit and kind being the
/// column's. `null` for a missing figure, matching the `—` of the tables.
fn cell(value: &Value) -> serde_json::Value {
    match value.normalised() {
        Value::Count(count) => serde_json::json!(count),
        Value::Sats(sats) => serde_json::json!(sats),
        Value::Ratio(ratio) => serde_json::json!(ratio),
        Value::Seconds(seconds) => serde_json::json!(seconds),
        Value::Fiat { amount, .. } => serde_json::json!(amount),
        Value::Text(text) => serde_json::json!(text),
        Value::Missing => serde_json::Value::Null,
    }
}

/// One document of a snapshot, ready to be enveloped and signed.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub address: Address,
    pub envelope: Envelope,
    /// The hash of §5, over the payload the envelope carries.
    pub hash: String,
    /// Unix seconds: when these figures last changed, which is what the
    /// index reports (§8) and is not the same as when they were last
    /// published. A snapshot on its own has no history, so
    /// [`Snapshot::compute`] sets it to the run's clock and
    /// `restated` gives an unchanged document back the one it had.
    pub updated_at: i64,
    /// The span a series partition covers; `None` for a window document.
    pub period: Option<Window>,
}

impl Document {
    /// The event's `content`: the envelope, serialised.
    ///
    /// The one place that says what goes on the wire, so the size gate of
    /// §9.1 weighs the bytes the signer will sign. Weighing the payload
    /// instead would let a document pass the gate and still be refused by
    /// a relay, for the envelope around it.
    pub fn content(&self) -> String {
        serde_json::to_string(&self.envelope).expect("an envelope of plain data serialises")
    }
}

/// Every document of one publication run (§7).
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub run: Run,
    pub coverage: Coverage,
    pub documents: Vec<Document>,
}

impl Snapshot {
    /// The whole snapshot from one reading of the archive: every window
    /// document of every report, and every series partition the archive
    /// can speak for, in a stable order. The index (§5) is built from the
    /// result rather than here; the revision is `1` for every document,
    /// since a snapshot on its own knows nothing of the one before it.
    pub fn compute(data: &Data, coverage: Coverage, snapshot_id: &str, now: i64) -> Self {
        let run = Run {
            snapshot_id: snapshot_id.to_string(),
            generated_at: now,
        };
        let mut documents = Vec::new();

        for report in Report::ALL {
            for span in Span::ALL {
                let window = window_of(span, coverage, now);
                let metrics = window_metrics(report, data, window, now);
                let payload = window_payload(window, &metrics);
                documents.push(Document {
                    address: Address::Window {
                        report,
                        window: span,
                        scope: None,
                    },
                    hash: hash_of(&payload),
                    updated_at: now,
                    envelope: Envelope::first(
                        &run,
                        serde_json::to_value(&payload).expect("plain data"),
                    ),
                    period: None,
                });
            }
            // Only the series depend on a family. A report without one has
            // no shape over time and is plotted nowhere; its windows were
            // published above regardless.
            if family_of(report).is_none() {
                continue;
            }
            // `partition` answers `None` for a bucket outside coverage, and
            // `coverage.partitions` names none: the filter is the contract,
            // not a branch this loop expects to take.
            for resolution in Resolution::ALL {
                documents.extend(
                    coverage
                        .partitions(resolution, now)
                        .into_iter()
                        .filter_map(|bucket| {
                            partition(data, report, resolution, bucket, coverage, now)
                        })
                        .map(|partition| Document {
                            address: partition.address,
                            hash: partition.hash,
                            updated_at: now,
                            envelope: Envelope::first(
                                &run,
                                serde_json::to_value(&partition.payload).expect("plain data"),
                            ),
                            period: Some(partition.period),
                        }),
                );
            }
        }

        // The scoped documents last, so the network-wide ones a client
        // renders first are also the ones a listing reads first. Profiles
        // come in the order the archive gave them, which is the order the
        // `instances` document lists them in.
        for profile in &data.profiles {
            // A pubkey the grammar of §3 cannot name has no address, and a
            // document published under a `d` that `Address::parse` refuses
            // is one no conforming client will ever construct. Skipped
            // rather than published unfetchably; an indexed pubkey is 32
            // bytes rendered as lowercase hex, so this is a guard on the
            // type and not on anything the network has been seen to do.
            let Some(scope) = Scope::instance(&profile.pubkey) else {
                continue;
            };
            let own: Vec<Order> = data
                .orders
                .iter()
                .filter(|order| order.pubkey == profile.pubkey)
                .cloned()
                .collect();
            for report in SCOPED_REPORTS {
                for span in Span::ALL {
                    let window = window_of(span, coverage, now);
                    let metrics = instance_metrics(&own, window, now);
                    let payload = window_payload(window, &metrics);
                    documents.push(Document {
                        address: Address::Window {
                            report,
                            window: span,
                            scope: Some(scope.clone()),
                        },
                        hash: hash_of(&payload),
                        updated_at: now,
                        envelope: Envelope::first(
                            &run,
                            serde_json::to_value(&payload).expect("plain data"),
                        ),
                        period: None,
                    });
                }
            }
        }

        Self {
            run,
            coverage,
            documents,
        }
    }
}

/// The window a `<report>:<window>` document is computed over: the span
/// its address names, ending at the archive's ceiling.
///
/// `all` reaches back to the archive's floor, which is what "all" can
/// honestly mean, and every span ends at its last stored event for the
/// same kind of reason. A window running to the wall clock counts the
/// stretch between the last event and `now` as a period with no activity
/// in it, when what the archive actually knows about that stretch is
/// nothing — the flat line at zero that §6.3 nulls a bucket to avoid,
/// drawn inside a window instead of across one. An ingest an hour behind
/// would publish an hour of quiet the network did not have.
///
/// It is also what makes §8 true as written. The payload carries the
/// range, and the hash of §5 is over the payload, so a ceiling at `now`
/// moves the hash of all twenty window documents every single run: each
/// would be a restatement of itself at revision 2, 3, 4, carrying one of
/// §8's four reasons for a figure that never moved — `rebuild`, since an
/// unchanged archive infers exactly that — and "a run over an archive
/// that has not moved re-sends no document" could never hold. Anchored
/// to the ceiling, an archive that gained nothing gives the same window,
/// the same figures and the same hash, and a run that ingested something
/// restates for a reason it really had.
///
/// The ceiling is clamped to `now` because a relay can serve an event
/// dated in the future, and a window is not the place to publish one.
/// With no ceiling to read — an archive holding nothing at all — there is
/// no extent to anchor to and the clock is the only anchor left.
fn window_of(span: Span, coverage: Coverage, now: i64) -> Window {
    const DAY: i64 = 86_400;
    let until = coverage.latest().map_or(now, |latest| latest.min(now));
    let from = match span {
        Span::Hours24 => until - DAY,
        Span::Days7 => until - 7 * DAY,
        Span::Days30 => until - 30 * DAY,
        Span::Days90 => until - 90 * DAY,
        // Clamped to the ceiling for the same reason the ceiling is
        // clamped to the clock: an archive holding nothing but
        // future-dated events has a floor above `now`, and a window
        // opening after it closes is not a narrower answer but a
        // nonsensical one — an inverted `range` published, containing
        // nothing and saying so backwards.
        Span::All => coverage.earliest().unwrap_or(until).min(until),
    };
    Window::new(from, until)
}

#[cfg(test)]
mod tests;
