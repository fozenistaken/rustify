use serde::Deserialize;

const LATEST: &str = "https://api.github.com/repos/fozenistaken/rustify/releases/latest";
pub const DOWNLOAD_PAGE: &str = "https://github.com/fozenistaken/rustify/releases/latest";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
}

fn parts(version: &str) -> Option<[u32; 3]> {
    let mut numbers = version.trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let version = [numbers.next()??, numbers.next()??, numbers.next()??];
    numbers.next().is_none().then_some(version)
}

fn newer(tag: &str, current: &str) -> Option<String> {
    (parts(tag)? > parts(current)?).then(|| tag.trim_start_matches('v').to_owned())
}

pub async fn check(http: &reqwest::Client) -> Option<String> {
    let release: Release = http.get(LATEST).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
    newer(&release.tag_name, env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_version_is_an_update() {
        assert_eq!(newer("v0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        for tag in ["v0.1.0", "v0.0.9", "nightly", "v0.2", "v0.2.0-beta", "v0.2.0.1"] {
            assert_eq!(newer(tag, "0.1.0"), None, "{tag}");
        }
    }
}
