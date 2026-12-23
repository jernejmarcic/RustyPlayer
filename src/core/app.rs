use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tidalrs::{
    Album, AlbumType, Artist, List, Playlist, ResourceType, SearchQuery, SearchResults,
    TidalClient, Track,
};

pub struct App {
    pub client: TidalClient,           // TIDAL: search, favourites
    player: rodio::Player,             // the queue: play, pause, skip
    _speakers: rodio::MixerDeviceSink, // must stay alive, or the sound stops
    songQueue: Mutex<VecDeque<u64>>,   // quque of songs, 0th is the one playing right now
    playedQueue: Mutex<Vec<u64>>,      // newest last
    askedFor: AtomicU64,               // counts the songs we asked TIDAL for
    arrived: AtomicU64,                // same number as askedFor when nothing is loading
}

impl App {
    pub async fn play(&self, trackID: u64) -> Result<(), Box<dyn std::error::Error>> {
        let number = self.askedFor.fetch_add(1, Ordering::SeqCst) + 1;
        let source = self
            .client
            .track_rodio_source(trackID, tidalrs::AudioQuality::HiResLossless)
            .await;

        // Another song was picked while this one was loading: forget this one
        if self.askedFor.load(Ordering::SeqCst) != number {
            return Ok(());
        }

        let result = source.map(|source| self.player.append(source));
        self.arrived.store(number, Ordering::SeqCst); // after append, or the player looks finished
        result?;
        return Ok(());
    }

    // Replaces the queue with these songs and starts at startIndex (0 is the first)
    pub async fn playTracks(
        &self,
        trackIDs: Vec<u64>,
        startIndex: usize,
    ) -> Result<(), Box<dyn std::error::Error>> {
        if startIndex >= trackIDs.len() { return Ok(()); } // nothing to play

        *self.playedQueue.lock().unwrap() = trackIDs[..startIndex].to_vec(); // the songs before it
        *self.songQueue.lock().unwrap() = trackIDs[startIndex..].iter().copied().collect(); // this one and the rest

        self.player.stop();
        self.play(trackIDs[startIndex]).await?;
        return Ok(());
    }

    pub async fn pause(&self) {
        if !self.player.is_paused() {
            self.player.pause()
        } else {
            self.player.play();
        }
    }

    pub async fn next(&self) -> Result<(), Box<dyn std::error::Error>> {
        let finished = self.songQueue.lock().unwrap().pop_front(); // take out the old song
        let upcoming = self.songQueue.lock().unwrap().front().copied(); // the new first song

        if let Some(trackID) = finished {
            self.playedQueue.lock().unwrap().push(trackID);
        }

        self.player.stop();
        if let Some(trackID) = upcoming {
            self.play(trackID).await?;
        }
        return Ok(());
    }

    pub async fn prev(&self) -> Result<(), Box<dyn std::error::Error>> {
        let previous = self.playedQueue.lock().unwrap().pop(); // the song before this one

        // Nothing played before: leave the current song playing
        if let Some(trackID) = previous {
            self.songQueue.lock().unwrap().push_front(trackID); // it's the first song again
            self.player.stop();
            self.play(trackID).await?;
        }
        return Ok(());
    }

    // Adds a song to the end of the queue. Doesn't start playing it
    pub fn addToQueue(&self, trackID: u64) {
        self.songQueue.lock().unwrap().push_back(trackID);
    }

    pub fn isPaused(&self) -> bool {
        self.player.is_paused()
    }

    // true while a song is on its way from TIDAL
    pub fn isLoading(&self) -> bool {
        self.askedFor.load(Ordering::SeqCst) != self.arrived.load(Ordering::SeqCst)
    }

    // true when the song has ended and no other one is loading
    pub fn isFinished(&self) -> bool {
        !self.isLoading() && self.player.empty()
    }

    // 0.0 is silent, 1.0 is full volume
    pub fn setVolume(&self, volume: f32) {
        self.player.set_volume(volume.clamp(0.0, 1.0));
    }

