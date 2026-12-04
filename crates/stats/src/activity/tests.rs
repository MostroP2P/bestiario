//! A hand-built dataset and hand-computed expected values (`docs/SPEC.md` §12).
//!
//! The window is `[1000, 2000)`, the previous one `[0, 1000)`, and `now` is
//! 2500. Every order below is placed relative to those three numbers so the
//! arithmetic can be checked by reading the fixture.

use super::*;

/// These datasets are invented whole, so the archive covers them all.
const ALL: Coverage = Coverage::since(0);

const WINDOW: Window = Window {
    from: 1_000,
    until: 2_000,
};
const NOW: i64 = 2_500;

/// An order with the given lifecycle, everything else defaulted. Its
/// `pending` version was not seen: see [`listed`] for one that was.
fn order(id: &str, created_at: i64, status: Status) -> Order {
    Order {
        order_id: id.to_string(),
        pubkey: "pk-a".into(),
        instance: "Alpha".into(),
        created_at,
        status,
        direction: Direction::Buy,
        fiat_code: "ARS".into(),
        payment_methods: vec!["cash".into()],
        amount_sats: 1_000,
        fiat_amount: Some(50.0),
        premium: 0.0,
        is_market_price: false,
        fiat_range: None,
        pending_at: None,
        origin: Origin::default(),
        taken_at: None,
        success_at: None,
        canceled_at: None,
        closed_from: None,
        expires_at: None,
    }
}

/// [`order`], with its `pending` version archived at `created_at` — an order
/// bestiario watched enter the book, as the live subscription does.
fn listed(id: &str, created_at: i64, status: Status) -> Order {
    Order {
        pending_at: Some(created_at),
        ..order(id, created_at, status)
    }
}

fn completed(id: &str, created_at: i64, taken_at: i64, success_at: i64) -> Order {
    Order {
        taken_at: Some(taken_at),
        success_at: Some(success_at),
        ..listed(id, created_at, Status::Success)
    }
}

fn abandoned(id: &str, created_at: i64, canceled_at: i64) -> Order {
    Order {
        canceled_at: Some(canceled_at),
        closed_from: Some(Status::Pending),
        ..listed(id, created_at, Status::Canceled)
    }
}

fn canceled_after_taker(id: &str, created_at: i64, taken_at: i64, canceled_at: i64) -> Order {
    Order {
        taken_at: Some(taken_at),
        canceled_at: Some(canceled_at),
        closed_from: Some(Status::InProgress),
        ..listed(id, created_at, Status::Canceled)
    }
}

/// Canceled, and first caught already canceled — the usual shape of a
/// backfill, where the relay kept only the latest version. Whether it ever
/// had a taker is unknown.
fn caught_canceled(id: &str, created_at: i64, canceled_at: i64) -> Order {
    Order {
        canceled_at: Some(canceled_at),
        ..order(id, created_at, Status::Canceled)
    }
}

/// Taken, sent back to the book by a taker who walked away, and then
/// canceled from `pending`: the requeue reset it, so it closed untaken.
fn requeued_then_canceled(id: &str, created_at: i64, taken_at: i64, canceled_at: i64) -> Order {
    Order {
        taken_at: Some(taken_at),
        canceled_at: Some(canceled_at),
        closed_from: Some(Status::Pending),
        ..listed(id, created_at, Status::Canceled)
    }
}

fn pending(id: &str, created_at: i64, expires_at: i64) -> Order {
    Order {
        expires_at: Some(expires_at),
        ..listed(id, created_at, Status::Pending)
    }
}

