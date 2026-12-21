use reqwest::{blocking::Client, redirect::Policy, StatusCode};
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;
use url::Url;

const CURRENT_TAG: &str = concat!(
    "v",
    env!("CARGO_PKG_VERSION"),
    "-preview.",
    include_str!("../ci/build.txt")
)
.trim_ascii_end();
#[cfg(test)]
use super::governance::DEFAULT_REPO;
const SUMS: &str = "SHA256SUMS.txt";
const NETWORK: &str = "GitHub에 연결할 수 없습니다. 네트워크와 저장소 접근 권한을 확인하세요.";
const CONFIG: &str = "업데이트를 다시 확인하세요. 저장소가 바뀌었거나 업데이트가 차단되었습니다.";
const META: &str = "GitHub 릴리스 정보를 읽을 수 없습니다.";
const VERIFY: &str = "설치 파일 크기 또는 SHA-256이 일치하지 않아 열지 않았습니다.";
const DISK: &str = "설치 파일을 저장할 수 없습니다. 폴더 권한과 남은 공간을 확인하세요.";

struct Repository {
    page: String,
    api: String,
}

impl Repository {
    fn parse(raw: &str) -> Result<Self, String> {
        let url = super::governance::repository_url(raw)?;
        let raw = url.as_str();
        let origin = url.origin().ascii_serialization();
        let path = url.path();
        let api = if origin == "https://github.com" {
            "https://api.github.com".to_owned()
        } else {
            format!("{origin}/api/v3")
        };
        Ok(Self {
            page: format!("{raw}/releases"),
            api: format!("{api}/repos{path}/releases?per_page=100"),
        })
    }
}

// Automatic checks can run before the WebView receives preferences. Never
// contact the public repository until the local policy is known.
static ACTIVE: std::sync::RwLock<Option<String>> = std::sync::RwLock::new(None);

pub(super) fn configure(opts: &Value) {
    let mut slot = ACTIVE.write().unwrap_or_else(|p| p.into_inner());
    *slot = opts["updateRepository"]
        .as_str()
        .filter(|_| opts["blockUpdates"] == false)
        .map(str::to_owned);
}

fn repository() -> Result<Repository, String> {
    let slot = ACTIVE.read().map_err(|_| CONFIG)?;
    Repository::parse(slot.as_deref().ok_or(CONFIG)?)
}

pub fn releases_page() -> Result<String, String> {
    Ok(repository()?.page)
}

pub struct Release {
    pub tag: String,
    page: String,
    dmg: String,
    size: u64,
    digest: Option<String>,
}

fn candidate(page: &str, item: &Value) -> Option<(Version, Release)> {
    let tag = item["tag_name"].as_str()?;
    if tag.len() > 96 {
        return None;
    }
    let v = Version::parse(tag.strip_prefix('v')?).ok()?;
    if item["draft"] != false || !v.build.is_empty() {
        return None;
    }
    if item["prerelease"] == true && v.pre.is_empty() {
        return None;
    }
    if !v.pre.is_empty() {
        v.pre
            .as_str()
            .strip_prefix("preview.")?
            .parse::<u64>()
            .ok()?;
    }
    let suffix = format!("{}.{}.{}-arm64.dmg", v.major, v.minor, v.patch);
    let assets = item["assets"].as_array()?;
    let uploaded = |name: &str| {
        assets
            .iter()
            .find(|a| a["state"] == "uploaded" && a["name"] == name)
    };
    uploaded(SUMS)?;
    // Builds 8–9 used the old filename. Prefer the current one when both are present.
    let dmg = format!("Dueting-{suffix}");
    let (dmg, image) = if let Some(image) = uploaded(&dmg) {
        (dmg, image)
    } else {
        let legacy = format!("Dueting-Rust-{suffix}");
        let image = uploaded(&legacy)?;
        (legacy, image)
    };
    let size = image["size"].as_u64()?;
    if !(1..=512 * 1024 * 1024).contains(&size) {
        return None;
    }
    let digest = match &image["digest"] {
        Value::Null => None,
        d => Some(d.as_str()?.strip_prefix("sha256:")?.to_owned()),
    };
    Some((
        v,
        Release {
            tag: tag.to_owned(),
            page: page.to_owned(),
            dmg,
            size,
            digest,
        },
    ))
}

fn select(page: &str, list: &[Value], installed: &str) -> Result<Option<Release>, String> {
    let current = Version::parse(installed.strip_prefix('v').ok_or(META)?).map_err(|_| META)?;
    Ok(list
        .iter()
        .filter_map(|item| candidate(page, item))
        .filter(|(v, _)| *v > current)
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, release)| release))
}