    // How far into the current song we are
    pub fn position(&self) -> Duration {
        self.player.get_pos()
    }

    // Jumps to a place in the current song
    pub fn seek(&self, position: Duration) -> Result<(), rodio::source::SeekError> {
        if self.player.empty() { return Ok(()); } // otherwise the next song would start there
        self.player.try_seek(position)
    }

    // The song playing now, None if the queue is empty
    pub fn nowPlaying(&self) -> Option<u64> {
        self.songQueue.lock().unwrap().front().copied()
    }

    // The songs after the one playing now
    pub fn getQueue(&self) -> Vec<u64> {
        self.songQueue.lock().unwrap().iter().skip(1).copied().collect()
    }

    // The songs before the one playing now, newest last
    pub fn getPlayed(&self) -> Vec<u64> {
        self.playedQueue.lock().unwrap().clone()
    }

    // Takes the logged in client, opens the default speakers and connects a player to them
    pub fn new(client: TidalClient) -> Result<App, Box<dyn std::error::Error>> {
        let speakers = rodio::DeviceSinkBuilder::open_default_sink()?;
        let player = rodio::Player::connect_new(speakers.mixer());
        Ok(App {
            client,
            player,
            _speakers: speakers,
            songQueue: Mutex::new(VecDeque::new()),
            playedQueue: Mutex::new(Vec::new()),
            askedFor: AtomicU64::new(0),
            arrived: AtomicU64::new(0),
        })
    }

    // ---------- Search ----------

    // Results are in .tracks.items, .albums.items, .artists.items and .playlists.items
    pub async fn search(&self, text: &str) -> Result<SearchResults, tidalrs::Error> {
        let mut query = SearchQuery::new(text);
        query.limit = Some(20);
        query.search_types = Some(vec![
            ResourceType::Track,
            ResourceType::Album,
            ResourceType::Artist,
            ResourceType::Playlist,
        ]);
        self.client.search(query).await
    }

    // ---------- Albums and artists ----------

    pub async fn getTrack(&self, trackID: u64) -> Result<Track, tidalrs::Error> {
        self.client.track(trackID).await
    }

    pub async fn getAlbum(&self, albumID: u64) -> Result<Album, tidalrs::Error> {
        self.client.album(albumID).await
    }

    pub async fn getAlbumTracks(&self, albumID: u64) -> Result<Vec<Track>, tidalrs::Error> {
        getAllPages(|offset| {
            self.client
                .album_tracks(albumID, Some(offset), Some(PAGE_SIZE))
        })
        .await
    }

    pub async fn getArtist(&self, artistID: u64) -> Result<Artist, tidalrs::Error> {
        self.client.artist(artistID).await
    }

    // albumType: None for TIDAL's default list, or Some(AlbumType::EpsAndSingles), Some(AlbumType::Compilations)...
    pub async fn getArtistAlbums(
        &self,
        artistID: u64,
        albumType: Option<AlbumType>,
    ) -> Result<Vec<Album>, tidalrs::Error> {
        getAllPages(|offset| {
            self.client
                .artist_albums(artistID, albumType, Some(offset), Some(PAGE_SIZE))
        })
        .await
    }

    // ---------- Favourites, newest first ----------

    pub async fn getFavouriteTracks(&self) -> Result<Vec<Track>, tidalrs::Error> {
        let favourites = getAllPages(|offset| {
            self.client
                .favorite_tracks(Some(offset), Some(PAGE_SIZE), None, None)
        })
        .await?;
        Ok(favourites
            .into_iter()
            .map(|favourite| favourite.item)
            .collect())
    }

    pub async fn getFavouriteAlbums(&self) -> Result<Vec<Album>, tidalrs::Error> {
        let favourites = getAllPages(|offset| {
            self.client
                .favorite_albums(Some(offset), Some(PAGE_SIZE), None, None)
        })
        .await?;
        Ok(favourites
            .into_iter()
            .map(|favourite| favourite.item)
            .collect())
    }

