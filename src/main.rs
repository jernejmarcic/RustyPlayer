mod core;
mod gui;
mod tui;

use crate::core::{app, auth, mediaKeys};
use souvlaki::MediaPlayback;
use std::{sync::Arc, time::Duration};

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

    let mut lastSong = None;
    let mut lastPaused = true; // so the first round says "playing"
    let mut failed = 0; // songs in a row that wouldn't play

    loop {
        // The song ended: play the next one. Stops after 3 that won't play, or no internet would empty the queue
        if !app.isFinished() {
            failed = 0;
        } else if app.nowPlaying().is_some() && failed < 3 {
            if let Err(error) = app.next().await {
                eprintln!("Can't play the next song: {error}");
                failed += 1;
            }
        }

        // Another song: tell the desktop its name
        if app.nowPlaying() != lastSong {
            lastSong = app.nowPlaying();
            if let Err(error) = mediaKeys::setMetadata(&app, &mut controls).await {
                eprintln!("Can't show the song on the desktop: {error}");
            }
        }

        // Paused or playing again: tell the desktop
        if app.isPaused() != lastPaused {
            lastPaused = app.isPaused();
            if lastPaused {
                controls.set_playback(MediaPlayback::Paused { progress: None })?;
            } else {
                controls.set_playback(MediaPlayback::Playing { progress: None })?;
            }
        }

        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}
