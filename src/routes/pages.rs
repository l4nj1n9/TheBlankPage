use crate::live::AppState;
use crate::performance_store;
use askama::Template;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};

const HOME_PAST_PAGE_SIZE: i64 = 10;

#[derive(Template)]
#[template(path = "home.html")]
struct HomeTemplate {
    title: &'static str,
    hero: Option<HomeHero>,
    has_future_cancelled: bool,
    recent: Vec<RecentItem>,
    page: i64,
    total_pages: i64,
    has_prev_page: bool,
    prev_page: i64,
    has_next_page: bool,
    next_page: i64,
    total_past: i64,
    agenda: Vec<AgendaMonth>,
    site_tz_label: String,
    public_works: Vec<PublicWorkItem>,
    csrf_token: String,
    show_repo_link: bool,
    subscribed: bool,
}

pub struct HomeHero {
    pub kind: &'static str, // "live" | "upcoming" | "past"
    pub id: String,
    pub title: String,
    pub log_id: String,
    pub when: String,
    pub when_iso: String,
    pub when_label: &'static str,
    pub duration: String,
    pub word_count: usize,
    pub char_count: usize,
    pub char_count_no_ws: usize,
    pub can_replay: bool,
}

struct PublicWorkItem {
    id: String,
    title: String,
}

pub struct RecentItem {
    pub id: String,
    pub title: String,
    pub when: String,
    pub when_iso: String,
    pub duration: String,
    pub word_count: usize,
    pub char_count: usize,
    pub char_count_no_ws: usize,
}

pub struct AgendaMonth {
    pub label: String,
    pub days: Vec<AgendaDay>,
}

pub struct AgendaDay {
    pub date_label: String,
    pub items: Vec<AgendaItem>,
}

pub struct AgendaItem {
    pub id: String,
    pub title: String,
    pub time_label: String,
    pub when_iso: String,
    pub is_cancelled: bool,
    pub is_late: bool,
}

fn parse_rfc3339_opt(s: &Option<String>) -> Option<time::OffsetDateTime> {
    s.as_deref().and_then(|v| {
        time::OffsetDateTime::parse(v, &time::format_description::well_known::Rfc3339).ok()
    })
}

fn format_duration_secs(started: &Option<String>, ended: &Option<String>) -> String {
    match (parse_rfc3339_opt(started), parse_rfc3339_opt(ended)) {
        (Some(a), Some(b)) if b >= a => {
            let d = b - a;
            format!("{} min {} s", d.whole_minutes(), d.whole_seconds() % 60)
        }
        _ => String::new(),
    }
}

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// Group agenda performances by month and day in the site's timezone (v1 §5.1).
fn build_agenda_groups(
    perfs: &[crate::performance::Performance],
    tz: &crate::tz::Tz,
    now: time::OffsetDateTime,
) -> Vec<AgendaMonth> {
    use std::collections::BTreeMap;
    let mut months: BTreeMap<(i32, u8), (String, BTreeMap<String, (String, Vec<AgendaItem>)>)> =
        BTreeMap::new();
    let mut undated: Vec<AgendaItem> = Vec::new();

    for p in perfs {
        let parsed = parse_rfc3339_opt(&p.planned_start_at);
        let Some(dt) = parsed else {
            if p.status == crate::performance::PerformanceStatus::Scheduled {
                undated.push(AgendaItem {
                    id: p.id.clone(),
                    title: p.title.clone(),
                    time_label: "Time to be announced".into(),
                    when_iso: String::new(),
                    is_cancelled: false,
                    is_late: false,
                });
            }
            continue;
        };
        let local = tz.to_local(dt);
        let (year, month) = (local.year(), u8::from(local.month()));
        let (utoff, abbr) = tz.offset_and_abbr(dt.unix_timestamp());
        let label = crate::tz::display_offset_label(tz, utoff, &abbr);
        let time_label = format!("{:02}:{:02} {label}", local.hour(), local.minute());
        let date_key = local
            .format(time::macros::format_description!("[year]-[month]-[day]"))
            .unwrap_or_default();
        let date_label = local
            .format(time::macros::format_description!(
                "[weekday repr:short], [day] [month repr:short]"
            ))
            .unwrap_or_else(|_| date_key.clone());
        let month_label = format!(
            "{} {}",
            MONTH_NAMES[(month as usize).saturating_sub(1).min(11)],
            year
        );
        let entry = months
            .entry((year, month))
            .or_insert_with(|| (month_label, BTreeMap::new()));
        let day_entry = entry
            .1
            .entry(date_key)
            .or_insert_with(|| (date_label, Vec::new()));
        day_entry.1.push(AgendaItem {
            id: p.id.clone(),
            title: p.title.clone(),
            time_label,
            when_iso: p.planned_start_at.clone().unwrap_or_default(),
            is_cancelled: p.status == crate::performance::PerformanceStatus::Cancelled,
            is_late: p.status == crate::performance::PerformanceStatus::Scheduled && dt < now,
        });
    }

    let mut out: Vec<AgendaMonth> = months
        .into_values()
        .map(|(label, days)| AgendaMonth {
            label,
            days: days
                .into_values()
                .map(|(date_label, items)| AgendaDay { date_label, items })
                .collect(),
        })
        .collect();
    if !undated.is_empty() {
        out.push(AgendaMonth {
            label: "Date to be announced".into(),
            days: vec![AgendaDay {
                date_label: "Planned date not set".into(),
                items: undated,
            }],
        });
    }
    out
}

