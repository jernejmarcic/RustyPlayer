# To do

## Core (what the GUI is waiting for)

- [ ] `play` should replace the current song. Now it waits behind it, while the GUI already shows the new one
- [ ] `pause`, `next`, `prev`: the buttons already call them, but they are empty
- [ ] `resume` and `isPaused`: play/pause button
- [ ] `nowPlaying`: replaces the GUI's own guess (the last song clicked)
- [ ] `position` and `seek`: progress bar
- [ ] `setVolume`: volume button
- [ ] `playTracks`: Play button on albums and playlists
- [ ] `getQueue`: queue button
- [ ] Login that returns the link instead of printing it: login screen
- [ ] Read `.env` from the config folder, so the app also starts outside the project folder

## GUI

- [x] Sidebar, player bar, covers, colours from the cover
- [x] Home, search, collection, album, playlist, and artist pages
- [ ] Turn on each greyed out control when the core has it
- [ ] Add and remove favourites (heart), edit playlists
- [ ] Queue panel and big now-playing view
- [ ] Login screen
