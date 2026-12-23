mod app;
mod auth;
mod mediaKeys;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = auth::login().await?;
    let app = app::App::new(client)?;

    return Ok(())
}
