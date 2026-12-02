mod api;
mod content;
mod game;
mod physics;
mod protocol;
mod rng;
mod room;
mod stage;

use std::{env, net::Ipv4Addr, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use tokio::net::TcpListener;
use tower_http::services::{ServeDir, ServeFile};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = env::var("PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse::<u16>()?;
    let static_dir = PathBuf::from(env::var("STATIC_DIR").unwrap_or_else(|_| "client/dist".into()));
    let content_dir = PathBuf::from(env::var("CONTENT_DIR").unwrap_or_else(|_| "content".into()));
    // Browsers accept `Secure` cookies on http://localhost, so this is only
    // needed when testing over plain HTTP on another host name.
    let secure_cookies = env::var("INSECURE_COOKIES").is_err();
    // Render and similar proxies put the client address in X-Forwarded-For.
    let trust_forwarded_for =
        env::var("TRUST_FORWARDED_FOR").is_ok_and(|v| v != "0") || env::var("RENDER").is_ok();

    let mut content = content::Content::load_dir(&content_dir).map_err(|error| {
        eprintln!("Content error: {error}");
        error
    })?;
    // Development aid: `STAGE_TEMPLATES=springs,factory` limits runs to those templates.
    if let Ok(list) = env::var("STAGE_TEMPLATES") {
        let wanted: Vec<&str> = list
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        content
            .templates
            .retain(|t| wanted.contains(&t.id.as_str()));
        if content.templates.is_empty() {
            return Err(format!("STAGE_TEMPLATES matched no template: {list}").into());
        }
    }
    println!(
        "Loaded content {} ({} templates)",
        content.version,
        content.templates.len()
    );

    let index = static_dir.join("index.html");
    let state = api::AppState::new(
        Arc::new(content),
        index.clone(),
        secure_cookies,
        trust_forwarded_for,
    );
    {
        let state = state.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(30));
            loop {
                interval.tick().await;
                state.sweep();
            }
        });
    }

    let app = api::router(state)
        .fallback_service(ServeDir::new(&static_dir).fallback(ServeFile::new(index)));
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    println!("Listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
