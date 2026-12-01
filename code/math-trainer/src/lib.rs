use std::borrow::Cow;
use std::convert::Infallible;
use std::ops::RangeInclusive;
use std::time::Duration;

use axum::{
    Form, Router,
    extract::Path,
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response, Sse, sse::Event},
    routing::{get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use datastar::{axum::ReadSignals, prelude::PatchSignals};
use maud::{DOCTYPE, Markup, html};
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Name of the cookie that identifies the current student.
const STUDENT_COOKIE: &str = "student-id";

/// A student that can be selected on the welcome page.
struct Student {
    id: &'static str,
    name: &'static str,
}

/// The registered students available for selection. Hardcoded until students are stored.
const STUDENTS: &[Student] = &[
    Student {
        id: "patrick",
        name: "Patrick",
    },
    Student {
        id: "erin",
        name: "Erin",
    },
    Student {
        id: "orion",
        name: "Orion",
    },
    Student {
        id: "loxley",
        name: "Loxley",
    },
];

/// Stands in for a student when practicing without a registered student.
const GUEST: Student = Student {
    id: "guest",
    name: "Guest",
};

/// Finds a registered student, or the guest, by id.
fn find_student(id: &str) -> Option<&'static Student> {
    STUDENTS
        .iter()
        .chain(std::iter::once(&GUEST))
        .find(|student| student.id == id)
}

/// Builds the service router.
pub fn router() -> Router {
    Router::new()
        .route("/", get(welcome).post(select_student))
        .route("/profile", get(profile))
        .route("/sign-out", post(sign_out))
        .route("/lessons", get(lessons))
        .route("/lessons/{slug}", get(lesson))
        .route("/lessons/{slug}/key", post(lesson_key))
        .route("/assets/datastar.js", get(datastar_js))
        .route("/assets/style-question.css", get(style_question_css))
        .route("/assets/style-site.css", get(style_site_css))
}

/// The bundled Datastar client.
async fn datastar_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript")],
        include_str!("../../../assets/datastar.js"),
    )
}

/// Styles for the question on lesson pages.
async fn style_question_css() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/css")],
        include_str!("../../../assets/style-question.css"),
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
async fn welcome(jar: CookieJar) -> Markup {
    let student = current_student(&jar);
    let mut students: Vec<&Student> = STUDENTS.iter().collect();
    students.sort_by_key(|student| student.name);
    page(
        Layout {
            root: "./",
            title: "Math Trainer",
            crumbs: vec![HOME],
            student,
            ..Layout::default()
        },
        html! {
            div."welcome" {
                h1 { "Welcome to Math Trainer" }
                @if let Some(student) = student {
                    p { "Welcome back, " (student.name) "!" }
                    p { a href="lessons" { "Go to lessons" } }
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
                            button type="submit" name="student" value=(GUEST.id) { (GUEST.name) }
                        }
                    }
                }
            }
        },
    )
}

#[derive(Deserialize)]
struct SelectStudent {
    student: String,
}

/// Records the selected student in a cookie and returns to the welcome page,
/// which then welcomes them back.
async fn select_student(jar: CookieJar, Form(form): Form<SelectStudent>) -> Response {
    let Some(student) = find_student(&form.student) else {
        return (StatusCode::BAD_REQUEST, "unknown student").into_response();
    };
    // The jar percent-encodes the value, so any student id is safe to store.
    // No Path attribute: the cookie defaults to the welcome page's directory,
    // which covers whatever prefix the service is served under.
    let cookie = Cookie::build((STUDENT_COOKIE, student.id))
        .http_only(true)
        .same_site(SameSite::Lax);
    (jar.add(cookie), Redirect::to("./")).into_response()
}

/// Signs the current student out and returns to the welcome page.
async fn sign_out(jar: CookieJar) -> Response {
    // No Path attribute, matching how the cookie was set, so the removal applies to it.
    (jar.remove(Cookie::from(STUDENT_COOKIE)), Redirect::to("./")).into_response()
}