fn asset_redirect(source: &Url, target: &Url) -> bool {
    target.scheme() == "https"
        && target.username().is_empty()
        && target.password().is_none()
        && (target.origin() == source.origin()
            || (source.origin().ascii_serialization() == "https://github.com"
                && target.port().is_none()
                && matches!(
                    target.host_str(),
                    Some(
                        "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                            | "github-releases.githubusercontent.com"
                    )
                )))
}

fn get(url: &str, asset: bool, seconds: u64) -> Result<reqwest::blocking::Response, String> {
    let redirects = Policy::custom(move |attempt| {
        if asset
            && attempt.previous().len() <= 3
            && attempt
                .previous()
                .first()
                .is_some_and(|source| asset_redirect(source, attempt.url()))
        {
            attempt.follow()
        } else {
            attempt.stop()
        }
    });
    let reply = Client::builder()
        .user_agent("Dueting-Mac")
        .https_only(true)
        .referer(false)
        .redirect(redirects)
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(seconds))
        .build()
        .and_then(|client| client.get(url).send())
        .map_err(|_| NETWORK)?;
    match reply.status() {
        StatusCode::OK => Ok(reply),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => Err(
            "GitHub가 요청을 제한했습니다. 잠시 후 다시 확인하거나 릴리스 페이지를 여세요.".into(),
        ),
        _ => Err(NETWORK.into()),
    }
}

fn bounded(body: impl Read, limit: u64) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    body.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| NETWORK)?;
    if bytes.len() as u64 > limit {
        return Err(META.into());
    }
    Ok(bytes)
}

pub fn check() -> Result<Option<Release>, String> {
    let repo = repository()?;
    let data = bounded(get(&repo.api, false, 15)?, 4 * 1024 * 1024)?;
    let list: Vec<Value> = serde_json::from_slice(&data).map_err(|_| META)?;
    select(&repo.page, &list, CURRENT_TAG)
}

impl Release {
    pub fn page(&self) -> String {
        let page = releases_page().unwrap_or_default();
        if self.page == page {
            format!("{page}/tag/{}", self.tag)
        } else {
            page
        }
    }

    fn same_repository(&self, current: &str) -> Result<(), String> {
        if self.page != current {
            return Err(CONFIG.into());
        }
        Ok(())
    }

    pub fn download(&self, directory: &Path) -> Result<PathBuf, String> {
        self.same_repository(&releases_page()?)?;
        let base = format!("{}/download/{}", self.page, self.tag);
        let sums = bounded(get(&format!("{base}/{SUMS}"), true, 20)?, 16 * 1024)?;
        let expected = self.checksum(std::str::from_utf8(&sums).map_err(|_| VERIFY)?)?;
        self.same_repository(&releases_page()?)?;
        let image = get(&format!("{base}/{}", self.dmg), true, 300)?;
        let path = self.save(directory, expected, image)?;
        self.same_repository(&releases_page()?)?;
        Ok(path)
    }