#[derive(serde::Deserialize)]
pub struct HomeQuery {
    pub subscribed: Option<String>,
    pub page: Option<String>,
}

pub async fn home(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    query: axum::extract::Query<HomeQuery>,
) -> Response {
    match crate::auth::author_exists(&state.db).await {
        Ok(false) => return axum::response::Redirect::to("/setup").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        Ok(true) => {}
    }
    let now = time::OffsetDateTime::now_utc();
    let (time_format, tz) = crate::datetime::load_display_prefs(&state.db).await;

    // §5.1: at most ONE primary hero, in strict priority order:
    // live public -> next public upcoming -> most recent public past -> no hero.
    let live = performance_store::first_public_active_performance(&state.db)
        .await
        .ok()
        .flatten();
    let next = if live.is_none() {
        performance_store::next_public_scheduled_performance(&state.db, now)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let latest_past = if live.is_none() && next.is_none() {
        performance_store::most_recent_public_completed_performance(&state.db)
            .await
            .ok()
            .flatten()
    } else {
        None
    };
    let hero = if let Some(p) = live {
        Some(HomeHero {
            kind: "live",
            id: p.id,
            title: p.title,
            log_id: p.log_id,
            when: crate::datetime::format_display_tz(
                p.actual_started_at.as_deref().unwrap_or(""),
                &time_format,
                &tz,
            ),
            when_iso: p.actual_started_at.unwrap_or_default(),
            when_label: "Started",
            duration: String::new(),
            word_count: 0,
            char_count: 0,
            char_count_no_ws: 0,
            can_replay: true,
        })
    } else if let Some(p) = next {
        let when_iso = p.planned_start_at.clone().unwrap_or_default();
        Some(HomeHero {
            kind: "upcoming",
            id: p.id,
            title: p.title,
            log_id: p.log_id,
            when: crate::datetime::format_display_tz(&when_iso, &time_format, &tz),
            when_iso,
            when_label: "Planned start",
            duration: p
                .planned_duration_seconds
                .filter(|d| *d > 0)
                .map(|d| format!("{} min {} s", d / 60, d % 60))
                .unwrap_or_default(),
            word_count: 0,
            char_count: 0,
            char_count_no_ws: 0,
            can_replay: false,
        })
    } else {
        latest_past.map(|p| {
            let when_iso = p
                .actual_ended_at
                .clone()
                .or(p.planned_start_at.clone())
                .unwrap_or_default();
            let text = p.final_text.unwrap_or_default();
            let counts = crate::markdown::counts(&text);
            HomeHero {
                kind: "past",
                id: p.id,
                title: p.title,
                log_id: p.log_id,
                when: crate::datetime::format_display_tz(&when_iso, &time_format, &tz),
                when_iso,
                when_label: "Ended",
                duration: format_duration_secs(&p.actual_started_at, &p.actual_ended_at),
                word_count: counts.words,
                char_count: counts.sec_with_spaces,
                char_count_no_ws: counts.sec_without_spaces,
                can_replay: p.replay_public,
            }
        })
    };

    let has_future_cancelled =
        performance_store::has_future_public_cancelled_performance(&state.db, now)
            .await
            .unwrap_or(false);

    // Paginated public past list (10 per page, SQL count excludes private/trashed).
    let total_past = performance_store::count_public_completed_performances(&state.db)
        .await
        .unwrap_or(0)
        .max(0);
    let total_pages = ((total_past + HOME_PAST_PAGE_SIZE - 1) / HOME_PAST_PAGE_SIZE).max(1);
    let requested_page = query
        .page
        .as_deref()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(1);
    let page = requested_page.clamp(1, total_pages);
    let recent_perfs = performance_store::list_public_completed_performances_page(
        &state.db,
        HOME_PAST_PAGE_SIZE,
        (page - 1) * HOME_PAST_PAGE_SIZE,
    )
    .await
    .unwrap_or_default();
    let recent = recent_perfs
        .into_iter()
        .map(|p| {
            let duration = format_duration_secs(&p.actual_started_at, &p.actual_ended_at);
            let when_iso = p
                .actual_ended_at
                .clone()
                .or(p.planned_start_at)
                .unwrap_or_default();
            let when = crate::datetime::format_display_tz(&when_iso, &time_format, &tz);
            let counts = crate::markdown::counts(&p.final_text.unwrap_or_default());
            RecentItem {
                id: p.id,
                title: p.title,
                when,
                when_iso,
                duration,
                word_count: counts.words,
                char_count: counts.sec_with_spaces,
                char_count_no_ws: counts.sec_without_spaces,
            }
        })
        .collect();

    let agenda_perfs = performance_store::list_public_agenda_performances(&state.db, now)
        .await
        .unwrap_or_default();
    let agenda = build_agenda_groups(&agenda_perfs, &tz, now);
    let (utoff, abbr) = tz.offset_and_abbr(now.unix_timestamp());
    let site_tz_label = if tz.name == "UTC" {
        "UTC".to_string()
    } else {
        format!(
            "{} ({})",
            tz.name,
            crate::tz::display_offset_label(&tz, utoff, &abbr)
        )
    };

    let csrf =
        crate::auth::csrf_from_cookie(&headers).unwrap_or_else(crate::auth::generate_csrf_token);
    let template = HomeTemplate {
        title: "The Blank Page",
        hero,
        has_future_cancelled,
        recent,
        page,
        total_pages,
        has_prev_page: page > 1,
        prev_page: (page - 1).max(1),
        has_next_page: page < total_pages,
        next_page: (page + 1).min(total_pages),
        total_past,
        agenda,
        site_tz_label,
        public_works: crate::editorial_store::list_public_works(&state.db)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|w| PublicWorkItem {
                id: w.id,
                title: w.title,
            })
            .collect(),
        csrf_token: csrf.clone(),
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
        subscribed: query.subscribed.as_deref() == Some("1"),
    };
    match template.render() {
        Ok(html) => {
            let mut h = axum::http::HeaderMap::new();
            h.insert(
                axum::http::header::SET_COOKIE,
                crate::auth::csrf_cookie(&csrf, state.config.cookie_secure)
                    .parse()
                    .unwrap(),
            );
            (h, Html(html)).into_response()
        }
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Legacy `/author/editor` route retired (v1 §10): never serves a shared
/// `log_id='live'` scratch editor. Redirects to the currently active live
/// performance screen, or to the author dashboard when nothing is live.
pub async fn author(State(state): State<AppState>, headers: axum::http::HeaderMap) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let target = match performance_store::get_active_performance(&state.db).await {
        Ok(Some(p)) => format!("/author/performances/{}", p.id),
        _ => "/author".to_string(),
    };
    axum::response::Redirect::to(&target).into_response()
}

#[derive(Template)]
#[template(path = "author_dashboard.html")]
struct AuthorDashboardTemplate {
    title: &'static str,
    live_id: String,
    live_title: String,
    live_log_id: String,
    total_count: i64,
    scheduled_count: i64,
    completed_count: i64,
    show_repo_link: bool,
}

pub async fn author_dashboard(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Err(r) = crate::auth::check_auth(&state, &headers).await {
        return r;
    }
    let live = performance_store::get_active_performance(&state.db)
        .await
        .ok()
        .flatten();
    let total_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE status != 'trashed'")
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);
    let scheduled_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE status='scheduled'")
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);
    let completed_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM performances WHERE status='completed'")
            .fetch_one(&state.db)
            .await
            .unwrap_or(0);
    let tpl = AuthorDashboardTemplate {
        title: "Author dashboard",
        live_id: live.as_ref().map(|p| p.id.clone()).unwrap_or_default(),
        live_title: live.as_ref().map(|p| p.title.clone()).unwrap_or_default(),
        live_log_id: live.as_ref().map(|p| p.log_id.clone()).unwrap_or_default(),
        total_count,
        scheduled_count,
        completed_count,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    };
    match tpl.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Template)]
