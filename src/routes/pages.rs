use askama::Template;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

#[derive(Template)]
#[template(path = "home.html")]
struct HomeTemplate {
    title: &'static str,
}

pub async fn home() -> Response {
    let template = HomeTemplate {
        title: "The Blank Page",
    };
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}
