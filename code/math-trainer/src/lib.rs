use axum::Router;
use maud::{DOCTYPE, Markup, html};

/// Builds the service router, which answers every request with the hello world page.
pub fn router() -> Router {
    Router::new().fallback(hello_world)
}

async fn hello_world() -> Markup {
    page(
        "Math Trainer",
        html! {
            h1 { "Hello, world!" }
        },
    )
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
