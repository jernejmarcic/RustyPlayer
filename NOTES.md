# Notes

- One shared core with two front ends: a TUI and a GUI.
- Jernej writes the core (`src/app.rs`, login) and the TUI. The GUI (`src/gui.rs`, `ui/`) is made with AI.
- The GUI follows the look of Jernej's own High Tide fork, not the original High Tide: TIDAL's
  layout on black, no blue links, the window coloured by the playing song's cover.
- The core never prints or draws. It does things and returns data or errors.
- Queue design: `played`, `current`, and `upcoming`, moved along by `next` and `prev`.
- Naming: camelCase that keeps initials in capitals (`trackID`, `coverURL`).
- The GUI gets everything through `App`. If something is missing there, it goes on the list in
  `TODO.md` and the button stays greyed out.