/// The dataset every summary test reads. In the window `[1000, 2000)`:
///
/// - created: c1, c2, c3, a1, t1, p1 → **6**
/// - completed (success_at in window): c1, c2, c4 → **3**
/// - canceled (canceled_at in window): a1, t1, a2 → **3**
/// - completion rate: 3 / (3 + 3) = **0.5**
/// - abandonment: of the 6 created, a1 died without a taker → **1/6**
/// - closed in the window: 3 completed + 3 canceled → **6**; of the canceled,
///   a1 and a2 closed from `pending` (untaken → **2**, 2/6) and t1 from
///   `in-progress` (not completed → **1**, 1/6); none unclassified
/// - open now (pending, expires > 2500): p1 → **1** (p2 expired)
/// - in progress now: i1 → **1**
/// - previous window `[0, 1000)`: created c4, a2, p2, i1 → 4; completed: none
fn dataset() -> Vec<Order> {
    vec![
        completed("c1", 1_100, 1_200, 1_300),
        completed("c2", 1_400, 1_500, 1_900),
        // Created in the window, completed after it: counts as created only.
        completed("c3", 1_800, 1_900, 2_100),
        // Created before the window, completed inside it: counts as completed only.
        completed("c4", 500, 600, 1_050),
        abandoned("a1", 1_200, 1_250),
        // Created before the window, canceled inside it.
        abandoned("a2", 800, 1_100),
        canceled_after_taker("t1", 1_300, 1_350, 1_400),
        pending("p1", 1_600, 3_000),
        // Expired: pending but its expiry is behind the clock.
        pending("p2", 900, 2_000),
        Order {
            taken_at: Some(950),
            ..order("i1", 900, Status::InProgress)
        },
    ]
}

#[test]
fn created_counts_first_versions_inside_the_window() {
    // Arrange / Act
    let activity = summarise(&dataset(), WINDOW, NOW);

    // Assert
    assert_eq!(activity.created, 6);
}

#[test]
fn completed_and_canceled_are_dated_by_when_they_happened_not_by_creation() {
    let activity = summarise(&dataset(), WINDOW, NOW);

    assert_eq!(
        activity.completed, 3,
        "c1, c2 and c4; c3 completed after the window"
    );
    assert_eq!(activity.canceled, 3, "a1, t1 and a2");
}

#[test]
fn completion_rate_is_completed_over_completed_plus_canceled() {
    let activity = summarise(&dataset(), WINDOW, NOW);

    assert_eq!(activity.completion_rate, Some(0.5));
}

#[test]
fn abandonment_rate_is_the_share_of_the_created_cohort_that_died_without_a_taker() {
    let activity = summarise(&dataset(), WINDOW, NOW);

    // a1 only: t1 was canceled but had a taker; a2 was created before the window.
    assert_eq!(activity.abandonment_rate, Some(1.0 / 6.0));
}

#[test]
fn untaken_and_not_completed_split_the_canceled_by_the_leg_that_closed_them() {
    // Arrange / Act
    let activity = summarise(&dataset(), WINDOW, NOW);

    // Assert
    assert_eq!(activity.untaken, 2, "a1 and a2 closed from pending");
    assert_eq!(activity.not_completed, 1, "t1 closed from in-progress");
    assert_eq!(activity.unclassified, 0);
    assert_eq!(activity.untaken_rate, Some(2.0 / 6.0));
    assert_eq!(activity.not_completed_rate, Some(1.0 / 6.0));
}

#[test]
fn untaken_and_not_completed_are_dated_by_when_the_order_closed() {
    // Arrange: created before the window and closed inside it, and created
    // inside it and closed after it.
    let orders = vec![
        canceled_after_taker("early", 500, 600, 1_500),
        canceled_after_taker("late", 1_500, 1_600, 2_500),
        abandoned("late-untaken", 1_900, 2_100),
    ];

    // Act
    let activity = summarise(&orders, WINDOW, NOW);

    // Assert
    assert_eq!(
        activity.not_completed, 1,
        "only `early` closed in the window"
    );
    assert_eq!(activity.untaken, 0);
    assert_eq!(activity.not_completed_rate, Some(1.0));
}

#[test]
fn an_order_requeued_by_its_taker_and_then_canceled_is_untaken() {
    let orders = vec![requeued_then_canceled("r1", 1_100, 1_200, 1_500)];

    let activity = summarise(&orders, WINDOW, NOW);

    assert_eq!(activity.untaken, 1);
    assert_eq!(activity.not_completed, 0);
}

