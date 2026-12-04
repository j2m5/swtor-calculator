use reqwest::{blocking::Client, redirect::Policy, Url};
use same_file::Handle;
use semver::Version;
use serde::Deserialize;
use std::{
    env, fs,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const REPO: &str = "j2m5/swtor-calculator";
const EXE: &str = "swtor-calculator.exe";
const MAX_ZIP: u64 = 128 * 1024 * 1024;
const MAX_LIST: u64 = 4 * 1024 * 1024;
const PUBLIC_KEY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/update-public-key.bin"));

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
}

#[derive(Clone, Debug)]
pub struct Offer {
    pub version: String,
    url: Url,
    size: u64,
}

#[derive(Debug)]
pub enum InstallOutcome {
    Updated,
    RestartRequired(String),
}

fn select_release(
    current: &Version,
    releases: Vec<Release>,
    local_api: Option<&Url>,
) -> Option<Offer> {
    releases
        .into_iter()
        .filter_map(|release| {
            let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
            if release.draft
                || release.prerelease != !version.pre.is_empty()
                || (current.pre.is_empty() && release.prerelease)
                || !version.cmp_precedence(current).is_gt()
            {
                return None;
            }
            let name = format!("swtor-calculator-{version}-windows-x64.zip");
            let asset = release
                .assets
                .into_iter()
                .find(|asset| asset.name == name)?;
            if !(1..=MAX_ZIP).contains(&asset.size) {
                return None;
            }
            let url = Url::parse(&asset.browser_download_url).ok()?;
            let valid_url = match local_api {
                Some(api) => {
                    url.origin() == api.origin()
                        && url.username().is_empty()
                        && url.password().is_none()
                }
                None => {
                    url.as_str()
                        == format!(
                            "https://github.com/{REPO}/releases/download/{}/{name}",
                            release.tag_name
                        )
                }
            };
            valid_url.then(|| {
                let offer = Offer {
                    version: version.to_string(),
                    url,
                    size: asset.size,
                };
                (version, offer)
            })
        })
        .max_by(|a, b| a.0.cmp_precedence(&b.0))
        .map(|(_, offer)| offer)
}

#[derive(Clone)]
pub struct Updater {
    key: zipsign_api::VerifyingKey,
    local_api: Option<Url>,
    executable: PathBuf,
    running_image: Arc<Handle>,
}

impl Updater {
    pub fn configured() -> Option<Self> {
        let key = zipsign_api::VerifyingKey::from_bytes(PUBLIC_KEY.try_into().ok()?).ok()?;
        if key.is_weak() {
            return None;
        }
        // Measurement processes are offline by default. A fixture may supply its own loopback feed.
        let local_api = if env::var_os("SWTOR_MEASURE_DIR").is_some() {
            env::var_os("SWTOR_DATA_DIR")?;
            let url = Url::parse(&env::var("SWTOR_UPDATE_TEST_API").ok()?).ok()?;
            if url.scheme() != "http"
                || url.host_str() != Some("127.0.0.1")
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return None;
            }
            Some(url)
        } else {
            None
        };
        let executable = env::current_exe().ok()?;
        let running_image = Arc::new(Handle::from_path(&executable).ok()?);
        Some(Self {
            key,
            local_api,
            executable,
            running_image,
        })
    }

    fn client(&self) -> Result<Client, String> {
        let local = self.local_api.clone();
        let mut builder = Client::builder()
            .user_agent(concat!("SWTOR-Gear-Calculator/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(8));
        if local.is_some() {
            builder = builder.no_proxy();
        }
        builder
            .redirect(Policy::custom(move |attempt| {
                let url = attempt.url();
                let trusted = match &local {
                    Some(api) => url.origin() == api.origin(),
                    None => {
                        url.scheme() == "https"
                            && matches!(
                                url.host_str(),
                                Some(
                                    "api.github.com"
                                        | "github.com"
                                        | "release-assets.githubusercontent.com"
                                        | "objects.githubusercontent.com"
                                )
                            )
                    }
                };
                if trusted
                    && url.username().is_empty()
                    && url.password().is_none()
                    && attempt.previous().len() < 5
                {
                    attempt.follow()
                } else {
                    attempt.error("unexpected update redirect")
                }
            }))
            .build()
            .map_err(|_| "Не удалось подключиться к сервису обновлений.".into())
    }

    pub fn check(&self) -> Result<Option<Offer>, String> {
        let base = self
            .local_api
            .as_ref()
            .map(Url::as_str)
            .unwrap_or("https://api.github.com");
        let url = format!(
            "{}/repos/{REPO}/releases?per_page=100",
            base.trim_end_matches('/')
        );
        let response = self
            .client()?
            .get(url)
            .timeout(Duration::from_secs(12))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|_| "Не удалось проверить обновления.")?;
        let mut body = Vec::new();
        response
            .take(MAX_LIST + 1)
            .read_to_end(&mut body)
            .map_err(|_| "Не удалось прочитать список версий.")?;
        if body.len() as u64 > MAX_LIST {
            return Err("Список версий слишком большой.".into());
        }
        let releases = serde_json::from_slice(&body)
            .map_err(|_| "Сервис прислал некорректный список версий.")?;
        let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo package version");
        Ok(select_release(&current, releases, self.local_api.as_ref()))
    }

    pub fn install(&self, offer: &Offer) -> Result<InstallOutcome, String> {
        let folder = self
            .executable
            .parent()
            .ok_or("Не найдена папка калькулятора.")?;
        let stage = self_update::TempDir::new_in(folder)
            .map_err(|_| "Нет доступа для записи в папку калькулятора.")?;
        let archive = stage.path().join("update.zip");
        let mut file = File::create(&archive).map_err(|_| "Не удалось создать временный ZIP.")?;
        let response = self
            .client()?
            .get(offer.url.clone())
            .timeout(Duration::from_secs(120))
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|_| "Не удалось скачать обновление.")?;
        let incomplete = "Загрузка прервалась или размер файла изменился.";
        if response
            .content_length()
            .is_some_and(|len| len != offer.size)
        {
            return Err(incomplete.into());
        }
        let bytes =
            io::copy(&mut response.take(offer.size + 1), &mut file).map_err(|_| incomplete)?;
        if bytes != offer.size {
            return Err(incomplete.into());
        }
        drop(file);
        let context = format!("swtor-calculator/windows-x64/{}", offer.version);
        // Keep this read-only handle open through extraction, denying writers and renames.
        const FILE_SHARE_READ: u32 = 1;
        let mut signed = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&archive)
            .map_err(|_| "Не удалось прочитать обновление.")?;
        zipsign_api::verify::verify_zip(
            &mut signed,
            std::slice::from_ref(&self.key),
            Some(context.as_bytes()),
        )
        .map_err(|_| "Подпись пакета обновления не прошла проверку.")?;
        self_update::Extract::from_source(&archive)
            .extract_file(stage.path(), EXE)
            .map_err(|_| "Не удалось извлечь калькулятор из ZIP.")?;
        drop(signed);
        let new_exe = stage.path().join(EXE);
        check_windows_image(&new_exe)
            .map_err(|_| "В архиве отсутствует приложение для Windows x64.")?;

        // All running copies share this short lock. Recheck the file ID under it:
        // a second instance may still be running the old image after the first has updated.
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        let _lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(folder.join(".swtor-calculator.update-lock"))
            .map_err(|_| "Другая копия калькулятора обновляется или папка недоступна.")?;
        replace_with_recovery(
            &self.executable,
            &self.running_image,
            stage,
            &new_exe,
            |path| self_update::self_replace::self_replace(path),
        )
    }
}

