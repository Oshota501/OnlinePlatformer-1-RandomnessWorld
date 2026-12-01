use std::{env, net::Ipv4Addr, path::PathBuf};

use axum::{Router, extract::State, http::StatusCode, routing::get};
use tokio::{fs, net::TcpListener};
use tower_http::services::ServeDir;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = env::var("PORT")
        .unwrap_or_else(|_| "3000".into())
        .parse::<u16>()?;
    let static_dir = PathBuf::from("client/dist");
    let app = Router::new()
        .route("/healthz", get(health))
        .fallback_service(ServeDir::new(&static_dir))
        .with_state(static_dir.join("index.html"));
    let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    println!("Listening on {}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health(State(index): State<PathBuf>) -> StatusCode {
    if fs::metadata(index).await.is_ok_and(|metadata| metadata.is_file()) {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}
