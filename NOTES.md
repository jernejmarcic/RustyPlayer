# Notes

- One shared core with two front ends: a TUI and a GUI.
- Jernej writes the core (`src/core/`) and the TUI (`src/tui/`). The GUI (`src/gui/`) is made with AI.
- The GUI follows the look of Jernej's own High Tide fork, not the original High Tide: TIDAL's
  layout on black, no blue links, the window coloured by the playing song's cover.
- The core never prints or draws. It does things and returns data or errors.
- Queue design: `playedQueue` (newest last) and `songQueue` (the first one is playing), moved by `next` and `prev`.
- Naming: camelCase that keeps initials in capitals (`trackID`, `coverURL`).
- The GUI gets everything through `App`. If something is missing there, it goes on the list in
  `TODO.md` and the button stays greyed out.
- The GUI sends play, next, previous, and queue clicks to one worker (`runCommands` in `src/gui/mod.rs`).
  A new click drops the song that's still loading, so quick clicks can't start two songs.
- App's queue only has IDs. The GUI remembers title, artist, and cover for the songs it queued,
  so a song queued by something else would show as "Song 123".
- `src/gui/lyrics.rs` finds lyrics and never draws, so the TUI can use it: `lyrics::find(&app.client, trackID)`.
  Ported from the High Tide fork. TIDAL and LRCLIB are asked first, then NetEase, Kugou, and lyrics.ovh,
  each only if it could still give better timing (words, then lines, then plain text).
- Outside sources only get the title, artist, album, and length, and only when the lyrics page is open.
  The TIDAL login is only sent to TIDAL. Wrong lyrics are worse than none, so keep the `isAlike` checks.
- Lyrics are only kept in memory. Never put real lyrics in this repo, tests included.
- Covers are made once in the exact size they're shown in, with the corners already cut, and kept in
  `~/.cache/rustyplayer/covers`. Don't cut them with `clip` in Slint: that costs time on every drawing.
- Covers that arrive together are shown together (`SHOW_COVERS`), and only tiles on the screen exist.
- The window is drawn again on every change, so don't set anything more often than you can see it.
