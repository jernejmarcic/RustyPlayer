// Lyrics from TIDAL and other sources, with a time per word where a source has it.
// Only returns data, so the GUI and the TUI can both use it.
// Ported from Jernej's High Tide fork (src/lib/lyrics.py, GPL-3.0-or-later).
//
// The sources, in the order they are asked. Each is asked only if it could still give something better:
// 1. TIDAL: a time per line, or plain text
// 2. LRCLIB: a time per word or line, or plain text
// 3. NetEase: a time per word or line
// 4. Kugou: a time per line
// 5. lyrics.ovh: plain text

use base64::Engine;
use regex::Regex;
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tidalrs::{TidalClient, Track};

type Error = Box<dyn std::error::Error + Send + Sync>;
type Found = Result<Option<Lyrics>, Error>; // None: the source doesn't have the song

const SAVED_SONGS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Timing {
    None, // plain text
    Lines,
    Words,
}

// Times are in milliseconds from the start of the song
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub start: u64,
    pub end: u64,
    pub text: String, // with the space after it, because some sources split inside a word
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub start: u64,
    pub text: String,
    pub words: Vec<Word>, // empty if the source has no times for this line's words
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lyrics {
    pub timing: Timing,
    pub lines: Vec<Line>,
    pub credit: String, // where they are from, to show with them
}

impl Lyrics {
    fn new(timing: Timing, mut lines: Vec<Line>, credit: &str) -> Option<Lyrics> {
        // NetEase and Kugou send this one line for songs without words: "pure music, please enjoy"
        lines.retain(|line| !line.text.contains("纯音乐，请欣赏"));
        lines.sort_by_key(|line| line.start); // keeps the order of lines that start together
        (!lines.is_empty()).then(|| Lyrics { timing, lines, credit: credit.to_string() })
    }

    // The line sung at this time. Before the first one it's the first
    pub fn lineAt(&self, time: u64) -> usize {
        self.lines.partition_point(|line| line.start <= time).saturating_sub(1)
    }
}

impl Line {
    fn new(start: u64, text: &str) -> Line {
        Line { start, text: text.trim().to_string(), words: Vec::new() }
    }

    fn fromWords(mut words: Vec<Word>) -> Option<Line> {
        while words.last().is_some_and(|word| word.text.trim().is_empty()) {
            words.pop();
        }
        let last = words.last_mut()?;
        last.text.truncate(last.text.trim_end().len());
        let first = words.first_mut()?;
        first.text = first.text.trim_start().to_string();
        let text = words.iter().map(|word| word.text.as_str()).collect();
        Some(Line { start: words[0].start, text, words })
    }

    // How much of the text is sung at this time: the bytes before the letter being sung,
    // the bytes including it, and how far that letter is (0 to 1)
    pub fn sungAt(&self, time: u64) -> (usize, usize, f32) {
        let index = self.words.partition_point(|word| word.start <= time);
        let Some(word) = index.checked_sub(1).map(|index| &self.words[index]) else { return (0, 0, 0.0) };
        let before: usize = self.words[..index - 1].iter().map(|word| word.text.len()).sum();
        let letters: Vec<char> = word.text.trim_end().chars().collect();
        let share = (time - word.start) as f32 / word.end.saturating_sub(word.start).max(1) as f32;
        let place = share.min(1.0) * letters.len() as f32;
        let Some(letter) = letters.get(place as usize) else {
            let end = before + word.text.len();
            return (end, end, 0.0); // the whole word, with its space
        };
        let sung = before + letters[..place as usize].iter().map(|letter| letter.len_utf8()).sum::<usize>();
        (sung, sung + letter.len_utf8(), place.fract())
    }
}

// ---------- Reading what the sources send ----------

// [01:02.50]Text. A line that is sung more than once can have all its times in front
fn readLRC(text: &str) -> Vec<Line> {
    static TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[(\d+):(\d+(?:\.\d+)?)\]").unwrap());
    let mut lines = Vec::new();
    for mut rest in text.lines().map(str::trim) {
        let mut starts = Vec::new();
        while let Some(found) = TIME.captures(rest) {
            if let (Ok(minutes), Ok(seconds)) = (found[1].parse::<u32>(), found[2].parse::<f64>()) {
                starts.push(((minutes as f64 * 60.0 + seconds) * 1000.0).round() as u64);
            }
            rest = &rest[found[0].len()..];
        }
        lines.extend(starts.into_iter().map(|start| Line::new(start, rest)));
    }
    lines
}