#[test]
fn a_cancel_with_no_archived_leg_before_it_is_unclassified() {
    // Arrange: the dataset plus an order first caught already canceled.
    let mut orders = dataset();
    orders.push(caught_canceled("b1", 1_500, 1_700));

    // Act
    let activity = summarise(&orders, WINDOW, NOW);

    // Assert: it stays in `canceled` and in the denominator, so the shares
    // no longer add up to 1 by exactly its share.
    assert_eq!(activity.unclassified, 1);
    assert_eq!(activity.untaken, 2);
    assert_eq!(activity.not_completed, 1);
    assert_eq!(activity.untaken_rate, Some(2.0 / 7.0));
    assert_eq!(activity.not_completed_rate, Some(1.0 / 7.0));
}

#[test]
fn completed_untaken_not_completed_and_unclassified_partition_the_closed_orders() {
    let mut orders = dataset();
    orders.push(caught_canceled("b1", 1_500, 1_700));
    orders.push(requeued_then_canceled("r1", 1_100, 1_200, 1_500));

    let activity = summarise(&orders, WINDOW, NOW);

    assert_eq!(
        activity.completed + activity.untaken + activity.not_completed + activity.unclassified,
        activity.completed + activity.canceled
    );
}

#[test]
fn abandonment_rate_leaves_out_orders_whose_pending_version_was_never_seen() {
    // Arrange: the dataset, plus two orders created in the window that were
    // first caught already canceled. Either may have had a taker whose
    // `in-progress` version expired off the relay before it was archived.
    let mut orders = dataset();
    orders.push(caught_canceled("b1", 1_500, 1_700));
    orders.push(caught_canceled("b2", 1_600, 1_800));

    // Act
    let activity = summarise(&orders, WINDOW, NOW);

    // Assert: both are still created and canceled orders, but neither is
    // counted toward abandonment on either side of the ratio — still 1/6,
    // not 3/8.
    assert_eq!(activity.created, 8);
    assert_eq!(activity.canceled, 5);
    assert_eq!(activity.abandonment_rate, Some(1.0 / 6.0));
}

#[test]
fn abandonment_rate_is_missing_when_no_order_created_in_the_window_was_seen_listed() {
    let orders = vec![caught_canceled("b1", 1_500, 1_700)];

    let activity = summarise(&orders, WINDOW, NOW);

    assert_eq!(activity.created, 1);
    assert_eq!(activity.abandonment_rate, None);
}

#[test]
fn open_now_counts_pending_orders_that_have_not_expired() {
    let activity = summarise(&dataset(), WINDOW, NOW);

    assert_eq!(
        activity.open_now, 1,
        "p1; p2 expired at 2000 and now is 2500"
    );
    assert_eq!(activity.in_progress_now, 1);
}

#[test]
fn in_progress_now_counts_an_order_taken_within_the_last_day() {
    let now = 200_000;
    let taken = Order {
        taken_at: Some(now - IN_PROGRESS_HORIZON + 1),
        ..order("t", now - IN_PROGRESS_HORIZON - 10, Status::InProgress)
    };

    assert_eq!(summarise(&[taken], WINDOW, now).in_progress_now, 1);
}

#[test]
fn in_progress_now_leaves_out_an_order_taken_more_than_a_day_ago() {
    // Its outcome never reached the archive — the final version expired off
    // the relays, or was published while nothing was listening — so its
    // last word is `in-progress` forever. Counting it would make the figure
    // about *now* a sum of every trade the archive lost track of.
    let now = 200_000;
    let stale = Order {
        taken_at: Some(now - IN_PROGRESS_HORIZON),
        ..order("s", now - IN_PROGRESS_HORIZON - 10, Status::InProgress)
    };

    assert_eq!(summarise(&[stale], WINDOW, now).in_progress_now, 0);
}

