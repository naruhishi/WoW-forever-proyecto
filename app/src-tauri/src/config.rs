//! Settings (game folder, language, Linux runner...), server definition and the saved login session.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Game folders under "World of Warcraft", newest first: since 1.60.1.70790 the Forever client is its own Battle.net
/// product `wowf` in `_forever_` (Wow.exe); before that it was the Classic beta in `_classic_beta_` (WowB.exe).
pub const GAME_FOLDERS: [&str; 2] = ["_forever_", "_classic_beta_"];
/// The .build.info product of each folder above.
const GAME_PRODUCTS: [&str; 2] = ["wowf", "wow_classic_beta"];
/// The game executable of each folder above (Windows, Linux/Wine).
pub const GAME_EXES: [&str; 2] = ["Wow.exe", "WowB.exe"];

/// Public half of the Ed25519 key built into stock TrinityCore (used by the forever branch too).
pub const STOCK_PUBLIC_KEY: &str = "02596F0D0C061A8B30745988FD72C59E29EC367FB0F341F28E0F08D037BAFC69";
/// Public certificate of the server's private CA (never the key).
pub const CA_PEM: &str = include_str!(concat!(env!("OUT_DIR"), "/forever_root_ca.crt"));

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Server {
    pub name: String,
    /// Host name the client and the certificate use.
    pub portal: String,
    /// Where that host name really is (IP or DNS name of the server).
    pub address: String,
    pub bnet_port: u16,
    pub rest_port: u16,
    pub world_port: u16,
    pub public_key: String,
    pub region_group: u32,
    pub website: String,
}

/// A build-time setting (FOREVER_SERVER_ADDRESS...), set by GitHub Actions from the repository variables.
fn built_in(value: Option<&'static str>, default: &str) -> String {
    value.filter(|v| !v.trim().is_empty()).unwrap_or(default).trim().to_string()
}

