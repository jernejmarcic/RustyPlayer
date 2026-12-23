// The window. Everything about TIDAL and playing music is App's job, this only shows it.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::rc::Rc;
use std::sync::Arc;

use image::imageops::FilterType;
use slint::{ComponentHandle, Image, ModelRc, Rgb8Pixel, SharedPixelBuffer, SharedString, VecModel, Weak};
use tidalrs::{Album, Artist, ArtistSummary, Playlist, Track};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

use crate::app::App;

slint::include_modules!();

const COVERS_IN_MEMORY: usize = 500;
const DOWNLOADS_AT_ONCE: usize = 6;

// ---------- TIDAL's types to rows and tiles ----------

fn time(seconds: u32) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn count(number: u32, word: &str) -> String {
    format!("{number} {word}{}", if number == 1 { "" } else { "s" })
}

fn coverURL(cover: &Option<String>, size: u16) -> SharedString {
    match cover {
        Some(cover) => format!("https://resources.tidal.com/images/{}/{size}x{size}.jpg", cover.replace('-', "/")).into(),
        None => SharedString::new(),
    }
}

// Some playlists only have a wide picture, even when TIDAL names a square one. So this
// gives both addresses with a space between them, and downloadCover tries them in order.
fn playlistCoverURL(playlist: &Playlist, size: u16, height: u16) -> SharedString {
    let square = coverURL(&playlist.square_image, size);
    let wide = match &playlist.image {
        Some(image) => format!("https://resources.tidal.com/images/{}/{size}x{height}.jpg", image.replace('-', "/")),
        None => String::new(),
    };
    format!("{square} {wide}").trim().into()
}

fn artistNames(artists: &[ArtistSummary]) -> SharedString {
    artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ").into()
}

fn firstArtistID(artists: &[ArtistSummary]) -> SharedString {
    artists.first().map(|artist| artist.id.to_string()).unwrap_or_default().into()
}

fn fullTitle(title: String, version: Option<String>) -> SharedString {
    match version {
        Some(version) if !version.is_empty() => format!("{title} ({version})").into(),
        _ => title.into(),
    }
}

impl From<Track> for Item {
    fn from(track: Track) -> Item {
        Item {
            kind: Kind::Track,
            id: track.id.to_string().into(),
            artist: artistNames(&track.artists),
            artistID: firstArtistID(&track.artists),
            album: track.album.title.into(),
            albumID: track.album.id.to_string().into(),
            duration: time(track.duration).into(),
            explicit: track.explicit,
            cover: coverURL(&track.album.cover, 160),
            title: fullTitle(track.title, track.version),
            ..Default::default()
        }
    }
}

impl From<Album> for Item {
    fn from(album: Album) -> Item {
        let artist = artistNames(&album.artists);
        Item {
            kind: Kind::Album,
            id: album.id.to_string().into(),
            artistID: firstArtistID(&album.artists),
            detail: artist.clone(),
            artist,
            meta: format!("{} ({})", count(album.number_of_tracks, "track"), time(album.duration)).to_uppercase().into(),
            explicit: album.explicit,
            cover: coverURL(&album.cover, 320),
            bigCover: coverURL(&album.cover, 640),
            title: fullTitle(album.title, album.version),
            ..Default::default()
        }
    }
}

impl From<Artist> for Item {
    fn from(artist: Artist) -> Item {
        let picture = artist.picture.or(artist.selected_album_cover_fallback);
        Item {
            kind: Kind::Artist,
            id: artist.id.to_string().into(),
            title: artist.name.into(),
            detail: "Artist".into(),
            meta: "ARTIST".into(),
            cover: coverURL(&picture, 320),
            bigCover: coverURL(&picture, 480),
            ..Default::default()
        }
    }
}

impl From<Playlist> for Item {
    fn from(playlist: Playlist) -> Item {
        let tracks = count(playlist.number_of_tracks, "track");
        Item {
            kind: Kind::Playlist,
            cover: playlistCoverURL(&playlist, 320, 214),
            bigCover: playlistCoverURL(&playlist, 640, 428),
            id: playlist.uuid.into(),
            title: playlist.title.into(),
            meta: format!("{tracks} ({})", time(playlist.duration)).to_uppercase().into(),
            detail: tracks.into(),
            ..Default::default()
        }
    }
}

fn items<T: Into<Item>>(list: Vec<T>) -> ModelRc<Item> {
    ModelRc::new(VecModel::from(list.into_iter().map(Into::into).collect::<Vec<Item>>()))
}