/// Profile page showing the current student's details. Stub until there are more details.
async fn profile(jar: CookieJar) -> Response {
    let Some(student) = current_student(&jar) else {
        return Redirect::to("./").into_response();
    };
    page(
        Layout {
            root: "./",
            title: "Profile",
            crumbs: vec![HOME, PROFILE],
            student: Some(student),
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
    .into_response()
}

/// Lessons landing page, listing the lessons to choose from.
async fn lessons(jar: CookieJar) -> Response {
    let Some(student) = current_student(&jar) else {
        return Redirect::to("./").into_response();
    };
    page(
        Layout {
            root: "./",
            title: "Lessons",
            crumbs: vec![HOME, LESSONS],
            student: Some(student),
            ..Layout::default()
        },
        html! {
            div."lessons" {
                @for section in Section::ALL {
                    section {
                        h2 { (section.name()) }
                        ul."choices" {
                            @for lesson in ALL_LESSONS.iter().filter(|lesson| lesson.section == section) {
                                // Relative to the lessons page, which has no trailing slash.
                                li { a."button" href={ "lessons/" (lesson.slug) } { (lesson.label) } }
                            }
                        }
                    }
                }
            }
        },
    )
    .into_response()
}

/// How long a correct answer stays on screen before the next question.
const SHOW_ANSWER_FOR: Duration = Duration::from_millis(400);

/// How long a wrong key stays on screen, in red, before the box is cleared.
const SHOW_WRONG_FOR: Duration = Duration::from_millis(100);

/// Points for a correct answer with no mistakes, by how long it took in milliseconds
/// to type all of its digits. The time limits grow with the number of digits.
fn points_for(elapsed_ms: f64, digits: usize) -> u32 {
    let per_digit = elapsed_ms / digits as f64;
    match per_digit {
        t if t < 250.0 => 5,
        t if t < 500.0 => 4,
        t if t < 1000.0 => 3,
        t if t < 2000.0 => 2,
        _ => 1,
    }
}

/// The kind of arithmetic a question asks for.
///
/// Signals carry a plain ASCII value (`+`, `-`); the page maps it to the symbol it shows.
#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
enum Op {
    #[serde(rename = "+")]
    Add,
    #[serde(rename = "-")]
    Subtract,
}

impl Op {
    const ALL: [Op; 2] = [Op::Add, Op::Subtract];

    /// The value sent in signals. Matches the serde names above.
    fn signal(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Subtract => "-",
        }
    }

    /// The symbol shown on the page.
    fn symbol(self) -> &'static str {
        match self {
            Op::Add => "+",
            // The true minus sign (U+2212), which is as wide as `+`.
            Op::Subtract => "\u{2212}",
        }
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

    /// The result of `x op y`, if it is a `u8`.
    fn apply(self, x: u8, y: u8) -> Option<u8> {
        match self {
            Op::Add => x.checked_add(y),
            Op::Subtract => x.checked_sub(y),
        }
    }
}

/// A question `x op y`.
#[derive(Clone, Copy)]
struct Question {
    op: Op,
    x: u8,
    y: u8,
}

/// A kind of question: an op and the ranges that x, y and the answer fall in.
struct Kind {
    op: Op,
    x: RangeInclusive<u8>,
    y: RangeInclusive<u8>,
    answer: RangeInclusive<u8>,
}

/// Single digits that add up to a single digit, so there is no carrying.
const ADD_SINGLE_NO_CARRY: Kind = Kind {
    op: Op::Add,
    x: 0..=9,
    y: 0..=9,
    answer: 0..=9,
};

/// Single digits with a single-digit difference, so it is never negative.
const SUB_SINGLE_NO_NEG: Kind = Kind {
    op: Op::Subtract,
    x: 0..=9,
    y: 0..=9,
    answer: 0..=9,
};

/// A two-digit number plus a single digit, carrying allowed, with a two-digit sum.
const ADD_DOUBLE_SINGLE_CARRY: Kind = Kind {
    op: Op::Add,
    x: 10..=99,
    y: 0..=9,
    answer: 10..=99,
};

/// A two-digit number minus a single digit, borrowing allowed, with a two-digit difference.
const SUB_DOUBLE_SINGLE_BORROW: Kind = Kind {
    op: Op::Subtract,
    x: 10..=99,
    y: 0..=9,
    answer: 10..=99,
};

impl Kind {
    /// The answer to `x op y`, if the question is of this kind.
    fn answer(&self, op: Op, x: u8, y: u8) -> Option<u8> {
        if op != self.op || !self.x.contains(&x) || !self.y.contains(&y) {
            return None;
        }
        op.apply(x, y).filter(|answer| self.answer.contains(answer))
    }

    /// Picks a random question of this kind.
    fn random_question(&self) -> Question {
        loop {
            let x = rand::random_range(self.x.clone());
            let y = rand::random_range(self.y.clone());
            if self.answer(self.op, x, y).is_some() {
                return Question { op: self.op, x, y };
            }
        }
    }
}

/// A heading the lessons page groups lessons under.
#[derive(Clone, Copy, PartialEq)]
enum Section {
    Addition,
    Subtraction,
    Mixed,
}

impl Section {
    /// The sections, in the order they are listed.
    const ALL: [Section; 3] = [Section::Addition, Section::Subtraction, Section::Mixed];

    fn name(self) -> &'static str {
        match self {
            Section::Addition => "Addition",
            Section::Subtraction => "Subtraction",
            Section::Mixed => "Mixed",
        }
    }
}

