use std::{env, error::Error, fs::{self, File}, io::prelude::*, path::PathBuf, sync::{Arc, LazyLock}};
use tidalrs::{Authz, DeviceAuthorizationResponse, TidalClient};

// ~/.config/rustyplayer (or $XDG_CONFIG_HOME/rustyplayer), worked out once on first use
static CONFIG_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .or_else(|| env::home_dir().map(|h| h.join(".config")))
        .expect("no home dir")
        .join("rustyplayer")
});

// Fetches the old client if you logged in before, otherwise logs in and saves it
pub async fn login() -> Result<TidalClient, Box<dyn Error>> {
    if isLoggedIn() {
        getOldAuth()
    } else {
        getNewAuth().await
    }
}

pub fn isLoggedIn() -> bool {
    CONFIG_DIR.join("authz.json").exists()
}

enum Client {
    ID,
    Secret
}

fn getClient(client: Client) -> Result<String, Box<dyn std::error::Error>> {
    // In the current folder, or next to the saved login
    let wholeEnv = fs::read_to_string(".env")
        .or_else(|_| fs::read_to_string(CONFIG_DIR.join(".env")))
        .map_err(|_| format!("Put your TIDAL client ID and secret in {}", CONFIG_DIR.join(".env").display()))?;
    let pair = match client {
        Client::ID => {wholeEnv.lines().nth(0).and_then(|line| line.split_once('='))}
        Client::Secret => {wholeEnv.lines().nth(1).and_then(|line| line.split_once('='))}
    };
    return Ok(pair.map(|(_, v)| v).ok_or("missing key in .env")?.to_string())
}

// Logs in from the terminal
async fn getNewAuth() -> Result<TidalClient, Box<dyn Error>>{
    let (client, device_auth) = startLogin().await?;
    println!("Visit: {}", device_auth.url);
    println!("Enter code: {}", device_auth.user_code);
    finishLogin(&client, &device_auth).await?;
    return Ok(client);
}

// Gives the link (.url) and the code (.user_code) to show
pub async fn startLogin() -> Result<(TidalClient, DeviceAuthorizationResponse), Box<dyn Error>> {
    // Create a client with your Tidal client ID and secret
    let clientID = getClient(Client::ID)?;
    let clientSecret = getClient(Client::Secret)?;
    let client = TidalClient::new(clientID)
        .with_client_secret(clientSecret);
    // Authenticate using device flow
    let device_auth = client.device_authorization().await?;
    return Ok((client, device_auth));
}

// Waits until the login is approved in the browser, then saves it
pub async fn finishLogin(client: &TidalClient, device_auth: &DeviceAuthorizationResponse) -> Result<(), Box<dyn Error>> {
    client
        .wait_for_authorization(
            &device_auth.device_code,
            device_auth.expires_in,
            device_auth.interval,
        )
        .await?;

    return createAuth(client);
}

fn createAuth(client: &TidalClient) -> Result<(), Box<dyn std::error::Error>> {
    let authz: Arc<Authz> = client.get_authz().expect("Not logged in"); // Saves the token to authz
    let authzSerialsed = serde_json::to_string(&*authz).unwrap();
    fs::create_dir_all(&*CONFIG_DIR)?; // make ~/.config/rustyplayer if it isn't there yet
    let mut file = File::create(CONFIG_DIR.join("authz.json")).expect("can't create authz.json");
    file.write_all(authzSerialsed.as_bytes())?;
    Ok(())
}

pub fn getOldAuth() -> Result<TidalClient, Box<dyn std::error::Error>> {
    
    let text = fs::read_to_string(CONFIG_DIR.join("authz.json"))?;
    let authz: Authz = serde_json::from_str(&text)?;

    let client = TidalClient::new(getClient(Client::ID)?)
    .with_client_secret(getClient(Client::Secret)?)
    .with_authz(authz);

    return Ok(client);
}