fn readPlain(text: &str) -> Vec<Line> {
    text.lines().filter(|line| !line.trim().is_empty()).map(|line| Line::new(0, line)).collect()
}

// LRCLIB's lyricsfile, a YAML file
fn readLyricsfile(text: &str) -> Result<Vec<Line>, Error> {
    #[derive(Deserialize)]
    struct File {
        lines: Vec<FileLine>,
    }
    #[derive(Deserialize)]
    struct FileLine {
        text: Option<String>,
        start_ms: Option<u64>,
        words: Option<Vec<FileWord>>,
    }
    #[derive(Deserialize)]
    struct FileWord {
        text: String,
        start_ms: u64,
        end_ms: Option<u64>,
    }

    let file: File = serde_saphyr::from_str(text)?;
    let lines = file.lines.into_iter().filter_map(|line| {
        let words = line.words.unwrap_or_default();
        // A word without an end lasts until the next one starts
        let nextStarts: Vec<_> = words.iter().skip(1).map(|word| Some(word.start_ms)).chain([None]).collect();
        let words = words.into_iter().zip(nextStarts).map(|(word, next)| Word {
            start: word.start_ms,
            end: word.end_ms.or(next).unwrap_or(word.start_ms + 500),
            text: word.text,
        });
        Line::fromWords(words.collect()).or_else(|| Some(Line::new(line.start_ms?, &line.text?)))
    });
    Ok(lines.collect())
}

// NetEase's YRC: [lineStart,length](wordStart,length,0)word(wordStart,length,0)word
// Lines that start with { are credits
fn readYRC(text: &str) -> Vec<Line> {
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[\d+,\d+\](.*)$").unwrap());
    static TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\((\d+),(\d+),\d+\)").unwrap());
    let readLine = |line: &str| {
        let line = LINE.captures(line.trim())?.get(1)?.as_str();
        let times: Vec<_> = TIME.captures_iter(line).collect();
        // A word goes on until the next time, because it can have a ( of its own
        let ends = times.iter().skip(1).map(|time| time.get(0).unwrap().start()).chain([line.len()]);
        let words = times.iter().zip(ends).filter_map(|(time, end)| {
            let start: u64 = time[1].parse().ok()?;
            let length: u64 = time[2].parse().ok()?;
            let text = line[time.get(0).unwrap().end()..end].to_string();
            Some(Word { start, end: start.saturating_add(length), text })
        });
        Line::fromWords(words.collect())
    };
    text.lines().filter_map(readLine).collect()
}

// ---------- Is it the same song? ----------

struct Song {
    title: String,
    artists: Vec<String>,
    album: String,
    seconds: f64,
}

impl Song {
    fn new(track: Track) -> Song {
        Song {
            title: track.title,
            artists: track.artists.into_iter().map(|artist| artist.name).collect(),
            album: track.album.title,
            seconds: track.duration as f64,
        }
    }

    fn artist(&self) -> &str {
        self.artists.first().map_or("", String::as_str)
    }

    fn searchText(&self) -> String {
        format!("{} {}", self.title, self.artist())
    }

    // Wrong lyrics are worse than none. The title has to be the same except for a "(feat. ...)",
    // one artist has to be shared, and the length has to be within a few seconds
    fn isAlike(&self, title: &str, artist: &str, seconds: Option<f64>) -> bool {
        static FEATURING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*[(\[]\s*(?:feat|ft|with)\b[^)\]]*[)\]]").unwrap());
        static BETWEEN_ARTISTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[,&、/]|\bfeat\.?\b").unwrap());
        let plainTitle = |title| onlyLetters(&FEATURING.replace_all(title, ""));
        let theirs: Vec<String> = BETWEEN_ARTISTS.split(artist).map(onlyLetters).filter(|name| !name.is_empty()).collect();
        // One name can be inside the other: "Weeknd" and "The Weeknd"
        let sharesArtist = self.artists.iter().map(|name| onlyLetters(name)).filter(|name| !name.is_empty())
            .any(|ours| theirs.iter().any(|name| name.contains(&ours) || ours.contains(name.as_str())));
        plainTitle(title) == plainTitle(&self.title) && sharesArtist && seconds.is_none_or(|seconds| (seconds - self.seconds).abs() <= 4.0)
    }

    // NetEase has many remixes and live versions with the same name, so this one is stricter
    fn isSameOnNetEase(&self, song: &Value) -> bool {
        let sharesArtist = list(&song["ar"]).iter().any(|artist| {
            let name = onlyLetters(string(&artist["name"]));
            !name.is_empty() && self.artists.iter().any(|ours| onlyLetters(ours) == name)
        });
        let seconds = song["dt"].as_f64().unwrap_or(0.0) / 1000.0;
        onlyLetters(string(&song["name"])) == onlyLetters(&self.title) && sharesArtist && (seconds - self.seconds).abs() <= 3.0
    }
}

