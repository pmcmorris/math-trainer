use std::convert::Infallible;
use std::time::Duration;

use axum::{
    Form, Router,
    http::{StatusCode, header},
    response::{IntoResponse, Redirect, Response, Sse, sse::Event},
    routing::{get, post},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use datastar::{axum::ReadSignals, prelude::PatchSignals};
use maud::{DOCTYPE, Markup, PreEscaped, html};
use serde::Deserialize;
use serde_json::json;

/// Name of the cookie that identifies the current student.
const STUDENT_COOKIE: &str = "student-id";

/// A student that can be selected on the welcome page.
struct Student {
    id: &'static str,
    name: &'static str,
}

/// The students available for selection. Only the guest student is supported for now.
const STUDENTS: &[Student] = &[Student {
    id: "guest",
    name: "Guest",
}];

fn find_student(id: &str) -> Option<&'static Student> {
    STUDENTS.iter().find(|student| student.id == id)
}

/// Builds the service router.
pub fn router() -> Router {
    Router::new()
        .route("/", get(welcome).post(select_student))
        .route("/lessons", get(lessons))
        .route("/lessons/random", get(lesson_random))
        .route("/lessons/random/key", post(lesson_random_key))
        .route("/assets/datastar.js", get(datastar_js))
}

/// The bundled Datastar client.
async fn datastar_js() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/javascript")],
        include_str!("../../../assets/datastar.js"),
    )
}

/// Welcome page listing the students to choose from.
async fn welcome() -> Markup {
    page(
        "Math Trainer",
        html! {
            h1 { "Welcome to Math Trainer" }
            p { "Who is practicing today?" }
            form method="post" action="./" {
                ul {
                    @for student in STUDENTS {
                        li {
                            button type="submit" name="student" value=(student.id) { (student.name) }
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

/// Records the selected student in a cookie and sends them to the lessons page.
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
    (jar.add(cookie), Redirect::to("lessons")).into_response()
}

/// Lessons landing page. Stub until lessons exist.
async fn lessons(jar: CookieJar) -> Response {
    let Some(student) = current_student(&jar) else {
        return Redirect::to("./").into_response();
    };
    page(
        "Lessons",
        html! {
            p { "student-id: \"" (student.id) "\"" }
            ul {
                // Relative to the lessons page, which has no trailing slash.
                li { a href="lessons/random" { "Random" } }
            }
        },
    )
    .into_response()
}

/// How long a correct answer stays on screen before the next question.
const SHOW_ANSWER_FOR: Duration = Duration::from_millis(500);

/// How long a wrong key stays on screen, in red, before the box is cleared.
const SHOW_WRONG_FOR: Duration = Duration::from_millis(100);

/// Picks a random addition question `x + y` where x, y and the sum are all single digits.
fn random_question() -> (u8, u8) {
    loop {
        let x = rand::random_range(0..=9);
        let y = rand::random_range(0..=9);
        if x + y <= 9 {
            return (x, y);
        }
    }
}

/// Random lesson page: asks an addition question and waits for the answer digit to be typed.
async fn lesson_random(jar: CookieJar) -> Response {
    if current_student(&jar).is_none() {
        // One level below the welcome page.
        return Redirect::to("../").into_response();
    }
    let (x, y) = random_question();
    let signals = json!({ "x": x, "y": y, "answer": "", "wrong": false, "sending": false });
    // Every key press is sent to the server, except while a request is in flight,
    // which covers the time a correct answer or a wrong key is shown. The URL is relative to this page.
    let on_keydown = "$sending || @post('random/key', {payload: {\
        x: $x, y: $y, key: evt.key, code: evt.code, \
        shift: evt.shiftKey, ctrl: evt.ctrlKey, alt: evt.altKey, meta: evt.metaKey, \
        repeat: evt.repeat}})";
    page(
        "Random",
        html! {
            // One level below the service root.
            script type="module" src="../assets/datastar.js" {}
            style { (PreEscaped(QUESTION_CSS)) }
            h1 { "Random" }
            div."question"
                data-signals=(signals.to_string())
                "data-indicator:sending"
                "data-on:keydown__window"=(on_keydown)
            {
                span data-text="$x" { (x) }
                " + "
                span data-text="$y" { (y) }
                " = "
                span."answer" data-text="$answer" "data-class:wrong"="$wrong" {}
            }
        },
    )
    .into_response()
}

const QUESTION_CSS: &str = "
.question { font-size: 3rem; font-family: monospace; }
.answer {
    display: inline-block;
    width: 1.2em;
    height: 1.2em;
    border: 2px solid currentColor;
    text-align: center;
    vertical-align: middle;
    line-height: 1.2em;
}
.answer.wrong { color: red; }
";

/// A key press on the random lesson page, along with the question it answers.
#[derive(Deserialize)]
#[allow(dead_code)] // The key details beyond `key` are received but not used yet.
struct State {
    // Question state
    x: u8,
    y: u8,
    // Key press state
    key: String,
    code: String,
    shift: bool,
    ctrl: bool,
    alt: bool,
    meta: bool,
    repeat: bool,
}

/// Checks a key press. A correct digit is shown briefly, then a new question is sent.
/// Any other printable character is shown briefly in red, then cleared.
/// Keys that aren't printable characters are ignored.
async fn lesson_random_key(jar: CookieJar, ReadSignals(state): ReadSignals<State>) -> Response {
    if current_student(&jar).is_none() {
        return StatusCode::FORBIDDEN.into_response();
    }
    if state.x > 9 || state.y > 9 || state.x + state.y > 9 {
        return (StatusCode::BAD_REQUEST, "invalid question").into_response();
    }
    let correct = state.key == (state.x + state.y).to_string();
    let printable = is_printable(&state.key);
    Sse::new(async_stream::stream! {
        if correct {
            yield Ok::<_, Infallible>(Event::from(PatchSignals::new(
                json!({ "answer": state.key }).to_string(),
            )));
            tokio::time::sleep(SHOW_ANSWER_FOR).await;
            let (x, y) = random_question();
            yield Ok(Event::from(PatchSignals::new(
                json!({ "x": x, "y": y, "answer": "" }).to_string(),
            )));
        } else if printable {
            yield Ok(Event::from(PatchSignals::new(
                json!({ "answer": state.key, "wrong": true }).to_string(),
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

fn page(title: &str, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                title { (title) }
            }
            body { (body) }
        }
    }
}