    pub async fn getFavouriteArtists(&self) -> Result<Vec<Artist>, tidalrs::Error> {
        let favourites = getAllPages(|offset| {
            self.client
                .favorite_artists(Some(offset), Some(PAGE_SIZE), None, None)
        })
        .await?;
        Ok(favourites
            .into_iter()
            .map(|favourite| favourite.item)
            .collect())
    }

    pub async fn addFavouriteTrack(&self, trackID: u64) -> Result<(), tidalrs::Error> {
        self.client.add_favorite_track(trackID).await
    }

    pub async fn removeFavouriteTrack(&self, trackID: u64) -> Result<(), tidalrs::Error> {
        self.client.remove_favorite_track(trackID).await
    }

    pub async fn addFavouriteAlbum(&self, albumID: u64) -> Result<(), tidalrs::Error> {
        self.client.add_favorite_album(albumID).await
    }

    pub async fn removeFavouriteAlbum(&self, albumID: u64) -> Result<(), tidalrs::Error> {
        self.client.remove_favorite_album(albumID).await
    }

    pub async fn addFavouriteArtist(&self, artistID: u64) -> Result<(), tidalrs::Error> {
        self.client.add_favorite_artist(artistID).await
    }

    pub async fn removeFavouriteArtist(&self, artistID: u64) -> Result<(), tidalrs::Error> {
        self.client.remove_favorite_artist(artistID).await
    }

    pub async fn getMyPlaylists(&self) -> Result<Vec<Playlist>, tidalrs::Error> {
        getAllPages(|offset| self.client.user_playlists(Some(offset), Some(PAGE_SIZE))).await
    }

    pub async fn getPlaylistTracks(&self, playlistID: &str) -> Result<Vec<Track>, tidalrs::Error> {
        getAllPages(|offset| {
            self.client
                .playlist_tracks(playlistID, Some(offset), Some(PAGE_SIZE))
        })
        .await
    }

    pub async fn createPlaylist(
        &self,
        title: &str,
        description: &str,
    ) -> Result<Playlist, tidalrs::Error> {
        self.client.create_playlist(title, description).await
    }

    // Tracks that are already in the playlist are not added again
    pub async fn addToPlaylist(
        &self,
        playlistID: &str,
        trackIDs: Vec<u64>,
    ) -> Result<(), tidalrs::Error> {
        let etag = self.getPlaylistEtag(playlistID).await?;
        self.client
            .add_tracks_to_playlist(playlistID, &etag, trackIDs, false)
            .await
    }

    pub async fn removeFromPlaylist(
        &self,
        playlistID: &str,
        trackID: u64,
    ) -> Result<(), tidalrs::Error> {
        let etag = self.getPlaylistEtag(playlistID).await?;
        self.client
            .remove_track_from_playlist(playlistID, &etag, trackID)
            .await
    }

    // The etag is the playlist's version. TIDAL wants the current one with every change,
    // so an edit made on another device in the meantime isn't overwritten.
    async fn getPlaylistEtag(&self, playlistID: &str) -> Result<String, tidalrs::Error> {
        let playlist = self.client.playlist(playlistID).await?;
        let missingEtag = tidalrs::Error::SerdeJson(serde::de::Error::missing_field("etag"));
        playlist.etag.ok_or(missingEtag)
    }
}

const PAGE_SIZE: u32 = 50;

// TIDAL returns long lists in pages. Calls getPage with a growing offset until there is nothing left.
async fn getAllPages<T, Page>(getPage: impl Fn(u32) -> Page) -> Result<Vec<T>, tidalrs::Error>
where
    Page: Future<Output = Result<List<T>, tidalrs::Error>>,
{
    let mut allItems = Vec::new();
    loop {
        let page = getPage(allItems.len() as u32).await?;
        let isLastPage = page.items.is_empty() || page.num_left() == 0;
        allItems.extend(page.items);
        if isLastPage {
            return Ok(allItems);
        }
    }
}