#[template(path = "replay.html")]
struct ReplayTemplate;

#[derive(serde::Deserialize)]
pub struct ReplayPageQuery {
    pub log_id: Option<String>,
}

pub async fn replay(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    axum::extract::Query(q): axum::extract::Query<ReplayPageQuery>,
) -> Response {
    // Server-side enforcement (v1 §5.4, §9.4, active spec §6): a replay deep link
    // stays valid only while the replay remains publicly available. Unknown log
    // ids and private/unpublished replays return 404 to anonymous viewers.
    let mut visit_target: Option<(String, crate::performance::PerformanceStatus)> = None;
    if let Some(log_id) = q.log_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let perf = performance_store::get_performance_by_log_id(&state.db, log_id)
            .await
            .ok()
            .flatten();
        let Some(perf) = perf else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let token = crate::auth::cookie_value(&headers);
        let allowed =
            performance_store::can_view_performance_replay(&state.db, &perf, token.as_deref())
                .await
                .unwrap_or(false);
        if !allowed {
            return StatusCode::NOT_FOUND.into_response();
        }
        visit_target = Some((perf.id.clone(), perf.status));
    }
    let template = ReplayTemplate;
    match template.render() {
        Ok(html) => {
            let mut resp = Html(html).into_response();
            if let Some((perf_id, status)) = visit_target {
                if !super::performances::is_author_request(&state, &headers).await {
                    let kind = match status {
                        crate::performance::PerformanceStatus::Active => {
                            Some(crate::perf_metrics::KIND_LIVE)
                        }
                        crate::performance::PerformanceStatus::Completed => {
                            Some(crate::perf_metrics::KIND_REPLAY)
                        }
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        let token = crate::perf_metrics::ensure_visitor_cookie(
                            &mut resp,
                            &headers,
                            state.config.cookie_secure,
                        );
                        if let Err(err) =
                            crate::perf_metrics::record_visit(&state.db, &perf_id, &token, kind)
                                .await
                        {
                            tracing::debug!(%err, "replay visit record failed");
                        }
                    }
                }
            }
            resp
        }
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Template)]
#[template(path = "privacy.html")]
struct PrivacyTemplate {
    title: &'static str,
    content_html: String,
    show_repo_link: bool,
}