#[test]
fn in_progress_now_dates_an_order_caught_mid_flight_by_its_creation() {
    // No taker version was seen, so the order's own date is all there is.
    let now = 200_000;
    let recent = order("r", now - 60, Status::InProgress);
    let old = order("o", now - IN_PROGRESS_HORIZON - 60, Status::InProgress);

    assert_eq!(summarise(&[recent, old], WINDOW, now).in_progress_now, 1);
}

#[test]
fn in_progress_now_leaves_out_an_order_taken_after_now() {
    // A publisher's clock running fast: as far as this report can tell the
    // order has not been taken yet, as with a dispute opened ahead of the
    // clock (`crate::disputes`). Its age would otherwise be negative, and
    // inside any horizon however far ahead it was dated.
    let now = 200_000;
    let taken = Order {
        taken_at: Some(now + IN_PROGRESS_HORIZON),
        ..order("f", now - 60, Status::InProgress)
    };
    let caught = order("c", now + 1, Status::InProgress);

    assert_eq!(summarise(&[taken, caught], WINDOW, now).in_progress_now, 0);
}

#[test]
fn in_progress_now_counts_an_order_taken_at_this_very_second() {
    let now = 200_000;
    let taken = Order {
        taken_at: Some(now),
        ..order("n", now - 60, Status::InProgress)
    };

    assert_eq!(summarise(&[taken], WINDOW, now).in_progress_now, 1);
}

#[test]
fn in_progress_horizon_is_one_day() {
    assert_eq!(IN_PROGRESS_HORIZON, 24 * 60 * 60);
}

#[test]
fn a_pending_order_with_no_expiry_is_not_reported_as_open() {
    // No expiry means the version did not say, and "open" is a claim the
    // data has to make.
    let orders = vec![order("p", 1_500, Status::Pending)];

    assert_eq!(summarise(&orders, WINDOW, NOW).open_now, 0);
}

#[test]
fn deltas_compare_against_the_previous_window_of_the_same_length() {
    let activity = summarise(&dataset(), WINDOW, NOW);

    // created: 6 now vs 4 before → +50%. completed: 3 now vs 0 before → no
    // base to grow from.
    assert_eq!(activity.created_delta, Some(0.5));
    assert_eq!(activity.completed_delta, None);
}

#[test]
fn a_window_with_nothing_in_it_reports_no_rates_rather_than_zero_ones() {
    let activity = summarise(&dataset(), Window::new(5_000, 6_000), NOW);

    assert_eq!(activity.created, 0);
    assert_eq!(activity.completion_rate, None);
    assert_eq!(activity.abandonment_rate, None);
    assert_eq!(activity.untaken_rate, None);
    assert_eq!(activity.not_completed_rate, None);
    assert_eq!(activity.created_delta, None);
}

#[test]
fn slicing_by_method_puts_an_order_with_two_methods_in_both() {
    let orders = vec![
        Order {
            payment_methods: vec!["cash".into(), "bank".into()],
            ..order("x", 1_100, Status::Pending)
        },
        order("y", 1_200, Status::Pending),
    ];

    let groups = slice(&orders, Dimension::Method);

    assert_eq!(groups["cash"].len(), 2);
    assert_eq!(groups["bank"].len(), 1);
}

#[test]
fn slicing_by_instance_uses_the_label_the_loader_chose() {
    let orders = vec![
        order("x", 1_100, Status::Pending),
        Order {
            pubkey: "pk-b".into(),
            instance: "pk-b".into(),
            ..order("y", 1_200, Status::Pending)
        },
    ];

    let keys: Vec<String> = slice(&orders, Dimension::Instance).into_keys().collect();

    assert_eq!(keys, vec!["Alpha", "pk-b"]);
}

#[test]
fn the_hour_histogram_buckets_created_and_completed_separately() {
    // 1_000 is 00:16 UTC on 1970-01-01; 1_000 + 3_600 is 01:16.
    let orders = vec![
        completed("c", 1_000, 1_100, 1_000 + 3_600),
        order("p", 1_010, Status::Pending),
    ];

    let histogram = by_hour(&orders, Window::new(0, 10_000));

    assert_eq!(histogram.labels.len(), 24);
    assert_eq!(histogram.created[0], 2);
    assert_eq!(histogram.completed[0], 0);
    assert_eq!(histogram.completed[1], 1);
}

