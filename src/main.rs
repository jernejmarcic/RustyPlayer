mod core;
mod gui;
mod tui;

use crate::core::{app, auth, mediaKeys};
use std::sync::Arc;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // cargo run -- gui
    if std::env::args().nth(1).as_deref() == Some("gui") {
        return gui::run();
    }

    let client = auth::login().await?;
    let app = Arc::new(app::App::new(client)?);
    let mut controls = mediaKeys::start(app.clone())?;

    // Only for trying it out, the TUI replaces this
    let results = app.search("Radiohead Creep").await?;
    let trackIDs = results.tracks.items.iter().map(|track| track.id).collect();
    app.playTracks(trackIDs, 0).await?;
    mediaKeys::setMetadata(&app, &mut controls).await?;
    tokio::time::sleep(std::time::Duration::from_secs(120)).await;

    return Ok(())
}
