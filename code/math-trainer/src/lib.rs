mod advice;
mod chart;
mod coach;
mod db;
mod facts;
mod gold;
mod mastery;
mod simulate;
mod store;

use std::borrow::Cow;
use std::convert::Infallible;
use std::ops::RangeInclusive;
use std::time::Duration;

use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response, Sse, sse::Event},
    routing::{get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use datastar::{
    axum::ReadSignals,
    prelude::{PatchElements, PatchSignals},
};
use maud::{DOCTYPE, Markup, html};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::json;
use sqlx::SqlitePool;

use db::Student;
pub use db::{
    Hand, add_student, award_gold, gold_balance, now_ms, open as open_database, set_birth_month,
    set_hand,
};
pub use simulate::{HardFact, Practice, Simulated, simulate_exercise};

/// Name of the cookie that identifies the current student.
const STUDENT_COOKIE: &str = "student-id";

/// An error that ends a request with a 500 response. The details are logged rather
/// than sent to the browser.
struct AppError(anyhow::Error);

impl<E: Into<anyhow::Error>> From<E> for AppError {
    fn from(err: E) -> Self {
        AppError(err.into())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        tracing::error!("request failed: {:#}", self.0);
        (StatusCode::INTERNAL_SERVER_ERROR, "something went wrong").into_response()
    }
}

/// Builds the service router, storing data in the given database.
pub fn router(db: SqlitePool) -> Router {
    Router::new()
        .route("/", get(welcome).post(select_student))
        .route("/profile", get(profile))
        .route("/sign-out", post(sign_out))
        .route("/skills", get(skills))
        .route("/store", get(store_page).post(buy))
        .route("/skills/{slug}", get(skill))
        .route("/exercises/{slug}", get(exercise))
        .route("/exercises/{slug}/key", post(exercise_key))
        .route("/assets/datastar.js", get(datastar_js))
        .route("/assets/style-question.css", get(style_question_css))
        .route("/assets/style-site.css", get(style_site_css))
        .route("/assets/audio/loot_coins.ogg", get(loot_coins_ogg))
        .with_state(db)
}

/// The bundled Datastar client.
async fn datastar_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript")],
        include_str!("../../../assets/datastar.js"),
    )
}

/// Styles for the question on exercise pages.
async fn style_question_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css")],
        include_str!("../../../assets/style-question.css"),
    )
}

/// The sound of coins, played when an answer earns gold.
async fn loot_coins_ogg() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "audio/ogg")],
        include_bytes!("../../../assets/audio/loot_coins.ogg").as_slice(),
    )
}

/// Styles shared by every page: a dark color scheme with a blue hue.
async fn style_site_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css")],
        include_str!("../../../assets/style-site.css"),
    )
}

/// Welcome page. Welcomes back the current student, or lists the students to choose from
/// when no one is signed in.
async fn welcome(State(db): State<SqlitePool>, jar: CookieJar) -> Result<Markup, AppError> {
    let student = current_student(&db, &jar).await?;
    let students = db::students(&db).await?;
    let guest = Student::guest();
    let stats = match &student {
        Some(student) if student.id != db::GUEST_ID => Some(Periods {
            today: Period::of(&db, &student.id, 0).await?,
            week: Period::of(&db, &student.id, 6).await?,
            recent: Period::of(&db, &student.id, 59).await?,
            days_since_last: db::days_since_practice(&db, &student.id).await?,
        }),
        _ => None,
    };
    let rewards = match &student {
        Some(student) => rewards(&db, student).await?,
        None => None,
    };
    Ok(page(
        Layout {
            root: "./",
            title: "Math Trainer",
            crumbs: vec![HOME],
            student: student.clone(),
            rewards,
            ..Layout::default()
        },
        html! {
            div."welcome" {
                h1 { "Welcome to Math Trainer" }
                @if let Some(student) = &student {
                    p { "Welcome back, " (student.name) "!" }
                    p { a href="skills" { "Practice a skill" } }
                    // The guest has no gold to spend.
                    @if student.id != db::GUEST_ID {
                        p { a href="store" { "Visit the store" } }
                    }
                    @match &stats {
                        Some(stats) => (stats_view(stats)),
                        None => p."note" { "Practice as a guest isn't recorded." },
                    }
                } @else {
                    p { "Who is practicing today?" }
                    form."choices" method="post" action="./" {
                        ul {
                            @for student in students {
                                li {
                                    button type="submit" name="student" value=(student.id) { (student.name) }
                                }
                            }
                        }
                        // Not a registered student, so always last and set apart.
                        div."guest" {
                            button type="submit" name="student" value=(guest.id) { (guest.name) }
                        }
                    }
                }
            }
        },
    ))
}

/// A student's practice statistics over the periods shown on the welcome page.
struct Periods {
    today: Period,
    /// Today and the 6 days before it.
    week: Period,
    /// Today and the 59 days before it.
    recent: Period,
    /// Whole days since the student last practiced, over all time; 0 is today.
    days_since_last: Option<i64>,
}

/// A student's practice statistics over one period, and the facts they most need to
/// practice from it.
struct Period {
    stats: db::Stats,
    advice: advice::Advice,
    /// Practice on each day, newest first, for periods longer than a day.
    days: Option<Vec<db::DayTotals>>,
    /// Items bought in the store, newest first.
    purchases: Vec<db::Purchase>,
}

impl Period {
    /// The period of today and the `days_before` days before it.
    async fn of(db: &SqlitePool, student_id: &str, days_before: u32) -> sqlx::Result<Self> {
        let since = db::start_of_day(db, days_before).await?;
        let days = if days_before > 0 {
            Some(db::daily_totals(db, student_id, since).await?)
        } else {
            None
        };
        Ok(Period {
            stats: db::student_stats(db, student_id, since).await?,
            advice: advice::advise(db::fact_totals(db, student_id, since).await?),
            days,
            purchases: db::purchases(db, student_id, since).await?,
        })
    }
}

/// Days of practice, today included, that the exercises recommended on the skills page
/// are chosen from: recent enough to reflect what the student needs now, long enough to
/// cover several exercises.
const ADVICE_DAYS: u32 = 14;

/// What a registered student should practice next, from the facts they answered in the
/// last [`ADVICE_DAYS`] days.
async fn student_advice(db: &SqlitePool, student_id: &str) -> sqlx::Result<advice::Advice> {
    let since = db::start_of_day(db, ADVICE_DAYS - 1).await?;
    Ok(advice::advise(
        db::fact_totals(db, student_id, since).await?,
    ))
}