/// A lesson: a series of questions of the kinds it allows.
struct Lesson {
    /// The lesson's URL segment, under `lessons/`.
    slug: &'static str,
    /// The full name, used for the lesson page's title and breadcrumb.
    name: &'static str,
    /// The section the lesson is listed under on the lessons page.
    section: Section,
    /// The lesson's button on the lessons page, which leaves out the section.
    label: &'static str,
    /// The kinds of question the lesson asks; each question picks one with equal chance.
    kinds: &'static [Kind],
}

/// The lessons, in the order they are listed.
const ALL_LESSONS: &[Lesson] = &[
    Lesson {
        slug: "add-single-no-carry",
        name: "Addition: single digits, no carrying",
        section: Section::Addition,
        label: "Single digits, no carrying",
        kinds: &[ADD_SINGLE_NO_CARRY],
    },
    Lesson {
        slug: "add-double-single-carry",
        name: "Addition: two digits plus one digit, with carrying",
        section: Section::Addition,
        label: "Two digits plus one digit, with carrying",
        kinds: &[ADD_DOUBLE_SINGLE_CARRY],
    },
    Lesson {
        slug: "sub-single-no-neg",
        name: "Subtraction: single digits, no negatives",
        section: Section::Subtraction,
        label: "Single digits, no negatives",
        kinds: &[SUB_SINGLE_NO_NEG],
    },
    Lesson {
        slug: "sub-double-single-borrow",
        name: "Subtraction: two digits minus one digit, with borrowing",
        section: Section::Subtraction,
        label: "Two digits minus one digit, with borrowing",
        kinds: &[SUB_DOUBLE_SINGLE_BORROW],
    },
    Lesson {
        slug: "random",
        name: "Random",
        section: Section::Mixed,
        label: "Random",
        kinds: &[
            ADD_SINGLE_NO_CARRY,
            SUB_SINGLE_NO_NEG,
            ADD_DOUBLE_SINGLE_CARRY,
            SUB_DOUBLE_SINGLE_BORROW,
        ],
    },
];

fn find_lesson(slug: &str) -> Option<&'static Lesson> {
    ALL_LESSONS.iter().find(|lesson| lesson.slug == slug)
}

impl Lesson {
    fn crumb(&self) -> Crumb {
        Crumb {
            name: self.name,
            path: Cow::Owned(format!("lessons/{}", self.slug)),
        }
    }

    /// Picks a random question of one of the lesson's kinds.
    fn random_question(&self) -> Question {
        self.kinds[rand::random_range(0..self.kinds.len())].random_question()
    }

    /// The answer to `x op y`, if the question is of one of the lesson's kinds.
    fn answer(&self, op: Op, x: u8, y: u8) -> Option<u8> {
        self.kinds.iter().find_map(|kind| kind.answer(op, x, y))
    }
}

/// The digits of a number in the order they are typed: ones first, like adding on paper.
fn typing_order(n: u8) -> String {
    n.to_string().chars().rev().collect()
}

/// The tens digit of a number as shown on the page, or nothing for a single digit.
fn tens_digit(n: u8) -> String {
    if n > 9 {
        (n / 10 % 10).to_string()
    } else {
        String::new()
    }
}

/// A Datastar expression for the tens digit of a signal, matching [`tens_digit`].
fn tens_expression(signal: &str) -> String {
    format!("${signal} > 9 ? Math.floor(${signal} / 10) % 10 : ''")
}

/// A Datastar expression for the text of the answer box at `place` (0 for ones,
/// 1 for tens): the digit typed there, or a wrong key being shown in the next box.
fn answer_box_text(place: usize) -> String {
    format!("$answer.length > {place} ? $answer[{place}] : $answer.length == {place} ? $wrong : ''")
}

/// A Datastar expression for whether the answer box at `place` shows a wrong key.
fn answer_box_wrong(place: usize) -> String {
    format!("$answer.length == {place} && $wrong != ''")
}

/// A Datastar expression for whether the answer box at `place` is the one the next
/// digit goes in.
fn answer_box_active(place: usize) -> String {
    format!("$answer.length == {place}")
}

