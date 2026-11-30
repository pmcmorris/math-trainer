use axum::{
    Form, Router,
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::get,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use maud::{DOCTYPE, Markup, html};
use serde::Deserialize;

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

/// Random lesson page. Stub until the lesson exists.
async fn lesson_random(jar: CookieJar) -> Response {
    if current_student(&jar).is_none() {
        // One level below the welcome page.
        return Redirect::to("../").into_response();
    }
    page(
        "Random",
        html! {
            h1 { "Random" }
        },
    )
    .into_response()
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