/// Your server, from the FOREVER_SERVER_NAME / FOREVER_SERVER_ADDRESS / FOREVER_WEBSITE variables at build time.
/// Players can still change them in Settings > Server (advanced).
impl Default for Server {
    fn default() -> Self {
        Self {
            name: built_in(option_env!("FOREVER_SERVER_NAME"), "Forever"),
            portal: "trinity.actual.battle.net".into(),
            address: built_in(option_env!("FOREVER_SERVER_ADDRESS"), "127.0.0.1"),
            bnet_port: 1119,
            rest_port: 8081,
            world_port: 8085,
            public_key: STOCK_PUBLIC_KEY.into(),
            region_group: 8,
            website: built_in(option_env!("FOREVER_WEBSITE"), ""),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LinuxSettings {
    /// Proton folder (run through umu-run) or "wine".
    pub runner: String,
    pub prefix: String,
    pub gamescope: bool,
    pub gamescope_args: String,
    pub keyboard: String,
}

impl Default for LinuxSettings {
    fn default() -> Self {
        Self {
            runner: String::new(),
            prefix: home().join("Games/forever-wow").to_string_lossy().into_owned(),
            gamescope: false,
            gamescope_args: "-f".into(),
            keyboard: String::new(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub server: Server,
    /// The `_forever_` folder (contains Wow.exe, or the game .app on macOS; `_classic_beta_` and WowB.exe before 70790).
    pub game_dir: String,
    /// textLocale / audioLocale, e.g. frFR.
    pub locale: String,
    /// Launcher language: fr, en, es, pt, or empty for the system language.
    pub language: String,
    pub linux: LinuxSettings,
}

/// Login kept between launches: the 30-day launcher token of the bnetserver, never the password.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub email: String,
    pub token: String,
    pub expires: u64,
}

pub const LOCALES: &[&str] = &["frFR", "enUS", "enGB", "deDE", "esES", "esMX", "itIT", "ptBR", "ruRU", "koKR", "zhCN", "zhTW"];

pub fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(home).join("forever-launcher-app")
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(data)?;
    }
    #[cfg(not(unix))]
    std::fs::write(&tmp, data)?;
    std::fs::rename(tmp, path)
}

impl Settings {
    pub fn load() -> Self {
        let mut s: Settings = read_json(&config_dir().join("settings.json")).unwrap_or_default();
        if s.game_dir.is_empty() {
            s.game_dir = detect_game_dir().unwrap_or_default();
        }
        if s.locale.is_empty() {
            s.locale = installed_locale(Path::new(&s.game_dir)).unwrap_or_else(|| "enUS".into());
        }
        #[cfg(target_os = "linux")]
        {
            if s.linux.runner.is_empty() {
                s.linux.runner = crate::system::default_runner();
            }
            if s.linux.keyboard.is_empty() {
                s.linux.keyboard = crate::system::keyboard_layout();
            }
        }
        s
    }

    pub fn save(&self) -> std::io::Result<()> {
        write_private(&config_dir().join("settings.json"), &serde_json::to_vec_pretty(self).unwrap())
    }

    /// Wow.exe / WowB.exe (Windows, Linux/Wine) or the game .app (macOS).
    pub fn exe(&self) -> PathBuf {
        game_binary(Path::new(&self.game_dir))
    }

    pub fn game_found(&self) -> bool {
        !self.game_dir.is_empty() && self.exe().exists()
    }
}

impl Session {
    pub fn load() -> Option<Self> {
        read_json::<Session>(&config_dir().join("session.json")).filter(|s| !s.token.is_empty())
    }

    pub fn save(&self) -> std::io::Result<()> {
        write_private(&config_dir().join("session.json"), &serde_json::to_vec(self).unwrap())
    }

    pub fn clear() {
        let _ = std::fs::remove_file(config_dir().join("session.json"));
    }
}

/// Index in GAME_FOLDERS of the client in this folder: by folder name, else by the executable it holds (0 if unknown).
fn game_kind(dir: &Path) -> usize {
    let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    GAME_FOLDERS
        .iter()
        .position(|f| *f == name)
        .or_else(|| GAME_EXES.iter().position(|e| dir.join(e).exists()))
        .unwrap_or(0)
}

/// The .build.info row of the client in this folder, as (column name, value) pairs.
fn build_info_row(game_dir: &Path) -> Option<Vec<(String, String)>> {
    let info = std::fs::read_to_string(game_dir.parent()?.join(".build.info")).ok()?;
    parse_build_info(&info, GAME_PRODUCTS[game_kind(game_dir)])
}

fn parse_build_info(info: &str, product: &str) -> Option<Vec<(String, String)>> {
    let mut lines = info.lines();
    let header: Vec<String> =
        lines.next()?.split('|').map(|c| c.split('!').next().unwrap_or("").trim().to_string()).collect();
    let col = header.iter().position(|c| c == "Product")?;
    let row = lines.map(|l| l.trim_end().split('|').collect::<Vec<_>>()).find(|row| row.get(col) == Some(&product))?;
    Some(header.into_iter().zip(row.into_iter().map(String::from)).collect())
}

fn column(row: &[(String, String)], name: &str) -> Option<String> {
    row.iter().find(|(c, _)| c == name).map(|(_, v)| v.clone()).filter(|v| !v.is_empty())
}

/// Language the client was installed with, from the Tags column of .build.info next to the game folder.
pub fn installed_locale(game_dir: &Path) -> Option<String> {
    let tags = column(&build_info_row(game_dir)?, "Tags")?;
    LOCALES.iter().find(|l| tags.contains(&format!("{l} text"))).map(|l| l.to_string())
}

/// Full client version (e.g. 1.60.1.71139), from the Version column of .build.info next to the game folder.
pub fn installed_version(game_dir: &Path) -> Option<String> {
    column(&build_info_row(game_dir)?, "Version")
}

/// File name of the game executable in this folder (Wow.exe for `_forever_`, WowB.exe for `_classic_beta_`).
#[cfg(not(target_os = "macos"))]
pub fn game_exe_name(dir: &Path) -> &'static str {
    GAME_EXES[game_kind(dir)]
}

#[cfg(not(target_os = "macos"))]
fn game_binary(dir: &Path) -> PathBuf {
    dir.join(game_exe_name(dir))
}

/// Re-signed copy of the game app that the launcher starts on macOS (see macos.rs), next to the original.
#[cfg(target_os = "macos")]
pub const MAC_COPY_NAME: &str = "World of Warcraft Forever.app";

/// The first .app in the folder (the Classic beta app name is not fixed), other than the launcher's copy.
#[cfg(target_os = "macos")]
fn game_binary(dir: &Path) -> PathBuf {
    std::fs::read_dir(dir)
        .ok()
        .and_then(|d| {
            let mut apps: Vec<PathBuf> = d
                .flatten()
                .filter(|e| {
                    let name = e.file_name().to_string_lossy().into_owned();
                    !name.starts_with('.') && name != MAC_COPY_NAME
                })
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "app"))
                .collect();
            apps.sort();
            apps.into_iter().next()
        })
        .unwrap_or_else(|| dir.join("World of Warcraft.app"))
}