#[test]
fn the_weekday_histogram_starts_on_monday() {
    // 1970-01-01 was a Thursday.
    let orders = vec![order("p", 1_000, Status::Pending)];

    let histogram = by_weekday(&orders, Window::new(0, 10_000));

    assert_eq!(histogram.labels[0], "mon");
    assert_eq!(histogram.created[3], 1, "thursday");
}

#[test]
fn the_global_report_names_the_fourteen_figures_of_the_spec() {
    let names: Vec<String> = report(&dataset(), WINDOW, NOW, None, ALL)
        .into_iter()
        .map(|metric| metric.name)
        .collect();

    assert_eq!(
        names,
        vec![
            "orders.created",
            "orders.completed",
            "orders.canceled",
            "orders.completion_rate",
            "orders.abandonment_rate",
            "orders.untaken",
            "orders.untaken_rate",
            "orders.not_completed",
            "orders.not_completed_rate",
            "orders.unclassified",
            "orders.created_delta",
            "orders.completed_delta",
            "orders.open_now",
            "orders.in_progress_now",
        ]
    );
}

#[test]
fn a_sliced_report_puts_the_slice_key_in_the_name() {
    let metrics = report(&dataset(), WINDOW, NOW, Some(Dimension::Kind), ALL);

    assert_eq!(metrics[0].name, "orders.buy.created");
    assert_eq!(metrics[0].value, Value::Count(6));
}

#[test]
fn a_missing_rate_is_reported_as_missing_not_as_zero() {
    let metrics = report(&dataset(), Window::new(5_000, 6_000), NOW, None, ALL);
    let rate = metrics
        .iter()
        .find(|metric| metric.name == "orders.completion_rate")
        .expect("present");

    assert_eq!(rate.value, Value::Missing);
}

#[test]
fn a_monthly_report_has_one_block_per_month_in_the_window() {
    // 2026-07-01 to 2026-09-01: two months.
    let window = Window::new(1_782_864_000, 1_788_220_800);
    let orders = vec![order("x", 1_782_864_000 + 86_400, Status::Pending)];

    let names: Vec<String> = report(&orders, window, NOW, Some(Dimension::Month), ALL)
        .into_iter()
        .map(|metric| metric.name)
        .collect();

    // Twelve per month: the two "now" figures are not dated and are left out.
    assert_eq!(names.len(), 24);
    assert_eq!(names[0], "orders.2026-07.created");
    assert_eq!(names[12], "orders.2026-08.created");
    assert!(
        names.iter().all(|name| !name.ends_with("_now")),
        "{names:?}"
    );
}

#[test]
fn every_activity_metric_is_observed() {
    // §6.1 is all counts of published events; nothing here is inferred, and
    // a stray `(inf)` would be a lie about the source.
    assert!(
        report(&dataset(), WINDOW, NOW, None, ALL)
            .iter()
            .all(|metric| !metric.is_inferred())
    );
}

#[test]
fn a_histogram_report_names_every_bucket_twice() {
    let names: Vec<String> = report(&dataset(), WINDOW, NOW, Some(Dimension::Hour), ALL)
        .into_iter()
        .map(|metric| metric.name)
        .collect();

    assert_eq!(names.len(), 48);
    assert_eq!(names[0], "orders.hour.00.created");
    assert_eq!(names[1], "orders.hour.00.completed");
    assert_eq!(names[47], "orders.hour.23.completed");

    let weekday = report(&dataset(), WINDOW, NOW, Some(Dimension::Weekday), ALL);
    assert_eq!(weekday.len(), 14);
    assert_eq!(weekday[0].name, "orders.weekday.mon.created");
}

#[test]
fn the_grouping_slicer_has_nothing_to_say_about_windows_or_histograms() {
    // Months are windows and the histograms are buckets; neither is a
    // group, and asking gives no groups rather than one wrong group.
    for dimension in [Dimension::Month, Dimension::Hour, Dimension::Weekday] {
        assert!(slice(&dataset(), dimension).is_empty(), "{dimension:?}");
    }
}

