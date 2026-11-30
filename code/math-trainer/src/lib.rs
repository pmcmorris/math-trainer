use std::borrow::Cow;
use std::convert::Infallible;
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
            ul."choices" {
                @for lesson in ALL_LESSONS {
                    // Relative to the lessons page, which has no trailing slash.
                    li { a."button" href={ "lessons/" (lesson.slug) } { (lesson.name) } }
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

/// Points for a correct answer with no mistakes, by how long it took in milliseconds.
fn points_for(elapsed_ms: f64) -> u32 {
    match elapsed_ms {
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

    /// The answer to `x op y`, if it is a single digit.
    fn answer(self, x: u8, y: u8) -> Option<u8> {
        let answer = match self {
            Op::Add => x.checked_add(y)?,
            Op::Subtract => x.checked_sub(y)?,
        };
        (answer <= 9).then_some(answer)
    }
}

/// A question `x op y` where x, y and the answer are all single digits.
#[derive(Clone, Copy)]
struct Question {
    op: Op,
    x: u8,
    y: u8,
}

/// A lesson: a series of questions of the kinds it allows.
struct Lesson {
    /// The lesson's URL segment, under `lessons/`.
    slug: &'static str,
    name: &'static str,
    /// The kinds of question the lesson asks; each question picks one with equal chance.
    ops: &'static [Op],
}

/// The lessons, in the order they are listed.
const ALL_LESSONS: &[Lesson] = &[
    Lesson {
        slug: "add-single-no-carry",
        name: "Addition: single digits, no carrying",
        ops: &[Op::Add],
    },
    Lesson {
        slug: "sub-single-no-neg",
        name: "Subtraction: single digits, no negatives",
        ops: &[Op::Subtract],
    },
    Lesson {
        slug: "random",
        name: "Random",
        ops: &[Op::Add, Op::Subtract],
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
        let op = self.ops[rand::random_range(0..self.ops.len())];
        random_question(op)
    }
}

/// Picks a random question of the given kind.
fn random_question(op: Op) -> Question {
    loop {
        let x = rand::random_range(0..=9);
        let y = rand::random_range(0..=9);
        if op.answer(x, y).is_some() {
            return Question { op, x, y };
        }
    }
}

/// Lesson page: asks a question of one of the lesson's kinds and waits for the
/// answer digit to be typed.
async fn lesson(jar: CookieJar, Path(slug): Path<String>) -> Response {
    let Some(lesson) = find_lesson(&slug) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(student) = current_student(&jar) else {
        // One level below the welcome page.
        return Redirect::to("../").into_response();
    };
    let Question { op, x, y } = lesson.random_question();
    let signals = json!({
        "op": op,
        "x": x,
        "y": y,
        // Number of the current question, counting from 1. It changes with every new
        // question, even when x and y repeat, which restarts the timer.
        "question": 1,
        "askedAt": 0,
        "mistake": false,
        "score": 0,
        "lastAward": "",
        "answer": "",
        "wrong": false,
        "sending": false,
    });
    // Start timing whenever a new question appears.
    let on_question = "$question; $askedAt = performance.now()";
    // Every key press is sent to the server, except while a request is in flight,
    // which covers the time a correct answer or a wrong key is shown. The URL is relative to this page.
    let on_keydown = format!(
        "$sending || @post('{}/key', {{payload: {{\
        question: $question, op: $op, x: $x, y: $y, mistake: $mistake, score: $score, \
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
                // Written vertically, like a sum on paper: x, then + and y, a bar, the answer.
                div."question" {
                    span {}
                    span data-text="$x" { (x) }
                    span data-text=(Op::symbol_expression()) { (op.symbol()) }
                    span data-text="$y" { (y) }
                    span."bar" {}
                    span {}
                    span."answer" data-text="$answer" "data-class:wrong"="$wrong" {}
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

/// Checks a key press. A correct digit is shown briefly with the points it earned,
/// then a new question is sent. Any other printable character is shown briefly in red,
/// then cleared, and forfeits the points for the question.
/// Keys that aren't printable characters are ignored.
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
    if !lesson.ops.contains(&state.op) || state.x > 9 || state.y > 9 {
        return (StatusCode::BAD_REQUEST, "invalid question").into_response();
    }
    let Some(answer) = state.op.answer(state.x, state.y) else {
        return (StatusCode::BAD_REQUEST, "invalid question").into_response();
    };
    if !state.elapsed.is_finite() || state.elapsed < 0.0 {
        return (StatusCode::BAD_REQUEST, "invalid elapsed time").into_response();
    }
    let correct = state.key == answer.to_string();
    let printable = is_printable(&state.key);
    Sse::new(async_stream::stream! {
        if correct {
            let points = if state.mistake { 0 } else { points_for(state.elapsed) };
            yield Ok::<_, Infallible>(Event::from(PatchSignals::new(
                json!({
                    "answer": state.key,
                    "score": state.score.saturating_add(points),
                    "lastAward": format!("+{points} ({} ms)", state.elapsed.floor()),
                })
                .to_string(),
            )));
            tokio::time::sleep(SHOW_ANSWER_FOR).await;
            let Question { op, x, y } = lesson.random_question();
            yield Ok(Event::from(PatchSignals::new(
                json!({
                    "op": op,
                    "x": x,
                    "y": y,
                    "question": state.question.saturating_add(1),
                    "mistake": false,
                    "answer": "",
                })
                .to_string(),
            )));
        } else if printable {
            yield Ok(Event::from(PatchSignals::new(
                json!({ "answer": state.key, "wrong": true, "mistake": true }).to_string(),
            )));
            tokio::time::sleep(SHOW_WRONG_FOR).await;
            yield Ok(Event::from(PatchSignals::new(
                json!({ "answer": "", "wrong": false }).to_string(),
            )));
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
}
