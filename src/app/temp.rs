// TEMPORARY, for the GUI. Delete each function when the core has its own, and this file when it's empty.

use super::App;

impl App {
    // True when no song is in the player: it ended, or it's still loading.
    // Not needed any more when the core starts the next song by itself
    pub fn isSilentTemp(&self) -> bool {
        self.player.empty()
    }

    // The songs before the current one, newest last
    pub fn getPlayedTemp(&self) -> Vec<u64> {
        self.playedQueue.lock().unwrap().clone()
    }
}