#[test]
fn slicing_by_status_fiat_and_method_each_name_the_slice() {
    let by_status = report(&dataset(), WINDOW, NOW, Some(Dimension::Status), ALL);
    let by_fiat = report(&dataset(), WINDOW, NOW, Some(Dimension::Fiat), ALL);
    let by_method = report(&dataset(), WINDOW, NOW, Some(Dimension::Method), ALL);

    assert_eq!(by_status[0].name, "orders.canceled.created");
    assert_eq!(by_fiat[0].name, "orders.ARS.created");
    assert_eq!(by_method[0].name, "orders.cash.created");
}

#[test]
fn a_monthly_delta_compares_against_the_calendar_month_before_not_the_same_number_of_seconds() {
    // 2026-03-01 and 2026-04-01. March has thirty-one days; the thirty-one
    // days before it start on January 29, and February has twenty-eight.
    let mar_1 = 1_772_323_200;
    let apr_1 = 1_775_001_600;
    let feb_1 = mar_1 - 28 * 86_400;
    let jan_30 = feb_1 - 2 * 86_400;

    let orders = vec![
        order("march", mar_1 + 86_400, Status::Pending),
        order("february", feb_1 + 86_400, Status::Pending),
        // Inside the thirty-one seconds-window before March, outside February.
        order("january", jan_30, Status::Pending),
    ];

    let march = report(
        &orders,
        Window::new(mar_1, apr_1),
        NOW,
        Some(Dimension::Month),
        ALL,
    )
    .into_iter()
    .find(|metric| metric.name == "orders.2026-03.created_delta")
    .expect("present");

    // One created in March against one in February: no growth. The
    // same-length window would have counted January 30 and reported −50%.
    assert_eq!(march.value, Value::Ratio(0.0));
}

#[test]
fn a_summary_with_no_previous_window_reports_no_deltas() {
    let activity = summarise_against(&dataset(), WINDOW, None, NOW);

    assert_eq!(activity.created, 6);
    assert_eq!(activity.created_delta, None);
    assert_eq!(activity.completed_delta, None);
}

// Daily buckets — the `--by day` slice (issue #53).

/// 2026-08-26T00:00:00Z, and the day after it.
const AUG_26: i64 = 1_787_702_400;
const DAY: i64 = 86_400;

fn created_on(id: &str, at: i64) -> Order {
    order(id, at, Status::Pending)
}

fn day_names(metrics: &[Metric]) -> Vec<&str> {
    metrics
        .iter()
        .map(|metric| metric.name.as_str())
        .filter(|name| name.ends_with(".created"))
        .collect()
}

fn day_value<'a>(metrics: &'a [Metric], name: &str) -> &'a Value {
    &metrics
        .iter()
        .find(|metric| metric.name == name)
        .unwrap_or_else(|| panic!("`{name}` is in the report"))
        .value
}

#[test]
fn a_day_holds_the_orders_of_its_own_utc_day_to_the_second() {
    // Arrange: the last second of the 26th, the first of the 27th, and the
    // last of the 27th. UTC throughout: no zone, no summer time.
    let orders = vec![
        created_on("last-second-of-26", AUG_26 + DAY - 1),
        created_on("first-second-of-27", AUG_26 + DAY),
        created_on("last-second-of-27", AUG_26 + 2 * DAY - 1),
    ];
    let window = Window::new(AUG_26, AUG_26 + 2 * DAY);

    // Act
    let metrics = report(&orders, window, NOW, Some(Dimension::Day), ALL);

    // Assert
    assert_eq!(
        day_value(&metrics, "orders.2026-08-26.created"),
        &Value::Count(1)
    );
    assert_eq!(
        day_value(&metrics, "orders.2026-08-27.created"),
        &Value::Count(2)
    );
}

