mod app;
mod auth;
mod gui;
mod mediaKeys;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = auth::login().await?;
    let app = app::App::new(client)?;

    return gui::run(app);
}
