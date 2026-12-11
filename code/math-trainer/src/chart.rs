//! Charts of values over a run of days, drawn as SVG on the server. Each day has a slot
//! along the bottom, oldest on the left. Colors come from the site's CSS, and each bar or
//! point has a title the browser shows on hover.

use maud::{Markup, html};

/// The chart's size in SVG units. It scales to the width of the page, keeping its shape.
const WIDTH: f64 = 480.0;
const HEIGHT: f64 = 170.0;

/// Room around the plot for the value labels on the left and the day labels below.
const LEFT: f64 = 46.0;
const RIGHT: f64 = 6.0;
const TOP: f64 = 10.0;
const BOTTOM: f64 = 30.0;

/// Day labels shown at most along the bottom, so they do not crowd: enough for each day
/// of a week.
const MAX_DAY_LABELS: usize = 7;

/// One day's value in a chart.
pub struct Point {
    /// The day, as shown in the hover title, such as `Sun, Dec 6`.
    pub day: String,
    /// The day, as shown along the bottom, such as `Sun` or `Dec 6`.
    pub axis_label: String,
    /// The day's value, or none for a day without practice.
    pub value: Option<f64>,
}

/// A bar for each day, from zero; days without a value have no bar. Each bar's title is
/// its day and value, followed by `unit`, such as `563 points`.
pub fn bars(name: &str, points: &[Point], unit: &str) -> Markup {
    let most = points
        .iter()
        .filter_map(|point| point.value)
        .fold(0.0, f64::max);
    let top = nice_ceiling(most);
    let frame = Frame {
        days: points.len(),
        low: 0.0,
        high: top,
    };
    let ticks = if top / 2.0 == (top / 2.0).round() {
        vec![0.0, top / 2.0, top]
    } else {
        vec![0.0, top]
    };
    let width = frame.slot() * 0.7;
    html! {
        svg."chart" viewBox=(format!("0 0 {WIDTH} {HEIGHT}")) role="img" aria-label=(name) {
            (frame.axes(&ticks, points, number))
            @for (i, point) in points.iter().enumerate() {
                @if let Some(value) = point.value {
                    @let y = frame.y(value);
                    rect."bar"
                        x=(round(frame.x(i) - width / 2.0))
                        y=(round(y))
                        width=(round(width))
                        height=(round(frame.y(0.0) - y))
                    {
                        title { (point.day) ": " (value) " " (unit) }
                    }
                }
            }
        }
    }
}

/// A line through each day's percentage, with a dot on each day. Days without a value
/// have no dot, and the line joins the days on either side of them. The scale runs up to
/// 100%, from 50% or lower if a value is lower.
pub fn percent_line(name: &str, points: &[Point]) -> Markup {
    let least = points
        .iter()
        .filter_map(|point| point.value)
        .fold(50.0, f64::min);
    let frame = Frame {
        days: points.len(),
        low: (least / 10.0).floor() * 10.0,
        high: 100.0,
    };
    line(
        name,
        points,
        &frame,
        |value| format!("{}%", number(value)),
        |value| format!("{value:.0}%"),
    )
}

/// A line through each day's rate, such as digits per second, with a dot on each day,
/// joining across days without a value as [`percent_line`] does. The scale runs from zero
/// to a round number at or above the highest rate, and each dot's title gives its rate to
/// two decimal places, followed by `unit`.
pub fn rate_line(name: &str, points: &[Point], unit: &str) -> Markup {
    let most = points
        .iter()
        .filter_map(|point| point.value)
        .fold(0.0, f64::max);
    let frame = Frame {
        days: points.len(),
        low: 0.0,
        high: nice_ceiling(most),
    };
    line(name, points, &frame, number, |value| {
        format!("{value:.2} {unit}")
    })
}