// ---------- Colours from the cover ----------

type Colour = [f32; 3];

fn toHSL([r, g, b]: Colour) -> (f32, f32, f32) {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (lightness, range) = ((max + min) / 2.0, max - min);
    if range == 0.0 {
        return (0.0, 0.0, lightness);
    }
    let hue = if max == r {
        ((g - b) / range).rem_euclid(6.0)
    } else if max == g {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    (hue / 6.0, range / (1.0 - (2.0 * lightness - 1.0).abs()), lightness)
}

fn fromHSL(hue: f32, saturation: f32, lightness: f32) -> Colour {
    let a = saturation * lightness.min(1.0 - lightness);
    [0.0, 8.0, 4.0].map(|n| {
        let k = (n + hue * 12.0) % 12.0;
        lightness - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    })
}

// Same method as cover_colour.py in the High Tide fork. The wash is the hue that covers the most
// of the picture, as dark as the picture is. The accent is its most vivid hue, light enough to read on black.
fn coverColours(pixels: &[Colour]) -> (Colour, Colour) {
    const HUES: usize = 36;
    let mut area = [[0.0f32; 4]; HUES]; // weight, r, g, b
    let mut vivid = [[0.0f32; 4]; HUES];
    let mut brightness = 0.0;
    for &colour in pixels {
        let max = colour.into_iter().fold(0.0, f32::max);
        let min = colour.into_iter().fold(1.0, f32::min);
        let saturation = if max > 0.0 { (max - min) / max } else { 0.0 };
        brightness += max;
        if saturation < 0.18 || max < 0.12 {
            continue; // greys and near-black have no hue
        }
        let hue = (toHSL(colour).0 * HUES as f32) as usize % HUES;
        for (bins, weight) in [(&mut area, max), (&mut vivid, saturation.powi(3) * max)] {
            bins[hue][0] += weight;
            for i in 0..3 {
                bins[hue][i + 1] += colour[i] * weight;
            }
        }
    }
    // The strongest hue together with its two neighbours
    let pick = |bins: &[[f32; 4]; HUES]| {
        (0..HUES)
            .map(|hue| {
                let near = [bins[(hue + HUES - 1) % HUES], bins[hue], bins[(hue + 1) % HUES]];
                std::array::from_fn::<f32, 4, _>(|i| near.iter().map(|bin| bin[i]).sum())
            })
            .max_by(|a, b| a[0].total_cmp(&b[0]))
            .unwrap_or_default()
    };
    let average = brightness / pixels.len().max(1) as f32;
    let [weight, r, g, b] = pick(&area);
    if weight / (pixels.len().max(1) as f32) < 0.02 {
        return ([(average * 0.4).clamp(0.06, 0.28); 3], [0.92; 3]); // a grey cover
    }
    let (hue, saturation, _) = toHSL([r / weight, g / weight, b / weight]);
    let wash = fromHSL(hue, saturation.min(0.85), (average * 0.42).clamp(0.07, 0.32));
    let [weight, r, g, b] = pick(&vivid);
    let (hue, saturation, lightness) = toHSL([r / weight, g / weight, b / weight]);
    (wash, fromHSL(hue, saturation.min(0.9), lightness.clamp(0.62, 0.8)))
}

fn slintColour(colour: Colour) -> slint::Color {
    slint::Color::from_rgb_f32(colour[0], colour[1], colour[2])
}

// ---------- Covers ----------

struct DownloadedCover {
    picture: SharedPixelBuffer<Rgb8Pixel>,
    wash: Colour,
    accent: Colour,
}

struct SavedCover {
    image: Image, // empty while it downloads, or if it couldn't
    colours: Option<(Colour, Colour)>,
}

#[derive(Default)]
struct CoverCache {
    covers: HashMap<SharedString, SavedCover>,
    order: VecDeque<SharedString>, // oldest first
}

thread_local! {
    // Images can only be used on the window's thread, so the cache lives there
    static COVERS: RefCell<CoverCache> = RefCell::default();
}

async fn downloadCover(http: reqwest::Client, urls: String) -> Result<DownloadedCover, Box<dyn std::error::Error + Send + Sync>> {
    let mut found = None;
    for url in urls.split(' ') {
        let answer = http.get(url).send().await?;
        if answer.status().is_success() {
            found = Some(answer.bytes().await?);
            break;
        }
    }
    let bytes = found.ok_or("no cover")?;
    tokio::task::spawn_blocking(move || {
        let picture = image::load_from_memory(&bytes)?;
        let small = picture.resize_exact(32, 32, FilterType::Triangle).to_rgb8();
        let pixels: Vec<Colour> = small.pixels().map(|pixel| pixel.0.map(|part| part as f32 / 255.0)).collect();
        let (wash, accent) = coverColours(&pixels);
        let picture = picture.to_rgb8();
        let picture = SharedPixelBuffer::clone_from_slice(picture.as_raw(), picture.width(), picture.height());
        Ok(DownloadedCover { picture, wash, accent })
    })
    .await?
}

// Gives the cover if it's here, otherwise an empty picture, and starts downloading it
fn getCover(url: SharedString, window: &Weak<AppWindow>, tasks: &Handle, http: &reqwest::Client, downloads: &Arc<Semaphore>) -> Image {
    if url.is_empty() {
        return Image::default();
    }
    let saved = COVERS.with_borrow(|cache| cache.covers.get(&url).map(|cover| cover.image.clone()));
    if let Some(image) = saved {
        return image;
    }
    COVERS.with_borrow_mut(|cache| {
        cache.covers.insert(url.clone(), SavedCover { image: Image::default(), colours: None });
        cache.order.push_back(url.clone());
        if cache.order.len() > COVERS_IN_MEMORY
            && let Some(oldest) = cache.order.pop_front()
        {
            cache.covers.remove(&oldest);
        }
    });
    let (window, http, downloads) = (window.clone(), http.clone(), downloads.clone());
    tasks.spawn(async move {
        let _turn = downloads.acquire().await;
        // A cover that can't be loaded keeps the music note, it's not worth an error message
        let Ok(cover) = downloadCover(http, url.to_string()).await else { return };
        let _ = window.upgrade_in_event_loop(move |window| {
            COVERS.with_borrow_mut(|cache| {
                if let Some(saved) = cache.covers.get_mut(&url) {
                    saved.image = Image::from_rgb8(cover.picture);
                    saved.colours = Some((cover.wash, cover.accent));
                }
            });
            if window.get_now().cover == url {
                showColours(&window);
            }
            let covers = window.global::<Covers>();
            covers.set_version(covers.get_version().wrapping_add(1));
        });
    });
    Image::default()
}

// Colours the window like the playing song's cover, if that has arrived
fn showColours(window: &AppWindow) {
    let colours = COVERS.with_borrow(|cache| cache.covers.get(&window.get_now().cover).and_then(|cover| cover.colours));
    if let Some((wash, accent)) = colours {
        let theme = window.global::<Theme>();
        theme.set_wash(slintColour(wash));
        theme.set_accent(slintColour(accent));
    }
}

// ---------- Window ----------

// What's needed to ask App for something and show the answer
#[derive(Clone)]
struct Gui {
    app: Arc<App>,
    window: Weak<AppWindow>,
    tasks: Handle,
}

impl Gui {
    // Runs `job` in the background, then `show` on the window's thread. Errors go to the red bar.
    fn load<T, Job>(&self, job: Job, show: impl FnOnce(AppWindow, T) + Send + 'static)
    where
        T: Send + 'static,
        Job: Future<Output = Result<T, tidalrs::Error>> + Send + 'static,
    {
        let window = self.window.clone();
        self.tasks.spawn(async move {
            let answer = job.await;
            let _ = window.upgrade_in_event_loop(move |window| match answer {
                Ok(answer) => show(window, answer),
                Err(error) => {
                    window.set_loading(false);
                    window.set_error(error.to_string().into());
                }
            });
        });
    }

    fn loadLibrary(&self) {
        let app = self.app.clone();
        self.load(async move { app.getMyPlaylists().await }, |window, list| window.set_myPlaylists(items(list)));
        let app = self.app.clone();
        self.load(async move { app.getFavouriteAlbums().await }, |window, list| window.set_myAlbums(items(list)));
        let app = self.app.clone();
        self.load(async move { app.getFavouriteArtists().await }, |window, list| window.set_myArtists(items(list)));
        let app = self.app.clone();
        self.load(async move { app.getFavouriteTracks().await }, |window, list| window.set_myTracks(items(list)));
    }

    fn search(&self, text: SharedString) {
        let Some(window) = self.window.upgrade() else { return };
        window.set_searchedFor(text.clone());
        window.set_loading(true);
        let app = self.app.clone();
        let asked = text.clone();
        self.load(async move { app.search(&text).await }, move |window, results| {
            if window.get_searchedFor() != asked {
                return; // something else was searched for in the meantime
            }
            window.set_loading(false);
            window.set_foundTracks(items(results.tracks.items));
            window.set_foundAlbums(items(results.albums.items));
            window.set_foundArtists(items(results.artists.items));
            window.set_foundPlaylists(items(results.playlists.items));
        });
    }

    // Fills the page of an album, playlist, or artist. `item` can be just a kind and an ID.
    fn showDetails(&self, item: Item) {
        let Some(window) = self.window.upgrade() else { return };
        window.set_details(item.clone());
        window.set_detailsTracks(ModelRc::default());
        window.set_detailsAlbums(ModelRc::default());
        window.set_page(Page::Details);
        window.set_loading(true);

        let app = self.app.clone();
        let opened = item.id.clone();
        let isOpen = move |window: &AppWindow| window.get_page() == Page::Details && window.get_details().id == opened;
        let number = item.id.parse::<u64>().unwrap_or_default(); // playlists have text IDs and don't use it
        match item.kind {
            Kind::Track => {}
            Kind::Album => self.load(
                async move { tokio::try_join!(app.getAlbum(number), app.getAlbumTracks(number)) },
                move |window, (album, tracks)| {
                    if isOpen(&window) {
                        window.set_loading(false);
                        window.set_details(album.into());
                        window.set_detailsTracks(items(tracks));
                    }
                },
            ),
            Kind::Artist => self.load(
                async move { tokio::try_join!(app.getArtist(number), app.getArtistAlbums(number, None)) },
                move |window, (artist, albums)| {
                    if isOpen(&window) {
                        window.set_loading(false);
                        window.set_details(artist.into());
                        window.set_detailsAlbums(items(albums));
                    }
                },
            ),
            Kind::Playlist => self.load(async move { app.getPlaylistTracks(&item.id).await }, move |window, tracks| {
                if isOpen(&window) {
                    window.set_loading(false);
                    window.set_detailsTracks(items(tracks));
                }
            }),
        }
    }

    fn play(&self, item: Item) {
        let Some(window) = self.window.upgrade() else { return };
        let Ok(trackID) = item.id.parse::<u64>() else { return };
        // Temporary: App can't say yet what's playing, so show the song that was clicked
        let before = window.get_now();
        window.set_now(item.clone());
        window.set_songLoading(true);
        showColours(&window);
        let (app, window) = (self.app.clone(), self.window.clone());
        self.tasks.spawn(async move {
            let answer = app.play(trackID).await.map_err(|error| error.to_string());
            let _ = window.upgrade_in_event_loop(move |window| {
                if window.get_now().id == item.id {
                    window.set_songLoading(false);
                    if answer.is_err() {
                        window.set_now(before);
                        showColours(&window);
                    }
                }
                if let Err(error) = answer {
                    window.set_error(format!("Can't play {}: {error}", item.title).into());
                }
            });
        });
    }
}

// Where Back goes
#[derive(Clone)]
struct Place {
    page: Page,
    details: Item,
}

fn currentPlace(window: &AppWindow) -> Place {
    Place { page: window.get_page(), details: window.get_details() }
}

// Opens the window and returns when it's closed. Has to run on the main thread, inside tokio.
pub fn run(app: App) -> Result<(), Box<dyn std::error::Error>> {
    let window = AppWindow::new()?;
    let gui = Gui { app: Arc::new(app), window: window.as_weak(), tasks: Handle::current() };

    let http = reqwest::Client::new();
    let downloads = Arc::new(Semaphore::new(DOWNLOADS_AT_ONCE));
    let coverGui = gui.clone();
    window.global::<Covers>().on_get(move |url, _version| getCover(url, &coverGui.window, &coverGui.tasks, &http, &downloads));

    let history: Rc<RefCell<Vec<Place>>> = Rc::default();
    let remember = {
        let (window, history) = (window.as_weak(), history.clone());
        move || {
            if let Some(window) = window.upgrade() {
                history.borrow_mut().push(currentPlace(&window));
                window.set_canGoBack(true);
                window.set_loading(false);
                window.set_error(SharedString::new());
            }
        }
    };

    let openItem = {
        let (gui, remember) = (gui.clone(), remember.clone());
        move |kind: Kind, item: Item| {
            // Clicking the album you're already on does nothing
            let isOpen = gui.window.upgrade().is_some_and(|window| window.get_page() == Page::Details && window.get_details().id == item.id);
            if !item.id.is_empty() && !isOpen {
                remember();
                gui.showDetails(Item { kind, ..item });
            }
        }
    };
    let open = openItem.clone();
    window.on_open(move |item| open(item.kind, item));
    let open = openItem.clone();
    window.on_openAlbum(move |item| open(Kind::Album, Item { id: item.albumID, title: item.album, ..Default::default() }));
    window.on_openArtist(move |item| openItem(Kind::Artist, Item { id: item.artistID, ..Default::default() }));

    let (weak, go) = (window.as_weak(), remember.clone());
    window.on_goTo(move |page| {
        if let Some(window) = weak.upgrade()
            && window.get_page() != page
        {
            go();
            window.set_page(page);
        }
    });
    let backGui = gui.clone();
    window.on_back(move || {
        let Some(window) = backGui.window.upgrade() else { return };
        let Some(place) = history.borrow_mut().pop() else { return };
        window.set_canGoBack(!history.borrow().is_empty());
        window.set_loading(false);
        window.set_error(SharedString::new());
        if place.page == Page::Details {
            backGui.showDetails(place.details);
        } else {
            window.set_page(place.page);
        }
    });

    let searchGui = gui.clone();
    window.on_search(move |text| {
        let text = SharedString::from(text.trim());
        let Some(window) = searchGui.window.upgrade() else { return };
        if !text.is_empty() {
            if window.get_page() != Page::Search {
                remember();
                window.set_page(Page::Search);
            }
            window.set_error(SharedString::new());
            searchGui.search(text);
        }
    });

    let playGui = gui.clone();
    window.on_play(move |item| playGui.play(item));
    let (app, tasks) = (gui.app.clone(), gui.tasks.clone());
    window.on_pause(move || {
        let app = app.clone();
        tasks.spawn(async move { app.pause().await });
    });
    let (app, tasks) = (gui.app.clone(), gui.tasks.clone());
    let weak = window.as_weak();
    window.on_next(move || {
        let app = app.clone();
        let window = weak.clone();
        tasks.spawn(async move {
            if let Err(error) = app.next().await.map_err(|error| error.to_string()) {
                let _ = window.upgrade_in_event_loop(move |window| window.set_error(error.into()));
            }
        });
    });
    let (app, tasks) = (gui.app.clone(), gui.tasks.clone());
    let weak = window.as_weak();
    window.on_prev(move || {
        let app = app.clone();
        let window = weak.clone();
        tasks.spawn(async move {
            if let Err(error) = app.prev().await.map_err(|error| error.to_string()) {
                let _ = window.upgrade_in_event_loop(move |window| window.set_error(error.into()));
            }
        });
    });

    gui.loadLibrary();
    window.run()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(time(65), "1:05");
        assert_eq!(time(3661), "1:01:01");
        assert_eq!(count(1, "track"), "1 track");
        assert_eq!(count(2, "track"), "2 tracks");
    }

    #[test]
    fn coloursFollowTheCover() {
        // Bright red: a strong red wash, and an accent light enough to read on black
        let (wash, accent) = coverColours(&[[0.9, 0.05, 0.05]; 400]);
        assert!(wash[0] > 0.4 && wash[1] < 0.1);
        assert!(toHSL(accent).2 >= 0.61);
        // Mostly black with some red: still red, nearly black
        let mut pixels = vec![[0.0; 3]; 300];
        pixels.extend([[0.8, 0.0, 0.0]; 100]);
        let (wash, _) = coverColours(&pixels);
        assert!(wash[0] > wash[1] && toHSL(wash).2 < 0.15);
        // Grey: a grey wash and a white accent
        let (wash, accent) = coverColours(&[[0.5; 3]; 400]);
        assert!(wash[0] == wash[1] && wash[1] == wash[2] && accent == [0.92; 3]);
        // The biggest area gives the wash, the most vivid patch the accent
        let mut pixels = vec![[0.3, 0.3, 0.6]; 350];
        pixels.extend([[1.0, 0.9, 0.0]; 50]);
        let (wash, accent) = coverColours(&pixels);
        assert!(wash[2] > wash[0] && accent[0] > accent[2]);
    }
}