    fn checksum<'a>(&self, sums: &'a str) -> Result<&'a str, String> {
        let mut hashes = sums.lines().filter_map(|line| {
            let (hash, name) = line.split_once("  ")?;
            (name == self.dmg).then_some(hash)
        });
        let hash = hashes.next().ok_or(VERIFY)?;
        if hashes.next().is_some()
            || hash.len() != 64
            || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            || self
                .digest
                .as_ref()
                .is_some_and(|d| !hash.eq_ignore_ascii_case(d))
        {
            return Err(VERIFY.into());
        }
        Ok(hash)
    }

    fn save(&self, dir: &Path, expected: &str, mut body: impl Read) -> Result<PathBuf, String> {
        if !dir.is_absolute() || dir.is_symlink() {
            return Err(DISK.into());
        }
        fs::create_dir_all(dir).map_err(|_| DISK)?;
        let mut tmp = NamedTempFile::new_in(dir).map_err(|_| DISK)?;
        let mut hash = Sha256::new();
        let mut size = 0;
        let mut buf = [0; 65536];
        loop {
            let n = body.read(&mut buf).map_err(|_| NETWORK)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > self.size {
                return Err(VERIFY.into());
            }
            hash.update(&buf[..n]);
            tmp.write_all(&buf[..n]).map_err(|_| DISK)?;
        }
        if size != self.size || !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected) {
            return Err(VERIFY.into());
        }
        tmp.as_file().sync_all().map_err(|_| DISK)?;
        let path = dir.join("Dueting-Update-arm64.dmg");
        tmp.persist(&path).map_err(|_| DISK)?;
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHA: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn item(tag: &str) -> Value {
        json!({"tag_name":tag, "draft":false, "html_url":"https://untrusted.invalid",
            "assets":[{"name":"Dueting-Rust-2.0.0-arm64.dmg", "state":"uploaded", "size":3,
                       "digest":format!("sha256:{SHA}")}, {"name":SUMS, "state":"uploaded"}]})
    }

    #[test]
    fn addresses_come_from_the_configured_repo() {
        let repo = Repository::parse(DEFAULT_REPO).unwrap();
        assert_eq!(
            repo.api,
            "https://api.github.com/repos/coille02/Dueting/releases?per_page=100"
        );
        let ghe = Repository::parse("https://git.example:9443/team/mac/").unwrap();
        assert_eq!(
            ghe.api,
            "https://git.example:9443/api/v3/repos/team/mac/releases?per_page=100"
        );
        for bad in [
            "http://git.example/a/b",
            "https://key@git.example/a/b",
            "https://git.example/a/../a/b",
            "https://git.example/a/b?token=1",
        ] {
            assert!(Repository::parse(bad).is_err());
        }
        let source = Url::parse(DEFAULT_REPO).unwrap();
        let cdn = Url::parse("https://release-assets.githubusercontent.com/img").unwrap();
        assert!(asset_redirect(&source, &cdn));
        let internal = Url::parse("https://git.example:9443/team/mac").unwrap();
        assert!(asset_redirect(&internal, &internal));
        assert!(!asset_redirect(&internal, &cdn));
        for bad in [
            "https://evil.example/file",
            "http://github.com/file",
            "https://user@github.com/file",
        ] {
            assert!(!asset_redirect(&source, &Url::parse(bad).unwrap()));
        }
    }

    #[test]
    fn selects_the_highest_complete_app_release() {
        let page = Repository::parse(DEFAULT_REPO).unwrap().page;
        let mut draft = item("v2.0.0");
        draft["draft"] = json!(true);
        let mut misleading = item("v2.0.0");
        misleading["prerelease"] = json!(true);
        let mut partial = item("v2.0.0-preview.13");
        partial["assets"][1]["state"] = json!("new");
        let installed = "v2.0.0-preview.4";
        let mut list = vec![
            draft,
            misleading,
            partial,
            item(installed),
            item("v2.0.0-preview.3"),
            item("models-high-v1"),
            item("v2.0.0-rc.1"),
            item("v2.0.0-preview.5+meta"),
            item("v2.0.0-preview.99/x"),
            item("v3.0.0"),
        ];
        assert!(select(&page, &list, installed).unwrap().is_none());
        list.extend([item("v2.0.0-preview.10"), item("v2.0.0-preview.9")]);
        let found = select(&page, &list, installed).unwrap().unwrap();
        assert_eq!(found.tag, "v2.0.0-preview.10");
        list.push(item("v2.0.0"));
        assert_eq!(
            select(&page, &list, installed).unwrap().unwrap().tag,
            "v2.0.0"
        );
        let mut later = item("v2.1.0");
        later["assets"][0]["name"] = json!("Dueting-Rust-2.1.0-arm64.dmg");
        later["assets"][0]["digest"] = Value::Null;
        list.push(later);
        assert_eq!(
            select(&page, &list, installed).unwrap().unwrap().tag,
            "v2.1.0"
        );
    }

    #[test]
    fn renamed_installer_takes_precedence_and_verifies_its_own_checksum() {
        let mut release = item("v2.0.0-preview.6");
        let old = "Dueting-Rust-2.0.0-arm64.dmg";
        let new = "Dueting-2.0.0-arm64.dmg";
        let sums = format!("{SHA}  {new}\n{SHA}  {old}\n");
        let legacy = candidate("", &release).unwrap().1;
        assert_eq!(legacy.dmg, old);
        assert_eq!(legacy.checksum(&sums).unwrap(), SHA);
        let mut renamed = release["assets"][0].clone();
        renamed["name"] = json!(new);
        release["assets"].as_array_mut().unwrap().push(renamed);
        let preferred = candidate("", &release).unwrap().1;
        assert_eq!(preferred.dmg, new);
        assert_eq!(preferred.checksum(&sums).unwrap(), SHA);
        assert!(preferred.checksum(&format!("{SHA}  {old}")).is_err());
        release["assets"].as_array_mut().unwrap().remove(0);
        assert_eq!(candidate("", &release).unwrap().1.dmg, new);
        release["tag_name"] = json!("models-koasr-nano-v1");
        assert!(candidate("", &release).is_none());
    }

    #[test]
    fn build_10_detects_build_11_and_ignores_model_packs() {
        let mut release = item(CURRENT_TAG);
        release["assets"][0]["name"] = json!("Dueting-2.0.0-arm64.dmg");
        let page = Repository::parse(DEFAULT_REPO).unwrap().page;
        let list = [release, item("models-koasr-nano-v1")];
        assert!(include_str!("../Info.plist").contains(&format!(
            "<key>CFBundleVersion</key><string>{}</string>",
            include_str!("../ci/build.txt").trim()
        )));
        // Build 10 shipped as preview.6 before tags followed CFBundleVersion.
        let next = select(&page, &list, "v2.0.0-preview.6").unwrap().unwrap();
        assert!(next.same_repository(&page).is_ok());
        assert!(next
            .same_repository("https://other.example/team/mac/releases")
            .is_err());
        assert_eq!(next.tag, CURRENT_TAG);
        assert_eq!(next.dmg, "Dueting-2.0.0-arm64.dmg");
        assert!(select(&page, &list, CURRENT_TAG).unwrap().is_none());
    }

    #[test]
    fn changing_repository_or_blocking_updates_invalidates_a_cached_offer() {
        configure(&json!({"updateRepository":DEFAULT_REPO,"blockUpdates":false}));
        let release = candidate(&releases_page().unwrap(), &item("v2.0.0-preview.10"))
            .unwrap()
            .1;
        assert_eq!(
            release.page(),
            "https://github.com/coille02/Dueting/releases/tag/v2.0.0-preview.10"
        );
        configure(&json!({"updateRepository":"https://git.example/team/mac","blockUpdates":false}));
        assert_eq!(release.page(), "https://git.example/team/mac/releases");
        assert!(release.same_repository(&releases_page().unwrap()).is_err());
        configure(&json!({"updateRepository":DEFAULT_REPO,"blockUpdates":true}));
        assert!(releases_page().is_err());
        assert!(release.page().is_empty());
    }

    #[test]
    fn rejects_oversized_metadata() {
        assert!(bounded(&b"123"[..], 2).is_err());
        assert_eq!(bounded(&b"12"[..], 2).unwrap(), b"12");
    }

    #[test]
    #[ignore = "downloads a real release from the configured GitHub repository"]
    fn download_published_release() {
        configure(
            &json!({"updateRepository":option_env!("DUETING_UPDATE_REPOSITORY").unwrap_or(DEFAULT_REPO),"blockUpdates":false}),
        );
        let repo = repository().unwrap();
        assert_eq!(releases_page().unwrap(), repo.page);
        if let Some(offer) = check().unwrap() {
            assert_ne!(offer.tag, CURRENT_TAG);
        }
        let data = bounded(get(&repo.api, false, 20).unwrap(), 4 * 1024 * 1024).unwrap();
        let entries: Vec<Value> = serde_json::from_slice(&data).unwrap();
        let tag = std::env::var("DUETING_TEST_RELEASE").unwrap_or_else(|_| CURRENT_TAG.into());
        let release = entries
            .iter()
            .filter_map(|item| candidate(&repo.page, item))
            .map(|(_, release)| release)
            .find(|r| r.tag == tag)
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = release.download(temp.path()).unwrap();
        assert_eq!(fs::metadata(path).unwrap().len(), release.size);
        println!("Verified {} ({} bytes)", release.tag, release.size);
    }

    #[test]
    fn publishes_only_the_named_verified_dmg() {
        let (_, r) = candidate("", &item("v2.0.0")).unwrap();
        let line = format!("{SHA}  {}\n", r.dmg);
        assert!(r.checksum(&format!("{SHA}  other.dmg")).is_err());
        assert!(r.checksum(&line.repeat(2)).is_err());
        assert!(r
            .checksum(&format!("{}  {}", "0".repeat(64), r.dmg))
            .is_err());
        let expected = r.checksum(&line).unwrap();
        let dir = tempfile::tempdir().unwrap();
        for invalid in ["ab", "abd", "abcd"] {
            assert!(r.save(dir.path(), expected, invalid.as_bytes()).is_err());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        }
        let path = r.save(dir.path(), expected, &b"abc"[..]).unwrap();
        assert_eq!(path.parent(), Some(dir.path()));
        assert_eq!(path.extension().unwrap(), "dmg");
        assert_eq!(fs::read(&path).unwrap(), b"abc");
        assert!(r.save(dir.path(), expected, &b"abd"[..]).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"abc");
        assert_eq!(r.save(dir.path(), expected, &b"abc"[..]).unwrap(), path);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