/// A line through each day's value in `frame`, with a dot on each day, joining across
/// days without a value. Grid lines are at the bottom, middle and top of the scale, labeled
/// with `tick_label`; each dot's title is its day and `value_label`.
fn line(
    name: &str,
    points: &[Point],
    frame: &Frame,
    tick_label: impl Fn(f64) -> String,
    value_label: impl Fn(f64) -> String,
) -> Markup {
    let ticks = [frame.low, (frame.low + frame.high) / 2.0, frame.high];
    // One stroke through the days with values, skipping those without.
    let mut path = String::new();
    for (i, value) in points
        .iter()
        .enumerate()
        .filter_map(|(i, point)| Some((i, point.value?)))
    {
        let command = if path.is_empty() { 'M' } else { 'L' };
        path.push_str(&format!(
            "{command}{} {} ",
            round(frame.x(i)),
            round(frame.y(value))
        ));
    }
    html! {
        svg."chart" viewBox=(format!("0 0 {WIDTH} {HEIGHT}")) role="img" aria-label=(name) {
            (frame.axes(&ticks, points, tick_label))
            path."line" d=(path.trim_end()) {}
            @for (i, point) in points.iter().enumerate() {
                @if let Some(value) = point.value {
                    circle."dot" cx=(round(frame.x(i))) cy=(round(frame.y(value))) r="3.5" {
                        title { (point.day) ": " (value_label(value)) }
                    }
                }
            }
        }
    }
}

/// Where a chart's days and values fall in the plot.
struct Frame {
    days: usize,
    /// The values at the bottom and top of the plot.
    low: f64,
    high: f64,
}

impl Frame {
    /// The width of each day's slot.
    fn slot(&self) -> f64 {
        (WIDTH - LEFT - RIGHT) / self.days.max(1) as f64
    }

    /// The middle of day `i`'s slot.
    fn x(&self, i: usize) -> f64 {
        LEFT + self.slot() * (i as f64 + 0.5)
    }

    fn y(&self, value: f64) -> f64 {
        let share = (value - self.low) / (self.high - self.low);
        HEIGHT - BOTTOM - share * (HEIGHT - TOP - BOTTOM)
    }

    /// Grid lines at `ticks`, labeled on the left, and day labels along the bottom. With
    /// more days than fit, every few days are labeled, counting back from the last, and
    /// every other one of those is `minor`, for the page to hide where space is short.
    fn axes(&self, ticks: &[f64], points: &[Point], label: impl Fn(f64) -> String) -> Markup {
        let every = points.len().div_ceil(MAX_DAY_LABELS).max(1);
        html! {
            @for &tick in ticks {
                @let y = round(self.y(tick));
                line."grid" x1=(LEFT) x2=(WIDTH - RIGHT) y1=(y) y2=(y) {}
                text x=(LEFT - 6.0) y=(y) text-anchor="end" dominant-baseline="middle" {
                    (label(tick))
                }
            }
            @for (i, point) in points.iter().enumerate() {
                @let from_last = points.len() - 1 - i;
                @if from_last.is_multiple_of(every) {
                    @let minor = points.len() > MAX_DAY_LABELS && (from_last / every) % 2 == 1;
                    text.minor[minor] x=(round(self.x(i))) y=(HEIGHT - 4.0) text-anchor="middle" {
                        (point.axis_label)
                    }
                }
            }
        }
    }
}

/// The smallest of 1, 2, 2.5, 3, 4, 5, 6 or 8 times a power of ten that is at least
/// `value`, so the top of a scale is a round number not far above it; 1 for nothing above
/// zero.
fn nice_ceiling(value: f64) -> f64 {
    if value <= 0.0 {
        return 1.0;
    }
    let exponent = value.log10().floor() as i32;
    // Below 1, divide by a power of ten rather than multiply by a fraction of one, which
    // has no exact float: 6 / 10 is 0.6, where 6 × 0.1 is 0.6000000000000001.
    let scale = |step: f64| {
        if exponent < 0 {
            step / 10f64.powi(-exponent)
        } else {
            step * 10f64.powi(exponent)
        }
    };
    [1.0, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]
        .into_iter()
        .map(scale)
        .find(|&top| top >= value)
        .unwrap_or(scale(10.0))
}