fn onlyLetters(text: &str) -> String {
    text.to_lowercase().chars().filter(|letter| letter.is_alphanumeric()).collect()
}

// ---------- The sources ----------

fn string(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

// Says nothing about the app or its user. NetEase only answers browsers
static HTTP: LazyLock<Client> = LazyLock::new(|| {
    Client::builder().user_agent("Mozilla/5.0 (X11; Linux x86_64)").timeout(Duration::from_secs(6)).build().unwrap()
});

async fn answer(request: reqwest::RequestBuilder) -> Result<Option<Value>, Error> {
    let response = request.send().await?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    Ok(Some(response.error_for_status()?.json().await?))
}

async fn get(url: &str, query: &[(&str, &str)]) -> Result<Option<Value>, Error> {
    answer(HTTP.get(url).query(query)).await
}

async fn fromTIDAL(client: &TidalClient, trackID: u64) -> Found {
    let login = client.get_authz().ok_or("not logged in")?;
    let url = format!("https://api.tidal.com/v1/tracks/{trackID}/lyrics");
    let country = client.get_country_code();
    let request = HTTP.get(url).query(&[("countryCode", country.as_str()), ("deviceType", "BROWSER")]);
    let Some(body) = answer(request.bearer_auth(&login.access_token)).await? else { return Ok(None) };
    let credit = match string(&body["lyricsProvider"]) {
        "" => "Lyrics from TIDAL".to_string(),
        provider => format!("Lyrics by {provider} via TIDAL"),
    };
    Ok(Lyrics::new(Timing::Lines, readLRC(string(&body["subtitles"])), &credit)
        .or_else(|| Lyrics::new(Timing::None, readPlain(string(&body["lyrics"])), &credit)))
}

fn readLRCLIB(body: &Value) -> Option<Lyrics> {
    let credit = "Lyrics from LRCLIB";
    // If the file can't be read, there are still the times per line
    let withWords = readLyricsfile(string(&body["lyricsfile"])).unwrap_or_default();
    withWords.iter().any(|line| !line.words.is_empty()).then(|| Lyrics::new(Timing::Words, withWords, credit)).flatten()
        .or_else(|| Lyrics::new(Timing::Lines, readLRC(string(&body["syncedLyrics"])), credit))
        .or_else(|| Lyrics::new(Timing::None, readPlain(string(&body["plainLyrics"])), credit))
}

async fn fromLRCLIB(song: &Song) -> Found {
    let names = [("track_name", song.title.as_str()), ("artist_name", song.artist())];
    let seconds = song.seconds.to_string();
    let exact = [names[0], names[1], ("album_name", song.album.as_str()), ("duration", seconds.as_str())];
    if let Some(body) = get("https://lrclib.net/api/get", &exact).await? {
        return Ok(readLRCLIB(&body));
    }
    // That one wants the album and length to be the same too. The search finds more
    let results = get("https://lrclib.net/api/search", &names).await?.unwrap_or_default();
    Ok(list(&results).iter()
        .filter(|body| song.isAlike(string(&body["trackName"]), string(&body["artistName"]), body["duration"].as_f64()))
        .find_map(readLRCLIB))
}

async fn fromNetEase(song: &Song) -> Found {
    let text = song.searchText();
    let results = get("https://music.163.com/api/cloudsearch/pc", &[("s", text.as_str()), ("type", "1"), ("limit", "10")]).await?.unwrap_or_default();
    let found = list(&results["result"]["songs"]).iter().find(|other| song.isSameOnNetEase(other));
    let Some(id) = found.and_then(|other| other["id"].as_u64()) else { return Ok(None) };
    let query = [("id", id.to_string()), ("lv", "1".to_string()), ("yv", "1".to_string())];
    let body = answer(HTTP.get("https://music.163.com/api/song/lyric/v1").query(&query)).await?.unwrap_or_default();
    let credit = "Lyrics from NetEase Cloud Music";
    Ok(Lyrics::new(Timing::Words, readYRC(string(&body["yrc"]["lyric"])), credit)
        .or_else(|| Lyrics::new(Timing::Lines, readLRC(string(&body["lrc"]["lyric"])), credit)))
}

fn readKugou(content: &str) -> Option<Lyrics> {
    let text = base64::engine::general_purpose::STANDARD.decode(content).ok()?;
    let mut lines = readLRC(String::from_utf8_lossy(&text).trim_start_matches('\u{feff}'));
    // It puts the title first ("Title - Artist"), and the writers with a wide colon
    if lines.first().is_some_and(|line| line.text.contains(" - ")) {
        lines.remove(0);
    }
    lines.retain(|line| !line.text.contains('：'));
    Lyrics::new(Timing::Lines, lines, "Lyrics from Kugou")
}

async fn fromKugou(song: &Song) -> Found {
    let query = [("format", "json"), ("keyword", &song.searchText()), ("page", "1"), ("pagesize", "8")];
    let mut url = Url::parse_with_params("https://mobileservice.kugou.com/api/v3/search/song", query)?;
    let query = url.query().unwrap_or("").replace('+', "%20"); // it reads a + as a plus
    url.set_query(Some(&query));
    let results = answer(HTTP.get(url)).await?.unwrap_or_default();
    for other in list(&results["data"]["info"]) {
        let seconds = other["duration"].as_f64();
        if !song.isAlike(string(&other["songname"]), string(&other["singername"]), seconds) {
            continue;
        }
        let length = ((seconds.unwrap_or(song.seconds) * 1000.0) as u64).to_string();
        let query = [("ver", "1"), ("man", "yes"), ("client", "pc"), ("keyword", ""), ("duration", &length), ("hash", string(&other["hash"]))];
        let found = get("https://lyrics.kugou.com/search", &query).await?.unwrap_or_default();
        for candidate in list(&found["candidates"]) {
            if (candidate["duration"].as_f64().unwrap_or(0.0) / 1000.0 - song.seconds).abs() > 4.0 {
                continue;
            }
            let id = candidate["id"].to_string().replace('"', ""); // text or a number
            let query = [("ver", "1"), ("client", "pc"), ("fmt", "lrc"), ("charset", "utf8"), ("id", &id), ("accesskey", string(&candidate["accesskey"]))];
            let body = get("https://lyrics.kugou.com/download", &query).await?.unwrap_or_default();
            if let Some(lyrics) = readKugou(string(&body["content"])) {
                return Ok(Some(lyrics));
            }
        }
    }
    Ok(None)
}

// Finds a song by its exact artist and title
async fn fromLyricsOvh(song: &Song) -> Found {
    let mut url = Url::parse("https://api.lyrics.ovh/v1")?;
    url.path_segments_mut().map_err(|()| "not a web address")?.push(song.artist()).push(&song.title);
    let body = answer(HTTP.get(url)).await?.unwrap_or_default();
    let mut lines = readPlain(string(&body["lyrics"]));
    if lines.first().is_some_and(|line| line.text.starts_with("Paroles de la chanson")) {
        lines.remove(0);
    }
    Ok(Lyrics::new(Timing::None, lines, "Lyrics from lyrics.ovh"))
}

// ---------- All together ----------

// The best lyrics for a song. None if no source has them, an error if no source could be reached
pub async fn find(client: &TidalClient, trackID: u64) -> Result<Option<Arc<Lyrics>>, Error> {
    static SAVED: Mutex<VecDeque<(u64, Arc<Lyrics>)>> = Mutex::new(VecDeque::new());
    if let Some((_, lyrics)) = SAVED.lock().unwrap().iter().find(|(savedID, _)| *savedID == trackID) {
        return Ok(Some(lyrics.clone()));
    }

    // Also makes tidalrs renew the login if it's too old, which fromTIDAL can't do
    let song = Song::new(client.track(trackID).await?);
    let mut best: Option<Lyrics> = None;
    let mut errors = Vec::new();
    let mut compare = |found: Found| {
        match found {
            Ok(Some(lyrics)) if best.as_ref().is_none_or(|best| lyrics.timing > best.timing) => best = Some(lyrics),
            Ok(_) => {}
            Err(error) => errors.push(error),
        }
        best.as_ref().map(|best| best.timing)
    };

    // TIDAL never has times per word, so LRCLIB is always asked: both at once is faster
    let (tidal, lrclib) = tokio::join!(fromTIDAL(client, trackID), fromLRCLIB(&song));
    compare(tidal);
    let mut timing = compare(lrclib);
    if timing < Some(Timing::Words) {
        timing = compare(fromNetEase(&song).await);
    }
    if timing < Some(Timing::Lines) {
        timing = compare(fromKugou(&song).await);
    }
    if timing.is_none() {
        compare(fromLyricsOvh(&song).await);
    }

    let Some(best) = best.map(Arc::new) else {
        // Nothing is saved, so the next try asks again
        return if errors.len() == 5 { Err(errors.remove(0)) } else { Ok(None) };
    };
    let mut saved = SAVED.lock().unwrap();
    saved.push_back((trackID, best.clone()));
    if saved.len() > SAVED_SONGS {
        saved.pop_front();
    }
    Ok(Some(best))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every line in here is made up
    fn starts(lines: &[Line]) -> Vec<(u64, &str)> {
        lines.iter().map(|line| (line.start, line.text.as_str())).collect()
    }

    fn word(start: u64, end: u64, text: &str) -> Word {
        Word { start, end, text: text.to_string() }
    }

    #[test]
    fn linesWithTimes() {
        let lines = readLRC("[ti:Test]\n[00:01.00][01:03.5]Red kettle\n[00:02.25] Blue lamp \n\nno time");
        let lyrics = Lyrics::new(Timing::Lines, lines, "").unwrap();
        assert_eq!(starts(&lyrics.lines), [(1000, "Red kettle"), (2250, "Blue lamp"), (63500, "Red kettle")]);
        assert_eq!([0, 1000, 2249, 2250, 99999].map(|time| lyrics.lineAt(time)), [0, 0, 0, 1, 2]);
        assert_eq!(Lyrics::new(Timing::Lines, readLRC("[00:00.00]纯音乐，请欣赏"), ""), None);
        assert_eq!(starts(&readPlain("One\n\n two ")), [(0, "One"), (0, "two")]);
    }

    #[test]
    fn wordsFromLRCLIB() {
        let file = "version: '1.0'\nlines:\n- text: 'Tin robots '\n  start_ms: 100\n  words:\n  - text: 'Tin '\n    start_ms: 100\n    end_ms: 200\n  \
                    - text: ro\n    start_ms: 250\n  - text: 'bots '\n    start_ms: 300\n- text: Hum\n  start_ms: 900\n";
        let lines = readLyricsfile(file).unwrap();
        assert_eq!(starts(&lines), [(100, "Tin robots"), (900, "Hum")]);
        assert_eq!(lines[0].words, [word(100, 200, "Tin "), word(250, 300, "ro"), word(300, 800, "bots")]);
        // A broken file must not cost the times per line
        let body = serde_json::json!({ "lyricsfile": "lines: [", "syncedLyrics": "[00:01.00]Hum" });
        assert_eq!(readLRCLIB(&body).unwrap().timing, Timing::Lines);
    }

    #[test]
    fn wordsFromNetEase() {
        let lines = readYRC("{\"t\":0,\"c\":[]}\n[10,90](10,40,0)Čaj (50,20,0)(mint)(70,30,0) tea ");
        assert_eq!(starts(&lines), [(10, "Čaj (mint) tea")]);
        assert_eq!(lines[0].words[1], word(50, 70, "(mint)"));
        // "Č" is two bytes
        assert_eq!(lines[0].sungAt(5), (0, 0, 0.0));
        assert_eq!(lines[0].sungAt(10), (0, 2, 0.0));
        assert_eq!(lines[0].sungAt(30).0, 2);
        assert_eq!(lines[0].sungAt(500).0, lines[0].text.len());
    }

    #[test]
    fn onlyTheSameSong() {
        let song = Song { title: "Kettle".into(), artists: vec!["The Lamps".into()], album: String::new(), seconds: 200.0 };
        assert!(song.isAlike("kettle (feat. Robot)", "Lamps", Some(202.0)));
        assert!(song.isAlike("Kettle", "Robot & The Lamps", None));
        assert!(!song.isAlike("Kettle (Live)", "The Lamps", Some(200.0)));
        assert!(!song.isAlike("Kettle", "Someone Else", Some(200.0)));
        assert!(!song.isAlike("Kettle", "The Lamps", Some(230.0)));
        let theirs = |seconds: u64| serde_json::json!({ "name": "Kettle", "ar": [{ "name": "The Lamps" }], "dt": seconds * 1000 });
        assert!(song.isSameOnNetEase(&theirs(201)));
        assert!(!song.isSameOnNetEase(&theirs(205)));
    }
}
