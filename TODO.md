# To do

## Core (what the GUI is waiting for)

- [ ] Start the next song when one ends. The GUI does it now, with `isSilentTemp`. Remove that
      in the same change, or songs will be skipped
- [ ] The same guard against quick clicks for the TUI and media keys: `play` starts every song that
      finishes loading, also when something newer was clicked. The GUI has its own (`runCommands`)
- [ ] Media keys. They have to go through that guard too: if they call `next` directly, the GUI
      sees a silent player while the song loads and skips one more
- [ ] `getPlayed`: replaces `getPlayedTemp`
- [ ] Read `.env` from the config folder, so the app also starts outside the project folder
- [ ] Save the refreshed login (`with_authz_refresh_callback`)

## GUI

- [x] Sidebar, player bar, covers, colours from the cover
- [x] Home, search, collection, album, playlist, and artist pages
- [x] Play a list from any song, play/pause, next, previous, progress, seeking, and volume
- [x] Queue panel, add to queue
- [x] Hearts for tracks and albums
- [x] Login screen
- [ ] Hearts for artists, edit playlists
- [ ] Remove from the queue, shuffle, repeat
- [ ] Big now-playing view
- [ ] Remember the volume

tidalrs has no lyrics, so there are none.
