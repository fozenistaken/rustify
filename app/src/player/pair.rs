use std::time::Duration;

use aes::cipher::{Array, BlockCipherEncrypt as _, KeyInit as _, KeyIvInit as _, StreamCipher as _};
use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hmac::{Hmac, Mac as _};
use librespot_core::authentication::Credentials;
use librespot_core::diffie_hellman::DhLocalKeys;
use serde::Deserialize;
use sha1::{Digest as _, Sha1};

const STORED_CREDENTIALS: usize = 1;
const LOGGED_IN: i32 = 101;
const VERSION: &str = "2.10.0";
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
const PORT_TRIES: usize = 10;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    #[serde(rename = "deviceID")]
    device_id: String,
    public_key: String,
    token_type: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    status: i32,
    status_string: String,
}

fn put_int(out: &mut Vec<u8>, n: usize) {
    if n < 0x80 {
        out.push(n as u8);
    } else {
        out.extend([(n & 0x7f) as u8 | 0x80, (n >> 7) as u8]);
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_int(out, bytes.len());
    out.extend(bytes);
}

fn account_blob(user: &str, auth_data: &[u8], device_id: &str) -> String {
    let mut data = vec![0x49];
    put_bytes(&mut data, user.as_bytes());
    data.push(0x50);
    put_int(&mut data, STORED_CREDENTIALS);
    data.push(0x51);
    put_bytes(&mut data, auth_data);
    let pad = 16 - data.len() % 16;
    data.resize(data.len() + pad - 1, 0);
    data.push(pad as u8);
    for i in 16..data.len() {
        data[i] ^= data[i - 16];
    }
    let mut derived = [0u8; 20];
    pbkdf2::pbkdf2_hmac::<Sha1>(&Sha1::digest(device_id), user.as_bytes(), 0x100, &mut derived);
    let mut key = [0u8; 24];
    key[..20].copy_from_slice(&Sha1::digest(derived));
    key[20..].copy_from_slice(&20u32.to_be_bytes());
    let cipher = aes::Aes192::new(&Array::from(key));
    for block in data.as_chunks_mut::<16>().0 {
        cipher.encrypt_block(block.into());
    }
    STANDARD.encode(data)
}

fn sign(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).unwrap();
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn seal(blob: &str, shared: &[u8], iv: [u8; 16]) -> String {
    let base = Sha1::digest(shared);
    let checksum_key = sign(&base[..16], b"checksum");
    let key: [u8; 16] = sign(&base[..16], b"encryption")[..16].try_into().unwrap();
    let mut data = blob.as_bytes().to_vec();
    ctr::Ctr128BE::<aes::Aes128>::new(&key.into(), &iv.into()).apply_keystream(&mut data);
    let mac = sign(&checksum_key, &data);
    STANDARD.encode([&iv[..], &data, &mac].concat())
}

async fn find_player(http: &reqwest::Client, pid: u32) -> Result<(String, Info)> {
    for _ in 0..PORT_TRIES {
        for port in tokio::task::spawn_blocking(move || crate::system::listening_ports(pid)).await? {
            let url = format!("http://127.0.0.1:{port}/zc");
            if let Ok(res) = http.get(&url).query(&[("action", "getInfo")]).timeout(REPLY_TIMEOUT).send().await
                && let Ok(info) = res.json().await
            {
                return Ok((url, info));
            }
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    bail!("The player did not open its sign-in port")
}

pub async fn pair(http: &reqwest::Client, pid: u32, account: &Credentials) -> Result<()> {
    let (url, info) = find_player(http, pid).await?;
    if info.token_type != "default" {
        bail!("The player wants an unknown sign-in ({})", info.token_type);
    }
    let user = account.username.as_deref().context("The saved sign-in has no user name")?;
    let keys = DhLocalKeys::random(&mut rand::rng());
    let shared = keys.shared_secret(&STANDARD.decode(&info.public_key)?);
    let mut iv = [0u8; 16];
    getrandom::fill(&mut iv).map_err(|e| anyhow::anyhow!("random: {e}"))?;
    let blob = seal(&account_blob(user, &account.auth_data, &info.device_id), &shared, iv);
    let answer: Answer = http
        .post(&url)
        .form(&[
            ("action", "addUser"),
            ("userName", user),
            ("blob", &blob),
            ("clientKey", &STANDARD.encode(keys.public_key())),
            ("tokenType", "default"),
            ("loginId", ""),
            ("version", VERSION),
        ])
        .timeout(REPLY_TIMEOUT)
        .send()
        .await?
        .json()
        .await?;
    if answer.status != LOGGED_IN {
        bail!("The player refused the sign-in: {} {}", answer.status, answer.status_string);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn librespot_reads_the_account_back() {
        for size in [5, 40, 127, 128, 300] {
            let data: Vec<u8> = (0..size).map(|i| i as u8).collect();
            let blob = account_blob("someone", &data, "device");
            let read = Credentials::with_blob("someone", blob, "device").unwrap();
            assert_eq!(serde_json::to_value(&read).unwrap()["auth_type"], STORED_CREDENTIALS);
            assert_eq!(read.auth_data, data);
        }
    }

    #[test]
    fn a_receiver_opens_the_sealed_blob() {
        let shared = [7u8; 96];
        let sealed = STANDARD.decode(seal("hello blob", &shared, [3; 16])).unwrap();
        let (iv, rest) = sealed.split_at(16);
        let (body, mac) = rest.split_at(rest.len() - 20);
        let base = Sha1::digest(shared);
        assert_eq!(sign(&sign(&base[..16], b"checksum"), body), mac);
        let key: [u8; 16] = sign(&base[..16], b"encryption")[..16].try_into().unwrap();
        let mut text = body.to_vec();
        let iv: [u8; 16] = iv.try_into().unwrap();
        ctr::Ctr128BE::<aes::Aes128>::new(&key.into(), &iv.into()).apply_keystream(&mut text);
        assert_eq!(text, b"hello blob");
    }

    #[tokio::test]
    #[ignore = "signs the running Soloist in with the saved Jam account; needs RUSTIFY_PAIR_PID"]
    async fn signs_the_running_player_in() {
        let pid = std::env::var("RUSTIFY_PAIR_PID").unwrap().parse().unwrap();
        let account = crate::jam::auth::saved().unwrap();
        pair(&reqwest::Client::new(), pid, &account).await.unwrap();
    }
}