/// Lesson page: asks a question of one of the lesson's kinds and waits for the
/// answer digits to be typed, ones first.
async fn lesson(jar: CookieJar, Path(slug): Path<String>) -> Response {
    let Some(lesson) = find_lesson(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(student) = current_student(&jar) else {
        // One level below the welcome page.
        return Redirect::to("../").into_response();
    };
    let Question { op, x, y } = lesson.random_question();
    let digits = lesson
        .answer(op, x, y)
        .map_or(1, |answer| typing_order(answer).len());
    let signals = json!({
        "op": op,
        "x": x,
        "y": y,
        // How many digits the answer has, which decides how many answer boxes are shown.
        "digits": digits,
        // Number of the current question, counting from 1. It changes with every new
        // question, even when x and y repeat, which restarts the timer.
        "question": 1,
        "askedAt": 0,
        "mistake": false,
        "score": 0,
        "lastAward": "",
        // The correct digits typed so far, in typing order (ones first).
        "answer": "",
        // A wrong key being shown in red in the next answer box, or empty.
        "wrong": "",
        "sending": false,
    });
    // Start timing whenever a new question appears.
    let on_question = "$question; $askedAt = performance.now()";
    // Every key press is sent to the server, except while a request is in flight,
    // which covers the time a correct answer or a wrong key is shown. The URL is relative to this page.
    let on_keydown = format!(
        "$sending || @post('{}/key', {{payload: {{\
        question: $question, op: $op, x: $x, y: $y, answer: $answer, \
        mistake: $mistake, score: $score, \
        elapsed: performance.now() - $askedAt, \
        key: evt.key, code: evt.code, \
        shift: evt.shiftKey, ctrl: evt.ctrlKey, alt: evt.altKey, meta: evt.metaKey, \
        repeat: evt.repeat}}}})",
        lesson.slug
    );
    // One level below the service root.
    let root = "../";
    page(
        Layout {
            root,
            title: lesson.name,
            crumbs: vec![HOME, LESSONS, lesson.crumb()],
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
            }),
            status: Some(html! {
                span."score" {
                    "Score: " span."score-value" data-text="$score" { "0" }
                    " " span."last-award" data-text="$lastAward" {}
                }
            }),
        },
        html! {
            div."card" {
                p."question-number" { "Question " span data-text="$question" { "1" } }
                // Written vertically, like a sum on paper: x, then + and y, a bar, the answer,
                // with the digits lined up in tens and ones columns. The tens column is
                // empty, and takes no space, for single-digit questions.
                div."question" {
                    span."x"."tens" data-text=(tens_expression("x")) { (tens_digit(x)) }
                    span."x"."ones" data-text="$x % 10" { (x % 10) }
                    span."op" data-text=(Op::symbol_expression()) { (op.symbol()) }
                    span."y"."tens" data-text=(tens_expression("y")) { (tens_digit(y)) }
                    span."y"."ones" data-text="$y % 10" { (y % 10) }
                    span."bar" {}
                    span."answer"."tens"
                        style=[(digits < 2).then_some("display: none")]
                        data-show="$digits > 1"
                        data-text=(answer_box_text(1))
                        "data-class:wrong"=(answer_box_wrong(1))
                        "data-class:active"=(answer_box_active(1))
                    {}
                    // The ones digit is typed first, so its box starts out active.
                    span."answer"."ones"."active"
                        data-text=(answer_box_text(0))
                        "data-class:wrong"=(answer_box_wrong(0))
                        "data-class:active"=(answer_box_active(0))
                    {}
                }
            }
        },
    )
    .into_response()
}