fn detect_game_dir() -> Option<String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    for root in ["C:\\Program Files (x86)", "C:\\Program Files", "D:\\", "D:\\Games", "E:\\", "E:\\Games"] {
        for folder in GAME_FOLDERS {
            candidates.push(Path::new(root).join("World of Warcraft").join(folder));
        }
    }
    #[cfg(target_os = "macos")]
    for root in ["/Applications/World of Warcraft", &home().join("Applications/World of Warcraft").to_string_lossy()] {
        for folder in GAME_FOLDERS {
            candidates.push(Path::new(root).join(folder));
        }
    }
    #[cfg(target_os = "linux")]
    {
        // a Lutris entry that already points at the game (Wow.exe in _forever_, or WowB.exe)
        if let Ok(dir) = std::fs::read_dir(home().join(".local/share/lutris/games")) {
            for entry in dir.flatten() {
                if let Ok(text) = std::fs::read_to_string(entry.path()) {
                    for line in text.lines() {
                        if let Some(exe) = line.trim().strip_prefix("exe:") {
                            let exe = exe.trim().trim_matches(|c| c == '\'' || c == '"');
                            let lower = exe.to_ascii_lowercase().replace('\\', "/");
                            if lower.ends_with("/wowb.exe") || lower.ends_with("_forever_/wow.exe") {
                                if let Some(parent) = Path::new(exe).parent() {
                                    candidates.push(parent.to_path_buf());
                                }
                            }
                        }
                    }
                }
            }
        }
        for root in ["Games/battlenet/drive_c/Program Files (x86)/World of Warcraft", "Games/World of Warcraft"] {
            for folder in GAME_FOLDERS {
                candidates.push(home().join(root).join(folder));
            }
        }
    }
    candidates.into_iter().find(|p| game_binary(p).exists()).map(|p| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUILD_INFO: &str = "Branch!STRING:0|Active!DEC:1|Tags!STRING:0|Version!STRING:0|Product!STRING:0\r\n\
        us|1|Windows x86_64 US? acct-ESP? geoip-ES? esES speech?:Windows x86_64 US? acct-ESP? geoip-ES? esES text?|11.0.5.57000|wow\r\n\
        us|1|Windows x86_64 US? acct-ESP? geoip-ES? frFR speech?:Windows x86_64 US? acct-ESP? geoip-ES? frFR text?|1.60.1.71139|wowf\r\n";

    #[test]
    fn build_info_picks_the_forever_product() {
        let row = parse_build_info(BUILD_INFO, "wowf").unwrap();
        assert_eq!(column(&row, "Version").as_deref(), Some("1.60.1.71139"));
        assert!(column(&row, "Tags").unwrap().contains("frFR text"));
        assert!(parse_build_info(BUILD_INFO, "wow_classic_beta").is_none());
    }

    #[test]
    fn game_kind_follows_the_folder() {
        assert_eq!(game_kind(Path::new("/x/World of Warcraft/_forever_")), 0);
        assert_eq!(game_kind(Path::new("/x/World of Warcraft/_classic_beta_")), 1);
    }
}