/// The facts a student most needs to practice: their slowest facts and the facts they get
/// wrong most often. Each skill's page recommends the exercise of the skill that best
/// practices them.
fn weak_facts_view(advice: &advice::Advice) -> Markup {
    html! {
        section."weak-facts" {
            h2 { "Challenging Facts" }
            @if advice.slowest.is_empty() {
                p."note" { "Answer each fact a few times to see which ones need practice." }
            } @else {
                div."fact-lists" {
                    div {
                        h3 { "Slowest, per digit" }
                        ol {
                            @for fact in &advice.slowest {
                                li {
                                    span."fact" { (fact.label()) }
                                    span."fact-value" {
                                        (format!("{:.1} s", fact.totals.mean_ms_per_digit / 1000.0))
                                    }
                                }
                            }
                        }
                    }
                    div {
                        h3 { "Most mistakes" }
                        @if advice.most_missed.is_empty() {
                            p."note" { "No mistakes. Well done!" }
                        } @else {
                            ol {
                                @for fact in &advice.most_missed {
                                    li {
                                        span."fact" { (fact.label()) }
                                        span."fact-value" {
                                            (fact.totals.mistakes) " of " (fact.totals.answers)
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A student's practice statistics for today, the last 7 days or the last 60 days, with buttons
/// to choose between them. Only the chosen period is shown; today to begin with.
fn stats_view(periods: &Periods) -> Markup {
    let Some(days_since_last) = periods.days_since_last else {
        return html! {
            section."stats" {
                p."note" { "Your practice statistics will show here once you answer a question." }
            }
        };
    };
    let today = &periods.today;
    let (week, recent) = (&periods.week, &periods.recent);
    let last_practiced = format!("Last practiced {}.", days_ago(days_since_last));
    let not_today = format!("No practice yet today. {last_practiced}");
    let not_week = format!("No practice in the last 7 days. {last_practiced}");
    let not_recent = format!("No practice in the last 60 days. {last_practiced}");
    // Each period's signal value, button label, statistics, last tile, and message
    // when there is no practice in it.
    let choices = [
        (
            "today",
            "Today",
            today,
            ("Exercises", today.stats.exercises.len() as i64),
            not_today.as_str(),
        ),
        (
            "week",
            "Last 7 Days",
            week,
            ("Days practiced", week.stats.days),
            not_week.as_str(),
        ),
        (
            "recent",
            "Last 60 Days",
            recent,
            ("Days practiced", recent.stats.days),
            not_recent.as_str(),
        ),
    ];
    html! {
        // The chosen period is a local signal: choosing one needs no request.
        div."stats" data-signals=r#"{"_period": "today", "_view": "charts"}"# {
            (picker(
                "_period",
                "Period",
                &choices.map(|(period, label, ..)| (period, label)),
            ))
            @for (period, label, stats, count, empty) in &choices {
                // Hidden until Datastar shows it, except today, so the page never shows
                // more than one period while loading.
                section."period"
                    aria-label=(label)
                    style=[(*period != "today").then_some("display: none")]
                    data-show=(format!("$_period == '{period}'"))
                {
                    (period_view(stats, *count, empty))
                }
            }
        }
    }
}

/// One period of a student's practice statistics: totals in tiles, with `count` as the
/// last tile, then tables: for periods longer than a day, a row for each day, then the
/// facts to practice and a row for each exercise practiced. Periods longer than a day also
/// have charts of each day, with buttons to show either the charts or the tables. A
/// period without practice shows `empty` instead.
/// Items bought in the period follow, whether or not there was practice in it.
fn period_view(period: &Period, count: (&str, i64), empty: &str) -> Markup {
    let stats = &period.stats;
    // Exercises in the order they are listed, then any no longer offered.
    let mut exercises: Vec<(&str, &db::AnswerTotals)> = stats
        .exercises
        .iter()
        .map(|(slug, totals)| {
            (
                find_exercise(slug).map_or(slug.as_str(), |exercise| exercise.name),
                totals,
            )
        })
        .collect();
    exercises.sort_by_key(|(name, _)| {
        ALL_EXERCISES
            .iter()
            .position(|exercise| exercise.name == *name)
            .unwrap_or(usize::MAX)
    });
    // The tables: practice on each day, for periods longer than a day, then the facts to
    // practice and the exercises practiced.
    let tables = html! {
        @if let Some(days) = &period.days {
            h2."period-heading" { "Practice Frequency" }
            div."wide" {
                table."exercise-stats"."practice-days" {
                    thead {
                        tr {
                            th scope="col" { "Date" }
                            th scope="col" { "Minutes" }
                            th scope="col" { "Questions" }
                            th scope="col" { "Gold" }
                        }
                    }
                    tbody {
                        @for day in days {
                            @if day.questions == 0 {
                                tr."day-off" {
                                    th scope="row" { (day_label(day)) }
                                    td { "–" }
                                    td { "–" }
                                    td { "–" }
                                }
                            } @else {
                                tr {
                                    th scope="row" { (day_label(day)) }
                                    td { (practice_minutes(day.practice_ms)) }
                                    td { (day.questions) }
                                    td { (day.gold) }
                                }
                            }
                        }
                    }
                }
            }
        }
        (weak_facts_view(&period.advice))
        h2."period-heading" { "Exercises Logged" }
        div."wide" {
            table."exercise-stats" {
                thead {
                    tr {
                        th scope="col" { "Exercise" }
                        th scope="col" { "Questions" }
                        th scope="col" { "Accuracy" }
                        th scope="col" { "Average time" }
                        th scope="col" { "Gold" }
                    }
                }
                tbody {
                    @for (name, totals) in exercises {
                        tr {
                            th scope="row" { (name) }
                            td { (totals.questions) }
                            td { (accuracy(totals)) }
                            td { (mean_time(totals)) }
                            td { (totals.gold) }
                        }
                    }
                }
            }
        }
    };
    html! {
        (period_content(period, count, empty, tables))
        (purchases_view(&period.purchases))
    }
}

/// A period's tiles, then its charts and `tables`, or `empty` without practice.
fn period_content(period: &Period, count: (&str, i64), empty: &str, tables: Markup) -> Markup {
    let stats = &period.stats;
    let totals = &stats.totals;
    html! {
        @if totals.questions == 0 {
            p."note" { (empty) }
        } @else {
            dl."stat-tiles" {
                div { dt { "Questions" } dd { (totals.questions) } }
                div { dt { "Accuracy" } dd { (accuracy(totals)) } }
                div { dt { "Average time" } dd { (mean_time(totals)) } }
                div { dt { "Gold" } dd { (totals.gold) } }
                div { dt { "Practice time" } dd { (practice_time(stats.practice_ms)) } }
                div { dt { (count.0) } dd { (count.1) } }
            }
            @match &period.days {
                // Periods longer than a day have charts, with buttons to choose between
                // them and the tables. Charts are shown to begin with; the tables are
                // hidden until Datastar shows them, so both never show while loading.
                Some(days) => {
                    (picker("_view", "View", &[("charts", "Charts"), ("tables", "Tables")]))
                    div."view" data-show="$_view == 'charts'" {
                        (daily_charts(days))
                    }
                    div."view" style="display: none" data-show="$_view == 'tables'" {
                        (tables)
                    }
                }
                None => (tables),
            }
        }
    }
}

/// The items bought in a period, with their dates and prices; nothing if none were.
fn purchases_view(purchases: &[db::Purchase]) -> Markup {
    html! {
        @if !purchases.is_empty() {
            section."purchases" {
                h2."period-heading" { "Purchases" }
                div."wide" {
                    table."exercise-stats" {
                        thead {
                            tr {
                                th scope="col" { "Date" }
                                th scope="col" { "Item" }
                                th scope="col" { "Cost" }
                            }
                        }
                        tbody {
                            @for purchase in purchases {
                                tr {
                                    th scope="row" {
                                        (date_label(&purchase.date, purchase.weekday))
                                    }
                                    td."item-name" { (purchase.item_name) }
                                    td { (purchase.price) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Buttons joined in a row that choose the value of a local `signal`, from `options` of
/// values and labels; the first is chosen to begin with. Choosing needs no request.
fn picker(signal: &str, label: &str, options: &[(&str, &str)]) -> Markup {
    let first = options.first().map(|(value, _)| *value);
    html! {
        div."period-picker" role="group" aria-label=(label) {
            @for (value, text) in options {
                button type="button"
                    aria-pressed=(Some(*value) == first)
                    "data-attr:aria-pressed"=(format!("String(${signal} == '{value}')"))
                    "data-on:click"=(format!("${signal} = '{value}'"))
                { (text) }
            }
        }
    }
}

/// Charts of a period's practice minutes, questions, gold, accuracy and speed on each
/// day, oldest first.
fn daily_charts(days: &[db::DayTotals]) -> Markup {
    // A week's days are labeled by weekday; longer runs by date, as fewer are labeled.
    let by_weekday = days.len() <= 7;
    let points = |value: fn(&db::DayTotals) -> f64| -> Vec<chart::Point> {
        days.iter()
            .rev()
            .map(|day| {
                let (weekday, date) = day_parts(day)
                    .map(|(weekday, month, day_of_month)| {
                        (weekday.to_string(), format!("{month} {day_of_month}"))
                    })
                    .unwrap_or_else(|| (day.date.clone(), day.date.clone()));
                chart::Point {
                    day: day_label(day),
                    axis_label: if by_weekday { weekday } else { date },
                    value: (day.questions > 0).then(|| value(day)),
                }
            })
            .collect()
    };
    html! {
        div."charts" {
            figure {
                figcaption { "Minutes" }
                (chart::bars(
                    "Minutes of practice per day",
                    // To a tenth of a minute, so a short day still has a bar.
                    &points(|day| (day.practice_ms as f64 / 6_000.0).round() / 10.0),
                    "minutes",
                ))
            }
            figure {
                figcaption { "Questions" }
                (chart::bars(
                    "Questions per day",
                    &points(|day| day.questions as f64),
                    "questions",
                ))
            }
            figure {
                figcaption { "Gold" }
                (chart::bars("Gold per day", &points(|day| day.gold as f64), "gold"))
            }
            figure {
                figcaption { "Accuracy" }
                (chart::percent_line(
                    "Accuracy per day",
                    &points(|day| (day.clean as f64 * 100.0 / day.questions as f64).round()),
                ))
            }
            figure {
                figcaption { "Digits per second" }
                // Practice time counts each answer up to its limit, so a pause does not
                // make a day look slow.
                (chart::rate_line(
                    "Digits per second each day",
                    &points(|day| day.digits as f64 * 1000.0 / day.practice_ms.max(1) as f64),
                    "digits per second",
                ))
            }
        }
    }
}

/// A day's weekday, month and day of the month, such as `Mon`, `Dec` and 7, if its date
/// can be read.
fn day_parts(day: &db::DayTotals) -> Option<(&'static str, &'static str, u32)> {
    date_parts(&day.date, day.weekday)
}

/// The weekday, month and day of the month of a `YYYY-MM-DD` date on `weekday`, from 0
/// for Sunday, such as `Mon`, `Dec` and 7, if it can be read.
fn date_parts(date: &str, weekday: i64) -> Option<(&'static str, &'static str, u32)> {
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let weekday = WEEKDAYS.get(usize::try_from(weekday).ok()?)?;
    let month: usize = date.get(5..7)?.parse().ok()?;
    let month = MONTHS.get(month.checked_sub(1)?)?;
    let day_of_month = date.get(8..10)?.parse().ok()?;
    Some((weekday, month, day_of_month))
}

/// A day's date as shown, such as `Mon, Dec 7`.
fn day_label(day: &db::DayTotals) -> String {
    date_label(&day.date, day.weekday)
}

/// A `YYYY-MM-DD` date on `weekday`, from 0 for Sunday, as shown, such as `Mon, Dec 7`.
fn date_label(date: &str, weekday: i64) -> String {
    match date_parts(date, weekday) {
        Some((weekday, month, day_of_month)) => format!("{weekday}, {month} {day_of_month}"),
        None => date.to_string(),
    }
}

/// Practice time in whole minutes, or `<1` for some practice that rounds to none.
fn practice_minutes(practice_ms: i64) -> String {
    let minutes = (practice_ms as f64 / 60_000.0).round();
    if minutes == 0.0 && practice_ms > 0 {
        "<1".to_string()
    } else {
        format!("{minutes}")
    }
}

/// The share of questions answered without a wrong key, as a whole percentage.
fn accuracy(totals: &db::AnswerTotals) -> String {
    if totals.questions == 0 {
        return "–".to_string();
    }
    let percent = (totals.clean as f64 * 100.0 / totals.questions as f64).round();
    format!("{percent}%")
}

/// The mean time to answer a question, in seconds to one decimal place.
fn mean_time(totals: &db::AnswerTotals) -> String {
    totals
        .mean_ms
        .map_or("–".to_string(), |ms| format!("{:.1} s", ms / 1000.0))
}

/// A length of practice in hours and minutes to the nearest tenth, or whole seconds when
/// under a minute.
fn practice_time(ms: i64) -> String {
    if ms < 60_000 {
        return format!("{} s", ms / 1000);
    }
    // Rounded to tenths of a minute first, so 59.97 minutes shows as 1 h 0.0 min.
    let tenths = (ms + 3_000) / 6_000;
    let (hours, minutes, tenth) = (tenths / 600, tenths / 10 % 60, tenths % 10);
    if hours == 0 {
        format!("{minutes}.{tenth} min")
    } else {
        format!("{hours} h {minutes}.{tenth} min")
    }
}

/// How long ago a day was, in words.
fn days_ago(days: i64) -> String {
    match days {
        ..=0 => "today".to_string(),
        1 => "yesterday".to_string(),
        _ => format!("{days} days ago"),
    }
}

#[derive(Deserialize)]
struct SelectStudent {
    student: String,
}

/// Records the selected student in a cookie and returns to the welcome page,
/// which then welcomes them back.
async fn select_student(
    State(db): State<SqlitePool>,
    jar: CookieJar,
    Form(form): Form<SelectStudent>,
) -> Result<Response, AppError> {
    let Some(student) = db::find_student(&db, &form.student).await? else {
        return Ok((StatusCode::BAD_REQUEST, "unknown student").into_response());
    };
    // The jar percent-encodes the value, so any student id is safe to store.
    // No Path attribute: the cookie defaults to the welcome page's directory,
    // which covers whatever prefix the service is served under.
    let cookie = Cookie::build((STUDENT_COOKIE, student.id))
        .http_only(true)
        .same_site(SameSite::Lax);
    Ok((jar.add(cookie), Redirect::to("./")).into_response())
}

/// Signs the current student out and returns to the welcome page.
async fn sign_out(jar: CookieJar) -> Response {
    // No Path attribute, matching how the cookie was set, so the removal applies to it.
    (jar.remove(Cookie::from(STUDENT_COOKIE)), Redirect::to("./")).into_response()
}

/// Profile page showing the current student's details. Stub until there are more details.
async fn profile(State(db): State<SqlitePool>, jar: CookieJar) -> Result<Response, AppError> {
    let Some(student) = current_student(&db, &jar).await? else {
        return Ok(Redirect::to("./").into_response());
    };
    Ok(page(
        Layout {
            root: "./",
            title: "Profile",
            crumbs: vec![HOME, PROFILE],
            student: Some(student.clone()),
            rewards: rewards(&db, &student).await?,
            ..Layout::default()
        },
        html! {
            h1 { "Profile" }
            dl."details" {
                dt { "Name" }
                dd { (student.name) }
                dt { "Student id" }
                dd { (student.id) }
            }
        },
    )
    .into_response())
}

#[derive(Deserialize)]
struct StoreQuery {
    /// The slug of the item just bought, to confirm the purchase.
    bought: Option<String>,
}

/// Store page, where a registered student spends their gold: each item for sale with its
/// price and a button to buy it, disabled when their balance does not cover it. The
/// guest has no gold, so is sent to the welcome page.
async fn store_page(
    State(db): State<SqlitePool>,
    jar: CookieJar,
    Query(query): Query<StoreQuery>,
) -> Result<Response, AppError> {
    let Some(student) = current_student(&db, &jar).await? else {
        return Ok(Redirect::to("./").into_response());
    };
    let Some(rewards) = rewards(&db, &student).await? else {
        return Ok(Redirect::to("./").into_response());
    };
    let bought = query.bought.as_deref().and_then(store::find);
    Ok(page(
        Layout {
            root: "./",
            title: "Store",
            crumbs: vec![HOME, STORE],
            student: Some(student),
            rewards: Some(rewards),
            ..Layout::default()
        },
        html! {
            div."store" {
                h1 { "Store" }
                @if let Some(item) = bought {
                    p."purchased" role="status" { "You bought " (item.name) "." }
                    // The sound of coins being spent, as the purchase is confirmed.
                    audio src="assets/audio/loot_coins.ogg" autoplay {}
                }
                ul."store-items" {
                    @for item in store::ITEMS {
                        @let short = item.price - rewards.gold;
                        // A form for each item, so the item is sent in a field: a disabled
                        // button sends nothing, and the button is disabled once pressed.
                        li {
                            form."store-item" method="post" action="store" {
                                input type="hidden" name="item" value=(item.slug);
                                span."item-name" { (item.name) }
                                span."gold-balance" {
                                    span."coin" aria-hidden="true" {}
                                    (item.price)
                                    span."visually-hidden" { " gold" }
                                }
                                // Once pressed, lights up for a moment and is disabled as the
                                // purchase is made, and stays disabled while the store
                                // reloads, so a second press cannot buy it again.
                                button type="submit" disabled[short > 0]
                                    "data-on:click__prevent"="el.disabled = true; \
                                        el.classList.add('buying'); \
                                        setTimeout(() => (el.classList.remove('buying'), \
                                        el.form.submit()), 200)"
                                { "Buy" }
                                @if short > 0 {
                                    span."note"."item-short" { (short) " more gold needed" }
                                }
                            }
                        }
                    }
                }
            }
        },
    )
    .into_response())
}

#[derive(Deserialize)]
struct Buy {
    item: String,
}

/// Buys an item for the current student, if their balance covers it, and returns to the
/// store, which confirms the purchase.
async fn buy(
    State(db): State<SqlitePool>,
    jar: CookieJar,
    Form(form): Form<Buy>,
) -> Result<Response, AppError> {
    let Some(student) = current_student(&db, &jar).await? else {
        return Ok(Redirect::to("./").into_response());
    };
    if student.id == db::GUEST_ID {
        return Ok(Redirect::to("./").into_response());
    }
    let Some(item) = store::find(&form.item) else {
        return Ok((StatusCode::BAD_REQUEST, "unknown item").into_response());
    };
    let bought = db::buy(
        &db,
        &student.id,
        item.slug,
        item.name,
        item.price,
        db::now_ms(),
    )
    .await?;
    // Relative to the store page, which has no trailing slash.
    Ok(if bought {
        Redirect::to(&format!("store?bought={}", item.slug))
    } else {
        Redirect::to("store")
    }
    .into_response())
}

/// Skills page, the way in to practice: a button for each skill, leading to that skill's
/// exercises.
async fn skills(State(db): State<SqlitePool>, jar: CookieJar) -> Result<Response, AppError> {
    let Some(student) = current_student(&db, &jar).await? else {
        return Ok(Redirect::to("./").into_response());
    };
    // Guest practice isn't recorded, so there is no progress to show. The coach may clear
    // some on the first visit of the day.
    let progress = if student.id == db::GUEST_ID {
        None
    } else {
        coach(&db, &student.id, db::now_ms()).await?;
        Some(student_progress(&db, &student.id).await?)
    };
    Ok(page(
        Layout {
            root: "./",
            title: "Skills",
            crumbs: vec![HOME, SKILLS],
            rewards: rewards(&db, &student).await?,
            student: Some(student),
            ..Layout::default()
        },
        html! {
            div."skills" {
                ul."choices" {
                    @for skill in Skill::ALL {
                        li { (skill_button(skill, progress.as_ref())) }
                    }
                }
            }
        },
    )
    .into_response())
}

/// A skill's button on the skills page. For a registered student it also shows how many of
/// the skill's exercises are at their accuracy goal, as a count and a bar.
fn skill_button(skill: Skill, progress: Option<&mastery::Progress>) -> Markup {
    // Relative to the skills page, which has no trailing slash.
    let href = format!("skills/{}", skill.slug());
    let Some(progress) = progress else {
        return html! { a."button" href=(href) { (skill.name()) } };
    };
    let total = skill.exercises().count();
    let at_goal = skill
        .exercises()
        .filter(|exercise| progress.of(exercise).at_goal())
        .count();
    let percent = (at_goal * 100 / total.max(1)) as u32;
    html! {
        a.button.skill."at-goal"[at_goal == total] href=(href) {
            span."skill-name" { (skill.name()) }
            span."skill-progress" { (at_goal) " of " (total) " at your goal" }
            span."exercise-status" aria-hidden="true" {
                span."status-bar" { span."status-fill" style={ "width: " (percent) "%" } {} }
                @if at_goal == total {
                    span."status-mark done" { "✓" }
                }
            }
        }
    }
}

/// A skill's page: the exercise the student should practice next, then the skill's
/// exercises to choose from.
async fn skill(
    State(db): State<SqlitePool>,
    jar: CookieJar,
    Path(slug): Path<String>,
) -> Result<Response, AppError> {
    let Some(skill) = Skill::find(&slug) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let Some(student) = current_student(&db, &jar).await? else {
        // One level below the welcome page.
        return Ok(Redirect::to("../").into_response());
    };
    // Guest practice isn't recorded, so there is nothing to advise or judge from.
    let (next, standing) = if student.id == db::GUEST_ID {
        (None, None)
    } else {
        let advice = student_advice(&db, &student.id).await?;
        let standing = student_standing(&db, &student.id).await?;
        (
            next_exercise(skill, &advice, &standing.progress),
            Some(standing),
        )
    };
    let progress = standing.as_ref().map(|standing| &standing.progress);
    let at_goal = progress.as_ref().map(|progress| {
        skill
            .exercises()
            .filter(|exercise| progress.of(exercise).at_goal())
            .count()
    });
    let total = skill.exercises().count();
    let (tiles, wide): (Vec<&Exercise>, Vec<&Exercise>) =
        skill.exercises().partition(|exercise| exercise.tile);
    Ok(page(
        Layout {
            // One level below the service root.
            root: "../",
            title: skill.name(),
            crumbs: vec![HOME, SKILLS, skill.crumb()],
            rewards: rewards(&db, &student).await?,
            student: Some(student),
            ..Layout::default()
        },
        html! {
            div."exercises" {
                h2 { (skill.name()) }
                @if let Some(at_goal) = at_goal {
                    p."skill-progress" { (at_goal) " of " (total) " at your goal" }
                }
                @if let Some((exercise, reason)) = &next {
                    section."practice-next" {
                        ul."choices" {
                            li {
                                // Relative to the skill's page, one level below the root.
                                a."button" href={ "../exercises/" (exercise.slug) } {
                                    span."practice-next-label" { "Practice next" }
                                    span."exercise-name" {
                                        (exercise.name)
                                        @if let Some(standing) = &standing {
                                            " " (bonus_pill(standing.bonus_on(exercise)))
                                        }
                                    }
                                    span."exercise-facts" { (reason) }
                                }
                            }
                        }
                    }
                }
                @if standing.is_some() {
                    (goal_view())
                }
                // Tiles come first, in a grid, then the full-width buttons.
                @for (class, exercises) in [("tiles", tiles), ("choices", wide)] {
                    @if !exercises.is_empty() {
                        ul class=(class) {
                            @for exercise in exercises {
                                li { (exercise_button(exercise, standing.as_ref())) }
                            }
                        }
                    }
                }
            }
        },
    )
    .into_response())
}

/// The exercise of a skill a registered student should practice next, with why: the one
/// that best practices their weak facts, or else the first not yet at its accuracy goal.
/// None once every exercise of the skill is at its goal.
fn next_exercise(
    skill: Skill,
    advice: &advice::Advice,
    progress: &mastery::Progress,
) -> Option<(&'static Exercise, String)> {
    if let Some((exercise, facts)) = advice.next_in(skill) {
        return Some((exercise, format!("Work on {}", facts.join(", "))));
    }
    let exercise = skill
        .exercises()
        .find(|exercise| !progress.of(exercise).at_goal())?;
    let reason = if progress.of(exercise).started {
        "Keep going toward your goal"
    } else {
        "Start here"
    };
    Some((exercise, reason.to_string()))
}

/// How likely each fact is to be chosen for a student's next question, from their recent
/// answers to it. The guest's practice is not recorded, so every fact is new to them.
async fn fact_weights(
    db: &SqlitePool,
    student_id: &str,
    exercise: &Exercise,
) -> sqlx::Result<facts::Weights> {
    if student_id == db::GUEST_ID {
        return Ok(facts::Weights::default());
    }
    let answers = db::recent_fact_answers(db, student_id, mastery::RECENT_ANSWERS).await?;
    let clears = mastery::Clears::new(&db::clears(db, student_id).await?);
    let counted: Vec<db::RecentFactAnswer> = clears
        .counted(exercise, &answers)
        .into_iter()
        .cloned()
        .collect();
    Ok(facts::Weights::new(&counted, db::now_ms()))
}

/// How close a registered student is to the accuracy goal of each exercise, from all their
/// practice since the coach last cleared it.
async fn student_progress(db: &SqlitePool, student_id: &str) -> sqlx::Result<mastery::Progress> {
    Ok(mastery::progress(
        &db::recent_fact_answers(db, student_id, mastery::RECENT_ANSWERS).await?,
        &mastery::Clears::new(&db::clears(db, student_id).await?),
    ))
}

/// A registered student's progress on each exercise, with the bonuses waiting on them.
struct Standing {
    progress: mastery::Progress,
    bonuses: Vec<db::Bonus>,
}

impl Standing {
    /// The factor of the bonus completing an exercise would use, if one is waiting on it.
    fn bonus_on(&self, exercise: &Exercise) -> Option<f64> {
        bonus_on(&self.bonuses, exercise).map(|bonus| bonus.factor)
    }
}

/// The bonus among `bonuses` that completing an exercise uses: the lowest waiting on it,
/// since only one bonus is used at a time. `bonuses` are lowest first, as
/// [`db::waiting_bonuses`] gives them.
fn bonus_on<'a>(bonuses: &'a [db::Bonus], exercise: &Exercise) -> Option<&'a db::Bonus> {
    bonuses
        .iter()
        .find(|bonus| bonus.exercise_slug == exercise.slug)
}

/// A registered student's standing, once the coach has given them today's bonuses.
async fn student_standing(db: &SqlitePool, student_id: &str) -> sqlx::Result<Standing> {
    coach(db, student_id, db::now_ms()).await?;
    Ok(Standing {
        progress: student_progress(db, student_id).await?,
        bonuses: db::waiting_bonuses(db, student_id, db::now_ms()).await?,
    })
}

/// Days of practice before the coach's day, at most, that it judges a fact on.
const COACH_DAYS: i64 = ADVICE_DAYS as i64;

/// Has the coach coach a registered student, unless it has already done so on the day of
/// the time `at`. It clears their progress on the slowest and the most missed fact of each
/// op, judged on their answers since the fact was last cleared, over the last
/// [`COACH_DAYS`] days at most, in the exercises that are not random; then on every random
/// exercise at its goal; then gives them their bonuses, on the exercises they need most
/// after that.
async fn coach(db: &SqlitePool, student_id: &str, at: i64) -> sqlx::Result<()> {
    if db::coached_on(db, student_id, at).await? {
        return Ok(());
    }
    let since = at - COACH_DAYS * 24 * 60 * 60 * 1000;
    let totals = db::fact_totals_since_cleared(db, student_id, since).await?;
    let facts = coach::facts_to_clear(totals);
    let mut clears = mastery::Clears::new(&db::clears(db, student_id).await?);
    for &fact in &facts {
        clears.clear_fact(fact, at);
    }
    let answers = db::recent_fact_answers(db, student_id, mastery::RECENT_ANSWERS).await?;
    let progress = mastery::progress(&answers, &clears);
    let random: Vec<&'static Exercise> = ALL_EXERCISES
        .iter()
        .filter(|exercise| exercise.random && progress.of(exercise).at_goal())
        .collect();
    for exercise in &random {
        clears.clear_exercise(exercise, at);
    }
    let progress = mastery::progress(&answers, &clears);
    let practiced = db::practiced_exercises(db, student_id).await?;
    let bonuses: Vec<(&str, f64)> = coach::choose(&progress, &practiced)
        .into_iter()
        .map(|(exercise, factor)| (exercise.slug, factor))
        .collect();
    let fact_clears: Vec<String> = facts.iter().map(|fact| fact.slug()).collect();
    let exercise_clears: Vec<&str> = random.iter().map(|exercise| exercise.slug).collect();
    let coaching = db::Coaching {
        fact_clears: &fact_clears,
        exercise_clears: &exercise_clears,
        bonuses: &bonuses,
    };
    db::coach_day(db, student_id, &coaching, at).await?;
    Ok(())
}

/// The gold awarded for goals newly reached by an answer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reached {
    /// For the accuracy goal of the answer's exercise.
    goal: Option<u32>,
    /// For completing the exercise's skill, with every exercise of it at its goal.
    skill: Option<u32>,
}

impl Reached {
    fn gold(&self) -> u32 {
        self.goal.unwrap_or(0) + self.skill.unwrap_or(0)
    }
}

/// Records, at time `at`, that a student has reached an exercise's accuracy goal, and
/// completed its skill, if they have and had not before, awarding [`gold::goal_award`] and
/// [`gold::SKILL_AWARD`] for them. A skill is checked whether or not the exercise's goal is
/// new, since facts are shared and practicing one exercise can bring others to their goal.
async fn reach_goal(
    db: &SqlitePool,
    student_id: &str,
    exercise: &Exercise,
    at: i64,
) -> sqlx::Result<Reached> {
    let progress = student_progress(db, student_id).await?;
    if !progress.of(exercise).at_goal() {
        return Ok(Reached::default());
    }
    let award = gold::goal_award(exercise.random);
    let goal = db::reach_goal(db, student_id, exercise.slug, award, at)
        .await?
        .then_some(award);
    let skill = exercise.skill;
    let mut skill_award = None;
    if skill
        .exercises()
        .all(|exercise| progress.of(exercise).at_goal())
    {
        let award = gold::SKILL_AWARD;
        skill_award = db::complete_skill(db, student_id, skill.slug(), award, at)
            .await?
            .then_some(award);
    }
    Ok(Reached {
        goal,
        skill: skill_award,
    })
}

/// Uses up, at time `at`, the lowest bonus waiting for a student on the exercise of a
/// session they have just completed, paying gold for it from the gold the session's
/// answers earned. Returns the bonus's factor and the gold it paid, if one was waiting.
async fn use_bonus(
    db: &SqlitePool,
    student_id: &str,
    exercise: &Exercise,
    session_id: i64,
    at: i64,
) -> sqlx::Result<Option<(f64, u32)>> {
    let waiting = db::waiting_bonuses(db, student_id, at).await?;
    let Some(bonus) = bonus_on(&waiting, exercise) else {
        return Ok(None);
    };
    let earned: i64 = db::session_answers(db, session_id)
        .await?
        .iter()
        .map(|answer| answer.gold)
        .sum();
    let paid = gold::bonus_gold(earned.max(0) as u32, bonus.factor);
    db::use_bonus(db, bonus.id, session_id, paid, at).await?;
    Ok(Some((bonus.factor, paid)))
}

/// A pill showing the bonus completing an exercise would use, if one is waiting on it.
fn bonus_pill(factor: Option<f64>) -> Markup {
    let Some(factor) = factor else {
        return html! {};
    };
    html! {
        span."gold-rate bonus" title=(bonus_explanation(factor)) {
            span."coin" aria-hidden="true" {}
            span."visually-hidden" { "Bonus " }
            (gold::bonus_label(factor))
            span."visually-hidden" { " gold." }
        }
    }
}

/// Why an exercise shows a bonus, for the student.
fn bonus_explanation(factor: f64) -> String {
    format!(
        "Your coach picked this one for you today. Complete it for {} the gold.",
        gold::bonus_label(factor)
    )
}

/// What the bars on a skill's page show, with a key to the marks on the exercise buttons.
fn goal_view() -> Markup {
    html! {
        section."goal" {
            p."note" {
                "Fill an exercise's bar by getting each of its facts right at least "
                (mastery::GOAL_ACCURACY * f64::from(mastery::RECENT_ANSWERS))
                " times in the last " (mastery::RECENT_ANSWERS) "."
            }
            ul."goal-key" aria-label="Key" {
                li { span."status-mark done" { "✓" } "At your goal" }
                li { span."gold-rate bonus" { span."coin" {} } "Bonus from your coach" }
            }
        }
    }
}

/// An exercise's button on its skill's page. For a registered student it also shows a bar
/// of how close it is to its accuracy goal, a check mark once it is there, and the bonus
/// completing it would use.
fn exercise_button(exercise: &Exercise, standing: Option<&Standing>) -> Markup {
    // Relative to the skill's page, one level below the service root.
    let href = format!("../exercises/{}", exercise.slug);
    let label = html! { (exercise.label) };
    match standing {
        Some(standing) => progress_button(&href, label, exercise, standing),
        None => html! { a."button" href=(href) { (label) } },
    }
}

/// A button to `href` with `label` that also shows a registered student's progress on
/// `exercise`: a bar of how close it is to its accuracy goal, a check mark once it is
/// there, and the bonus completing it would use.
fn progress_button(href: &str, label: Markup, exercise: &Exercise, standing: &Standing) -> Markup {
    let exercise_progress = standing.progress.of(exercise);
    let at_goal = exercise_progress.at_goal();
    let percent = (exercise_progress.toward_goal * 100.0).floor();
    let bonus = standing.bonus_on(exercise);
    let mut status = if at_goal {
        "At your goal.".to_string()
    } else {
        format!("{percent}% of the way to your goal.")
    };
    if let Some(factor) = bonus {
        status.push_str(&format!(" Bonus {} gold.", gold::bonus_label(factor)));
    }
    html! {
        a.button.exercise."at-goal"[at_goal] href=(href) title=(status) {
            span."exercise-label" { (label) " " span aria-hidden="true" { (bonus_pill(bonus)) } }
            span."exercise-status" aria-hidden="true" {
                span."status-bar" { span."status-fill" style={ "width: " (percent) "%" } {} }
                @if at_goal {
                    span."status-mark done" { "✓" }
                }
            }
            span."visually-hidden" { (status) }
        }
    }
}

/// Id of the buttons on a completed exercise's page, which a recorded exercise replaces
/// once it is complete, to show the progress it made.
const COMPLETE_CHOICES_ID: &str = "complete-choices";

/// The buttons on a completed exercise's page: practice it again, then, once it is at its
/// goal, go on to the next exercise not yet at its goal, then go back to its skill's page.
/// For a registered student, given their `standing`, the buttons to exercises show
/// progress on them.
fn complete_choices(exercise: &Exercise, standing: Option<&Standing>) -> Markup {
    // Relative to the exercise's page: other exercises' pages are its siblings.
    let again = html! { "Practice again" };
    let next = standing
        .filter(|standing| standing.progress.of(exercise).at_goal())
        .and_then(|standing| Some((next_unfinished(exercise, &standing.progress)?, standing)));
    html! {
        div #(COMPLETE_CHOICES_ID) ."choices" {
            @match standing {
                Some(standing) => (progress_button(exercise.slug, again, exercise, standing)),
                None => a."button" href=(exercise.slug) { (again) },
            }
            @if let Some((next, standing)) = next {
                (progress_button(next.slug, html! { "Next: " (next.name) }, next, standing))
            }
            a."button" href={ "../skills/" (exercise.skill.slug()) } {
                "Back to " (exercise.skill.name())
            }
        }
    }
}

/// The exercise to go on to from `exercise` once it is at its goal: the next of its skill
/// not yet at its goal, in the order they are listed, coming back round to the start of the
/// skill, or else the next such exercise of the skills after it. None once every exercise
/// is at its goal.
fn next_unfinished(exercise: &Exercise, progress: &mastery::Progress) -> Option<&'static Exercise> {
    let index = ALL_EXERCISES
        .iter()
        .position(|other| other.slug == exercise.slug)?;
    let (before, after) = ALL_EXERCISES.split_at(index);
    let following = after.iter().skip(1).chain(before);
    let same_skill = following
        .clone()
        .filter(|other| other.skill == exercise.skill);
    let other_skills = following.filter(|other| other.skill != exercise.skill);
    same_skill
        .chain(other_skills)
        .find(|other| !progress.of(other).at_goal())
}

/// How long a correct answer stays on screen before the next question.
const SHOW_ANSWER_FOR: Duration = Duration::from_millis(300);

/// How long a wrong key stays on screen, in red, before the box is cleared.
const SHOW_WRONG_FOR: Duration = Duration::from_millis(100);

/// How long the correct answer to a failed question stays on screen before the next
/// question.
const SHOW_FAILED_FOR: Duration = Duration::from_secs(2);

/// The wrong keys a question with an answer of `digits` digits allows. One more fails
/// the question, so pressing keys until one is right earns nothing.
fn max_errors(digits: usize) -> u32 {
    (digits as u32 * 3 / 2) + 1
}

/// The questions an exercise asks: once this many are answered or failed, the exercise is
/// complete.
const EXERCISE_QUESTIONS: u32 = 20;

/// The most practice time a question credits for each digit of its answer, so time
/// spent idle on a question does not count as practice.
const MAX_PRACTICE_PER_DIGIT_MS: f64 = 5000.0;

/// Practice time credited for a question answered in `elapsed_ms` milliseconds:
/// the time taken, up to the limit for an answer with `digits` digits, plus the time
/// the answer is shown before the next question, so an exercise lasts about as long as
/// its practice time on the clock.
fn practice_for(elapsed_ms: f64, digits: usize) -> f64 {
    elapsed_ms.min(MAX_PRACTICE_PER_DIGIT_MS * digits as f64) + SHOW_ANSWER_FOR.as_millis() as f64
}

/// How a question is written on the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
enum QuestionLayout {
    /// Vertically, like a sum on paper, with the digits lined up in columns.
    Column,
    /// On one row, such as `7 × 8 = 56`.
    Row,
}

/// The kind of arithmetic a question asks for.
///
/// Signals carry a plain ASCII value (`+`, `-`); the page maps it to the symbol it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
enum Op {
    #[serde(rename = "+")]
    Add,
    #[serde(rename = "-")]
    Subtract,
    #[serde(rename = "*")]
    Multiply,
    #[serde(rename = "/")]
    Divide,
}

impl Op {
    const ALL: [Op; 4] = [Op::Add, Op::Subtract, Op::Multiply, Op::Divide];

    /// The value sent in signals. Matches the serde names above.
    fn signal(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Subtract => "-",
            Op::Multiply => "*",
            Op::Divide => "/",
        }
    }

    /// The op for a value sent in signals or stored, such as `*`.
    fn from_signal(signal: &str) -> Option<Op> {
        Op::ALL.into_iter().find(|op| op.signal() == signal)
    }

    /// The symbol shown on the page.
    fn symbol(self) -> &'static str {
        match self {
            Op::Add => "+",
            // The true minus sign (U+2212), which is as wide as `+`.
            Op::Subtract => "\u{2212}",
            // The multiplication sign (U+00D7).
            Op::Multiply => "\u{00D7}",
            // The division sign (U+00F7).
            Op::Divide => "\u{00F7}",
        }
    }

    /// Whether answers are typed left to right, from the highest digit down, rather than
    /// ones first, the way the sum is worked out on paper.
    fn left_to_right(self) -> bool {
        matches!(self, Op::Multiply | Op::Divide)
    }

    /// A Datastar expression for whether answers to the `op` signal's questions are typed
    /// left to right, such as `({"*":true,"+":false,"-":false})[$op]`, built from
    /// [`Op::left_to_right`].
    fn left_to_right_expression() -> String {
        let directions: serde_json::Map<String, serde_json::Value> = Op::ALL
            .iter()
            .map(|op| (op.signal().into(), op.left_to_right().into()))
            .collect();
        format!("({})[$op]", serde_json::Value::Object(directions))
    }

    /// A Datastar expression that shows the symbol for the `op` signal, such as
    /// `({"+":"+","-":"−"})[$op]`, built from the same mapping the server uses.
    fn symbol_expression() -> String {
        let symbols: serde_json::Map<String, serde_json::Value> = Op::ALL
            .iter()
            .map(|op| (op.signal().into(), op.symbol().into()))
            .collect();
        format!("({})[$op]", serde_json::Value::Object(symbols))
    }

    /// The result of `x op y`, if it is a `u8`. Division must come out exact.
    fn apply(self, x: u8, y: u8) -> Option<u8> {
        match self {
            Op::Add => x.checked_add(y),
            Op::Subtract => x.checked_sub(y),
            Op::Multiply => x.checked_mul(y),
            Op::Divide => (y != 0 && x.is_multiple_of(y)).then(|| x / y),
        }
    }
}

/// A question `x op y`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Question {
    op: Op,
    x: u8,
    y: u8,
}

/// A kind of question: questions that each test one fact, or column arithmetic, which
/// tests a fact in each column.
enum Kind {
    Facts(Ranges),
    Columns(Columns),
}

/// Questions that each test one fact: an op and the ranges that x, y and the answer fall
/// in.
struct Ranges {
    op: Op,
    x: RangeInclusive<u8>,
    y: RangeInclusive<u8>,
    answer: RangeInclusive<u8>,
    /// Whether a question may be written on one row, such as `7 × 8 = 56`, rather than
    /// vertically; each such question is written one way or the other at random. Only for
    /// answers typed left to right or of one digit, so the row is typed as it reads.
    row: bool,
}

/// Addition or subtraction worked in columns, ones first, each column testing its own
/// fact. Both numbers have the digits given, and so does the answer: there is no carry out
/// of, or borrow from beyond, the last column, and no leading zero.
struct Columns {
    op: Op,
    x_digits: usize,
    y_digits: usize,
    /// The most columns that may carry or borrow; any number when none is given.
    max_carries: Option<usize>,
}

/// Single digits that add up to a single digit, so there is no carrying.
const ADD_SINGLE_NO_CARRY: Kind = Kind::Facts(Ranges {
    op: Op::Add,
    x: 0..=9,
    y: 0..=9,
    answer: 0..=9,
    row: true,
});

/// Single digits with a single-digit difference, so it is never negative.
const SUB_SINGLE_NO_NEG: Kind = Kind::Facts(Ranges {
    op: Op::Subtract,
    x: 0..=9,
    y: 0..=9,
    answer: 0..=9,
    row: true,
});

/// A two-digit number plus a single digit, carrying allowed, with a two-digit sum.
const ADD_DOUBLE_SINGLE_CARRY: Kind = Kind::Columns(Columns {
    op: Op::Add,
    x_digits: 2,
    y_digits: 1,
    max_carries: None,
});

/// A two-digit number minus a single digit, borrowing allowed, with a two-digit difference.
const SUB_DOUBLE_SINGLE_BORROW: Kind = Kind::Columns(Columns {
    op: Op::Subtract,
    x_digits: 2,
    y_digits: 1,
    max_carries: None,
});

/// The times table of `n`: `n` times a digit from 2 to 9, either way round. Times 0 and
/// times 1 are left out as too easy to practice on their own.
const fn times_table(n: u8) -> [Kind; 2] {
    [
        Kind::Facts(Ranges {
            op: Op::Multiply,
            x: n..=n,
            y: 2..=9,
            answer: 0..=u8::MAX,
            row: true,
        }),
        Kind::Facts(Ranges {
            op: Op::Multiply,
            x: 2..=9,
            y: n..=n,
            answer: 0..=u8::MAX,
            row: true,
        }),
    ]
}

/// The times tables of 2 through 12, mixed, either way round, including times 0 and times 1.
const MUL_TABLES_RANDOM: [Kind; 2] = [
    Kind::Facts(Ranges {
        op: Op::Multiply,
        x: 2..=12,
        y: 0..=9,
        answer: 0..=u8::MAX,
        row: true,
    }),
    Kind::Facts(Ranges {
        op: Op::Multiply,
        x: 0..=9,
        y: 2..=12,
        answer: 0..=u8::MAX,
        row: true,
    }),
];

/// Division by `n`: a multiple of `n` divided by `n`, with an answer from 2 to 9, the
/// reverse of [`times_table`]`(n)`.
const fn divide_by(n: u8) -> Kind {
    Kind::Facts(Ranges {
        op: Op::Divide,
        x: 2 * n..=9 * n,
        y: n..=n,
        answer: 2..=9,
        row: true,
    })
}

/// Division facts for the times tables of 2 through 12, mixed: the reverse of every
/// [`MUL_TABLES_RANDOM`] question, including dividing by 1 and answers of 0 and 1.
const DIV_TABLES_RANDOM: [Kind; 2] = [
    // Divided by the table's number, such as 56 ÷ 7 = 8 or 0 ÷ 7 = 0.
    Kind::Facts(Ranges {
        op: Op::Divide,
        x: 0..=108,
        y: 2..=12,
        answer: 0..=9,
        row: true,
    }),
    // Divided by the other number, such as 56 ÷ 8 = 7 or 7 ÷ 1 = 7.
    Kind::Facts(Ranges {
        op: Op::Divide,
        x: 0..=108,
        y: 1..=9,
        answer: 2..=12,
        row: true,
    }),
];

impl Kind {
    /// The answer to `x op y`, if the question is of this kind.
    fn answer(&self, op: Op, x: u8, y: u8) -> Option<u8> {
        match self {
            Kind::Facts(ranges) => ranges.answer(op, x, y),
            Kind::Columns(columns) => columns.answer(op, x, y),
        }
    }

    /// Whether this kind asks `x op y` and may write it on one row.
    fn may_use_row(&self, op: Op, x: u8, y: u8) -> bool {
        match self {
            Kind::Facts(ranges) => ranges.row && ranges.answer(op, x, y).is_some(),
            Kind::Columns(_) => false,
        }
    }

    /// Every question of this kind, as its x and y.
    fn questions(&self) -> Vec<(u8, u8)> {
        let (op, xs, ys) = match self {
            Kind::Facts(ranges) => (ranges.op, ranges.x.clone(), ranges.y.clone()),
            Kind::Columns(columns) => (columns.op, 0..=u8::MAX, 0..=u8::MAX),
        };
        xs.flat_map(|x| ys.clone().map(move |y| (x, y)))
            .filter(|&(x, y)| self.answer(op, x, y).is_some())
            .collect()
    }

    fn op(&self) -> Op {
        match self {
            Kind::Facts(ranges) => ranges.op,
            Kind::Columns(columns) => columns.op,
        }
    }

    /// Makes a question of this kind, choosing the facts it tests by their `weights`.
    fn question(&self, weights: &facts::Weights) -> Question {
        match self {
            Kind::Facts(ranges) => ranges.question(weights),
            Kind::Columns(columns) => columns.question(weights),
        }
    }
}

impl Ranges {
    fn answer(&self, op: Op, x: u8, y: u8) -> Option<u8> {
        if op != self.op || !self.x.contains(&x) || !self.y.contains(&y) {
            return None;
        }
        op.apply(x, y).filter(|answer| self.answer.contains(answer))
    }

    /// Chooses a fact by its weight from those this kind asks, then which way round to ask
    /// it, if there is a choice, with equal chance.
    fn question(&self, weights: &facts::Weights) -> Question {
        let options: Vec<(facts::Fact, (u8, u8))> = self
            .x
            .clone()
            .flat_map(|x| self.y.clone().map(move |y| (x, y)))
            .filter(|&(x, y)| self.answer(self.op, x, y).is_some())
            .filter_map(|(x, y)| {
                let tested = facts::tested(self.op, x, y);
                tested.first().map(|tested| (tested.fact, (x, y)))
            })
            .collect();
        let (_, (x, y)) = weights
            .choose(&options)
            .expect("every kind of question tests facts");
        Question { op: self.op, x, y }
    }
}

impl Columns {
    fn answer(&self, op: Op, x: u8, y: u8) -> Option<u8> {
        let has_digits = |n: u8, digits: usize| {
            facts::digit_count(n) == digits && (digits == 1 || facts::digit(n, digits - 1) > 0)
        };
        if op != self.op || !has_digits(x, self.x_digits) || !has_digits(y, self.y_digits) {
            return None;
        }
        let columns = facts::columns(op, x, y);
        let carries = columns.iter().filter(|(_, carries)| *carries).count();
        if columns.len() != self.x_digits || self.max_carries.is_some_and(|most| carries > most) {
            return None;
        }
        op.apply(x, y)
            .filter(|answer| facts::digit_count(*answer) == self.x_digits)
    }

    /// The digits a number with `digits` digits can have at `place`: none beyond them, and
    /// no leading zero.
    fn digit_range(digits: usize, place: usize) -> RangeInclusive<u8> {
        if place >= digits {
            0..=0
        } else if place == digits - 1 && digits > 1 {
            1..=9
        } else {
            0..=9
        }
    }

    /// Chooses the fact for each column by its weight, ones first, from those the column
    /// can have given the carry from the column before, then which digit goes on top, if
    /// there is a choice, with equal chance.
    fn question(&self, weights: &facts::Weights) -> Question {
        loop {
            let (mut x, mut y, mut carry, mut carries) = (0u8, 0u8, false, 0);
            let mut complete = true;
            for place in 0..self.x_digits {
                let last = place == self.x_digits - 1;
                let options: Vec<(facts::Fact, (u8, u8, bool))> =
                    Columns::digit_range(self.x_digits, place)
                        .flat_map(|xd| {
                            Columns::digit_range(self.y_digits, place).map(move |yd| (xd, yd))
                        })
                        .filter_map(|(xd, yd)| {
                            let (fact, out) = facts::column(self.op, xd, yd, carry);
                            let too_many = self
                                .max_carries
                                .is_some_and(|most| carries + usize::from(out) > most);
                            let leading_zero = last && self.x_digits > 1 && fact.value() % 10 == 0;
                            (!(too_many || (last && out) || leading_zero))
                                .then_some((fact, (xd, yd, out)))
                        })
                        .collect();
                let Some((_, (xd, yd, out))) = weights.choose(&options) else {
                    complete = false;
                    break;
                };
                let scale = 10u8.pow(place as u32);
                x += xd * scale;
                y += yd * scale;
                carry = out;
                carries += usize::from(out);
            }
            if complete && self.answer(self.op, x, y).is_some() {
                return Question { op: self.op, x, y };
            }
        }
    }
}

/// An area of arithmetic that exercises practice, such as addition. The skills page lists
/// them, and each skill's page lists its exercises.
#[derive(Clone, Copy, PartialEq)]
enum Skill {
    Addition,
    Subtraction,
    Multiplication,
    Division,
    Mixed,
}

impl Skill {
    /// The skills, in the order they are listed.
    const ALL: [Skill; 5] = [
        Skill::Addition,
        Skill::Subtraction,
        Skill::Multiplication,
        Skill::Division,
        Skill::Mixed,
    ];

    fn name(self) -> &'static str {
        match self {
            Skill::Addition => "Addition",
            Skill::Subtraction => "Subtraction",
            Skill::Multiplication => "Multiplication",
            Skill::Division => "Division",
            Skill::Mixed => "Mixed",
        }
    }

    /// The skill's URL segment, under `skills/`.
    fn slug(self) -> &'static str {
        match self {
            Skill::Addition => "addition",
            Skill::Subtraction => "subtraction",
            Skill::Multiplication => "multiplication",
            Skill::Division => "division",
            Skill::Mixed => "mixed",
        }
    }

    fn find(slug: &str) -> Option<Skill> {
        Skill::ALL.into_iter().find(|skill| skill.slug() == slug)
    }

    fn crumb(self) -> Crumb {
        Crumb {
            name: self.name(),
            path: Cow::Owned(format!("skills/{}", self.slug())),
        }
    }

    /// The skill's exercises, in the order they are listed.
    fn exercises(self) -> impl Iterator<Item = &'static Exercise> {
        ALL_EXERCISES
            .iter()
            .filter(move |exercise| exercise.skill == self)
    }
}

/// An exercise: a series of questions of the kinds it allows.
struct Exercise {
    /// The exercise's URL segment, under `exercises/`.
    slug: &'static str,
    /// The full name, used for the exercise page's title and breadcrumb.
    name: &'static str,
    /// The skill the exercise practices, whose page lists it.
    skill: Skill,
    /// The exercise's button on its skill's page, which leaves out the skill.
    label: &'static str,
    /// Whether the button is a small tile in a grid, for a short label in a long run of
    /// similar exercises, rather than a full-width button.
    tile: bool,
    /// Whether the exercise mixes a skill's facts at random, such as all the times tables,
    /// so reaching its goal shows the whole skill and awards more gold.
    random: bool,
    /// The kinds of question the exercise asks; each question picks one with equal chance.
    kinds: &'static [Kind],
}

/// The exercises, in the order they are listed.
const ALL_EXERCISES: &[Exercise] = &[
    Exercise {
        slug: "add-single-no-carry",
        name: "Addition: single digits, no carrying",
        skill: Skill::Addition,
        label: "Single digits, no carrying",
        tile: false,
        random: false,
        kinds: &[ADD_SINGLE_NO_CARRY],
    },
    Exercise {
        slug: "add-double-single-carry",
        name: "Addition: two digits plus one digit, with carrying",
        skill: Skill::Addition,
        label: "Two digits plus one digit, with carrying",
        tile: false,
        random: false,
        kinds: &[ADD_DOUBLE_SINGLE_CARRY],
    },
    Exercise {
        slug: "sub-single-no-neg",
        name: "Subtraction: single digits, no negatives",
        skill: Skill::Subtraction,
        label: "Single digits, no negatives",
        tile: false,
        random: false,
        kinds: &[SUB_SINGLE_NO_NEG],
    },
    Exercise {
        slug: "sub-double-single-borrow",
        name: "Subtraction: two digits minus one digit, with borrowing",
        skill: Skill::Subtraction,
        label: "Two digits minus one digit, with borrowing",
        tile: false,
        random: false,
        kinds: &[SUB_DOUBLE_SINGLE_BORROW],
    },
    Exercise {
        slug: "mul-times-2",
        name: "Multiplication: times 2",
        skill: Skill::Multiplication,
        label: "Times 2",
        tile: true,
        random: false,
        kinds: &times_table(2),
    },
    Exercise {
        slug: "mul-times-3",
        name: "Multiplication: times 3",
        skill: Skill::Multiplication,
        label: "Times 3",
        tile: true,
        random: false,
        kinds: &times_table(3),
    },
    Exercise {
        slug: "mul-times-4",
        name: "Multiplication: times 4",
        skill: Skill::Multiplication,
        label: "Times 4",
        tile: true,
        random: false,
        kinds: &times_table(4),
    },
    Exercise {
        slug: "mul-times-5",
        name: "Multiplication: times 5",
        skill: Skill::Multiplication,
        label: "Times 5",
        tile: true,
        random: false,
        kinds: &times_table(5),
    },
    Exercise {
        slug: "mul-times-6",
        name: "Multiplication: times 6",
        skill: Skill::Multiplication,
        label: "Times 6",
        tile: true,
        random: false,
        kinds: &times_table(6),
    },
    Exercise {
        slug: "mul-times-7",
        name: "Multiplication: times 7",
        skill: Skill::Multiplication,
        label: "Times 7",
        tile: true,
        random: false,
        kinds: &times_table(7),
    },
    Exercise {
        slug: "mul-times-8",
        name: "Multiplication: times 8",
        skill: Skill::Multiplication,
        label: "Times 8",
        tile: true,
        random: false,
        kinds: &times_table(8),
    },
    Exercise {
        slug: "mul-times-9",
        name: "Multiplication: times 9",
        skill: Skill::Multiplication,
        label: "Times 9",
        tile: true,
        random: false,
        kinds: &times_table(9),
    },
    Exercise {
        slug: "mul-times-10",
        name: "Multiplication: times 10",
        skill: Skill::Multiplication,
        label: "Times 10",
        tile: true,
        random: false,
        kinds: &times_table(10),
    },
    Exercise {
        slug: "mul-times-11",
        name: "Multiplication: times 11",
        skill: Skill::Multiplication,
        label: "Times 11",
        tile: true,
        random: false,
        kinds: &times_table(11),
    },
    Exercise {
        slug: "mul-times-12",
        name: "Multiplication: times 12",
        skill: Skill::Multiplication,
        label: "Times 12",
        tile: true,
        random: false,
        kinds: &times_table(12),
    },
    Exercise {
        slug: "mul-random",
        name: "Multiplication: random",
        skill: Skill::Multiplication,
        label: "Random",
        tile: false,
        random: true,
        kinds: &MUL_TABLES_RANDOM,
    },
    Exercise {
        slug: "div-by-2",
        name: "Division: divide by 2",
        skill: Skill::Division,
        label: "Divide by 2",
        tile: true,
        random: false,
        kinds: &[divide_by(2)],
    },
    Exercise {
        slug: "div-by-3",
        name: "Division: divide by 3",
        skill: Skill::Division,
        label: "Divide by 3",
        tile: true,
        random: false,
        kinds: &[divide_by(3)],
    },
    Exercise {
        slug: "div-by-4",
        name: "Division: divide by 4",
        skill: Skill::Division,
        label: "Divide by 4",
        tile: true,
        random: false,
        kinds: &[divide_by(4)],
    },
    Exercise {
        slug: "div-by-5",
        name: "Division: divide by 5",
        skill: Skill::Division,
        label: "Divide by 5",
        tile: true,
        random: false,
        kinds: &[divide_by(5)],
    },
    Exercise {
        slug: "div-by-6",
        name: "Division: divide by 6",
        skill: Skill::Division,
        label: "Divide by 6",
        tile: true,
        random: false,
        kinds: &[divide_by(6)],
    },
    Exercise {
        slug: "div-by-7",
        name: "Division: divide by 7",
        skill: Skill::Division,
        label: "Divide by 7",
        tile: true,
        random: false,
        kinds: &[divide_by(7)],
    },
    Exercise {
        slug: "div-by-8",
        name: "Division: divide by 8",
        skill: Skill::Division,
        label: "Divide by 8",
        tile: true,
        random: false,
        kinds: &[divide_by(8)],
    },
    Exercise {
        slug: "div-by-9",
        name: "Division: divide by 9",
        skill: Skill::Division,
        label: "Divide by 9",
        tile: true,
        random: false,
        kinds: &[divide_by(9)],
    },
    Exercise {
        slug: "div-by-10",
        name: "Division: divide by 10",
        skill: Skill::Division,
        label: "Divide by 10",
        tile: true,
        random: false,
        kinds: &[divide_by(10)],
    },
    Exercise {
        slug: "div-by-11",
        name: "Division: divide by 11",
        skill: Skill::Division,
        label: "Divide by 11",
        tile: true,
        random: false,
        kinds: &[divide_by(11)],
    },
    Exercise {
        slug: "div-by-12",
        name: "Division: divide by 12",
        skill: Skill::Division,
        label: "Divide by 12",
        tile: true,
        random: false,
        kinds: &[divide_by(12)],
    },
    Exercise {
        slug: "div-random",
        name: "Division: random",
        skill: Skill::Division,
        label: "Random",
        tile: false,
        random: true,
        kinds: &DIV_TABLES_RANDOM,
    },
    Exercise {
        slug: "random",
        name: "Random",
        skill: Skill::Mixed,
        label: "Random",
        tile: false,
        random: true,
        kinds: &[
            ADD_SINGLE_NO_CARRY,
            SUB_SINGLE_NO_NEG,
            ADD_DOUBLE_SINGLE_CARRY,
            SUB_DOUBLE_SINGLE_BORROW,
        ],
    },
];

fn find_exercise(slug: &str) -> Option<&'static Exercise> {
    ALL_EXERCISES.iter().find(|exercise| exercise.slug == slug)
}

impl Exercise {
    /// Whether the exercise's answers can have a decimal point, which enables the number
    /// pad's decimal point. No exercise asks for decimals yet.
    fn uses_decimals(&self) -> bool {
        false
    }

    fn crumb(&self) -> Crumb {
        Crumb {
            name: self.name,
            path: Cow::Owned(format!("exercises/{}", self.slug)),
        }
    }

    /// Picks the question to ask after `previous`, if any: one of the exercise's kinds with
    /// equal chance, then the facts it tests by their `weights`. The same question is never
    /// asked twice in a row.
    fn next_question(&self, previous: Option<Question>, weights: &facts::Weights) -> Question {
        loop {
            let question = self.kinds[rand::random_range(0..self.kinds.len())].question(weights);
            if Some(question) != previous {
                return question;
            }
        }
    }

    /// The different facts the exercise's questions test, each once, in order.
    fn facts(&self) -> Vec<facts::Fact> {
        let mut facts: Vec<facts::Fact> = self
            .kinds
            .iter()
            .flat_map(|kind| {
                let op = kind.op();
                kind.questions()
                    .into_iter()
                    .flat_map(move |(x, y)| facts::tested(op, x, y))
                    .map(|tested| tested.fact)
            })
            .collect();
        facts.sort();
        facts.dedup();
        facts
    }

    /// The answer to `x op y`, if the question is of one of the exercise's kinds.
    fn answer(&self, op: Op, x: u8, y: u8) -> Option<u8> {
        self.kinds.iter().find_map(|kind| kind.answer(op, x, y))
    }

    /// The CSS width that holds every question of the exercise in any layout it may be
    /// written in, so the question, and the number pad beside it, stay put from one question
    /// to the next. Digits and signs take `1ch` each in the question's monospace font, an
    /// answer box `0.86em` with its margin, and the space around a sign `0.3em` a side.
    fn question_width(&self) -> String {
        // The most digits in a column vertically, and on one row the most digits of x and
        // y and the most of the answer.
        let (mut column_digits, mut row_digits, mut row_answer_digits) = (0, 0, 0);
        for kind in self.kinds {
            let op = kind.op();
            for (x, y) in kind.questions() {
                let Some(answer) = kind.answer(op, x, y) else {
                    continue;
                };
                let (x_digits, y_digits) = (facts::digit_count(x), facts::digit_count(y));
                let answer_digits = facts::digit_count(answer);
                column_digits = column_digits.max(x_digits.max(y_digits).max(answer_digits));
                if kind.may_use_row(op, x, y) {
                    row_digits = row_digits.max(x_digits + y_digits);
                    row_answer_digits = row_answer_digits.max(answer_digits);
                }
            }
        }
        // Vertically, the op and its space, then columns each as wide as an answer box.
        let column = format!("calc(1ch + {:.2}em)", 0.3 + 0.86 * column_digits as f64);
        if row_digits == 0 {
            return column;
        }
        // On one row, the digits of x and y, the op and the equals sign with their spaces,
        // then the answer boxes.
        let row = format!(
            "calc({}ch + {:.2}em)",
            row_digits + 2,
            0.6 * 2.0 + 0.86 * row_answer_digits as f64
        );
        format!("max({column}, {row})")
    }

    /// How to write `x op y`: on one row at random half the time, if a kind of the
    /// exercise that asks it allows that, and otherwise vertically.
    fn layout(&self, op: Op, x: u8, y: u8) -> QuestionLayout {
        let may_use_row = self.kinds.iter().any(|kind| kind.may_use_row(op, x, y));
        if may_use_row && rand::random_bool(0.5) {
            QuestionLayout::Row
        } else {
            QuestionLayout::Column
        }
    }
}

/// The digits of an answer in the order they are typed: ones first, the way addition and
/// subtraction are worked out on paper, or left to right for ops that type that way.
fn typing_order(op: Op, n: u8) -> String {
    let digits = n.to_string();
    if op.left_to_right() {
        digits
    } else {
        digits.chars().rev().collect()
    }
}

/// Where the answer digit at `place` (0 for ones) comes in the typing order of an answer
/// with `digits` digits, or `None` if the answer has no digit at that place.
fn typing_index(left_to_right: bool, digits: usize, place: usize) -> Option<usize> {
    if place >= digits {
        None
    } else if left_to_right {
        Some(digits - 1 - place)
    } else {
        Some(place)
    }
}

/// A Datastar expression for [`typing_index`] of the answer box at `place`.
fn typing_index_expression(place: usize) -> String {
    format!(
        "({} ? $digits - 1 - {place} : {place})",
        Op::left_to_right_expression()
    )
}

/// The digit columns of a question, by place value, as (place, class name), in the order
/// they are laid out: hundreds, tens, ones.
const PLACES: [(u32, &str); 3] = [(2, "hundreds"), (1, "tens"), (0, "ones")];

/// The digit of a number at a place value (0 for ones) as shown on the page, or nothing
/// if the number has no digit there. The ones digit is always shown.
fn place_digit(n: u8, place: u32) -> String {
    let unit = 10u32.pow(place);
    if place == 0 || u32::from(n) >= unit {
        (u32::from(n) / unit % 10).to_string()
    } else {
        String::new()
    }
}

/// A Datastar expression for the digit of a signal at a place value, matching [`place_digit`].
fn place_digit_expression(signal: &str, place: u32) -> String {
    let unit = 10u32.pow(place);
    if place == 0 {
        format!("${signal} % 10")
    } else {
        format!("${signal} >= {unit} ? Math.floor(${signal} / {unit}) % 10 : ''")
    }
}

/// A Datastar expression for the text of the answer box at `place` (0 for ones,
/// 1 for tens): the digit typed there, or a wrong key being shown in the next box.
fn answer_box_text(place: usize) -> String {
    let i = typing_index_expression(place);
    format!("$answer.length > {i} ? $answer[{i}] : $answer.length == {i} ? $wrong : ''")
}

/// A Datastar expression for whether the answer box at `place` shows a wrong key.
fn answer_box_wrong(place: usize) -> String {
    let i = typing_index_expression(place);
    format!("$answer.length == {i} && $wrong != ''")
}

/// A Datastar expression for whether the answer box at `place` is the one the next
/// digit goes in.
fn answer_box_active(place: usize) -> String {
    let i = typing_index_expression(place);
    format!("$answer.length == {i}")
}

/// Exercise page: asks a question of one of the exercise's kinds and waits for the
/// answer digits to be typed, in the op's typing order.
async fn exercise(
    State(db): State<SqlitePool>,
    jar: CookieJar,
    Path(slug): Path<String>,
) -> Result<Response, AppError> {
    let Some(exercise) = find_exercise(&slug) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let Some(student) = current_student(&db, &jar).await? else {
        // One level below the welcome page.
        return Ok(Redirect::to("../").into_response());
    };
    let rewards = rewards(&db, &student).await?;
    // The student's progress and bonuses; the guest's practice isn't recorded, so the
    // guest has neither.
    let standing = if student.id == db::GUEST_ID {
        None
    } else {
        Some(student_standing(&db, &student.id).await?)
    };
    // The bonus completing the exercise would use.
    let bonus = standing
        .as_ref()
        .and_then(|standing| standing.bonus_on(exercise));
    let weights = fact_weights(&db, &student.id, exercise).await?;
    let Question { op, x, y } = exercise.next_question(None, &weights);
    let digits = exercise
        .answer(op, x, y)
        .map_or(1, |answer| answer.to_string().len());
    let layout = exercise.layout(op, x, y);
    let signals = json!({
        // The practice session that answers are recorded in. Null until the server
        // starts one, with the first answer or wrong key, so a visit without practice
        // leaves no session behind.
        "session": null,
        "op": op,
        "x": x,
        "y": y,
        // How many digits the answer has, which decides how many answer boxes are shown.
        "digits": digits,
        // How the question is written: "column", vertically, or "row", on one row.
        "layout": layout,
        // Number of the current question, counting from 1. It changes with every new
        // question, even when x and y repeat, which restarts the timer.
        "question": 1,
        "askedAt": 0,
        "mistake": false,
        // Wrong keys pressed for this question, and whether that is more than it allows,
        // which fails it: its answer is shown in red and no keys are taken.
        "errors": 0,
        "failed": false,
        "gold": 0,
        // Gold awarded in the exercise for reaching its goal and for bonuses.
        "awarded": 0,
        // The bonus completing the exercise would use, as the factor it multiplies the
        // exercise's gold by, shown as a pill in the nav bar; empty when there is none.
        // Completing the exercise uses it up, which empties it.
        "bonus": bonus.map_or(String::new(), gold::bonus_label),
        // The student's heat, which multiplies the gold they earn; shown as a flame in
        // the nav bar once it is above 1.
        "heat": rewards.map_or(1.0, |rewards| rewards.heat),
        "lastAward": "",
        // The gold earned so far that the sound of coins has been played for.
        "_goldHeard": 0,
        // Questions answered or failed so far, and whether that is all the exercise's
        // questions, which completes the exercise.
        "answered": 0,
        "finished": false,
        // The correct digits typed so far, in typing order (see `typing_order`).
        "answer": "",
        // A wrong key being shown in red in the next answer box, or empty.
        "wrong": "",
        "sending": false,
        // The question being timed, so the timer starts only once for each question.
        "_timedQuestion": 0,
    });
    // Start timing whenever a new question appears. Datastar can run this effect again
    // while the question is unchanged, such as when other signals change, so the timer
    // only restarts when the question number differs from the one being timed.
    let on_question = "$question !== $_timedQuestion \
        && ($_timedQuestion = $question, $askedAt = performance.now())";
    // Every key press is sent to the server, as `send_key` allows.
    let on_keydown = send_key(
        exercise.slug,
        "key: evt.key, code: evt.code, \
        shift: evt.shiftKey, ctrl: evt.ctrlKey, alt: evt.altKey, meta: evt.metaKey, \
        repeat: evt.repeat",
    );
    let hand = student.hand;
    // One level below the service root.
    let root = "../";
    Ok(page(
        Layout {
            root,
            title: exercise.name,
            crumbs: vec![HOME, SKILLS, exercise.skill.crumb(), exercise.crumb()],
            // Gold and heat are recorded as they are earned, so the nav bar follows them.
            rewards: rewards.map(|rewards| Rewards {
                live: true,
                ..rewards
            }),
            student: Some(student),
            head: Some(html! {
                link rel="stylesheet" href={ (root) "assets/style-question.css" };
            }),
            state: Some(html! {
                div
                    data-signals=(signals.to_string())
                    "data-indicator:sending"
                    data-effect=(on_question)
                    "data-on:keydown__window"=(on_keydown)
                {}
                // Plays the sound of coins whenever an answer earns gold. Rewound first,
                // so answers in quick succession each play it.
                audio src={ (root) "assets/audio/loot_coins.ogg" } preload="auto"
                    data-effect="$gold + $awarded > $_goldHeard \
                        && ($_goldHeard = $gold + $awarded, \
                        el.currentTime = 0, el.play().catch(() => {}))"
                {}
            }),
            status: Some(html! {
                // The compact nav bar leaves out the label and the last award.
                span."gold-earned" {
                    span."gold-earned-label" { "Earned: " }
                    span."gold-earned-value" data-text="$gold" { "0" } " gold"
                    @if let Some(factor) = bonus {
                        " "
                        span."gold-rate bonus" title=(bonus_explanation(factor))
                            data-show="$bonus != ''"
                        {
                            span."coin" aria-hidden="true" {}
                            span."visually-hidden" { "Bonus " }
                            span data-text="$bonus" { (gold::bonus_label(factor)) }
                            span."visually-hidden" { " gold." }
                        }
                    }
                    " " span."last-award" data-text="$lastAward" {}
                }
            }),
        },
        html! {
            // The question with the number pad, below it where there is room, and otherwise
            // beside it, on the side of the student's writing hand.
            div."practice".(pad_side_class(hand)) {
                div."card" data-show="!$finished" "data-class:failed"="$failed" {
                    p."question-number" { "Question " span data-text="$question" { "1" } }
                    // Written vertically, like a sum on paper: x, then + and y, a bar, the
                    // answer, with the digits lined up in tens and ones columns. The tens
                    // column is empty, and takes no space, for single-digit questions. Some
                    // questions are instead written on one row, with an equals sign in
                    // place of the bar.
                    div."question".row[layout == QuestionLayout::Row]
                        style={ "min-width: " (exercise.question_width()) }
                        "data-class:row"="$layout == 'row'"
                    {
                        @for (place, column) in PLACES {
                            span.x.(column) data-text=(place_digit_expression("x", place)) {
                                (place_digit(x, place))
                            }
                        }
                        span."op" data-text=(Op::symbol_expression()) { (op.symbol()) }
                        @for (place, column) in PLACES {
                            span.y.(column) data-text=(place_digit_expression("y", place)) {
                                (place_digit(y, place))
                            }
                        }
                        span."bar" {}
                        span."equals" { "=" }
                        // One box per answer digit. The box typed first starts out active.
                        @for (place, column) in PLACES {
                            @let place = place as usize;
                            span."answer".(column)
                                .active[typing_index(op.left_to_right(), digits, place) == Some(0)]
                                style=[(digits <= place).then_some("display: none")]
                                data-show=[(place > 0).then(|| format!("$digits > {place}"))]
                                data-text=(answer_box_text(place))
                                "data-class:wrong"=(answer_box_wrong(place))
                                "data-class:active"=(answer_box_active(place))
                            {}
                        }
                    }
                    progress."exercise-progress"
                        max=(EXERCISE_QUESTIONS)
                        value="0"
                        "data-attr:value"="$answered"
                        aria-label="Exercise progress"
                    {}
                }
                (number_pad(exercise.slug, exercise.uses_decimals()))
            }
            // Hidden until Datastar shows it, once the exercise is complete.
            div."card"."complete" style="display: none" data-show="$finished" {
                h1 { "Exercise complete!" }
                // Replaced by the exercise's chart and statistics when it is recorded.
                div #(EXERCISE_SUMMARY_ID) {
                    p {
                        "You earned " span."gold-earned-value" data-text="$gold" { "0" }
                        " gold in " span data-text="$question" { "0" } " questions."
                    }
                }
                // Replaced by the progress the exercise made when it is recorded.
                (complete_choices(exercise, standing.as_ref()))
            }
        },
    )
    .into_response())
}

/// The Datastar expression that sends a key press to the server for the exercise with
/// `slug`, from `key_fields`, the JavaScript object fields describing the key. Keys are
/// not sent while a request is in flight, which covers the time a correct answer, a wrong
/// key or a failed question's answer is shown, nor once the question is failed or the
/// exercise is complete. The URL is relative to the exercise page.
fn send_key(slug: &str, key_fields: &str) -> String {
    format!(
        "$finished || $sending || $failed || @post('{slug}/key', {{payload: {{\
        session: $session, question: $question, op: $op, x: $x, y: $y, answer: $answer, \
        mistake: $mistake, errors: $errors, gold: $gold, \
        elapsed: performance.now() - $askedAt, {key_fields}}}}})"
    )
}

/// The class that puts the number pad on the side of a student's writing hand, when it
/// goes beside the question.
fn pad_side_class(hand: db::Hand) -> &'static str {
    match hand {
        db::Hand::Left => "pad-left",
        db::Hand::Right => "pad-right",
    }
}

/// Buttons for typing the digits of an answer by touch, laid out like a keyboard's number
/// pad: 7, 8 and 9 on top, then 0, two columns wide, and a decimal point along the bottom.
/// The decimal point is disabled unless `decimals` is set. For answering by touch or with a
/// mouse; a key is sent as soon as its button is pressed, not when it is released, so
/// those answers are timed as fairly as typed ones, and is the same as the key typed on a
/// keyboard. A pressed button lights up for a moment as feedback.
fn number_pad(slug: &str, decimals: bool) -> Markup {
    let press = |key: char, code: &str| {
        format!(
            "el.classList.add('pressed'); \
            setTimeout(() => el.classList.remove('pressed'), 100); {}",
            send_key(
                slug,
                &format!(
                    "key: '{key}', code: '{code}', shift: false, \
                    ctrl: false, alt: false, meta: false, repeat: false"
                ),
            )
        )
    };
    html! {
        div."number-pad" role="group" aria-label="Number pad" data-show="!$finished" {
            @for digit in ['7', '8', '9', '4', '5', '6', '1', '2', '3', '0'] {
                // Never focused, so a keyboard's keys still go to the question.
                button."zero"[digit == '0'] type="button" tabindex="-1"
                    "data-on:pointerdown__prevent"=(press(digit, &format!("Digit{digit}")))
                { (digit) }
            }
            button type="button" tabindex="-1" aria-label="Decimal point" disabled[!decimals]
                "data-on:pointerdown__prevent"=(press('.', "Period"))
            { "." }
        }
    }
}

/// Id of the element on the exercise page that a recorded exercise's summary replaces once
/// the exercise is complete.
const EXERCISE_SUMMARY_ID: &str = "exercise-summary";

/// The gold awarded during a practice session, beyond what its answers earned.
#[derive(Debug, Default)]
struct SessionAwards {
    /// For first reaching the accuracy goal of its exercise.
    goal: Option<i64>,
    /// For first completing the skill of its exercise.
    skill: Option<i64>,
    /// For the bonus it used up, as its factor and the gold it paid.
    bonus: Option<(f64, i64)>,
}

/// A summary of a completed exercise's answers: the gold `awards` given in it, a chart of
/// the digits per second of each question, totals in tiles, then the facts to work on.
fn exercise_summary(
    exercise: &Exercise,
    answers: &[db::SessionAnswer],
    facts: &[db::SessionFact],
    awards: &SessionAwards,
) -> Markup {
    // Failed questions earn no practice time and type no digits, so they count as no
    // speed at all, and are left out of the time an answer takes on average.
    let digits = |answer: &db::SessionAnswer| {
        if answer.failed {
            0
        } else {
            answer.answer.to_string().len()
        }
    };
    // Practice time counts each answer up to its limit, so a pause does not make a
    // question look slow.
    let practice_ms = |answer: &db::SessionAnswer| {
        if answer.failed {
            0.0
        } else {
            practice_for(answer.elapsed_ms, digits(answer))
        }
    };
    let points: Vec<chart::Point> = answers
        .iter()
        .map(|answer| chart::Point {
            day: format!("Question {}", answer.question_number),
            axis_label: answer.question_number.to_string(),
            value: Some(digits(answer) as f64 * 1000.0 / practice_ms(answer).max(1.0)),
        })
        .collect();
    let answered: Vec<&db::SessionAnswer> =
        answers.iter().filter(|answer| !answer.failed).collect();
    let totals = db::AnswerTotals {
        questions: answers.len() as i64,
        clean: answers.iter().filter(|answer| !answer.mistake).count() as i64,
        gold: answers.iter().map(|answer| answer.gold).sum(),
        mean_ms: (!answered.is_empty()).then(|| {
            answered.iter().map(|answer| answer.elapsed_ms).sum::<f64>() / answered.len() as f64
        }),
    };
    let total_digits: usize = answers.iter().map(digits).sum();
    let total_practice_ms: f64 = answers.iter().map(practice_ms).sum();
    let speed = total_digits as f64 * 1000.0 / total_practice_ms.max(1.0);
    html! {
        div #(EXERCISE_SUMMARY_ID) {
            @if let Some(gold) = awards.goal {
                p."award" {
                    span aria-hidden="true" { "🎉 " }
                    strong { "Goal reached!" }
                    " " span."award-gold" { "+" (gold) " gold" }
                }
            }
            @if let Some(gold) = awards.skill {
                p."award" {
                    span aria-hidden="true" { "🏆 " }
                    strong { (exercise.skill.name()) " complete!" }
                    " " span."award-gold" { "+" (gold) " gold" }
                }
            }
            @if let Some((factor, gold)) = awards.bonus {
                p."award" {
                    strong { "Bonus " (gold::bonus_label(factor)) }
                    " " span."award-gold" { "+" (gold) " gold" }
                }
            }
            figure."exercise-chart" {
                figcaption { "Digits per second" }
                (chart::rate_line("Digits per second for each question", &points, "digits per second"))
            }
            dl."stat-tiles" {
                div { dt { "Questions" } dd { (totals.questions) } }
                div { dt { "Accuracy" } dd { (accuracy(&totals)) } }
                div { dt { "Gold" } dd { (totals.gold) } }
                div { dt { "Average time" } dd { (mean_time(&totals)) } }
                div { dt { "Practice time" } dd { (practice_time(total_practice_ms.round() as i64)) } }
                div { dt { "Digits per second" } dd { (format!("{speed:.2}")) } }
            }
            (work_on_view(exercise, facts))
        }
    }
}

/// The facts a completed exercise's answers show need work, under the most specific
/// exercises that practice them: those tested with a mistake, given the `tested` facts of
/// each answer. Empty when there are none.
fn work_on_view(exercise: &Exercise, tested: &[db::SessionFact]) -> Markup {
    /// A fact tested in the exercise, with totals over the answers that tested it.
    struct Totals {
        fact: facts::Fact,
        mistakes: u32,
        total_ms_per_digit: f64,
        answers: u32,
    }
    impl Totals {
        fn mean_ms_per_digit(&self) -> f64 {
            self.total_ms_per_digit / f64::from(self.answers)
        }
    }
    let mut facts: Vec<Totals> = Vec::new();
    for answer in tested {
        let Some(fact) = facts::Fact::from_slug(&answer.fact) else {
            continue;
        };
        let index = match facts.iter().position(|totals| totals.fact == fact) {
            Some(index) => index,
            None => {
                facts.push(Totals {
                    fact,
                    mistakes: 0,
                    total_ms_per_digit: 0.0,
                    answers: 0,
                });
                facts.len() - 1
            }
        };
        let totals = &mut facts[index];
        totals.mistakes += u32::from(answer.mistake);
        totals.total_ms_per_digit += answer.ms_per_digit;
        totals.answers += 1;
    }
    facts.retain(|fact| fact.mistakes > 0);
    // Most mistakes first, then slowest.
    facts.sort_by(|a, b| {
        b.mistakes
            .cmp(&a.mistakes)
            .then(b.mean_ms_per_digit().total_cmp(&a.mean_ms_per_digit()))
    });
    let asked: Vec<facts::Fact> = facts.iter().map(|totals| totals.fact).collect();
    let groups = advice::exercises_for(&asked);
    if groups.is_empty() {
        return html! {};
    }
    // Facts this exercise itself practices best are left to its Practice again button,
    // rather than given a second button to the same place.
    let (own, others): (Vec<_>, Vec<_>) = groups
        .iter()
        .partition(|(other, _)| other.slug == exercise.slug);
    html! {
        section."work-on" {
            h2 { "Facts to work on" }
            @for (_, labels) in &own {
                p."note" {
                    "Missed in this exercise: " (labels.join(", ")) ". "
                    "Practice again to master them."
                }
            }
            @if !others.is_empty() {
                p."note" {
                    @if own.is_empty() { "Missed in this exercise. " }
                    "Practice them on their own:"
                }
                ul."choices" {
                    @for (other, labels) in &others {
                        li {
                            // Relative to this page, which is an exercise page.
                            a."button" href=(other.slug) {
                                span."exercise-name" { (other.name) }
                                span."exercise-facts" { (labels.join(", ")) }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A key press on an exercise page, along with the question it answers.
#[derive(Deserialize)]
#[allow(dead_code)] // The key details beyond `key` are received but not used yet.
struct KeyPress {
    /// The practice session to record in, or none when practice is not recorded.
    #[serde(default, deserialize_with = "session_id")]
    session: Option<i64>,
    // Question state
    op: Op,
    x: u8,
    y: u8,
    /// Number of the current question, counting from 1.
    question: u32,
    /// The correct digits typed so far, in typing order (see `typing_order`).
    answer: String,
    /// Whether a wrong key has been pressed for this question.
    mistake: bool,
    /// Wrong keys pressed for this question so far.
    #[serde(default)]
    errors: u32,
    /// Gold earned in the exercise so far.
    gold: u32,
    /// Gold awarded in the exercise so far for reaching its goal.
    #[serde(default)]
    awarded: u32,
    /// Milliseconds from the question appearing to this key press, measured by the browser.
    elapsed: f64,
    // Key press state
    key: String,
    code: String,
    shift: bool,
    ctrl: bool,
    alt: bool,
    meta: bool,
    repeat: bool,
}

/// Reads the session signal: a session id, or none. Datastar sends a signal whose value
/// is null as an empty string, so that also means none.
fn session_id<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<i64>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Signal {
        Id(i64),
        Text(String),
    }
    match Option::<Signal>::deserialize(deserializer)? {
        Some(Signal::Id(id)) => Ok(Some(id)),
        Some(Signal::Text(text)) if text.is_empty() => Ok(None),
        Some(Signal::Text(text)) => text.parse().map(Some).map_err(serde::de::Error::custom),
        None => Ok(None),
    }
}

/// Checks a key press against the next digit of the answer, in the op's typing order.
/// A correct digit is added to the answer; once the answer is complete it is shown
/// briefly with the gold it earned, then a new question is sent. Any other printable
/// character is shown briefly in red in the next answer box, then cleared, and halves
/// the gold for the question. A wrong key beyond the question's [`max_errors`] fails
/// it instead: its correct answer is shown on a red card, it earns no gold or practice
/// time, and then a new question is sent. Keys that aren't printable characters are
/// ignored.
/// Completed answers and wrong keys are recorded in the page's practice session. Once
/// [`EXERCISE_QUESTIONS`] questions are answered or failed, the exercise is complete and no
/// new question is sent.
async fn exercise_key(
    State(db): State<SqlitePool>,
    jar: CookieJar,
    Path(slug): Path<String>,
    ReadSignals(state): ReadSignals<KeyPress>,
) -> Result<Response, AppError> {
    let Some(exercise) = find_exercise(&slug) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let Some(student) = current_student(&db, &jar).await? else {
        return Ok(StatusCode::FORBIDDEN.into_response());
    };
    let Some(answer) = exercise.answer(state.op, state.x, state.y) else {
        return Ok((StatusCode::BAD_REQUEST, "invalid question").into_response());
    };
    let expected = typing_order(state.op, answer);
    let Some(next) = expected
        .strip_prefix(state.answer.as_str())
        .and_then(|rest| rest.chars().next())
    else {
        return Ok((StatusCode::BAD_REQUEST, "invalid answer").into_response());
    };
    if !state.elapsed.is_finite() || state.elapsed < 0.0 {
        return Ok((StatusCode::BAD_REQUEST, "invalid elapsed time").into_response());
    }
    let max_errors = max_errors(expected.len());
    // A failed question takes no more keys.
    if state.errors > max_errors {
        return Ok((StatusCode::BAD_REQUEST, "question already failed").into_response());
    }
    // A complete exercise takes no more answers.
    if state.question > EXERCISE_QUESTIONS {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let correct = state.key == next.to_string();
    let printable = is_printable(&state.key);
    let typed = format!("{}{next}", state.answer);
    let complete = correct && typed.len() == expected.len();
    let wrong = !correct && printable;
    let errors = state.errors + u32::from(wrong);
    let failed = errors > max_errors;
    // Completed answers and wrong keys, and so failed questions, are recorded; other
    // keys are not.
    let recorded = complete || wrong;
    // A session is only recorded in by the student it belongs to, for its own exercise.
    // The first recorded key press of a visit starts the session, from when the page
    // showed its first question, and the page is sent its id. The guest's practice is
    // never recorded.
    let mut started = None;
    let session = match state.session {
        _ if student.id == db::GUEST_ID => None,
        Some(id) => {
            if !db::owns_session(&db, id, &student.id, exercise.slug).await? {
                return Ok(StatusCode::FORBIDDEN.into_response());
            }
            Some(id)
        }
        None if recorded => {
            let opened_at = db::now_ms() - state.elapsed.round() as i64;
            // Whether the exercise is at its goal is latched as the session starts, so the
            // answers of a session that reaches it are all paid in full.
            let at_goal = student_progress(&db, &student.id)
                .await?
                .of(exercise)
                .at_goal();
            let id = db::start_session(&db, &student.id, exercise.slug, opened_at, at_goal).await?;
            started = Some(id);
            Some(id)
        }
        None => None,
    };
    // Adds the id of a session started by this key press to the first signals sent back.
    let with_session = move |mut signals: serde_json::Value| {
        if let Some(id) = started {
            signals["session"] = json!(id);
        }
        signals.to_string()
    };
    let practice_ms = if failed {
        0.0
    } else {
        practice_for(state.elapsed, expected.len())
    };
    // The student's practice today before this answer, which sets their heat. Only a
    // recorded, completed answer earns gold for heat to multiply.
    let practice_ms_today = match session {
        Some(_) if complete => {
            Some(db::practice_ms_on_day(&db, &student.id, db::now_ms()).await? as f64)
        }
        _ => None,
    };
    let heat = practice_ms_today.map_or(1.0, gold::heat);
    // Likewise only a recorded, completed answer is valued by the student's pace in the
    // exercise, and moves it; an answer without one, such as the first or the guest's, is
    // paced by itself.
    let moves_pace = session.is_some() && complete;
    let pace = match moves_pace {
        true => db::pace(&db, &student.id, exercise.slug).await?,
        false => None,
    };
    let value = gold::answer_value(pace, practice_ms);
    // A bonus waiting on the exercise eases the cost of wrong keys; the guest has none.
    let bonus = match session {
        Some(_) if complete => db::waiting_bonuses(&db, &student.id, db::now_ms())
            .await?
            .iter()
            .any(|bonus| bonus.exercise_slug == exercise.slug),
        _ => false,
    };
    // An exercise already at its accuracy goal when the session started pays at a lower
    // rate; a session that reaches the goal is paid in full to its end.
    let at_goal = match session {
        Some(id) if complete => db::session_at_goal(&db, id).await?,
        _ => false,
    };
    let gold = if failed {
        0
    } else {
        // A mistake means at least one wrong key, even if the count was lost.
        let errors = state.errors.max(u32::from(state.mistake));
        gold::gold_for(value, expected.len(), errors, heat, bonus, at_goal)
    };
    // The heat after this answer's practice, for the nav bar's flame.
    let heat_after = practice_ms_today.map(|today| gold::heat(today + practice_ms));
    if let Some(session_id) = session {
        let asked = db::Asked {
            session_id,
            question_number: state.question,
            op: state.op.signal(),
            x: state.x,
            y: state.y,
        };
        if wrong {
            db::record_wrong_key(
                &db,
                &asked,
                &state.answer,
                &state.key,
                state.elapsed,
                db::now_ms(),
            )
            .await?;
        }
        if complete || failed {
            let answered = db::Answered {
                question: asked,
                answer,
                elapsed_ms: state.elapsed,
                mistake: state.mistake || failed,
                failed,
                gold,
                practice_ms,
                pace: moves_pace.then(|| gold::next_pace(pace, practice_ms)),
            };
            db::record_answer(&db, &answered, db::now_ms()).await?;
        }
    }
    // A completed answer may bring the exercise to its goal for the first time.
    let reached = match session {
        Some(_) if complete => reach_goal(&db, &student.id, exercise, db::now_ms()).await?,
        _ => Reached::default(),
    };
    // The exercise's last question, answered or failed, completes it, which uses up the
    // lowest bonus waiting on it. A recorded exercise is then summarized from its answers.
    let finished = (complete || failed) && state.question >= EXERCISE_QUESTIONS;
    let bonus_paid = match session {
        Some(session_id) if finished => {
            use_bonus(&db, &student.id, exercise, session_id, db::now_ms()).await?
        }
        _ => None,
    };
    let summary = match session {
        Some(session_id) if finished => {
            let answers = db::session_answers(&db, session_id).await?;
            let facts = db::session_facts(&db, session_id).await?;
            let awards = SessionAwards {
                goal: db::session_goal(&db, session_id).await?,
                skill: db::session_skill(&db, session_id, exercise.skill.slug()).await?,
                bonus: db::session_bonus(&db, session_id).await?,
            };
            let standing = student_standing(&db, &student.id).await?;
            Some((
                exercise_summary(exercise, &answers, &facts, &awards).into_string(),
                complete_choices(exercise, Some(&standing)).into_string(),
            ))
        }
        _ => None,
    };
    // Gold awarded in the exercise so far, for the coins to sound for.
    let mut awarded = state.awarded;
    // The question after this one, if this key press ends it without ending the exercise,
    // choosing its facts from the student's answers so far, this one included.
    let weights = if (complete || failed) && !finished {
        fact_weights(&db, &student.id, exercise).await?
    } else {
        facts::Weights::default()
    };
    let next = (!finished).then(|| {
        let previous = Question {
            op: state.op,
            x: state.x,
            y: state.y,
        };
        let Question { op, x, y } = exercise.next_question(Some(previous), &weights);
        let digits = exercise
            .answer(op, x, y)
            .map_or(1, |answer| answer.to_string().len());
        json!({
            "op": op,
            "x": x,
            "y": y,
            "digits": digits,
            "layout": exercise.layout(op, x, y),
            "question": state.question.saturating_add(1),
            "mistake": false,
            "errors": 0,
            "failed": false,
            "answer": "",
        })
        .to_string()
    });
    Ok(Sse::new(async_stream::stream! {
        if correct && !complete {
            yield Ok::<_, Infallible>(Event::from(PatchSignals::new(
                json!({ "answer": typed }).to_string(),
            )));
            return;
        }
        if wrong && !failed {
            yield Ok(Event::from(PatchSignals::new(with_session(
                json!({ "wrong": state.key, "mistake": true, "errors": errors }),
            ))));
            tokio::time::sleep(SHOW_WRONG_FOR).await;
            yield Ok(Event::from(PatchSignals::new(json!({ "wrong": "" }).to_string())));
            return;
        }
        if !complete && !failed {
            return;
        }
        // The question is over: show its answer, typed or failed, for a moment.
        if complete {
            let mut last_award = format!("+{gold} ({} ms)", state.elapsed.floor());
            let mut signals = json!({
                "answer": typed,
                "gold": state.gold.saturating_add(gold),
                "answered": state.question,
            });
            if let Some(gold) = reached.goal {
                last_award.push_str(&format!(" · Goal reached! +{gold} gold"));
            }
            if let Some(gold) = reached.skill {
                last_award.push_str(&format!(" · Skill complete! +{gold} gold"));
            }
            if reached.gold() > 0 {
                awarded = awarded.saturating_add(reached.gold());
                signals["awarded"] = json!(awarded);
            }
            signals["lastAward"] = json!(last_award);
            if let Some(heat) = heat_after {
                signals["heat"] = json!(heat);
            }
            yield Ok(Event::from(PatchSignals::new(with_session(signals))));
            tokio::time::sleep(SHOW_ANSWER_FOR).await;
        } else {
            yield Ok(Event::from(PatchSignals::new(with_session(json!({
                "answer": expected,
                "wrong": "",
                "mistake": true,
                "errors": errors,
                "failed": true,
                "lastAward": "+0 (missed)",
                "answered": state.question,
            })))));
            tokio::time::sleep(SHOW_FAILED_FOR).await;
        }
        match next {
            Some(next) => yield Ok(Event::from(PatchSignals::new(next))),
            None => {
                if let Some((factor, gold)) = bonus_paid {
                    awarded = awarded.saturating_add(gold);
                    yield Ok(Event::from(PatchSignals::new(json!({
                        "awarded": awarded,
                        "bonus": "",
                        "lastAward": format!("Bonus {}: +{gold} gold", gold::bonus_label(factor)),
                    }).to_string())));
                }
                if let Some((summary, choices)) = summary {
                    yield Ok(Event::from(PatchElements::new(summary)));
                    yield Ok(Event::from(PatchElements::new(choices)));
                }
                yield Ok(Event::from(PatchSignals::new(json!({ "finished": true }).to_string())));
            }
        }
    })
    .into_response())
}

/// Whether a browser key value is a single visible character, as opposed to a
/// named key such as `Shift` or `Enter`, or a space.
fn is_printable(key: &str) -> bool {
    let mut chars = key.chars();
    matches!(
        (chars.next(), chars.next()),
        (Some(c), None) if !c.is_control() && !c.is_whitespace()
    )
}

/// Returns the student named by the request's student cookie, if it names a known student.
async fn current_student(db: &SqlitePool, jar: &CookieJar) -> sqlx::Result<Option<Student>> {
    match jar.get(STUDENT_COOKIE) {
        Some(cookie) => db::find_student(db, cookie.value()).await,
        None => Ok(None),
    }
}

/// A level of the site, shown as a breadcrumb in the nav bar.
struct Crumb {
    name: &'static str,
    /// Path of the page relative to the service root.
    path: Cow<'static, str>,
}

const HOME: Crumb = Crumb {
    name: "Home",
    path: Cow::Borrowed(""),
};
const PROFILE: Crumb = Crumb {
    name: "Profile",
    path: Cow::Borrowed("profile"),
};
const SKILLS: Crumb = Crumb {
    name: "Skills",
    path: Cow::Borrowed("skills"),
};
const STORE: Crumb = Crumb {
    name: "Store",
    path: Cow::Borrowed("store"),
};

/// What the shared layout needs to know about a page.
#[derive(Default)]
struct Layout {
    /// Relative URL from the page to the service root, such as `./` or `../`,
    /// since URLs sent to the browser must never be root-absolute.
    root: &'static str,
    title: &'static str,
    /// Breadcrumbs from the home page down to this page.
    crumbs: Vec<Crumb>,
    /// The current student, shown on the right of the nav bar.
    student: Option<Student>,
    /// Extra elements for the document head, such as scripts and stylesheets.
    head: Option<Markup>,
    /// Datastar state for the page. It comes before the nav bar so the nav bar
    /// can bind to its signals.
    state: Option<Markup>,
    /// Shown in the middle of the nav bar, such as the gold earned in an exercise.
    status: Option<Markup>,
    /// The current student's gold and heat, shown just left of their name. None for the
    /// guest, whose practice is not recorded.
    rewards: Option<Rewards>,
}

/// A registered student's gold balance and heat when a page is loaded.
#[derive(Clone, Copy)]
struct Rewards {
    gold: i64,
    heat: f64,
    /// Whether the page has `gold` and `heat` signals, of the gold earned since it was
    /// loaded and the heat now, for the nav bar to follow.
    live: bool,
}

/// The student's gold balance and heat, for the nav bar. None for the guest, whose
/// practice is not recorded.
async fn rewards(db: &SqlitePool, student: &Student) -> sqlx::Result<Option<Rewards>> {
    if student.id == db::GUEST_ID {
        return Ok(None);
    }
    let practice_ms_today = db::practice_ms_on_day(db, &student.id, db::now_ms()).await?;
    Ok(Some(Rewards {
        gold: db::gold_balance(db, &student.id).await?,
        heat: gold::heat(practice_ms_today as f64),
        live: false,
    }))
}

/// The student's heat, as a flame once it is above where each day starts, then their gold
/// balance, for the nav bar.
fn rewards_view(rewards: Rewards) -> Markup {
    let Rewards { gold, heat, live } = rewards;
    let heat_label = format!("Heat: gold ×{heat}");
    html! {
        @if live {
            // Shown by Datastar as the heat changes; hidden at first unless the student
            // is already heated, so it never flashes while loading.
            span."heat"
                style=[(!gold::is_heated(heat)).then_some("display: none")]
                data-show="$heat > 1"
                title=(heat_label)
                "data-attr:title"="'Heat: gold ×' + $heat"
            {
                span aria-hidden="true" { "🔥" }
                span."visually-hidden" data-text="'Heat: gold ×' + $heat" { (heat_label) }
            }
        } @else if gold::is_heated(heat) {
            span."heat" title=(heat_label) {
                span aria-hidden="true" { "🔥" }
                span."visually-hidden" { (heat_label) }
            }
        }
        // Live during an exercise, where the compact nav bar leaves it out.
        span."gold-balance".live[live] title="Gold" {
            span."coin" aria-hidden="true" {}
            span."visually-hidden" { "Gold: " }
            span."gold-value" data-text=[live.then(|| format!("{gold} + $gold + $awarded"))] {
                (gold)
            }
        }
    }
}

/// The breadcrumbs in the nav bar, from the home page, shown as a house, down to the
/// current page, whose name is cut short with an ellipsis when it is long. In the compact
/// nav bar, the levels between the home page and the current page are folded into a `…`
/// button, which opens a menu of them; it closes on a click outside it or on Escape.
fn crumbs_view(root: &str, crumbs: &[Crumb]) -> Markup {
    let last = crumbs.len().saturating_sub(1);
    let middle = crumbs.get(1..last).unwrap_or_default();
    html! {
        ol."crumbs" {
            @for (i, crumb) in crumbs.iter().enumerate() {
                li.crumb-middle[i > 0 && i < last].crumb-current[i == last && i > 0] {
                    @if i > 0 { span."separator" aria-hidden="true" { ">" } }
                    @let name = html! {
                        @if i == 0 {
                            (house_icon())
                            span."visually-hidden" { (crumb.name) }
                        } @else {
                            (crumb.name)
                        }
                    };
                    @if i == last {
                        span."crumb-name" aria-current="page" title=(crumb.name) { (name) }
                    } @else {
                        a."crumb-name" href={ (root) (crumb.path) } title=(crumb.name) {
                            (name)
                        }
                    }
                }
                @if i == 0 && !middle.is_empty() {
                    li."crumb-more" {
                        span."separator" aria-hidden="true" { ">" }
                        div."crumb-menu"
                            data-signals=r#"{"_crumbsOpen": false}"#
                            "data-on:click__window"="el.contains(evt.target) || ($_crumbsOpen = false)"
                            "data-on:keydown__window"="evt.key === 'Escape' && ($_crumbsOpen = false)"
                        {
                            button."crumb-more-button" type="button" aria-haspopup="menu"
                                aria-expanded="false" aria-label="More levels"
                                "data-attr:aria-expanded"="String($_crumbsOpen)"
                                "data-on:click"="$_crumbsOpen = !$_crumbsOpen"
                            { "…" }
                            // Hidden until Datastar shows it, so it never flashes open while
                            // loading.
                            div."menu" role="menu" style="display: none" data-show="$_crumbsOpen" {
                                @for crumb in middle {
                                    a role="menuitem" href={ (root) (crumb.path) } { (crumb.name) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A house, standing for the home page in the breadcrumbs.
fn house_icon() -> Markup {
    html! {
        svg."house" viewBox="0 0 24 24" width="20" height="20" aria-hidden="true" {
            path d="M3 11 12 3l9 8M5.5 9v12h5v-6h3v6h5V9"
                fill="none" stroke="currentColor" stroke-width="2"
                stroke-linecap="round" stroke-linejoin="round" {}
        }
    }
}

/// The student's name in the nav bar, which opens a menu of student actions.
/// The menu closes on a click outside it or on Escape.
fn student_menu(root: &str, student: &Student) -> Markup {
    html! {
        div."student-menu"
            data-signals=r#"{"_menuOpen": false}"#
            "data-on:click__window"="el.contains(evt.target) || ($_menuOpen = false)"
            "data-on:keydown__window"="evt.key === 'Escape' && ($_menuOpen = false)"
        {
            button."student-name" type="button" aria-haspopup="menu" aria-expanded="false"
                "data-attr:aria-expanded"="String($_menuOpen)"
                "data-on:click"="$_menuOpen = !$_menuOpen"
            {
                (student.name) span."caret" aria-hidden="true" { "▾" }
            }
            // Hidden until Datastar shows it, so it never flashes open while loading.
            div."menu" role="menu" style="display: none" data-show="$_menuOpen" {
                a role="menuitem" href={ (root) "profile" } { "Profile" }
                form method="post" action={ (root) "sign-out" } {
                    button type="submit" role="menuitem" { "Sign Out" }
                }
            }
        }
    }
}

/// Wraps a page body in the shared document layout, with the nav bar across the top.
fn page(layout: Layout, body: Markup) -> Markup {
    let root = layout.root;
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (layout.title) }
                link rel="stylesheet" href={ (root) "assets/style-site.css" };
                script type="module" src={ (root) "assets/datastar.js" } {}
                @if let Some(head) = layout.head { (head) }
            }
            body {
                @if let Some(state) = layout.state { (state) }
                nav."navbar" {
                    (crumbs_view(root, &layout.crumbs))
                    div."nav-status" {
                        @if let Some(status) = layout.status { (status) }
                    }
                    div."nav-student" {
                        @if let Some(rewards) = layout.rewards {
                            (rewards_view(rewards))
                        }
                        @if let Some(student) = &layout.student { (student_menu(root, student)) }
                    }
                }
                main { (body) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_exercise_page_renders() {
        let db = db::open_in_memory().await.unwrap();
        let jar = CookieJar::new().add(Cookie::new(STUDENT_COOKIE, db::GUEST_ID));
        for exercise in ALL_EXERCISES {
            // Enough loads to see questions with every answer length the exercise has.
            for _ in 0..200 {
                let response = super::exercise(
                    State(db.clone()),
                    jar.clone(),
                    Path(exercise.slug.to_string()),
                )
                .await
                .unwrap_or_else(|err| panic!("{}: {:#}", exercise.slug, err.0));
                assert_eq!(response.status(), StatusCode::OK, "{}", exercise.slug);
            }
        }
    }

    #[tokio::test]
    async fn only_known_students_can_be_selected() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        for (id, expected) in [
            ("erin", StatusCode::SEE_OTHER),
            (db::GUEST_ID, StatusCode::SEE_OTHER),
            ("nobody", StatusCode::BAD_REQUEST),
        ] {
            let form = SelectStudent {
                student: id.to_string(),
            };
            let response = select_student(State(db.clone()), CookieJar::new(), Form(form))
                .await
                .unwrap_or_else(|err| panic!("{id}: {:#}", err.0));
            assert_eq!(response.status(), expected, "{id}");
        }
    }

    /// A key press answering `7 × 8` in a `mul-times-7` practice session.
    fn key_press(
        session: Option<i64>,
        answer: &str,
        key: &str,
        mistake: bool,
    ) -> ReadSignals<KeyPress> {
        ReadSignals(KeyPress {
            session,
            op: Op::Multiply,
            x: 7,
            y: 8,
            question: 1,
            answer: answer.to_string(),
            mistake,
            errors: u32::from(mistake),
            gold: 0,
            awarded: 0,
            elapsed: 1200.0,
            key: key.to_string(),
            code: String::new(),
            shift: false,
            ctrl: false,
            alt: false,
            meta: false,
            repeat: false,
        })
    }

    #[test]
    fn longer_answers_allow_more_wrong_keys() {
        assert_eq!(max_errors(1), 2);
        assert_eq!(max_errors(2), 4);
        assert_eq!(max_errors(3), 5);
    }

    #[tokio::test]
    async fn too_many_wrong_keys_fail_a_question_without_gold_or_time() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        // 7 × 8 = 56 has two digits, so it allows 4 wrong keys. The 4th is only shown.
        let mut allowed = key_press(None, "", "9", true);
        allowed.0.errors = 3;
        let (_, events) = press_and_read(&db, signed_in("erin"), allowed).await;
        assert!(events.contains(r#""wrong":"9""#), "{events}");
        assert!(events.contains(r#""errors":4"#), "{events}");
        assert!(!events.contains("failed"), "{events}");

        // The 5th fails it: the answer is shown, then the next question is asked.
        let mut failing = key_press(Some(1), "5", "9", true);
        failing.0.errors = 4;
        failing.0.gold = 7;
        let (_, events) = press_and_read(&db, signed_in("erin"), failing).await;
        assert!(events.contains(r#""failed":true"#), "{events}");
        assert!(events.contains(r#""answer":"56""#), "{events}");
        assert!(!events.contains(r#""gold""#), "{events}");
        assert!(events.contains(r#""question":2"#), "{events}");
        assert!(events.contains(r#""failed":false"#), "{events}");

        // It is recorded as an answer with a mistake, no gold and no practice time.
        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(stats.totals.questions, 1);
        assert_eq!(stats.totals.clean, 0);
        assert_eq!(stats.totals.gold, 0);
        assert_eq!(stats.totals.mean_ms, None);
        let (failed, practice_ms): (bool, i64) = sqlx::query_as(
            "SELECT a.failed, s.practice_ms FROM answers a \
             JOIN practice_sessions s ON s.id = a.session_id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert!(failed);
        assert_eq!(practice_ms, 0);
        let wrong_keys: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM wrong_keys")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(wrong_keys, 2);
        // Both wrong keys count as one mistake on 8 × 7.
        let facts: Vec<(String, bool)> = sqlx::query_as("SELECT fact, mistake FROM answer_facts")
            .fetch_all(&db)
            .await
            .unwrap();
        assert_eq!(facts, [("multiply_8_7".to_string(), true)]);

        // A failed question takes no more keys.
        let mut after = key_press(Some(1), "5", "6", true);
        after.0.errors = 5;
        assert_eq!(
            press(&db, signed_in("erin"), after).await,
            StatusCode::BAD_REQUEST
        );
    }

    fn signed_in(id: &str) -> CookieJar {
        CookieJar::new().add(Cookie::new(STUDENT_COOKIE, id.to_string()))
    }

    #[tokio::test]
    async fn a_wrong_key_counts_against_the_fact_of_its_column() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        // 47 + 5 = 52 is typed ones first: the 2 is right, then a wrong key for the 5.
        let press = |session, answer: &str, key: &str, mistake| {
            let mut signals = key_press(session, answer, key, mistake);
            signals.0.op = Op::Add;
            signals.0.x = 47;
            signals.0.y = 5;
            signals
        };
        let send = |signals| {
            exercise_key(
                State(db.clone()),
                signed_in("erin"),
                Path("add-double-single-carry".to_string()),
                signals,
            )
        };
        let response = send(press(None, "2", "4", false))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0));
        assert_eq!(response.status(), StatusCode::OK);
        let session: i64 = sqlx::query_scalar("SELECT id FROM practice_sessions")
            .fetch_one(&db)
            .await
            .unwrap();
        send(press(Some(session), "2", "5", true))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0));
        let facts: Vec<(String, bool)> = db::session_facts(&db, session)
            .await
            .unwrap()
            .into_iter()
            .map(|fact| (fact.fact, fact.mistake))
            .collect();
        assert_eq!(
            facts,
            [
                ("add_7_5".to_string(), false),
                ("add_carry_one_4_0".to_string(), true),
            ]
        );
    }

    async fn press(db: &SqlitePool, jar: CookieJar, signals: ReadSignals<KeyPress>) -> StatusCode {
        press_and_read(db, jar, signals).await.0
    }

    /// Sends a key press and reads the whole event stream sent back.
    async fn press_and_read(
        db: &SqlitePool,
        jar: CookieJar,
        signals: ReadSignals<KeyPress>,
    ) -> (StatusCode, String) {
        let response = exercise_key(
            State(db.clone()),
            jar,
            Path("mul-times-7".to_string()),
            signals,
        )
        .await
        .unwrap_or_else(|err| panic!("{:#}", err.0));
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    async fn session_count(db: &SqlitePool) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM practice_sessions")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn exercise_answers_are_recorded_and_shown_on_the_welcome_page() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let response = exercise(
            State(db.clone()),
            signed_in("erin"),
            Path("mul-times-7".to_string()),
        )
        .await
        .unwrap_or_else(|err| panic!("{:#}", err.0));
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            session_count(&db).await,
            0,
            "opening an exercise starts no session"
        );

        // A wrong key starts the session and sends its id back.
        let (status, events) =
            press_and_read(&db, signed_in("erin"), key_press(None, "", "4", false)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(events.contains(r#""session":1"#), "{events}");
        assert_eq!(session_count(&db).await, 1);
        let session = Some(1);

        // Then 5 and 6 for 56, in the same session.
        for (answer, key, mistake) in [("", "5", true), ("5", "6", true)] {
            let status = press(
                &db,
                signed_in("erin"),
                key_press(session, answer, key, mistake),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{answer}{key}");
        }

        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(
            stats.totals,
            db::AnswerTotals {
                questions: 1,
                clean: 0,
                // A first answer is paced by itself: 1.2 seconds plus 0.3 shown is worth
                // 25, and a wrong key multiplies that by 0.8.
                gold: 20,
                mean_ms: Some(1200.0)
            }
        );
        let page = welcome(State(db), signed_in("erin"))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
            .into_string();
        for period in ["Today", "Last 7 Days", "Last 60 Days"] {
            assert!(
                page.contains(&format!(r#"aria-label="{period}""#)),
                "{period}: {page}"
            );
        }
        // Only today is shown until another period is chosen.
        assert_eq!(
            page.matches(r#"style="display: none" data-show="$_period"#)
                .count(),
            2,
            "{page}"
        );
        assert!(page.contains("Multiplication: times 7"), "{page}");
        // The longer periods choose between charts and tables, with charts shown and
        // tables hidden to begin with; today has only tables.
        assert_eq!(page.matches(r#"aria-label="View""#).count(), 2, "{page}");
        assert_eq!(page.matches(r#"<svg class="chart""#).count(), 10, "{page}");
        assert_eq!(
            page.matches(r#"style="display: none" data-show="$_view == 'tables'""#)
                .count(),
            2,
            "{page}"
        );
        assert_eq!(page.matches("Exercises Logged").count(), 3, "{page}");
    }

    #[tokio::test]
    async fn todays_exercise_count_counts_each_exercise_once() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        // Times 7 is left and come back to, so it has two sessions.
        for slug in ["mul-times-7", "mul-times-7", "mul-times-8"] {
            let practice = Practice {
                questions: Some(3),
                days_ago: 0,
                minutes_ago: 0,
                mistake_rate: 0.0,
                seconds_per_digit: 1.0,
                slow_facts: Vec::new(),
                missed_facts: Vec::new(),
            };
            simulate_exercise(&db, "erin", Some(slug), &practice)
                .await
                .unwrap();
        }
        let page = welcome(State(db), signed_in("erin"))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
            .into_string();
        // Matching the rows of the exercises logged today.
        assert!(
            page.contains("<div><dt>Exercises</dt><dd>2</dd></div>"),
            "{page}"
        );
    }

    #[test]
    fn a_session_signal_without_a_session_is_read_as_none() {
        let read = |session: serde_json::Value| {
            let mut signals = json!({
                "question": 1, "op": "*", "x": 7, "y": 8, "answer": "", "mistake": false,
                "gold": 0, "elapsed": 100.0, "key": "5", "code": "", "shift": false,
                "ctrl": false, "alt": false, "meta": false, "repeat": false,
            });
            if !session.is_null() {
                signals["session"] = session;
            }
            serde_json::from_value::<KeyPress>(signals).map(|press| press.session)
        };
        // As Datastar sends a null signal, and as it sends an id.
        assert_eq!(read(json!("")).unwrap(), None);
        assert_eq!(read(json!(12)).unwrap(), Some(12));
        assert_eq!(read(json!("12")).unwrap(), Some(12));
        // Left out altogether.
        assert_eq!(read(serde_json::Value::Null).unwrap(), None);
        assert!(read(json!("twelve")).is_err());
    }

    #[tokio::test]
    async fn an_exercise_is_complete_after_its_last_question() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        // A question before the last is followed by a new question.
        let mut short = key_press(None, "5", "6", false);
        short.0.question = EXERCISE_QUESTIONS - 1;
        let (_, events) = press_and_read(&db, signed_in("erin"), short).await;
        assert!(!events.contains("finished"), "{events}");
        assert!(
            events.contains(&format!(r#""answered":{}"#, EXERCISE_QUESTIONS - 1)),
            "{events}"
        );
        assert!(
            events.contains(&format!(r#""question":{EXERCISE_QUESTIONS}"#)),
            "{events}"
        );
        // The last completes the exercise instead.
        let mut last = key_press(Some(1), "5", "6", false);
        last.0.question = EXERCISE_QUESTIONS;
        let (_, events) = press_and_read(&db, signed_in("erin"), last).await;
        assert!(events.contains(r#""finished":true"#), "{events}");
        // The buttons are sent again, showing the progress the exercise made.
        assert!(
            events.contains(&format!(r#"id="{COMPLETE_CHOICES_ID}""#)),
            "{events}"
        );
        assert!(events.contains("of the way to your goal."), "{events}");
        assert!(
            !events.contains(&format!(r#""question":{}"#, EXERCISE_QUESTIONS + 1)),
            "{events}"
        );
        // The recorded exercise's summary replaces the plain gold earned, with a point on the
        // chart for each of its 2 recorded questions.
        assert!(
            events.contains(r#"datastar-patch-elements"#)
                && events.contains(r#"<div id="exercise-summary">"#),
            "{events}"
        );
        assert_eq!(events.matches("<circle").count(), 2, "{events}");
        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(stats.totals.questions, 2);

        // A complete exercise records no more answers.
        let mut after = key_press(Some(1), "5", "6", false);
        after.0.question = EXERCISE_QUESTIONS + 1;
        let (status, events) = press_and_read(&db, signed_in("erin"), after).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(events.is_empty(), "{events}");
        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(stats.totals.questions, 2);
    }

    #[tokio::test]
    async fn a_failed_last_question_completes_the_exercise() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let mut failing = key_press(None, "", "9", true);
        failing.0.question = EXERCISE_QUESTIONS;
        failing.0.errors = max_errors(2);
        let (_, events) = press_and_read(&db, signed_in("erin"), failing).await;
        assert!(events.contains(r#""failed":true"#), "{events}");
        assert!(events.contains(r#""finished":true"#), "{events}");
        assert!(
            events.contains(r#"<div id="exercise-summary">"#),
            "{events}"
        );
    }

    #[tokio::test]
    async fn keys_that_record_nothing_start_no_session() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        // The first digit of 56, which records nothing until the answer is complete, and
        // a key that is not a printable character.
        for (answer, key) in [("", "5"), ("", "Shift")] {
            let (status, events) =
                press_and_read(&db, signed_in("erin"), key_press(None, answer, key, false)).await;
            assert_eq!(status, StatusCode::OK, "{key}");
            assert!(!events.contains("session"), "{key}: {events}");
        }
        assert_eq!(session_count(&db).await, 0);
        // Completing an answer starts one, from when the question was shown.
        let before = db::now_ms();
        let (_, events) =
            press_and_read(&db, signed_in("erin"), key_press(None, "5", "6", false)).await;
        assert!(events.contains(r#""session":1"#), "{events}");
        let started_at: i64 = sqlx::query_scalar("SELECT started_at FROM practice_sessions")
            .fetch_one(&db)
            .await
            .unwrap();
        // The key press came 1200 ms after the question appeared.
        assert!(
            (before - 1300..=db::now_ms() - 1200).contains(&started_at),
            "{started_at}"
        );
    }

    #[tokio::test]
    async fn students_cannot_record_in_another_students_session() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        db::add_student(&db, "orion", "Orion").await.unwrap();
        let session = db::start_session(&db, "erin", "mul-times-7", db::now_ms(), false)
            .await
            .unwrap();
        let status = press(
            &db,
            signed_in("orion"),
            key_press(Some(session), "5", "6", false),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(
            db::student_stats(&db, "erin", 0).await.unwrap(),
            db::Stats::default()
        );
    }

    #[tokio::test]
    async fn guest_practice_is_not_recorded() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let session = db::start_session(&db, "erin", "mul-times-7", db::now_ms(), false)
            .await
            .unwrap();
        let status = press(
            &db,
            signed_in(db::GUEST_ID),
            key_press(Some(session), "5", "6", false),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            db::student_stats(&db, "erin", 0).await.unwrap(),
            db::Stats::default()
        );
        // Nor does a guest's answer start a session of their own.
        let (_, events) = press_and_read(
            &db,
            signed_in(db::GUEST_ID),
            key_press(None, "5", "6", false),
        )
        .await;
        assert!(!events.contains("session"), "{events}");
        assert_eq!(session_count(&db).await, 1);
        let page = welcome(State(db), signed_in(db::GUEST_ID))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
            .into_string();
        assert!(page.contains("isn't recorded"), "{page}");
    }

    #[test]
    fn practice_time_is_limited_per_answer_digit() {
        // Each answer also credits the 300 ms it is shown for.
        assert_eq!(practice_for(3_000.0, 1), 3_300.0);
        assert_eq!(practice_for(7_000.0, 1), 5_300.0);
        assert_eq!(practice_for(7_000.0, 2), 7_300.0);
        assert_eq!(practice_for(60_000.0, 2), 10_300.0);
        assert_eq!(practice_for(60_000.0, 3), 15_300.0);
    }

    #[tokio::test]
    async fn idle_time_on_a_question_is_not_practice_time() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let session = Some(
            db::start_session(&db, "erin", "mul-times-7", db::now_ms(), false)
                .await
                .unwrap(),
        );
        // 56 has two answer boxes, so the question credits at most 10 seconds, plus the
        // time the answer is shown.
        let mut last = key_press(session, "5", "6", false);
        last.0.elapsed = 60_000.0;
        assert_eq!(press(&db, signed_in("erin"), last).await, StatusCode::OK);
        let stats = db::student_stats(&db, "erin", 0).await.unwrap();
        assert_eq!(stats.practice_ms, 10_300);
        assert_eq!(stats.totals.mean_ms, Some(60_000.0));
    }

    #[test]
    fn statistics_are_formatted_for_reading() {
        let day = |date: &str, weekday| db::DayTotals {
            date: date.to_string(),
            weekday,
            practice_ms: 0,
            questions: 0,
            clean: 0,
            digits: 0,
            gold: 0,
        };
        assert_eq!(day_label(&day("2026-12-07", 1)), "Mon, Dec 7");
        assert_eq!(day_label(&day("2026-01-31", 6)), "Sat, Jan 31");
        assert_eq!(day_label(&day("nonsense", 9)), "nonsense");
        assert_eq!(practice_minutes(0), "0");
        assert_eq!(practice_minutes(20_000), "<1");
        assert_eq!(practice_minutes(150_000), "3");
        assert_eq!(practice_time(45_000), "45 s");
        assert_eq!(practice_time(59_999), "59 s");
        assert_eq!(practice_time(60_000), "1.0 min");
        assert_eq!(practice_time(12 * 60_000 + 30_000), "12.5 min");
        // Rounded to the nearest tenth, carrying into the next minute and hour.
        assert_eq!(practice_time(838_223), "14.0 min");
        assert_eq!(practice_time(838_000 - 30_000), "13.5 min");
        assert_eq!(practice_time(60 * 60_000 - 1_000), "1 h 0.0 min");
        assert_eq!(practice_time(65 * 60_000), "1 h 5.0 min");
        assert_eq!(days_ago(0), "today");
        assert_eq!(days_ago(1), "yesterday");
        assert_eq!(days_ago(3), "3 days ago");
        let totals = db::AnswerTotals {
            questions: 3,
            clean: 2,
            gold: 9,
            mean_ms: Some(1234.0),
        };
        assert_eq!(accuracy(&totals), "67%");
        assert_eq!(mean_time(&totals), "1.2 s");
    }

    /// The one fact `x op y` tests, as a session's answer tested it.
    fn session_fact(op: Op, x: u8, y: u8, elapsed_ms: f64, mistake: bool) -> db::SessionFact {
        let tested = &facts::tested(op, x, y)[0];
        db::SessionFact {
            fact: tested.fact.slug(),
            mistake,
            ms_per_digit: elapsed_ms / tested.digits.len() as f64,
        }
    }

    #[test]
    fn a_mixed_exercise_sends_its_missed_facts_to_focused_exercises() {
        let mixed = find_exercise("mul-random").unwrap();
        let answers = [
            session_fact(Op::Multiply, 8, 7, 800.0, true),
            session_fact(Op::Multiply, 6, 7, 900.0, true),
            session_fact(Op::Multiply, 3, 4, 900.0, false),
            // Slow but right, so not one to work on.
            session_fact(Op::Multiply, 9, 3, 6000.0, false),
        ];
        let summary = work_on_view(mixed, &answers).into_string();
        assert!(summary.contains("Practice them on their own"), "{summary}");
        assert!(summary.contains(r#"href="mul-times-7""#), "{summary}");
        // As many mistakes each, so the slower first.
        assert!(summary.contains("7 × 6, 8 × 7"), "{summary}");
        assert!(!summary.contains("4 × 3"), "{summary}");
        assert!(!summary.contains("9 × 3"), "{summary}");

        // Nothing to work on shows nothing.
        let clean = [session_fact(Op::Multiply, 3, 4, 900.0, false)];
        assert!(work_on_view(mixed, &clean).into_string().is_empty());
    }

    #[test]
    fn a_focused_exercise_leaves_its_missed_facts_to_practice_again() {
        let times_7 = find_exercise("mul-times-7").unwrap();
        let answers = [session_fact(Op::Multiply, 7, 8, 800.0, true)];
        let summary = work_on_view(times_7, &answers).into_string();
        // Practice again already leads there, so there is no second button to it.
        assert!(
            summary.contains("Missed in this exercise: 8 × 7. Practice again to master them."),
            "{summary}"
        );
        assert!(!summary.contains("href="), "{summary}");
    }

    async fn read_body(response: Response) -> String {
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        String::from_utf8(body.to_vec()).unwrap()
    }

    async fn skills_page(db: &SqlitePool, student_id: &str) -> String {
        let response = skills(State(db.clone()), signed_in(student_id))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0));
        read_body(response).await
    }

    async fn skill_page(db: &SqlitePool, student_id: &str, slug: &str) -> Response {
        skill(
            State(db.clone()),
            signed_in(student_id),
            Path(slug.to_string()),
        )
        .await
        .unwrap_or_else(|err| panic!("{:#}", err.0))
    }

    #[tokio::test]
    async fn the_skills_page_leads_to_each_skills_exercises() {
        let db = db::open_in_memory().await.unwrap();
        let page = skills_page(&db, db::GUEST_ID).await;
        for skill in Skill::ALL {
            assert!(
                page.contains(&format!(r#"href="skills/{}""#, skill.slug())),
                "{page}"
            );
        }
        // Only exercises of the skill are listed, linked from one level below the root.
        let page = read_body(skill_page(&db, db::GUEST_ID, "multiplication").await).await;
        assert!(
            page.contains(r#"href="../exercises/mul-times-7""#),
            "{page}"
        );
        assert!(!page.contains("div-by-7"), "{page}");
        assert!(!page.contains("add-single-no-carry"), "{page}");

        let response = skill_page(&db, db::GUEST_ID, "no-such-skill").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_skill_pages_show_progress_toward_the_accuracy_goal() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let practice = Practice {
            questions: Some(200),
            days_ago: 0,
            minutes_ago: 0,
            mistake_rate: 0.0,
            seconds_per_digit: 0.6,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        };
        simulate_exercise(&db, "erin", Some("mul-times-7"), &practice)
            .await
            .unwrap();
        let page = skills_page(&db, "erin").await;
        assert!(!page.contains("Fill an exercise's bar"), "{page}");
        assert!(page.contains("1 of 12 at your goal"), "{page}");
        let page = read_body(skill_page(&db, "erin", "multiplication").await).await;
        assert!(page.contains("Fill an exercise's bar"), "{page}");
        assert!(page.contains(r#"title="At your goal.""#), "{page}");
        assert!(page.contains("1 of 12 at your goal"), "{page}");
        // Times 8 shares 8 × 7 with times 7: one fact of its eight at the goal.
        assert!(
            page.contains(r#"title="12% of the way to your goal.""#),
            "{page}"
        );

        // The guest's practice is not recorded, so there is no progress to show.
        let page = skills_page(&db, db::GUEST_ID).await;
        assert!(!page.contains("at your goal"), "{page}");
        let page = read_body(skill_page(&db, db::GUEST_ID, "multiplication").await).await;
        assert!(!page.contains("Fill an exercise's bar"), "{page}");
        assert!(!page.contains("exercise-status"), "{page}");
        assert!(!page.contains("Practice next"), "{page}");
    }

    #[tokio::test]
    async fn exercises_at_their_goal_pay_half_from_the_next_session() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let exercise = find_exercise("mul-times-7").unwrap();
        // Gold per minute of practice in the last session, which the pace keeps near 1000
        // before the rate.
        let per_minute = |gold: u32| {
            let db = db.clone();
            async move {
                let practice_ms: i64 = sqlx::query_scalar(
                    "SELECT practice_ms FROM practice_sessions ORDER BY id DESC LIMIT 1",
                )
                .fetch_one(&db)
                .await
                .unwrap();
                f64::from(gold) * 60_000.0 / practice_ms as f64
            }
        };

        // The session that reaches the goal, partway through, is paid in full to its end.
        let practice = Practice {
            questions: Some(100),
            days_ago: 0,
            minutes_ago: 30,
            mistake_rate: 0.0,
            seconds_per_digit: 0.6,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        };
        let simulated = simulate_exercise(&db, "erin", Some(exercise.slug), &practice)
            .await
            .unwrap();
        assert!(
            student_progress(&db, "erin")
                .await
                .unwrap()
                .of(exercise)
                .at_goal()
        );
        let rate = per_minute(simulated.gold).await;
        assert!(rate > 850.0, "{rate}");

        // The next session starts at the goal, so pays half.
        let again = Practice {
            questions: Some(20),
            minutes_ago: 0,
            ..practice
        };
        let simulated = simulate_exercise(&db, "erin", Some(exercise.slug), &again)
            .await
            .unwrap();
        let rate = per_minute(simulated.gold).await;
        assert!((380.0..620.0).contains(&rate), "{rate}");
    }

    #[test]
    fn the_random_exercises_award_more_for_their_goal() {
        let random: Vec<&str> = ALL_EXERCISES
            .iter()
            .filter(|exercise| exercise.random)
            .map(|exercise| exercise.slug)
            .collect();
        assert_eq!(random, ["mul-random", "div-random", "random"]);
        assert!(gold::goal_award(true) > gold::goal_award(false));
    }

    /// Records five answers at time `at` to every question of the exercise `slug`, in one
    /// session, taking 1 second each, or 4 for the questions `slow`, and the first answer
    /// to each question `missed` with a mistake.
    async fn record_every_question(
        db: &SqlitePool,
        slug: &str,
        at: i64,
        slow: &[(u8, u8)],
        missed: &[(u8, u8)],
    ) {
        let exercise = find_exercise(slug).unwrap();
        let session = db::start_session(db, "erin", slug, at, false)
            .await
            .unwrap();
        let mut number = 0;
        for kind in exercise.kinds {
            let op = kind.op();
            for (x, y) in kind.questions() {
                for repeat in 0..5 {
                    number += 1;
                    let elapsed_ms = if slow.contains(&(x, y)) {
                        4000.0
                    } else {
                        1000.0
                    };
                    let answered = db::Answered {
                        question: db::Asked {
                            session_id: session,
                            question_number: number,
                            op: op.signal(),
                            x,
                            y,
                        },
                        answer: kind.answer(op, x, y).unwrap(),
                        elapsed_ms,
                        mistake: repeat == 0 && missed.contains(&(x, y)),
                        failed: false,
                        gold: 10,
                        practice_ms: elapsed_ms,
                        pace: None,
                    };
                    db::record_answer(db, &answered, at + i64::from(number))
                        .await
                        .unwrap();
                }
            }
        }
    }

    #[tokio::test]
    async fn the_coach_clears_the_weakest_facts_and_random_exercises_at_their_goal() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let day = 24 * 60 * 60 * 1000;
        let now = db::now_ms();
        // Yesterday every multiplication fact was answered well, but 7 × 8 slowly and
        // 6 × 7 once wrongly.
        record_every_question(&db, "mul-random", now - day, &[(7, 8)], &[(6, 7)]).await;
        let at_goal = |progress: &mastery::Progress, slug: &str| {
            progress.of(find_exercise(slug).unwrap()).at_goal()
        };
        let progress = student_progress(&db, "erin").await.unwrap();
        for slug in ["mul-times-5", "mul-times-6", "mul-times-7", "mul-random"] {
            assert!(at_goal(&progress, slug), "{slug}");
        }

        coach(&db, "erin", now).await.unwrap();
        let clears = db::clears(&db, "erin").await.unwrap();
        let mut facts: Vec<&str> = clears.facts.iter().map(|(fact, _)| fact.as_str()).collect();
        facts.sort();
        let mut expected = [
            facts::Fact::multiply(6, 7).slug(),
            facts::Fact::multiply(7, 8).slug(),
        ];
        expected.sort();
        assert_eq!(facts, expected);
        // The only random exercise at its goal is cleared.
        assert_eq!(clears.exercises, [("mul-random".to_string(), now)]);
        let progress = student_progress(&db, "erin").await.unwrap();
        assert!(!at_goal(&progress, "mul-times-6"));
        assert!(!at_goal(&progress, "mul-times-7"));
        assert!(!at_goal(&progress, "mul-random"));
        // Exercises without a cleared fact keep their progress.
        assert!(at_goal(&progress, "mul-times-5"));
        // And the cleared facts are asked more, as if never answered.
        let weights = fact_weights(&db, "erin", find_exercise("mul-times-7").unwrap())
            .await
            .unwrap();
        assert!(
            weights.weight(facts::Fact::multiply(7, 8))
                > weights.weight(facts::Fact::multiply(7, 9))
        );

        // The coach clears only once a day.
        coach(&db, "erin", now + 1).await.unwrap();
        assert_eq!(db::clears(&db, "erin").await.unwrap().facts.len(), 2);

        // The next day, the facts cleared have no answers since, so the coach clears the
        // slowest of the rest; 7 × 8 keeps the time it was cleared.
        coach(&db, "erin", now + day).await.unwrap();
        let clears = db::clears(&db, "erin").await.unwrap();
        let cleared_at = |fact: facts::Fact| {
            clears
                .facts
                .iter()
                .find(|(slug, _)| *slug == fact.slug())
                .map(|(_, at)| *at)
        };
        assert_eq!(cleared_at(facts::Fact::multiply(7, 8)), Some(now));
        assert_eq!(clears.facts.len(), 3);
        assert!(clears.facts.iter().any(|(_, at)| *at == now + day));
    }

    #[tokio::test]
    async fn completing_every_exercise_of_a_skill_awards_gold_once() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let completed = || async {
            let rows: Vec<(String, i64)> =
                sqlx::query_as("SELECT skill_slug, gold FROM skills_completed")
                    .fetch_all(&db)
                    .await
                    .unwrap();
            rows
        };
        let at_goal = |slug: &'static str| {
            let db = db.clone();
            async move {
                student_progress(&db, "erin")
                    .await
                    .unwrap()
                    .of(find_exercise(slug).unwrap())
                    .at_goal()
            }
        };
        let clean = |questions, minutes_ago| Practice {
            questions: Some(questions),
            days_ago: 0,
            minutes_ago,
            mistake_rate: 0.0,
            seconds_per_digit: 0.6,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        };
        // Addition has two exercises; reaching the goal of one is not enough.
        simulate_exercise(&db, "erin", Some("add-single-no-carry"), &clean(200, 300))
            .await
            .unwrap();
        assert!(at_goal("add-single-no-carry").await);
        assert!(!at_goal("add-double-single-carry").await);
        assert!(completed().await.is_empty());
        // Once the other reaches its goal too, the skill is complete.
        for minutes_ago in (100..200).rev().step_by(10) {
            if at_goal("add-double-single-carry").await {
                break;
            }
            simulate_exercise(
                &db,
                "erin",
                Some("add-double-single-carry"),
                &clean(40, minutes_ago),
            )
            .await
            .unwrap();
        }
        assert!(at_goal("add-double-single-carry").await);
        assert_eq!(completed().await, [("addition".to_string(), 500)]);
        // It is awarded only once.
        simulate_exercise(&db, "erin", Some("add-single-no-carry"), &clean(20, 0))
            .await
            .unwrap();
        assert_eq!(completed().await.len(), 1);
    }

    #[tokio::test]
    async fn reaching_the_goal_awards_gold_once() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let exercise = find_exercise("mul-times-7").unwrap();
        assert!(
            !student_progress(&db, "erin")
                .await
                .unwrap()
                .of(exercise)
                .at_goal()
        );

        let practice = Practice {
            questions: Some(100),
            days_ago: 0,
            minutes_ago: 30,
            mistake_rate: 0.0,
            seconds_per_digit: 0.6,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        };
        let simulated = simulate_exercise(&db, "erin", Some(exercise.slug), &practice)
            .await
            .unwrap();
        assert!(
            student_progress(&db, "erin")
                .await
                .unwrap()
                .of(exercise)
                .at_goal()
        );
        // The coach's first bonuses go to the first exercises, not times 7.
        assert_eq!(simulated.awarded, gold::goal_award(false));
        assert_eq!(
            db::gold_balance(&db, "erin").await.unwrap(),
            i64::from(simulated.gold + gold::goal_award(false))
        );

        // A goal already reached awards nothing again, even after slipping back. Every
        // answer is wrong, so the exercise surely slips: a sloppier student could still bring
        // every fact back to the goal, since questions go to the facts short of it.
        let sloppy = Practice {
            minutes_ago: 20,
            mistake_rate: 1.0,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
            ..practice
        };
        simulate_exercise(&db, "erin", Some(exercise.slug), &sloppy)
            .await
            .unwrap();
        assert!(
            !student_progress(&db, "erin")
                .await
                .unwrap()
                .of(exercise)
                .at_goal()
        );
        let again = Practice {
            minutes_ago: 0,
            ..practice
        };
        let simulated = simulate_exercise(&db, "erin", Some(exercise.slug), &again)
            .await
            .unwrap();
        assert!(
            student_progress(&db, "erin")
                .await
                .unwrap()
                .of(exercise)
                .at_goal()
        );
        assert_eq!(simulated.awarded, 0);
    }

    #[tokio::test]
    async fn completing_an_exercise_uses_up_its_lowest_bonus_of_the_day() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let now = db::now_ms();
        // Yesterday's bonus is gone today.
        let yesterday = now - 24 * 60 * 60 * 1000;
        let old = [("mul-times-9", 1.5)];
        assert!(
            db::coach_day(
                &db,
                "erin",
                &db::Coaching {
                    bonuses: &old,
                    ..Default::default()
                },
                yesterday
            )
            .await
            .unwrap()
        );
        // Today's bonuses, given before the coach would give its own.
        let bonuses = [
            ("mul-times-7", 1.5),
            ("mul-times-7", 1.25),
            ("mul-times-8", 1.5),
        ];
        assert!(
            db::coach_day(
                &db,
                "erin",
                &db::Coaching {
                    bonuses: &bonuses,
                    ..Default::default()
                },
                now
            )
            .await
            .unwrap()
        );
        let page = read_body(skill_page(&db, "erin", "multiplication").await).await;
        // Only one bonus is active at a time: the lowest.
        assert!(page.contains("Bonus ×1.25 gold."), "{page}");
        // Yesterday's is not among those waiting.
        assert_eq!(
            db::waiting_bonuses(&db, "erin", now).await.unwrap().len(),
            3
        );

        // Too few questions to complete the exercise leaves its bonuses waiting.
        let partial = Practice {
            questions: Some(1),
            days_ago: 0,
            minutes_ago: 10,
            mistake_rate: 0.0,
            seconds_per_digit: 0.6,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        };
        let simulated = simulate_exercise(&db, "erin", Some("mul-times-7"), &partial)
            .await
            .unwrap();
        assert_eq!(simulated.awarded, 0);
        assert_eq!(
            db::waiting_bonuses(&db, "erin", now).await.unwrap().len(),
            3
        );

        // Twenty-one answers cannot bring times 7's eight facts to the goal, which needs
        // four answers each, so only the bonus pays: the ×1.25, leaving the ×1.5.
        let complete = Practice {
            questions: None,
            minutes_ago: 0,
            ..partial
        };
        let simulated = simulate_exercise(&db, "erin", Some("mul-times-7"), &complete)
            .await
            .unwrap();
        let paid = gold::bonus_gold(simulated.gold, 1.25);
        assert!(paid > 0);
        assert_eq!(simulated.awarded, paid);
        let waiting: Vec<(String, f64)> = db::waiting_bonuses(&db, "erin", now)
            .await
            .unwrap()
            .into_iter()
            .map(|bonus| (bonus.exercise_slug, bonus.factor))
            .collect();
        assert_eq!(
            waiting,
            [
                ("mul-times-7".to_string(), 1.5),
                ("mul-times-8".to_string(), 1.5)
            ]
        );
    }

    /// A standing from `count` answers without mistakes to each fact of the times tables
    /// `tables`, with no bonuses.
    fn standing_from_times(tables: &[u8], count: usize) -> Standing {
        let answers: Vec<db::RecentFactAnswer> = tables
            .iter()
            .flat_map(|&n| (2..=9).map(move |y| facts::Fact::multiply(n, y)))
            .flat_map(|fact| {
                (0..count).map(move |_| db::RecentFactAnswer {
                    fact: fact.slug(),
                    ms_per_digit: 1000.0,
                    mistake: false,
                    answered_at: 0,
                })
            })
            .collect();
        Standing {
            progress: mastery::progress(&answers, &mastery::Clears::default()),
            bonuses: Vec::new(),
        }
    }

    #[test]
    fn the_next_exercise_is_the_next_not_at_its_goal() {
        let times = |n| find_exercise(&format!("mul-times-{n}")).unwrap();
        let standing = standing_from_times(&[7, 8], 5);
        let next = next_unfinished(times(7), &standing.progress).unwrap();
        // Times 8 is at its goal too, so it is passed over.
        assert_eq!(next.slug, "mul-times-9");
        // The last of a skill comes back round to the start of the skill.
        let last = Skill::Multiplication.exercises().last().unwrap();
        let first = Skill::Multiplication.exercises().next().unwrap();
        assert_eq!(
            next_unfinished(last, &standing.progress).unwrap().slug,
            first.slug
        );
    }

    #[test]
    fn a_completed_exercise_at_its_goal_offers_the_next() {
        let times_7 = find_exercise("mul-times-7").unwrap();
        let standing = standing_from_times(&[7], 5);
        let choices = complete_choices(times_7, Some(&standing)).into_string();
        let again = choices.find("Practice again").unwrap();
        let next = choices
            .find("Next: Multiplication: times 8")
            .expect(&choices);
        let back = choices.find("Back to Multiplication").unwrap();
        assert!(again < next && next < back, "{choices}");
        assert!(choices.contains(r#"href="mul-times-8""#), "{choices}");
        assert!(choices.contains(r#"title="At your goal.""#), "{choices}");

        // Short of its goal, only practicing again and going back are offered.
        let standing = standing_from_times(&[7], 3);
        let choices = complete_choices(times_7, Some(&standing)).into_string();
        assert!(!choices.contains("Next:"), "{choices}");
        assert!(choices.contains("of the way to your goal."), "{choices}");

        // The guest has no progress to show.
        let choices = complete_choices(times_7, None).into_string();
        assert!(!choices.contains("exercise-status"), "{choices}");
        assert!(!choices.contains("Next:"), "{choices}");
    }

    #[test]
    fn exercise_summaries_show_the_goal_and_bonus() {
        let exercise = find_exercise("mul-times-7").unwrap();
        let summary = exercise_summary(
            exercise,
            &[],
            &[],
            &SessionAwards {
                goal: Some(1000),
                skill: None,
                bonus: Some((1.25, 150)),
            },
        )
        .into_string();
        assert!(
            summary.contains(
                r#"<strong>Goal reached!</strong> <span class="award-gold">+1000 gold</span>"#
            ),
            "{summary}"
        );
        assert!(
            summary.contains(
                r#"<strong>Bonus ×1.25</strong> <span class="award-gold">+150 gold</span>"#
            ),
            "{summary}"
        );
        let summary = exercise_summary(exercise, &[], &[], &SessionAwards::default()).into_string();
        assert!(!summary.contains(r#"class="award""#), "{summary}");
    }

    #[tokio::test]
    async fn the_gold_balance_carries_forward_and_shows_by_the_students_name() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let mut earned = 0;
        for days_ago in [3, 0] {
            let practice = Practice {
                questions: Some(20),
                days_ago,
                minutes_ago: 0,
                mistake_rate: 0.0,
                seconds_per_digit: 0.6,
                slow_facts: Vec::new(),
                missed_facts: Vec::new(),
            };
            let simulated = simulate_exercise(&db, "erin", Some("mul-times-7"), &practice)
                .await
                .unwrap();
            earned += simulated.gold + simulated.awarded;
        }
        assert!(earned > 0);
        let page = skills_page(&db, "erin").await;
        let balance = page
            .split(r#"class="gold-balance""#)
            .nth(1)
            .expect("a balance");
        assert!(
            balance.contains(&format!(r#"<span class="gold-value">{earned}</span>"#)),
            "{page}"
        );
        assert!(
            balance.contains("student-name"),
            "the balance comes before the name"
        );

        // The guest's practice is not recorded, so they have no gold.
        let page = skills_page(&db, db::GUEST_ID).await;
        assert!(!page.contains("gold-balance"), "{page}");
    }

    #[tokio::test]
    async fn a_flame_shows_once_a_student_has_practiced_12_minutes_today() {
        let db = db::open_in_memory().await.unwrap();
        // About 3 seconds a question, so 400 questions are over 12 minutes of practice.
        let long_practice = |days_ago| Practice {
            questions: Some(400),
            days_ago,
            minutes_ago: 0,
            mistake_rate: 0.0,
            seconds_per_digit: 2.0,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        };
        for (student, days_ago) in [("erin", 0), ("orion", 1)] {
            db::add_student(&db, student, student).await.unwrap();
            simulate_exercise(&db, student, Some("mul-times-7"), &long_practice(days_ago))
                .await
                .unwrap();
        }
        let page = skills_page(&db, "erin").await;
        assert!(page.contains("Heat: gold ×1.5"), "{page}");
        // Heat starts again at 1 each day.
        let page = skills_page(&db, "orion").await;
        assert!(!page.contains("Heat:"), "{page}");
    }

    #[tokio::test]
    async fn each_skill_page_suggests_an_exercise_to_practice_next() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        // Without weak facts, the first not at the goal is next.
        let page = read_body(skill_page(&db, "erin", "addition").await).await;
        let next = page
            .split(r#"class="practice-next""#)
            .nth(1)
            .expect("a suggestion");
        assert!(
            next.contains(r#"href="../exercises/add-single-no-carry""#),
            "{page}"
        );
        assert!(next.contains("Start here"), "{page}");

        // Times 7 is answered much more slowly than times 8, so its facts are weak.
        for (exercise, seconds_per_digit) in [("mul-times-8", 0.6), ("mul-times-7", 3.0)] {
            let practice = Practice {
                questions: Some(200),
                days_ago: 0,
                minutes_ago: 0,
                mistake_rate: 0.0,
                seconds_per_digit,
                slow_facts: Vec::new(),
                missed_facts: Vec::new(),
            };
            simulate_exercise(&db, "erin", Some(exercise), &practice)
                .await
                .unwrap();
        }
        let page = read_body(skill_page(&db, "erin", "multiplication").await).await;
        let next = page
            .split(r#"class="practice-next""#)
            .nth(1)
            .expect("a suggestion");
        assert!(
            next.contains(r#"href="../exercises/mul-times-7""#),
            "{page}"
        );
        assert!(next.contains("Work on"), "{page}");

        // Suggestions are made only on each skill's page.
        let page = skills_page(&db, "erin").await;
        assert!(!page.contains("Practice next"), "{page}");
    }

    #[tokio::test]
    async fn welcome_lists_registered_students() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let page = welcome(State(db), CookieJar::new())
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
            .into_string();
        assert!(page.contains(r#"value="erin""#), "{page}");
        assert!(page.contains(r#"value="guest""#), "{page}");
    }

    #[test]
    fn op_signal_matches_serde_name() {
        for op in Op::ALL {
            assert_eq!(serde_json::to_value(op).unwrap(), op.signal());
            assert!(op.signal().is_ascii());
        }
    }

    #[test]
    fn questions_are_of_their_exercises_kinds() {
        let weights = facts::Weights::default();
        for exercise in ALL_EXERCISES {
            for _ in 0..1000 {
                let Question { op, x, y } = exercise.next_question(None, &weights);
                assert!(
                    exercise.answer(op, x, y).is_some(),
                    "{}: {x} {} {y}",
                    exercise.slug,
                    op.signal()
                );
            }
        }
    }

    #[test]
    fn the_same_question_is_never_asked_twice_in_a_row() {
        let weights = facts::Weights::default();
        let exercise = find_exercise("div-by-7").unwrap();
        let mut previous = exercise.next_question(None, &weights);
        for _ in 0..10_000 {
            let question = exercise.next_question(Some(previous), &weights);
            assert_ne!(question, previous);
            previous = question;
        }
    }

    #[test]
    fn facts_are_asked_either_way_round() {
        let weights = facts::Weights::default();
        let exercise = find_exercise("mul-times-7").unwrap();
        let questions: Vec<Question> = (0..1000)
            .map(|_| exercise.next_question(None, &weights))
            .collect();
        assert!(questions.iter().any(|q| (q.x, q.y) == (7, 8)));
        assert!(questions.iter().any(|q| (q.x, q.y) == (8, 7)));
    }

    #[test]
    fn questions_favor_facts_not_yet_answered() {
        let exercise = find_exercise("add-single-no-carry").unwrap();
        let unanswered = facts::Fact::add(4, 5, false);
        // Every fact answered well five times, but one.
        let recent: Vec<db::RecentFactAnswer> = mastery::facts_of(exercise)
            .iter()
            .filter(|&&fact| fact != unanswered)
            .flat_map(|fact| {
                (0..5).map(|_| db::RecentFactAnswer {
                    fact: fact.slug(),
                    ms_per_digit: 1000.0,
                    mistake: false,
                    answered_at: db::now_ms(),
                })
            })
            .collect();
        let weights = facts::Weights::new(&recent, db::now_ms());
        let asked = (0..3000)
            .filter(|_| {
                let q = exercise.next_question(None, &weights);
                facts::tested(q.op, q.x, q.y)[0].fact == unanswered
            })
            .count();
        // 1 fact in 30 would be asked about 100 times in 3000 at random; a new fact is
        // 37 times as likely as each of the other 29.
        assert!(asked > 1400, "{asked} of 3000");
    }

    #[test]
    fn column_questions_keep_to_the_carries_they_allow() {
        let weights = facts::Weights::default();
        for (most, op) in [(0, Op::Add), (1, Op::Add), (0, Op::Subtract)] {
            let kind = Columns {
                op,
                x_digits: 2,
                y_digits: 2,
                max_carries: Some(most),
            };
            for _ in 0..1000 {
                let Question { x, y, .. } = kind.question(&weights);
                let carries = facts::columns(op, x, y)
                    .iter()
                    .filter(|(_, carries)| *carries)
                    .count();
                assert!(carries <= most, "{x} {} {y}", op.signal());
                assert!((10..=99).contains(&x) && (10..=99).contains(&y));
                assert!(kind.answer(op, x, y).is_some());
            }
        }
    }

    #[test]
    fn two_digit_addition_allows_carrying_up_to_99() {
        assert_eq!(ADD_DOUBLE_SINGLE_CARRY.answer(Op::Add, 27, 5), Some(32));
        assert_eq!(ADD_DOUBLE_SINGLE_CARRY.answer(Op::Add, 95, 4), Some(99));
        assert_eq!(ADD_DOUBLE_SINGLE_CARRY.answer(Op::Add, 95, 5), None);
        assert_eq!(ADD_DOUBLE_SINGLE_CARRY.answer(Op::Add, 5, 5), None);
    }

    #[test]
    fn two_digit_subtraction_allows_borrowing_down_to_10() {
        assert_eq!(
            SUB_DOUBLE_SINGLE_BORROW.answer(Op::Subtract, 32, 5),
            Some(27)
        );
        assert_eq!(
            SUB_DOUBLE_SINGLE_BORROW.answer(Op::Subtract, 15, 5),
            Some(10)
        );
        assert_eq!(SUB_DOUBLE_SINGLE_BORROW.answer(Op::Subtract, 12, 5), None);
        assert_eq!(SUB_DOUBLE_SINGLE_BORROW.answer(Op::Subtract, 7, 5), None);
    }

    #[test]
    fn the_question_is_as_wide_as_the_widest_of_its_exercise() {
        let width = |slug: &str| find_exercise(slug).unwrap().question_width();
        // Vertically, the op and two columns; on one row, 7 × 9 = and two answer boxes.
        assert_eq!(
            width("mul-times-7"),
            "max(calc(1ch + 2.02em), calc(4ch + 2.92em))"
        );
        // 108 ÷ 12 = on one row, and 12 as the widest answer.
        assert_eq!(
            width("div-random"),
            "max(calc(1ch + 2.88em), calc(7ch + 2.92em))"
        );
        // Questions worked in columns are only ever written vertically.
        assert_eq!(width("add-double-single-carry"), "calc(1ch + 2.02em)");
    }

    #[tokio::test]
    async fn the_exercise_page_holds_the_question_at_one_width() {
        let db = db::open_in_memory().await.unwrap();
        let page = exercise_page(&db, db::GUEST_ID).await;
        let width = find_exercise("mul-times-7").unwrap().question_width();
        assert!(
            page.contains(&format!(r#"style="min-width: {width}""#)),
            "{page}"
        );
    }

    #[test]
    fn questions_on_one_row_are_typed_as_they_read() {
        // A row is read left to right, so its answers must be typed that way, or have one
        // digit, since the typing order does not change with the layout.
        for exercise in ALL_EXERCISES {
            for kind in exercise.kinds {
                let op = kind.op();
                for (x, y) in kind.questions() {
                    if kind.may_use_row(op, x, y) {
                        let answer = kind.answer(op, x, y).unwrap();
                        assert!(
                            op.left_to_right() || answer < 10,
                            "{} {x} {op:?} {y}",
                            exercise.slug
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn some_exercises_write_questions_on_one_row_at_random() {
        let layouts = |slug: &str, op: Op, x: u8, y: u8| {
            let exercise = find_exercise(slug).unwrap();
            assert!(exercise.answer(op, x, y).is_some(), "{slug}");
            let layouts: std::collections::HashSet<QuestionLayout> =
                (0..100).map(|_| exercise.layout(op, x, y)).collect();
            layouts
        };
        let both = std::collections::HashSet::from([QuestionLayout::Column, QuestionLayout::Row]);
        let column = std::collections::HashSet::from([QuestionLayout::Column]);
        assert_eq!(layouts("add-single-no-carry", Op::Add, 3, 4), both);
        assert_eq!(layouts("sub-single-no-neg", Op::Subtract, 9, 4), both);
        assert_eq!(layouts("mul-times-7", Op::Multiply, 7, 8), both);
        assert_eq!(layouts("mul-random", Op::Multiply, 12, 0), both);
        // The mixed exercise writes its single-digit questions on a row, but not those
        // worked in columns.
        assert_eq!(layouts("random", Op::Add, 3, 4), both);
        assert_eq!(layouts("random", Op::Add, 37, 5), column);
        assert_eq!(layouts("add-double-single-carry", Op::Add, 37, 5), column);
        assert_eq!(layouts("div-by-7", Op::Divide, 56, 7), both);
        assert_eq!(layouts("div-random", Op::Divide, 108, 9), both);
    }

    #[test]
    fn times_tables_go_either_way_round() {
        let [on_top, below] = times_table(7);
        assert_eq!(on_top.answer(Op::Multiply, 7, 8), Some(56));
        assert_eq!(below.answer(Op::Multiply, 8, 7), Some(56));
        assert_eq!(on_top.answer(Op::Multiply, 8, 7), None);
        let [on_top, _] = times_table(12);
        assert_eq!(on_top.answer(Op::Multiply, 12, 9), Some(108));
    }

    #[test]
    fn only_random_multiplication_has_times_0_and_1() {
        for n in 2..=12 {
            let [on_top, below] = times_table(n);
            for small in [0, 1] {
                assert_eq!(on_top.answer(Op::Multiply, n, small), None);
                assert_eq!(below.answer(Op::Multiply, small, n), None);
            }
        }
        let [on_top, below] = MUL_TABLES_RANDOM;
        assert_eq!(on_top.answer(Op::Multiply, 7, 0), Some(0));
        assert_eq!(below.answer(Op::Multiply, 1, 7), Some(7));
    }

    #[test]
    fn division_is_the_reverse_of_the_times_tables() {
        assert_eq!(divide_by(7).answer(Op::Divide, 56, 7), Some(8));
        assert_eq!(divide_by(12).answer(Op::Divide, 108, 12), Some(9));
        // Answers of 0 and 1, and inexact division, are left out.
        assert_eq!(divide_by(7).answer(Op::Divide, 7, 7), None);
        assert_eq!(divide_by(7).answer(Op::Divide, 0, 7), None);
        assert_eq!(divide_by(7).answer(Op::Divide, 57, 7), None);
    }

    #[test]
    fn random_division_includes_0_1_and_dividing_by_1() {
        let answer = |x, y| {
            DIV_TABLES_RANDOM
                .iter()
                .find_map(|kind| kind.answer(Op::Divide, x, y))
        };
        assert_eq!(answer(0, 7), Some(0));
        assert_eq!(answer(7, 7), Some(1));
        assert_eq!(answer(7, 1), Some(7));
        assert_eq!(answer(108, 9), Some(12));
        assert_eq!(answer(56, 8), Some(7));
        assert_eq!(answer(7, 0), None);
        assert_eq!(answer(13, 1), None);
    }

    #[test]
    fn place_digits_match_place_values() {
        assert_eq!(place_digit(108, 2), "1");
        assert_eq!(place_digit(108, 1), "0");
        assert_eq!(place_digit(108, 0), "8");
        assert_eq!(place_digit(7, 1), "");
        assert_eq!(place_digit(0, 0), "0");
    }

    #[test]
    fn addition_and_subtraction_answers_are_typed_ones_first() {
        assert_eq!(typing_order(Op::Add, 32), "23");
        assert_eq!(typing_order(Op::Subtract, 7), "7");
    }

    #[test]
    fn multiplication_answers_are_typed_left_to_right() {
        assert_eq!(typing_order(Op::Multiply, 108), "108");
        // The hundreds box of 108 is typed first, the ones box last.
        assert_eq!(typing_index(true, 3, 2), Some(0));
        assert_eq!(typing_index(true, 3, 0), Some(2));
        assert_eq!(typing_index(false, 3, 0), Some(0));
        // Boxes past the answer's digits aren't shown and have no place in the order.
        assert_eq!(typing_index(true, 2, 2), None);
        assert_eq!(typing_index(false, 1, 1), None);
    }

    /// Gives a registered student at least `at_least` gold, as an award, and returns their
    /// balance.
    async fn earn_gold(db: &SqlitePool, student_id: &str, at_least: i64) -> i64 {
        let gold = u32::try_from(at_least).unwrap() + 1000;
        db::award_gold(db, student_id, gold, None, db::now_ms())
            .await
            .unwrap();
        db::gold_balance(db, student_id).await.unwrap()
    }

    async fn store(db: &SqlitePool, student_id: &str, bought: Option<&str>) -> Response {
        let query = StoreQuery {
            bought: bought.map(str::to_string),
        };
        store_page(State(db.clone()), signed_in(student_id), Query(query))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
    }

    async fn buy_item(db: &SqlitePool, student_id: &str, item: &str) -> Response {
        let form = Buy {
            item: item.to_string(),
        };
        buy(State(db.clone()), signed_in(student_id), Form(form))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
    }

    fn location(response: &Response) -> &str {
        response.headers()[header::LOCATION].to_str().unwrap()
    }

    #[tokio::test]
    async fn the_store_is_for_registered_students_only() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let page = welcome(State(db.clone()), signed_in("erin"))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
            .into_string();
        assert!(page.contains(r#"href="store""#), "{page}");

        // The guest has no gold, so is not offered the store and cannot buy.
        let page = welcome(State(db.clone()), signed_in(db::GUEST_ID))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
            .into_string();
        assert!(!page.contains(r#"href="store""#), "{page}");
        let response = store(&db, db::GUEST_ID, None).await;
        assert_eq!(location(&response), "./");
        let response = buy_item(&db, db::GUEST_ID, "screen-time-15").await;
        assert_eq!(location(&response), "./");
    }

    #[tokio::test]
    async fn items_the_balance_does_not_cover_cannot_be_bought() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let page = read_body(store(&db, "erin", None).await).await;
        assert!(page.contains("Screen Time: 15 Minutes"), "{page}");
        assert!(
            page.contains(r#"value="screen-time-15">"#)
                && page.contains(r#"<button type="submit" disabled"#),
            "{page}"
        );
        assert!(page.contains("15000 more gold needed"), "{page}");

        // Buying anyway, as from a page loaded before gold was spent elsewhere, buys nothing.
        let response = buy_item(&db, "erin", "screen-time-15").await;
        assert_eq!(location(&response), "store");
        assert_eq!(db::gold_balance(&db, "erin").await.unwrap(), 0);
        assert!(db::purchases(&db, "erin", 0).await.unwrap().is_empty());

        let response = buy_item(&db, "erin", "no-such-item").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn buying_an_item_spends_its_price_and_records_the_purchase() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let earned = earn_gold(&db, "erin", 15000).await;
        let page = read_body(store(&db, "erin", None).await).await;
        assert!(
            page.contains(r#"value="screen-time-15">"#)
                && !page.contains(r#"<button type="submit" disabled"#),
            "{page}"
        );
        assert!(!page.contains("more gold needed"), "{page}");
        // The coins sound only once something is bought.
        assert!(!page.contains("<audio"), "{page}");

        let response = buy_item(&db, "erin", "screen-time-15").await;
        assert_eq!(location(&response), "store?bought=screen-time-15");
        assert_eq!(db::gold_balance(&db, "erin").await.unwrap(), earned - 15000);
        let purchases = db::purchases(&db, "erin", 0).await.unwrap();
        assert_eq!(purchases.len(), 1);
        assert_eq!(purchases[0].item_name, "Screen Time: 15 Minutes");
        assert_eq!(purchases[0].price, 15000);

        let page = read_body(store(&db, "erin", Some("screen-time-15")).await).await;
        assert!(
            page.contains("You bought Screen Time: 15 Minutes."),
            "{page}"
        );
        assert!(
            page.contains(r#"<audio src="assets/audio/loot_coins.ogg" autoplay>"#),
            "{page}"
        );
        assert!(
            page.contains(&format!(
                r#"<span class="gold-value">{}</span>"#,
                earned - 15000
            )),
            "{page}"
        );
    }

    #[tokio::test]
    async fn gold_cannot_be_spent_twice() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        let earned = earn_gold(&db, "erin", 15000).await;
        let price = earned - 100;
        let now = db::now_ms();
        let buy = |price| db::buy(&db, "erin", "item", "Item", price, now);
        assert!(buy(price).await.unwrap());
        assert!(!buy(price).await.unwrap());
        assert!(buy(100).await.unwrap());
        assert_eq!(db::gold_balance(&db, "erin").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn purchases_show_in_the_periods_they_were_made_in() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        earn_gold(&db, "erin", 15000).await;
        // The welcome page shows its periods only once the student has practiced.
        let practice = Practice {
            questions: Some(5),
            days_ago: 0,
            minutes_ago: 0,
            mistake_rate: 0.0,
            seconds_per_digit: 1.0,
            slow_facts: Vec::new(),
            missed_facts: Vec::new(),
        };
        simulate_exercise(&db, "erin", None, &practice)
            .await
            .unwrap();
        let three_days_ago = db::now_ms() - 3 * 24 * 60 * 60 * 1000;
        let item = store::find("screen-time-15").unwrap();
        let (slug, name, price) = (item.slug, item.name, item.price);
        assert!(
            db::buy(&db, "erin", slug, name, price, three_days_ago)
                .await
                .unwrap()
        );
        let page = welcome(State(db.clone()), signed_in("erin"))
            .await
            .unwrap_or_else(|err| panic!("{:#}", err.0))
            .into_string();
        // The periods in order: today, the last 7 days and the last 60 days.
        let periods: Vec<&str> = page.split(r#"<section class="period""#).skip(1).collect();
        assert_eq!(periods.len(), 3, "{page}");
        let (today, week, recent) = (periods[0], periods[1], periods[2]);
        assert!(!today.contains("Purchases"), "{today}");
        for period in [week, recent] {
            assert!(period.contains("Purchases"), "{period}");
            assert!(
                period.contains(r#"<td class="item-name">Screen Time: 15 Minutes</td>"#),
                "{period}"
            );
            assert!(period.contains("<td>15000</td>"), "{period}");
        }
    }

    async fn exercise_page(db: &SqlitePool, student_id: &str) -> String {
        let response = super::exercise(
            State(db.clone()),
            signed_in(student_id),
            Path("mul-times-7".to_string()),
        )
        .await
        .unwrap_or_else(|err| panic!("{:#}", err.0));
        read_body(response).await
    }

    #[tokio::test]
    async fn the_exercise_page_follows_the_question_layout() {
        let db = db::open_in_memory().await.unwrap();
        let page = exercise_page(&db, db::GUEST_ID).await;
        assert!(
            page.contains("&quot;layout&quot;:&quot;column&quot;")
                || page.contains("&quot;layout&quot;:&quot;row&quot;"),
            "{page}"
        );
        assert!(
            page.contains(r#"data-class:row="$layout == 'row'""#),
            "{page}"
        );
        assert!(page.contains(r#"<span class="equals">=</span>"#), "{page}");
    }

    #[tokio::test]
    async fn answers_can_be_typed_on_a_number_pad() {
        let db = db::open_in_memory().await.unwrap();
        let page = exercise_page(&db, db::GUEST_ID).await;
        let pad = page
            .split(r#"class="number-pad""#)
            .nth(1)
            .expect("a number pad");
        let pad = pad.split("</div>").next().unwrap();
        // Every digit, each sent as the same key typed on a keyboard.
        assert_eq!(pad.matches("<button").count(), 11, "{pad}");
        // Laid out like a keyboard's number pad, with 7, 8 and 9 on top.
        let order: Vec<&str> = pad
            .split("</button>")
            .filter_map(|button| button.rsplit('>').next())
            .filter(|label| !label.is_empty())
            .collect();
        assert_eq!(
            order,
            ["7", "8", "9", "4", "5", "6", "1", "2", "3", "0", "."]
        );
        // No exercise uses decimals, so the decimal point is disabled.
        assert!(
            pad.contains(r#"aria-label="Decimal point" disabled"#),
            "{pad}"
        );
        for digit in 0..=9 {
            assert!(pad.contains(&format!(">{digit}</button>")), "{pad}");
            assert!(
                pad.contains(&format!("key: '{digit}', code: 'Digit{digit}'")),
                "{pad}"
            );
        }
        assert!(pad.contains("@post('mul-times-7/key'"), "{pad}");
    }

    #[tokio::test]
    async fn the_number_pad_goes_on_the_side_of_the_writing_hand() {
        let db = db::open_in_memory().await.unwrap();
        db::add_student(&db, "erin", "Erin").await.unwrap();
        db::add_student(&db, "orion", "Orion").await.unwrap();
        db::set_hand(&db, "orion", db::Hand::Left).await.unwrap();
        let page = exercise_page(&db, "erin").await;
        assert!(page.contains(r#"class="practice pad-right""#), "{page}");
        let page = exercise_page(&db, "orion").await;
        assert!(page.contains(r#"class="practice pad-left""#), "{page}");
        let page = exercise_page(&db, db::GUEST_ID).await;
        assert!(page.contains(r#"class="practice pad-right""#), "{page}");
    }

    #[test]
    fn breadcrumbs_fold_their_middle_levels_into_a_menu() {
        let exercise = find_exercise("mul-times-7").unwrap();
        let crumbs = [HOME, SKILLS, exercise.skill.crumb(), exercise.crumb()];
        let nav = crumbs_view("../", &crumbs).into_string();
        // Home is a house, named for screen readers.
        assert!(nav.contains(r#"<svg class="house""#), "{nav}");
        assert!(
            nav.contains(r#"<span class="visually-hidden">Home</span>"#),
            "{nav}"
        );
        // The levels between, shown in the full bar and listed in the `…` menu.
        assert_eq!(
            nav.matches(r#"<li class="crumb-middle">"#).count(),
            2,
            "{nav}"
        );
        let menu = nav.split(r#"class="crumb-more""#).nth(1).expect("a menu");
        assert!(menu.contains(r#"href="../skills""#), "{menu}");
        assert!(
            menu.contains(r#"href="../skills/multiplication""#),
            "{menu}"
        );
        // The current page, whose full name shows when it is cut short.
        assert!(
            nav.contains(r#"aria-current="page" title="Multiplication: times 7""#),
            "{nav}"
        );

        // With no levels between, there is no menu.
        let nav = crumbs_view("./", &[HOME, SKILLS]).into_string();
        assert!(!nav.contains("crumb-more"), "{nav}");
    }
}