/// A key press on a lesson page, along with the question it answers.
#[derive(Deserialize)]
#[allow(dead_code)] // The key details beyond `key` are received but not used yet.
struct State {
    // Question state
    op: Op,
    x: u8,
    y: u8,
    /// Number of the current question, counting from 1.
    question: u32,
    /// The correct digits typed so far, in typing order (ones first).
    answer: String,
    /// Whether a wrong key has been pressed for this question.
    mistake: bool,
    // Score state
    score: u32,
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

/// Checks a key press against the next digit of the answer, typed ones first.
/// A correct digit is added to the answer; once the answer is complete it is shown
/// briefly with the points it earned, then a new question is sent. Any other printable
/// character is shown briefly in red in the next answer box, then cleared, and forfeits
/// the points for the question. Keys that aren't printable characters are ignored.
async fn lesson_key(
    jar: CookieJar,
    Path(slug): Path<String>,
    ReadSignals(state): ReadSignals<State>,
) -> Response {
    let Some(lesson) = find_lesson(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if current_student(&jar).is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(answer) = lesson.answer(state.op, state.x, state.y) else {
        return (StatusCode::BAD_REQUEST, "invalid question").into_response();
    };
    let expected = typing_order(answer);
    let Some(next) = expected
        .strip_prefix(state.answer.as_str())
        .and_then(|rest| rest.chars().next())
    else {
        return (StatusCode::BAD_REQUEST, "invalid answer").into_response();
    };
    if !state.elapsed.is_finite() || state.elapsed < 0.0 {
        return (StatusCode::BAD_REQUEST, "invalid elapsed time").into_response();
    }
    let correct = state.key == next.to_string();
    let printable = is_printable(&state.key);
    Sse::new(async_stream::stream! {
        if correct {
            let typed = format!("{}{next}", state.answer);
            if typed.len() < expected.len() {
                yield Ok::<_, Infallible>(Event::from(PatchSignals::new(
                    json!({ "answer": typed }).to_string(),
                )));
                return;
            }
            let points = if state.mistake { 0 } else { points_for(state.elapsed, expected.len()) };
            yield Ok(Event::from(PatchSignals::new(
                json!({
                    "answer": typed,
                    "score": state.score.saturating_add(points),
                    "lastAward": format!("+{points} ({} ms)", state.elapsed.floor()),
                })
                .to_string(),
            )));
            tokio::time::sleep(SHOW_ANSWER_FOR).await;
            let Question { op, x, y } = lesson.random_question();
            let digits = lesson.answer(op, x, y).map_or(1, |answer| typing_order(answer).len());
            yield Ok(Event::from(PatchSignals::new(
                json!({
                    "op": op,
                    "x": x,
                    "y": y,
                    "digits": digits,
                    "question": state.question.saturating_add(1),
                    "mistake": false,
                    "answer": "",
                })
                .to_string(),
            )));
        } else if printable {
            yield Ok::<_, Infallible>(Event::from(PatchSignals::new(
                json!({ "wrong": state.key, "mistake": true }).to_string(),
            )));
            tokio::time::sleep(SHOW_WRONG_FOR).await;
            yield Ok(Event::from(PatchSignals::new(json!({ "wrong": "" }).to_string())));
        }
    })
    .into_response()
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
fn current_student(jar: &CookieJar) -> Option<&'static Student> {
    jar.get(STUDENT_COOKIE)
        .and_then(|cookie| find_student(cookie.value()))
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
const LESSONS: Crumb = Crumb {
    name: "Lessons",
    path: Cow::Borrowed("lessons"),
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
    student: Option<&'static Student>,
    /// Extra elements for the document head, such as scripts and stylesheets.
    head: Option<Markup>,
    /// Datastar state for the page. It comes before the nav bar so the nav bar
    /// can bind to its signals.
    state: Option<Markup>,
    /// Shown in the middle of the nav bar, such as a lesson's score.
    status: Option<Markup>,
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
                    ol."crumbs" {
                        @for (i, crumb) in layout.crumbs.iter().enumerate() {
                            li {
                                @if i > 0 { span."separator" aria-hidden="true" { ">" } }
                                @if i + 1 == layout.crumbs.len() {
                                    span aria-current="page" { (crumb.name) }
                                } @else {
                                    a href={ (root) (crumb.path) } { (crumb.name) }
                                }
                            }
                        }
                    }
                    div."nav-status" {
                        @if let Some(status) = layout.status { (status) }
                    }
                    div."nav-student" {
                        @if let Some(student) = layout.student { (student_menu(root, student)) }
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

    #[test]
    fn op_signal_matches_serde_name() {
        for op in Op::ALL {
            assert_eq!(serde_json::to_value(op).unwrap(), op.signal());
            assert!(op.signal().is_ascii());
        }
    }

    #[test]
    fn random_questions_are_of_their_lessons_kinds() {
        for lesson in ALL_LESSONS {
            for _ in 0..1000 {
                let Question { op, x, y } = lesson.random_question();
                assert!(
                    lesson.answer(op, x, y).is_some(),
                    "{}: {x} {} {y}",
                    lesson.slug,
                    op.signal()
                );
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
    fn answers_are_typed_ones_first() {
        assert_eq!(typing_order(32), "23");
        assert_eq!(typing_order(7), "7");
    }

    #[test]
    fn time_limits_grow_with_digits() {
        assert_eq!(points_for(240.0, 1), 5);
        assert_eq!(points_for(260.0, 1), 4);
        assert_eq!(points_for(490.0, 2), 5);
        assert_eq!(points_for(510.0, 2), 4);
    }
}
