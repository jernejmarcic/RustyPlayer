mod app;
mod auth;
mod gui;
mod lyrics;
mod mediaKeys;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The GUI has its own login screen. The TUI can use auth::login()
    return gui::run();
}