/// A scale value as labeled, to at most 6 decimal places without trailing zeros, so float
/// error such as 0.30000000000000004 reads as 0.3.
fn number(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    match text {
        "-0" => "0".to_string(),
        _ => text.to_string(),
    }
}

/// A coordinate to one decimal place, which is plenty for the chart's size and keeps the
/// SVG short.
fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(values: &[Option<f64>]) -> Vec<Point> {
        values
            .iter()
            .enumerate()
            .map(|(i, &value)| Point {
                day: format!("Day {i}"),
                axis_label: format!("D{i}"),
                value,
            })
            .collect()
    }

    #[test]
    fn scales_end_on_round_numbers() {
        assert_eq!(nice_ceiling(0.0), 1.0);
        assert_eq!(nice_ceiling(7.0), 8.0);
        assert_eq!(nice_ceiling(10.0), 10.0);
        assert_eq!(nice_ceiling(18.0), 20.0);
        assert_eq!(nice_ceiling(236.0), 250.0);
        assert_eq!(nice_ceiling(563.0), 600.0);
        assert_eq!(nice_ceiling(900.0), 1000.0);
        assert_eq!(nice_ceiling(420.0), 500.0);
        assert_eq!(nice_ceiling(0.55), 0.6);
        assert_eq!(nice_ceiling(0.07), 0.08);
    }

    #[test]
    fn scale_labels_hide_float_error() {
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(6.0 * 0.1), "0.6");
        assert_eq!(number(250.0), "250");
        assert_eq!(number(1.25), "1.25");
        assert_eq!(number(0.0), "0");
        // The middle of a scale up to 0.6.
        let chart = rate_line("Speed", &points(&[Some(0.55)]), "digits per second").0;
        assert!(
            chart.contains(">0.6</text>") && chart.contains(">0.3</text>"),
            "{chart}"
        );
    }

    #[test]
    fn days_without_practice_have_no_bar() {
        let chart = bars(
            "Points",
            &points(&[Some(200.0), None, Some(500.0)]),
            "points",
        )
        .0;
        assert_eq!(chart.matches("<rect").count(), 2);
        assert!(chart.contains("<title>Day 2: 500 points</title>"));
        assert!(chart.contains(r#"aria-label="Points""#));
    }

    #[test]
    fn lines_join_across_days_without_practice() {
        let chart = percent_line(
            "Accuracy",
            &points(&[Some(80.0), Some(90.0), None, Some(85.0)]),
        )
        .0;
        // One stroke through the three days with values.
        let path = chart
            .split(r#"d=""#)
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        assert_eq!(path.matches('M').count(), 1);
        assert_eq!(path.matches('L').count(), 2);
        assert_eq!(chart.matches("<circle").count(), 3);
        assert!(chart.contains("<title>Day 3: 85%</title>"));
    }

    #[test]
    fn rates_are_scaled_from_zero_to_a_round_number() {
        let chart = rate_line(
            "Speed",
            &points(&[Some(0.8), None, Some(1.3)]),
            "digits per second",
        )
        .0;
        // A scale from 0 to 2, with a grid line at 1.
        assert!(chart.contains(">2</text>") && chart.contains(">1</text>"));
        assert!(chart.contains("<title>Day 2: 1.30 digits per second</title>"));
        assert_eq!(chart.matches("<circle").count(), 2);
    }

    #[test]
    fn only_some_days_are_labeled_when_there_are_many() {
        let many = points(&[Some(1.0); 30]);
        let chart = bars("Points", &many, "points").0;
        // Every 5th day, counting back from the last.
        assert!(chart.contains(">D29</text>") && chart.contains(">D24</text>"));
        assert!(!chart.contains(">D28</text>"));
        // Every other label of those can be hidden.
        assert!(chart.contains(r#"<text class="minor" x="#));
        assert_eq!(chart.matches(r#"class="minor""#).count(), 3);
        // Each day of a week is labeled.
        let week = bars("Points", &points(&[Some(1.0); 7]), "points").0;
        assert!((0..7).all(|i| week.contains(&format!(">D{i}</text>"))));
    }
}
