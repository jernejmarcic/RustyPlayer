// The window. Everything about TIDAL and playing music is App's job, this only shows it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use image::imageops::FilterType;
use slint::{ComponentHandle, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, StyledText, Timer, TimerMode, VecModel, Weak};
use tidalrs::{Album, Artist, ArtistSummary, Playlist, Track};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::core::app::App;
use crate::core::auth;
use lyrics::{Line, Lyrics, Timing};

mod lyrics;

slint::include_modules!();

const COVERS_IN_MEMORY: usize = 500;
const COVERS_ON_DISK: usize = 3000; // about 100 MB
const SHOW_COVERS_EVERY: Duration = Duration::from_millis(50);
const DOWNLOADS_AT_ONCE: usize = 6;
const REFRESH_EVERY: Duration = Duration::from_millis(200);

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
            seconds: track.duration as i32,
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

// The same cover is a different picture in another size, or with rounder corners (both in screen pixels)
#[derive(Clone, PartialEq, Eq, Hash)]
struct CoverKey {
    urls: SharedString,
    size: u32,
    corner: u32,
}

struct LoadedCover {
    picture: SharedPixelBuffer<Rgba8Pixel>,
    wash: Colour,
    accent: Colour,
}

#[derive(Default)]
struct CoverCache {
    images: HashMap<CoverKey, Image>, // empty while it loads, or if it couldn't
    order: VecDeque<CoverKey>,        // oldest first
    colours: HashMap<SharedString, (Colour, Colour)>,
}

thread_local! {
    // Images can only be used on the window's thread, so the cache lives there
    static COVERS: RefCell<CoverCache> = RefCell::default();
    // Shows the covers that arrived. Drawing once for many covers is much cheaper than once for each
    static SHOW_COVERS: Timer = Timer::default();
}

fn coverDir() -> Option<PathBuf> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?;
    Some(cache.join("rustyplayer/covers"))
}

// Only keeps the newest covers on disk
fn cleanCoverDir() {
    let Some(files) = coverDir().and_then(|dir| std::fs::read_dir(dir).ok()) else { return };
    let mut files: Vec<_> = files.flatten().filter_map(|file| Some((file.metadata().ok()?.modified().ok()?, file.path()))).collect();
    files.sort_unstable_by(|a, b| b.cmp(a));
    for (_, path) in files.iter().skip(COVERS_ON_DISK) {
        let _ = std::fs::remove_file(path);
    }
}