fn replace_with_recovery(
    executable: &Path,
    running_image: &Handle,
    stage: self_update::TempDir,
    new_exe: &Path,
    replace: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<InstallOutcome, String> {
    if Handle::from_path(executable).map_err(|_| "Не удалось проверить установленную версию.")?
        != *running_image
    {
        return Ok(InstallOutcome::RestartRequired(
            "Файл калькулятора уже заменён.".into(),
        ));
    }

    // self-replace can fail after Windows has renamed the running image.
    // Keep a full copy until the replacement returns, even on FAT/exFAT.
    let backup = stage.path().join("previous.exe");
    fs::copy(executable, &backup)
        .map_err(|_| "Не удалось сохранить прежнюю версию перед заменой.")?;
    if replace(new_exe).is_err() {
        if !executable.try_exists().unwrap_or(false) {
            if fs::rename(&backup, executable).is_err() {
                let recovery = stage.keep().join("previous.exe");
                return Err(format!(
                    "Прежнюю версию можно восстановить из {}.",
                    recovery.display()
                ));
            }
            // This copy has a new file ID. Reopen it before attempting another update.
            return Ok(InstallOutcome::RestartRequired(
                "Замена не удалась. Прежняя версия восстановлена.".into(),
            ));
        }
        return Err("Windows не смогла заменить файл калькулятора.".into());
    }
    Ok(InstallOutcome::Updated)
}

fn check_windows_image(path: &Path) -> io::Result<()> {
    let bad_image = || io::Error::new(io::ErrorKind::InvalidData, "expected PE32+ x64 executable");
    let mut file = File::open(path)?;
    let mut dos = [0; 64];
    file.read_exact(&mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err(bad_image());
    }
    let pe_offset = u32::from_le_bytes(dos[60..64].try_into().unwrap());
    file.seek(SeekFrom::Start(u64::from(pe_offset)))?;
    let mut header = [0; 26];
    file.read_exact(&mut header)?;
    let flags = u16::from_le_bytes([header[22], header[23]]);
    if &header[..4] != b"PE\0\0"
        || header[4..6] != 0x8664u16.to_le_bytes()
        || header[24..26] != 0x20bu16.to_le_bytes()
        || flags & 0x2002 != 0x0002
    {
        return Err(bad_image());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_after_rename_restores_backup_and_requires_restart() {
        let folder = self_update::TempDir::new().unwrap();
        let executable = folder.path().join(EXE);
        fs::write(&executable, b"original executable").unwrap();
        let running_image = Handle::from_path(&executable).unwrap();
        let stage = self_update::TempDir::new_in(folder.path()).unwrap();
        let new_exe = stage.path().join(EXE);
        fs::write(&new_exe, b"new executable").unwrap();
        let outcome = replace_with_recovery(&executable, &running_image, stage, &new_exe, |_| {
            fs::rename(&executable, folder.path().join("relocated.exe"))?;
            Err(io::Error::other("simulated failure after rename"))
        })
        .unwrap();
        assert!(matches!(outcome, InstallOutcome::RestartRequired(_)));
        assert_eq!(fs::read(&executable).unwrap(), b"original executable");
        assert_ne!(Handle::from_path(&executable).unwrap(), running_image);
    }

    #[test]
    fn stale_instance_requests_restart_without_replacing_newer_image() {
        let folder = self_update::TempDir::new().unwrap();
        let executable = folder.path().join(EXE);
        fs::write(&executable, b"old executable").unwrap();
        let running_image = Handle::from_path(&executable).unwrap();
        fs::rename(&executable, folder.path().join("old.exe")).unwrap();
        fs::write(&executable, b"installed by another instance").unwrap();
        let stage = self_update::TempDir::new_in(folder.path()).unwrap();
        let new_exe = stage.path().join(EXE);
        let outcome = replace_with_recovery(&executable, &running_image, stage, &new_exe, |_| {
            panic!("a stale instance must not replace the installed image")
        })
        .unwrap();
        assert!(matches!(outcome, InstallOutcome::RestartRequired(_)));
        assert_eq!(
            fs::read(&executable).unwrap(),
            b"installed by another instance"
        );
    }

    #[test]
    fn failure_before_rename_remains_retryable() {
        let folder = self_update::TempDir::new().unwrap();
        let executable = folder.path().join(EXE);
        fs::write(&executable, b"original executable").unwrap();
        let running_image = Handle::from_path(&executable).unwrap();
        let stage = self_update::TempDir::new_in(folder.path()).unwrap();
        let new_exe = stage.path().join(EXE);
        let result = replace_with_recovery(&executable, &running_image, stage, &new_exe, |_| {
            Err(io::Error::other("simulated sharing violation"))
        });
        assert!(result.is_err());
        assert_eq!(Handle::from_path(&executable).unwrap(), running_image);
        assert_eq!(fs::read(&executable).unwrap(), b"original executable");
    }

    fn release(version: &str) -> Release {
        let name = format!("swtor-calculator-{version}-windows-x64.zip");
        Release {
            tag_name: format!("v{version}"),
            draft: false,
            prerelease: version.contains('-'),
            assets: vec![Asset {
                browser_download_url: format!(
                    "https://github.com/j2m5/swtor-calculator/releases/download/v{version}/{name}"
                ),
                name,
                size: 12_345,
            }],
        }
    }

    #[test]
    fn beta_takes_highest_eligible_semver_even_if_api_order_differs() {
        let list = ["0.2.0-beta.3", "0.2.0-beta.12", "0.2.0-beta.4"].map(release);
        let offer =
            select_release(&Version::parse("0.2.0-beta.2").unwrap(), list.into(), None).unwrap();
        assert_eq!(offer.version, "0.2.0-beta.12");
    }

    #[test]
    fn stable_skips_prereleases_and_beta_can_graduate_to_stable() {
        let stable = Version::parse("0.1.0").unwrap();
        assert_eq!(
            select_release(
                &stable,
                vec![release("0.3.0-beta.1"), release("0.2.0")],
                None
            )
            .unwrap()
            .version,
            "0.2.0"
        );
        assert_eq!(
            select_release(
                &Version::parse("0.2.0-beta.12").unwrap(),
                vec![release("0.2.0")],
                None
            )
            .unwrap()
            .version,
            "0.2.0"
        );
    }

    #[test]
    fn skips_drafts_downgrades_wrong_arch_and_cross_origin_or_oversized_downloads() {
        let mut bad = vec![];
        for kind in 0..8 {
            let mut r = release("0.2.0-beta.5");
            let a = &mut r.assets[0];
            match kind {
                0 => r.draft = true,
                1 => a.name = "swtor-calculator-0.2.0-beta.5-linux.zip".into(),
                2 => a.browser_download_url = "https://example.com/swtor.zip".into(),
                3 => a.size = MAX_ZIP + 1,
                4 => a.size = 0,
                5 => a.browser_download_url = a.browser_download_url.replace(REPO, "other/project"),
                6 => a.browser_download_url = a.browser_download_url.replace("https:", "http:"),
                _ => r.prerelease = false,
            }
            bad.push(r);
        }
        bad.extend([release("0.2.0-beta.1"), release("0.2.0-beta.2")]);
        assert!(select_release(&Version::parse("0.2.0-beta.2").unwrap(), bad, None).is_none());
    }
}
