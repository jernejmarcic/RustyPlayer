# To do

## Core (what the GUI is waiting for)

- [x] `play` forgets a song that finishes loading after a newer one was picked, and `isFinished` waits
      for a song that's still loading. So next can't skip or start two songs
- [x] Media keys, and the loop in `main.rs` that starts the next song. The TUI's loop replaces it
- [ ] Connect the media keys to the GUI. They have to go through `runCommands`, not `App` directly
- [ ] Read `.env` from the config folder, so the app also starts outside the project folder
- [ ] Save the refreshed login (`with_authz_refresh_callback`)

## GUI

- [x] Sidebar, player bar, covers, colours from the cover
- [x] Home, search, collection, album, playlist, and artist pages
- [x] Play a list from any song, play/pause, next, previous, progress, seeking, and volume
- [x] Queue panel, add to queue
- [x] Hearts for tracks and albums
- [x] Login screen
- [x] Lyrics that follow the song, by line or by word
- [ ] Hearts for artists, edit playlists
- [ ] Remove from the queue, shuffle, repeat
- [ ] Big now-playing view
- [ ] Remember the volume

Not ported from the High Tide fork's lyrics: Musixmatch (needs a token from its own app), Genius (reads
web pages), saving lyrics on disk, Whisper, vocal separation, beat detection, and the moving effects.