/// Public privacy policy and cookie/legal-basis disclosure (v1 §18).
pub async fn privacy_page(State(state): State<AppState>) -> Response {
    let content_html = crate::markdown::render_html(include_str!("../../docs/PRIVACY.md"));
    let template = PrivacyTemplate {
        title: "Privacy policy",
        content_html,
        show_repo_link: crate::routes::settings::show_repo_link(&state.db).await,
    };
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(err) => {
            tracing::error!(%err, "template render error");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::OffsetDateTime;

    fn mk_perf(
        title: &str,
        status: crate::performance::PerformanceStatus,
        planned: &str,
    ) -> crate::performance::Performance {
        crate::performance::Performance {
            id: uuid::Uuid::new_v4().to_string(),
            title: title.into(),
            description: String::new(),
            status,
            planned_start_at: if planned.is_empty() {
                None
            } else {
                Some(planned.into())
            },
            planned_duration_seconds: Some(1800),
            target_kind: None,
            target_value: None,
            published: true,
            start_at_time: false,
            end_at_scheduled_time: false,
            show_spectator_count: true,
            cancel_message: None,
            actual_started_at: None,
            actual_ended_at: None,
            final_text: None,
            final_text_published: true,
            replay_public: true,
            log_id: format!("log-{title}"),
            created_at: "2027-01-01T00:00:00Z".into(),
            updated_at: "2027-01-01T00:00:00Z".into(),
            trashed_at: None,
            state_before_trash: None,
            visibility: "public".into(),
            text_id: None,
            trashed_by_parent_id: None,
        }
    }

    #[test]
    fn agenda_groups_by_site_timezone_month_and_marks_cancelled() {
        // 2027-02-28 23:30 UTC is 2027-03-01 00:30 CET in Europe/Paris -> March, not February.
        let tz = crate::tz::get("Europe/Paris");
        let now = OffsetDateTime::parse(
            "2027-02-01T00:00:00Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        let perfs = vec![
            mk_perf(
                "Late Feb UTC into March Paris",
                crate::performance::PerformanceStatus::Scheduled,
                "2027-02-28T23:30:00Z",
            ),
            mk_perf(
                "Mid Feb Paris",
                crate::performance::PerformanceStatus::Scheduled,
                "2027-02-10T10:00:00Z",
            ),
            mk_perf(
                "Cancelled in March",
                crate::performance::PerformanceStatus::Cancelled,
                "2027-03-05T15:00:00Z",
            ),
        ];
        let groups = build_agenda_groups(&perfs, &tz, now);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "February 2027");
        assert_eq!(groups[1].label, "March 2027");
        assert_eq!(groups[0].days.len(), 1);
        assert_eq!(groups[0].days[0].items.len(), 1);
        assert_eq!(groups[0].days[0].items[0].title, "Mid Feb Paris");
        assert_eq!(groups[0].days[0].items[0].time_label, "11:00 CET");
        assert_eq!(groups[1].days.len(), 2);
        let first_march = &groups[1].days[0].items[0];
        assert_eq!(first_march.title, "Late Feb UTC into March Paris");
        assert_eq!(first_march.time_label, "00:30 CET");
        assert!(!first_march.is_cancelled);
        let second_march = &groups[1].days[1].items[0];
        assert_eq!(second_march.title, "Cancelled in March");
        assert!(second_march.is_cancelled);
    }
}