#[test]
fn every_day_of_the_window_gets_a_block_even_the_quiet_ones() {
    // A day nobody traded is a fact: reported as zero, not skipped, so a
    // chart cannot draw a straight line across the gap.
    let orders = vec![created_on("a", AUG_26 + 100)];
    let window = Window::new(AUG_26, AUG_26 + 3 * DAY);

    let metrics = report(&orders, window, NOW, Some(Dimension::Day), ALL);

    assert_eq!(
        day_names(&metrics),
        [
            "orders.2026-08-26.created",
            "orders.2026-08-27.created",
            "orders.2026-08-28.created"
        ]
    );
    assert_eq!(
        day_value(&metrics, "orders.2026-08-27.created"),
        &Value::Count(0),
        "quiet, not absent"
    );
}

#[test]
fn a_day_before_the_archive_begins_is_missing_rather_than_zero() {
    // The archive starts on the 27th. Reporting the 26th as zero would say
    // the network published nothing that day, which nobody knows.
    let orders = vec![created_on("a", AUG_26 + DAY + 100)];
    let window = Window::new(AUG_26, AUG_26 + 2 * DAY);

    let metrics = report(
        &orders,
        window,
        NOW,
        Some(Dimension::Day),
        Coverage::since(AUG_26 + DAY),
    );

    assert_eq!(
        day_value(&metrics, "orders.2026-08-26.created"),
        &Value::Missing,
        "not zero"
    );
    assert_eq!(
        day_value(&metrics, "orders.2026-08-27.created"),
        &Value::Count(1)
    );
    assert_eq!(
        day_names(&metrics).len(),
        2,
        "the day keeps its row, and its name"
    );
}

#[test]
fn a_withheld_day_keeps_every_row_of_a_day_that_was_counted() {
    let window = Window::new(AUG_26, AUG_26 + 2 * DAY);

    let metrics = report(
        &[],
        window,
        NOW,
        Some(Dimension::Day),
        Coverage::since(AUG_26 + DAY),
    );

    let rows = |day: &str| -> Vec<String> {
        metrics
            .iter()
            .filter_map(|metric| metric.name.strip_prefix(&format!("orders.{day}.")))
            .map(str::to_string)
            .collect()
    };
    assert_eq!(rows("2026-08-26"), rows("2026-08-27"));
    assert!(!rows("2026-08-26").is_empty());
}

#[test]
fn a_day_is_compared_against_the_day_before_it() {
    // Two on the 26th, three on the 27th: half as many again.
    let orders = vec![
        created_on("a", AUG_26 + 10),
        created_on("b", AUG_26 + 20),
        created_on("c", AUG_26 + DAY + 10),
        created_on("d", AUG_26 + DAY + 20),
        created_on("e", AUG_26 + DAY + 30),
    ];
    let window = Window::new(AUG_26, AUG_26 + 2 * DAY);

    let metrics = report(&orders, window, NOW, Some(Dimension::Day), ALL);

    assert!(matches!(
        day_value(&metrics, "orders.2026-08-27.created_delta"),
        Value::Ratio(delta) if (delta - 0.5).abs() < 1e-12
    ));
}

#[test]
fn the_first_day_of_the_archive_has_no_day_to_have_grown_from() {
    let orders = vec![created_on("a", AUG_26 + 10)];
    let window = Window::new(AUG_26, AUG_26 + 2 * DAY);

    let metrics = report(
        &orders,
        window,
        NOW,
        Some(Dimension::Day),
        Coverage::since(AUG_26),
    );

    assert_eq!(
        day_value(&metrics, "orders.2026-08-26.created_delta"),
        &Value::Missing,
        "the day before it is a day nobody indexed"
    );
}

#[test]
fn a_daily_report_leaves_the_now_figures_out_as_a_monthly_one_does() {
    let window = Window::new(AUG_26, AUG_26 + DAY);

    let metrics = report(&dataset(), window, NOW, Some(Dimension::Day), ALL);

    assert!(
        !metrics.iter().any(|metric| metric.name.ends_with("_now")),
        "a figure about now belongs to no day"
    );
}
