use tidalrs::{Authz, AuthzToken, TidalClient};
use std::{collections::HashMap, env, error::Error, fs::{self, File}, io::prelude::*, path::PathBuf, sync::{Arc, LazyLock}};
use serde::{Deserialize, Serialize};

mod app;
mod mediaKeys;

// ~/.config/rustyplayer (or $XDG_CONFIG_HOME/rustyplayer), worked out once on first use
static CONFIG_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .or_else(|| env::home_dir().map(|h| h.join(".config")))
        .expect("no home dir")
        .join("rustyplayer")
});

#[allow(non_snake_case)]

enum Client {
    ID,
    Secret
}

fn getClient(client: Client) -> Result<String, Box<dyn std::error::Error>> {
    let wholeEnv = std::fs::read_to_string(".env")?;
    let pair = match client {
        Client::ID => {wholeEnv.lines().nth(0).and_then(|line| line.split_once('='))}
        Client::Secret => {wholeEnv.lines().nth(1).and_then(|line| line.split_once('='))}
    };
    return Ok(pair.map(|(_, v)| v).ok_or("missing key in .env")?.to_string())
}

async fn getNewAuth() -> Result<TidalClient, Box<dyn Error>>{
    // Create a client with your Tidal client ID and secret
    let clientID = getClient(Client::ID)?;
    let clientSecret = getClient(Client::Secret)?;
    let client = TidalClient::new(clientID)
        .with_client_secret(clientSecret);
    // Authenticate using device flow
    let device_auth = client.device_authorization().await?;
    println!("Visit: {}", device_auth.url);
    println!("Enter code: {}", device_auth.user_code);
    
    let authz_token: AuthzToken = client
        .wait_for_authorization(
            &device_auth.device_code,
            device_auth.expires_in,
            device_auth.interval,
        )
        .await?;

    createAuth(&client)?;
    return Ok(client);

}

fn createAuth(client: &TidalClient) -> Result<(), Box<dyn std::error::Error>> {
    let authz: Arc<Authz> = client.get_authz().expect("Not logged in"); // Saves the token to authz
    let authzSerialsed = serde_json::to_string(&*authz).unwrap();
    fs::create_dir_all(&*CONFIG_DIR)?; // make ~/.config/rustyplayer if it isn't there yet
    let mut file = File::create(CONFIG_DIR.join("authz.json")).expect("can't create authz.json");
    file.write_all(authzSerialsed.as_bytes())?;
    Ok(())
}

fn getOldAuth() -> Result<TidalClient, Box<dyn std::error::Error>> {
    
    let text = fs::read_to_string(CONFIG_DIR.join("authz.json"))?;
    let authz: Authz = serde_json::from_str(&text)?;

    let client = TidalClient::new(getClient(Client::ID)?)
    .with_client_secret(getClient(Client::Secret)?)
    .with_authz(authz);

    return Ok(client);
}
    
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {

    // Either creates a new client or fetches the old one
    let client = if CONFIG_DIR.join("authz.json").exists() {
        getOldAuth()?
    } else {
        getNewAuth().await?
    };
    let app = app::App::new(client)?;


       
    return Ok(())
}
