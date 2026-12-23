use crate::core::app::App;
use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, PlatformConfig};
use std::{error::Error, sync::Arc, time::Duration};

pub async fn setMetadata(
    app: &App,
    controls: &mut MediaControls,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(trackID) = app.nowPlaying() {
        let track = app.getTrack(trackID).await?;

        // All the artists in one text: "Artist, Other Artist"
        let artistNames: Vec<&str> = track
            .artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect();
        let artists = artistNames.join(", ");

        // TIDAL gives an ID like ab12-cd34, the link has / instead of -
        let coverURL = track.album.cover.as_ref().map(|cover| {
            format!(
                "https://resources.tidal.com/images/{}/640x640.jpg",
                cover.replace('-', "/")
            )
        });

        controls.set_metadata(MediaMetadata {
            title: Some(&track.title),
            artist: Some(&artists),
            album: Some(&track.album.title),
            cover_url: coverURL.as_deref(),
            duration: Some(Duration::from_secs(track.duration as u64)),
        })?;
    }
    return Ok(());
}

pub fn start(app: Arc<App>) -> Result<MediaControls, Box<dyn Error>> {
    let config = PlatformConfig {
        dbus_name: "rustyplayer",
        display_name: "RustyPlayer",
        hwnd: None,
    };

    let mut controls = MediaControls::new(config)?;
    let runtime = tokio::runtime::Handle::current();

    controls.attach(move |event| {
        let app = app.clone();
        runtime.spawn(async move {
            match event {
                MediaControlEvent::Toggle => app.pause().await,
                MediaControlEvent::Next => {
                    let _ = app.next().await;
                }
                MediaControlEvent::Previous => {
                    let _ = app.prev().await;
                }
                MediaControlEvent::Play => {
                    if app.isPaused() {
                        app.pause().await;
                    }
                }
                MediaControlEvent::Pause => {
                    if !app.isPaused() {
                        app.pause().await;
                    }
                }
                _ => {}
            }
        });
    })?;

    return Ok(controls);
}