// From the disk, or from TIDAL if it's not there yet. A cover's address never gets another picture.
async fn coverBytes(http: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    let file = coverDir().map(|dir| dir.join(url.trim_start_matches("https://resources.tidal.com/images/").replace('/', "-")));
    if let Some(file) = &file
        && let Ok(bytes) = tokio::fs::read(file).await
    {
        return Some(bytes);
    }
    let answer = http.get(url).send().await.ok().filter(|answer| answer.status().is_success())?;
    let bytes = answer.bytes().await.ok()?.to_vec();
    if let Some(file) = file {
        // Written under another name first, so nobody reads half a picture. Not saving it is fine too
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let unfinished = file.with_extension(format!("{}-{}.part", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        if tokio::fs::write(&unfinished, &bytes).await.is_ok() {
            let _ = tokio::fs::rename(&unfinished, &file).await;
        }
    }
    Some(bytes)
}

// Makes the corners see-through. Much cheaper than letting the window cut them on every drawing
fn roundCorners(picture: &mut image::RgbaImage, corner: u32) {
    let (size, radius) = (picture.width(), corner as f32);
    for y in 0..corner.min(size) {
        for x in 0..corner.min(size) {
            let distance = (radius - x as f32 - 0.5).hypot(radius - y as f32 - 0.5);
            let alpha = ((radius - distance + 0.5).clamp(0.0, 1.0) * 255.0) as u8;
            for (x, y) in [(x, y), (size - 1 - x, y), (x, size - 1 - y), (size - 1 - x, size - 1 - y)] {
                let pixel = picture.get_pixel_mut(x, y);
                pixel.0[3] = pixel.0[3].min(alpha);
            }
        }
    }
}

async fn loadCover(http: reqwest::Client, key: CoverKey) -> Option<LoadedCover> {
    let mut found = None;
    for url in key.urls.split(' ') {
        found = coverBytes(&http, url).await;
        if found.is_some() {
            break;
        }
    }
    let bytes = found?;
    tokio::task::spawn_blocking(move || {
        let picture = image::load_from_memory(&bytes).ok()?;
        let small = picture.resize_exact(32, 32, FilterType::Triangle).to_rgb8();
        let pixels: Vec<Colour> = small.pixels().map(|pixel| pixel.0.map(|part| part as f32 / 255.0)).collect();
        let (wash, accent) = coverColours(&pixels);
        let mut picture = picture.resize_to_fill(key.size, key.size, FilterType::Triangle).into_rgba8();
        roundCorners(&mut picture, key.corner);
        let picture = SharedPixelBuffer::clone_from_slice(picture.as_raw(), picture.width(), picture.height());
        Some(LoadedCover { picture, wash, accent })
    })
    .await
    .ok()?
}

// Gives the cover if it's here, otherwise an empty picture, and starts loading it
fn getCover(key: CoverKey, window: &Weak<AppWindow>, tasks: &Handle, http: &reqwest::Client, downloads: &Arc<Semaphore>) -> Image {
    if key.urls.is_empty() || key.size == 0 {
        return Image::default();
    }
    if let Some(image) = COVERS.with_borrow(|cache| cache.images.get(&key).cloned()) {
        return image;
    }
    COVERS.with_borrow_mut(|cache| {
        cache.images.insert(key.clone(), Image::default());
        cache.order.push_back(key.clone());
        if cache.order.len() > COVERS_IN_MEMORY
            && let Some(oldest) = cache.order.pop_front()
        {
            cache.images.remove(&oldest);
        }
    });
    let (window, http, downloads) = (window.clone(), http.clone(), downloads.clone());
    tasks.spawn(async move {
        let _turn = downloads.acquire().await;
        // A cover that can't be loaded keeps the music note, it's not worth an error message
        let Some(cover) = loadCover(http, key.clone()).await else { return };
        let _ = window.upgrade_in_event_loop(move |window| {
            COVERS.with_borrow_mut(|cache| {
                cache.colours.insert(key.urls.clone(), (cover.wash, cover.accent));
                if let Some(image) = cache.images.get_mut(&key) {
                    *image = Image::from_rgba8(cover.picture);
                }
            });
            if window.get_now().cover == key.urls {
                showColours(&window);
            }
            SHOW_COVERS.with(|timer| {
                if !timer.running() {
                    timer.start(TimerMode::SingleShot, SHOW_COVERS_EVERY, move || {
                        let covers = window.global::<Covers>();
                        covers.set_version(covers.get_version().wrapping_add(1));
                    });
                }
            });
        });
    });
    Image::default()
}

// Colours the window like the playing song's cover, if that has arrived
fn showColours(window: &AppWindow) {
    let colours = COVERS.with_borrow(|cache| cache.colours.get(&window.get_now().cover).copied());
    if let Some((wash, accent)) = colours {
        let theme = window.global::<Theme>();
        theme.set_wash(slintColour(wash));
        theme.set_accent(slintColour(accent));
    }
}

// ---------- Playing ----------

enum Command {
    PlayTracks(Vec<u64>, usize),
    Next,
    Prev,
    Jump(isize), // 0 starts the current song again, 1 is the next one, -1 the one before
    AddToQueue(u64),
}

#[derive(Default)]
struct Status {
    loading: AtomicBool, // the song is on its way from TIDAL
    started: AtomicBool, // the song was given to the player, and its end wasn't noticed yet
}

type Job = Pin<Box<dyn Future<Output = Result<(), String>> + Send>>;

// What a command makes App do. None if there's nothing to load
fn startCommand(app: &Arc<App>, command: Command) -> Option<Job> {
    let playAt = |offset: isize| -> Command {
        let mut songs = app.getPlayed();
        let place = songs.len().saturating_add_signed(offset);
        songs.extend(app.nowPlaying());
        songs.extend(app.getQueue());
        Command::PlayTracks(songs, place)
    };
    let command = match command {
        Command::Prev if app.getPlayed().is_empty() => return None,
        Command::Jump(offset) => playAt(offset),
        Command::AddToQueue(trackID) => {
            let wasEmpty = app.nowPlaying().is_none();
            app.addToQueue(trackID);
            if !wasEmpty {
                return None;
            }
            playAt(0)
        }
        other => other,
    };
    let app = app.clone();
    Some(Box::pin(async move {
        // A new song plays, even if the old one was paused
        if app.isPaused() {
            app.pause().await;
        }
        match command {
            Command::Next => app.next().await,
            Command::Prev => app.prev().await,
            Command::PlayTracks(trackIDs, place) => app.playTracks(trackIDs, place).await,
            Command::Jump(_) | Command::AddToQueue(_) => Ok(()), // became PlayTracks above
        }
        .map_err(|error| error.to_string())
    }))
}

// Does the commands one at a time. A new one drops the song that's still loading, so after many
// quick clicks only the last song plays.
async fn runCommands(app: Arc<App>, status: Arc<Status>, mut commands: UnboundedReceiver<Command>, window: Weak<AppWindow>) {
    let mut current: Option<Job> = None;
    loop {
        tokio::select! {
            // The current job goes first: it changes App's queue before it waits for TIDAL,
            // so its part of the work is done even if the next command drops it
            biased;
            answer = async { current.as_mut().unwrap().await }, if current.is_some() => {
                current = None;
                status.started.store(answer.is_ok() && app.nowPlaying().is_some(), Ordering::Relaxed);
                status.loading.store(false, Ordering::Relaxed);
                if let Err(error) = answer {
                    let song = app.nowPlaying();
                    let _ = window.upgrade_in_event_loop(move |window| {
                        let title = song.map(|trackID| knownSong(trackID).title).unwrap_or_default();
                        window.set_error(format!("Can't play {title}: {error}").into());
                    });
                }
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                if let Some(job) = startCommand(&app, command) {
                    status.started.store(false, Ordering::Relaxed);
                    status.loading.store(true, Ordering::Relaxed);
                    current = Some(job);
                }
            }
        }
    }
}

thread_local! {
    // App's queue only has IDs, so the window remembers the songs it put there
    static KNOWN_SONGS: RefCell<HashMap<u64, Item>> = RefCell::default();
    // Refreshes the window. A timer stops when it's dropped
    static REFRESH: Timer = Timer::default();
}

fn knownSong(trackID: u64) -> Item {
    KNOWN_SONGS.with_borrow(|songs| songs.get(&trackID).cloned()).unwrap_or_else(|| Item {
        kind: Kind::Track,
        id: trackID.to_string().into(),
        title: format!("Song {trackID}").into(),
        ..Default::default()
    })
}

fn rememberSong(item: &Item) -> Option<u64> {
    let trackID = item.id.parse().ok()?;
    KNOWN_SONGS.with_borrow_mut(|songs| songs.insert(trackID, item.clone()));
    Some(trackID)
}

fn queueRows(played: &[u64], now: Option<u64>, upcoming: &[u64]) -> Vec<QueueRow> {
    let heading = |heading: &str| QueueRow { heading: heading.into(), ..Default::default() };
    let song = |trackID: u64, place: i32| QueueRow { item: knownSong(trackID), place, ..Default::default() };
    let mut rows = Vec::new();
    if let Some(trackID) = now {
        rows.extend([heading("Playing now"), song(trackID, 0)]);
    }
    if !upcoming.is_empty() {
        rows.push(heading(&format!("Next up ({})", upcoming.len())));
        rows.extend(upcoming.iter().zip(1..).map(|(trackID, place)| song(*trackID, place)));
    }
    if !played.is_empty() {
        rows.push(heading("Before this"));
        rows.extend(played.iter().rev().zip(1..).map(|(trackID, place)| song(*trackID, -place)));
    }
    rows
}

// ---------- Lyrics ----------

#[derive(Default)]
struct ShownLyrics {
    song: Option<u64>, // whose lyrics are shown or on their way
    lyrics: Option<Arc<Lyrics>>,
    sung: Option<(usize, usize, usize, u8)>, // line, bytes sung, bytes with the letter being sung, how far that one is
}

thread_local! {
    static LYRICS: RefCell<ShownLyrics> = RefCell::default();
}

// Slint's markdown would hide or restyle some of these
fn escaped(text: &str) -> String {
    text.chars().flat_map(|letter| letter.is_ascii_punctuation().then_some('\\').into_iter().chain([letter])).collect()
}

// The words still to come are dimmed. The letter being sung lights up in eight steps
fn sungText(line: &Line, sung: usize, letterEnd: usize, step: u8) -> StyledText {
    let alpha = 0.45 + 0.55 * step as f32 / 8.0;
    let part = |text: &str, alpha: f32| match text {
        "" => String::new(),
        text => format!("<font color=\"#ffffff{:02x}\">{}</font>", (alpha * 255.0) as u8, escaped(text)),
    };
    let (before, letter, after) = (&line.text[..sung], &line.text[sung..letterEnd], &line.text[letterEnd..]);
    let text = format!("**{}{}{}**", part(before, 1.0), part(letter, alpha), part(after, 0.45));
    StyledText::from_markdown(&text).unwrap_or_else(|_| StyledText::from_plain_text(&line.text))
}

fn showLyrics(window: &AppWindow, answer: Result<Option<Arc<Lyrics>>, String>) {
    let (message, detail) = match &answer {
        Ok(_) => ("No lyrics", "Lyrics are not available for this song".to_string()),
        Err(error) => ("Can't get the lyrics", error.clone()),
    };
    window.set_lyricsMessage(message.into());
    window.set_lyricsMessageDetail(detail.into());
    let lyrics = answer.ok().flatten();
    let lines = lyrics.iter().flat_map(|lyrics| &lyrics.lines).map(|line| LyricsLine {
        text: line.text.as_str().into(),
        start: line.start as i64,
        hasWords: !line.words.is_empty(),
    });
    window.set_lyricsCurrent(0);
    window.set_lyricsLines(ModelRc::new(VecModel::from(lines.collect::<Vec<_>>())));
    window.set_lyricsTimed(lyrics.as_ref().is_some_and(|lyrics| lyrics.timing != Timing::None));
    window.set_lyricsCredit(lyrics.as_ref().map(|lyrics| lyrics.credit.as_str().into()).unwrap_or_default());
    LYRICS.with_borrow_mut(|shown| (shown.lyrics, shown.sung) = (lyrics, None));
}

// Shows which line, word, and letter is being sung
fn followLyrics(window: &AppWindow, position: Duration) {
    LYRICS.with_borrow_mut(|shown| {
        let Some(lyrics) = &shown.lyrics else { return };
        let time = position.as_millis() as u64;
        let index = lyrics.lineAt(time);
        let Some(line) = lyrics.lines.get(index) else { return };
        let (sung, letterEnd, share) = line.sungAt(time);
        let now = (index, sung, letterEnd, (share * 8.0) as u8);
        if shown.sung != Some(now) {
            if !line.words.is_empty() {
                window.set_lyricsSung(sungText(line, now.1, now.2, now.3));
            }
            window.set_lyricsCurrent(index as i32);
            shown.sung = Some(now);
        }
    });
}

// ---------- Favourites ----------

#[derive(Default)]
struct LikedItems {
    tracks: Option<HashSet<SharedString>>, // None until TIDAL answered
    albums: Option<HashSet<SharedString>>,
    changing: HashSet<SharedString>, // clicked, and TIDAL hasn't answered yet
}

impl LikedItems {
    fn of(&mut self, kind: Kind) -> Option<&mut HashSet<SharedString>> {
        match kind {
            Kind::Track => self.tracks.as_mut(),
            Kind::Album => self.albums.as_mut(),
            _ => None,
        }
    }
}

thread_local! {
    static LIKED: RefCell<LikedItems> = RefCell::default();
}

fn refreshHearts(window: &AppWindow) {
    let likes = window.global::<Likes>();
    likes.set_version(likes.get_version().wrapping_add(1));
}

// Shows an item as a favourite or not, in the hearts and in the collection
fn showLiked(window: &AppWindow, item: &Item, liked: bool) {
    LIKED.with_borrow_mut(|all| {
        if let Some(ids) = all.of(item.kind) {
            if liked {
                ids.insert(item.id.clone());
            } else {
                ids.remove(&item.id);
            }
        }
    });
    let list = if item.kind == Kind::Track { window.get_myTracks() } else { window.get_myAlbums() };
    let others = list.iter().filter(|other| other.id != item.id);
    let list = ModelRc::new(VecModel::from(liked.then(|| item.clone()).into_iter().chain(others).collect::<Vec<_>>()));
    if item.kind == Kind::Track {
        window.set_myTracks(list);
    } else {
        window.set_myAlbums(list);
    }
    refreshHearts(window);
}

// ---------- Window ----------

// What's needed to ask App for something and show the answer
#[derive(Clone)]
struct Gui {
    app: Arc<App>,
    window: Weak<AppWindow>,
    tasks: Handle,
    commands: UnboundedSender<Command>,
    status: Arc<Status>,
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
        self.load(async move { app.getFavouriteAlbums().await }, |window, list| {
            let ids = list.iter().map(|album| album.id.to_string().into()).collect();
            LIKED.with_borrow_mut(|liked| liked.albums = Some(ids));
            window.set_myAlbums(items(list));
            refreshHearts(&window);
        });
        let app = self.app.clone();
        self.load(async move { app.getFavouriteArtists().await }, |window, list| window.set_myArtists(items(list)));
        let app = self.app.clone();
        self.load(async move { app.getFavouriteTracks().await }, |window, list| {
            let ids = list.iter().map(|track| track.id.to_string().into()).collect();
            LIKED.with_borrow_mut(|liked| liked.tracks = Some(ids));
            window.set_myTracks(items(list));
            refreshHearts(&window);
        });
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

    fn send(&self, command: Command) {
        if let Some(window) = self.window.upgrade() {
            window.set_error(SharedString::new()); // it was about the song before
        }
        let _ = self.commands.send(command); // only fails when the app is closing
    }

    fn playTracks(&self, tracks: ModelRc<Item>, index: i32) {
        let trackIDs: Vec<u64> = tracks.iter().filter_map(|item| rememberSong(&item)).collect();
        self.send(Command::PlayTracks(trackIDs, index as usize));
    }

    fn pause(&self) {
        // A song that couldn't be loaded: try again
        if !self.status.started.load(Ordering::Relaxed) && !self.status.loading.load(Ordering::Relaxed) {
            return self.send(Command::Jump(0));
        }
        let app = self.app.clone();
        self.tasks.spawn(async move { app.pause().await });
    }

    fn seek(&self, place: f32) {
        let Some(window) = self.window.upgrade() else { return };
        self.seekTo(Duration::from_secs_f32(place.clamp(0.0, 1.0) * window.get_now().seconds as f32));
    }

    fn seekTo(&self, position: Duration) {
        // Waits for the download if the song isn't there yet, so not on the window's thread
        let (app, window) = (self.app.clone(), self.window.clone());
        self.tasks.spawn_blocking(move || {
            if let Err(error) = app.seek(position) {
                let error = format!("Can't go there in the song: {error}");
                let _ = window.upgrade_in_event_loop(move |window| window.set_error(error.into()));
            }
        });
    }

    // Gets the lyrics of the song playing now, if the lyrics are open and it isn't done yet
    fn loadLyrics(&self, window: &AppWindow) {
        let song = self.app.nowPlaying().filter(|_| window.get_page() == Page::Lyrics);
        if LYRICS.with_borrow(|shown| shown.song == song || (song.is_none() && shown.lyrics.is_some() && self.app.nowPlaying() == shown.song)) {
            return; // closed lyrics stay, so opening them again is instant
        }
        showLyrics(window, Ok(None));
        LYRICS.with_borrow_mut(|shown| shown.song = song);
        window.set_lyricsMessageDetail(SharedString::new());
        let Some(trackID) = song else { return window.set_lyricsMessage("Nothing is playing".into()) };
        window.set_lyricsMessage("Loading…".into());
        let (app, window) = (self.app.clone(), self.window.clone());
        self.tasks.spawn(async move {
            let answer = lyrics::find(&app.client, trackID).await.map_err(|error| error.to_string());
            let _ = window.upgrade_in_event_loop(move |window| {
                // Another song can be playing by now
                if LYRICS.with_borrow(|shown| shown.song == Some(trackID)) {
                    showLyrics(&window, answer);
                }
            });
        });
    }

    fn toggleLike(&self, item: Item) {
        let (Some(window), Ok(number)) = (self.window.upgrade(), item.id.parse::<u64>()) else { return };
        let Some(liked) = LIKED.with_borrow_mut(|all| Some(!all.of(item.kind)?.contains(&item.id))) else { return };
        LIKED.with_borrow_mut(|all| all.changing.insert(item.id.clone()));
        showLiked(&window, &item, liked);

        let (app, window) = (self.app.clone(), self.window.clone());
        self.tasks.spawn(async move {
            let answer = match (item.kind, liked) {
                (Kind::Track, true) => app.addFavouriteTrack(number).await,
                (Kind::Track, false) => app.removeFavouriteTrack(number).await,
                (_, true) => app.addFavouriteAlbum(number).await,
                (_, false) => app.removeFavouriteAlbum(number).await,
            };
            let _ = window.upgrade_in_event_loop(move |window| {
                LIKED.with_borrow_mut(|all| all.changing.remove(&item.id));
                if let Err(error) = answer {
                    showLiked(&window, &item, !liked); // it didn't work, so show it as it was
                    window.set_error(format!("Can't change your favourites: {error}").into());
                }
                refreshHearts(&window);
            });
        });
    }

    // Runs a few times a second: shows what App is doing, and starts the next song when one ends
    fn refresh(&self, shown: &mut (Vec<u64>, Option<u64>, Vec<u64>)) {
        let Some(window) = self.window.upgrade() else { return };
        let loading = self.status.loading.load(Ordering::Relaxed);
        let started = self.status.started.load(Ordering::Relaxed);
        if started && !loading && self.app.isFinished() {
            self.status.started.store(false, Ordering::Relaxed);
            self.send(Command::Next);
        }

        let queue = (self.app.getPlayed(), self.app.nowPlaying(), self.app.getQueue());
        if queue != *shown {
            window.set_queue(ModelRc::new(VecModel::from(queueRows(&queue.0, queue.1, &queue.2))));
            window.set_now(queue.1.map(knownSong).unwrap_or_default());
            showColours(&window);
            *shown = queue;
        }

        self.loadLyrics(&window);

        let position = if started { self.app.position() } else { Duration::ZERO };
        window.set_songLoading(loading);
        window.set_playing((started || loading) && !self.app.isPaused());
        window.set_positionText(time(position.as_secs() as u32).into());
        // Whole seconds, like the text: anything finer draws the window again without a visible change
        window.set_progress(position.as_secs() as f32 / window.get_now().seconds.max(1) as f32);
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
pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let window = AppWindow::new()?;
    slint::set_xdg_app_id("rustyplayer")?; // the name the desktop knows the window by
    if auth::isLoggedIn() {
        match auth::getOldAuth().and_then(App::new) {
            Ok(app) => start(&window, app),
            Err(error) => window.set_loginError(error.to_string().into()),
        }
    }

    let (weak, tasks) = (window.as_weak(), Handle::current());
    window.on_login(move || {
        let Some(window) = weak.upgrade() else { return };
        window.set_loginRunning(true);
        window.set_loginError(SharedString::new());
        let weak = weak.clone();
        tasks.spawn(async move {
            let answer = login(weak.clone()).await;
            let _ = weak.upgrade_in_event_loop(move |window| {
                window.set_loginRunning(false);
                window.set_loginLink(SharedString::new());
                match answer.and_then(|client| App::new(client).map_err(|error| error.to_string())) {
                    Ok(app) => start(&window, app),
                    Err(error) => window.set_loginError(error.into()),
                }
            });
        });
    });
    window.on_openLink(|link| openLink(&link));

    window.run()?;
    Ok(())
}

// Shows the link and the code, opens the browser, and waits until the login is approved
async fn login(window: Weak<AppWindow>) -> Result<tidalrs::TidalClient, String> {
    let (client, deviceAuth) = auth::startLogin().await.map_err(|error| error.to_string())?;
    let (link, code) = (deviceAuth.url.clone(), deviceAuth.user_code.clone());
    let _ = window.upgrade_in_event_loop(move |window| {
        openLink(&link);
        window.set_loginLink(link.into());
        window.set_loginCode(code.into());
    });
    auth::finishLogin(&client, &deviceAuth).await.map_err(|error| error.to_string())?;
    Ok(client)
}

fn openLink(link: &str) {
    // If there's no browser, the link is still on the screen
    let _ = std::process::Command::new("xdg-open").arg(link).spawn();
}

// Connects the window to App and loads the library
fn start(window: &AppWindow, app: App) {
    let (commands, received) = unbounded_channel();
    let gui = Gui {
        app: Arc::new(app),
        window: window.as_weak(),
        tasks: Handle::current(),
        commands,
        status: Arc::default(),
    };
    gui.tasks.spawn(runCommands(gui.app.clone(), gui.status.clone(), received, gui.window.clone()));

    let http = reqwest::Client::new();
    let downloads = Arc::new(Semaphore::new(DOWNLOADS_AT_ONCE));
    let coverGui = gui.clone();
    gui.tasks.spawn_blocking(|| {
        if let Some(dir) = coverDir() {
            let _ = std::fs::create_dir_all(dir);
        }
        cleanCoverDir();
    });
    window.global::<Covers>().on_get(move |urls, size, corner, _version| getCover(CoverKey { urls, size: size.max(0) as u32, corner: corner.max(0) as u32 }, &coverGui.window, &coverGui.tasks, &http, &downloads));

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
    window.on_play(move |tracks, index| playGui.playTracks(tracks, index));
    let queueGui = gui.clone();
    window.on_addToQueue(move |item| {
        if let Some(trackID) = rememberSong(&item) {
            queueGui.send(Command::AddToQueue(trackID));
        }
    });
    let jumpGui = gui.clone();
    window.on_jumpTo(move |place| jumpGui.send(Command::Jump(place as isize)));
    let nextGui = gui.clone();
    window.on_next(move || nextGui.send(Command::Next));
    let prevGui = gui.clone();
    window.on_prev(move || prevGui.send(Command::Prev));
    let pauseGui = gui.clone();
    window.on_pause(move || pauseGui.pause());
    let seekGui = gui.clone();
    window.on_seek(move |place| seekGui.seek(place));
    let seekGui = gui.clone();
    window.on_seekTo(move |start| seekGui.seekTo(Duration::from_millis(start.max(0) as u64)));
    let followGui = gui.clone();
    window.on_followLyrics(move || {
        if let Some(window) = followGui.window.upgrade()
            && followGui.status.started.load(Ordering::Relaxed)
        {
            followLyrics(&window, followGui.app.position());
        }
    });
    let volumeApp = gui.app.clone();
    window.on_changeVolume(move |volume| volumeApp.setVolume(volume));

    let likes = window.global::<Likes>();
    likes.on_has(|kind, id, _version| LIKED.with_borrow_mut(|all| all.of(kind).is_some_and(|ids| ids.contains(&id))));
    likes.on_canChange(|kind, id, _version| LIKED.with_borrow_mut(|all| !id.is_empty() && !all.changing.contains(&id) && all.of(kind).is_some()));
    let likeGui = gui.clone();
    likes.on_toggle(move |item| likeGui.toggleLike(item));

    let refreshGui = gui.clone();
    let mut shown = Default::default();
    REFRESH.with(|timer| timer.start(TimerMode::Repeated, REFRESH_EVERY, move || refreshGui.refresh(&mut shown)));

    window.set_loggedIn(true);
    gui.loadLibrary();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cornersAreSeeThrough() {
        let alphas = |corner| {
            let mut picture = image::RgbaImage::from_pixel(20, 20, image::Rgba([255; 4]));
            roundCorners(&mut picture, corner);
            [(0, 0), (19, 0), (0, 19), (19, 19), (10, 0), (10, 10)].map(|(x, y)| picture.get_pixel(x, y).0[3])
        };
        assert_eq!(alphas(5), [0, 0, 0, 0, 255, 255]);
        assert_eq!(alphas(0), [255; 6]);
        let circle = alphas(10);
        assert_eq!((circle[0], circle[3], circle[5]), (0, 0, 255));
    }

    #[test]
    fn times() {
        assert_eq!(time(65), "1:05");
        assert_eq!(time(3661), "1:01:01");
        assert_eq!(count(1, "track"), "1 track");
        assert_eq!(count(2, "track"), "2 tracks");
    }

    #[test]
    fn lyricsAreNotMarkdown() {
        let text = "1. *Tin* <b>robots</b> [hum](a) & \\ `x` _y_ #z";
        assert_eq!(StyledText::from_markdown(&escaped(text)).unwrap(), StyledText::from_plain_text(text));
        let line = Line { start: 0, text: "(ooh) kettle!".into(), words: Vec::new() };
        for sung in 0..line.text.len() {
            assert_ne!(sungText(&line, sung, sung + 1, 3), StyledText::from_plain_text(&line.text));
        }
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
