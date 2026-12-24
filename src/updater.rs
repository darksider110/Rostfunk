use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::thread;
use std::time::Duration;

use crate::logging;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RELEASES_URL: &str = "https://api.github.com/repos/darksider110/Rostfunk/releases/latest";
const PRERELEASE_RELEASES_URL: &str =
    "https://api.github.com/repos/darksider110/Rostfunk/releases?per_page=5";
const SHA256SUMS_NAME: &str = "SHA256SUMS.txt";
const DOWNLOAD_ATTEMPTS: u64 = 3;
const RETRY_BACKOFF_MS: [u64; 2] = [500, 1500];
static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone)]
pub struct UpdateInfo {
    pub version: String,
    pub download_url: String,
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct StagedUpdate {
    pub version: String,
    pub exe_path: PathBuf,
}

#[derive(Debug, Clone, Copy)]
pub enum UpdateProgress {
    Downloading { downloaded: u64, total: Option<u64> },
    Verifying,
}

fn github_token() -> Option<String> {
    std::env::var("ROSTFUNK_GITHUB_TOKEN")
        .ok()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn curl_config(token: &str) -> String {
    let escaped = token.replace('\\', "\\\\").replace('"', "\\\"");
    format!("header = \"Authorization: Bearer {escaped}\"\n")
}

fn run_curl(args: &[String], token: Option<&str>) -> Option<std::process::Output> {
    let mut cmd = Command::new("curl.exe");
    cmd.args(args);
    cmd.stdin(if token.is_some() { Stdio::piped() } else { Stdio::null() });
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().ok()?;
    if let Some(token) = token {
        if let Some(mut stdin) = child.stdin.take() {
            let config = curl_config(token);
            if stdin.write_all(config.as_bytes()).is_err() {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    child.wait_with_output().ok()
}

enum Json {
    Str(String),
    Bool(bool),
    Number(u64),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
    Other,
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(value) => Some(*value),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Number(value) => Some(*value),
            _ => None,
        }
    }

    fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(items) => Some(items),
            _ => None,
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self { bytes: input.as_bytes(), pos: 0 }
    }

    fn parse_document(&mut self) -> Option<Json> {
        self.skip_ws();
        let value = self.parse_value()?;
        self.skip_ws();
        if self.pos == self.bytes.len() { Some(value) } else { None }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Option<Json> {
        self.skip_ws();
        match *self.bytes.get(self.pos)? {
            b'"' => self.parse_string().map(Json::Str),
            b'[' => self.parse_array(),
            b'{' => self.parse_object(),
            b't' => {
                self.expect_literal(b"true")?;
                Some(Json::Bool(true))
            }
            b'f' => {
                self.expect_literal(b"false")?;
                Some(Json::Bool(false))
            }
            b'n' => {
                self.expect_literal(b"null")?;
                Some(Json::Other)
            }
            b'-' | b'0'..=b'9' => {
                let start = self.pos;
                self.parse_number()?;
                let text = std::str::from_utf8(self.bytes.get(start..self.pos)?).ok()?;
                Some(text.parse::<u64>().map(Json::Number).unwrap_or(Json::Other))
            }
            _ => None,
        }
    }

    fn expect_literal(&mut self, literal: &[u8]) -> Option<()> {
        if self.bytes.get(self.pos..self.pos + literal.len())? == literal {
            self.pos += literal.len();
            Some(())
        } else {
            None
        }
    }

    fn parse_number(&mut self) -> Option<()> {
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let digits_start = self.pos;
        while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if self.pos == digits_start {
            return None;
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return None;
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e') | Some(b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return None;
            }
        }
        Some(())
    }

    fn parse_hex4(&mut self) -> Option<u32> {
        let slice = self.bytes.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        let mut value = 0u32;
        for &b in slice {
            let digit = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return None,
            };
            value = value * 16 + u32::from(digit);
        }
        Some(value)
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let b = *self.bytes.get(self.pos)?;
            self.pos += 1;
            match b {
                b'"' => return Some(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.parse_hex4()?;
                            let mut code = first;
                            if (0xD800..=0xDBFF).contains(&first) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                    return None;
                                }
                                self.pos += 2;
                                let second = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&second) {
                                    return None;
                                }
                                code = 0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00);
                            } else if (0xDC00..=0xDFFF).contains(&first) {
                                return None;
                            }
                            out.push(char::from_u32(code)?);
                        }
                        _ => return None,
                    }
                }
                0x00..=0x1F => return None,
                _ => {
                    let start = self.pos - 1;
                    while let Some(&next) = self.bytes.get(self.pos) {
                        if next == b'"' || next == b'\\' || next < 0x20 {
                            break;
                        }
                        self.pos += 1;
                    }
                    out.push_str(std::str::from_utf8(&self.bytes[start..self.pos]).ok()?);
                }
            }
        }
    }

    fn parse_array(&mut self) -> Option<Json> {
        self.pos += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Some(Json::Arr(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Some(Json::Arr(items));
                }
                _ => return None,
            }
        }
    }

    fn parse_object(&mut self) -> Option<Json> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Some(Json::Obj(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return None;
            }
            self.pos += 1;
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Some(Json::Obj(entries));
                }
                _ => return None,
            }
        }
    }
}

fn trim_version_prefix(tag: &str) -> &str {
    let trimmed = tag.trim();
    if let Some(rest) = trimmed.strip_prefix('v') {
        rest
    } else if let Some(rest) = trimmed.strip_prefix('V') {
        rest
    } else {
        trimmed
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<Vec<String>>,
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_prerelease(a, b),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(a: &[String], b: &[String]) -> Ordering {
    for (left, right) in a.iter().zip(b.iter()) {
        let ordering = compare_prerelease_identifier(left, right);
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    a.len().cmp(&b.len())
}

fn compare_prerelease_identifier(a: &str, b: &str) -> Ordering {
    let a_numeric = !a.is_empty() && a.bytes().all(|c| c.is_ascii_digit());
    let b_numeric = !b.is_empty() && b.bytes().all(|c| c.is_ascii_digit());
    match (a_numeric, b_numeric) {
        (true, true) => {
            let ordering = a
                .parse::<u64>()
                .ok()
                .zip(b.parse::<u64>().ok())
                .map(|(left, right)| left.cmp(&right));
            match ordering {
                Some(Ordering::Equal) | None => a.cmp(b),
                Some(order) => order,
            }
        }
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => match (split_alpha_numeric_suffix(a), split_alpha_numeric_suffix(b)) {
            (Some((a_prefix, a_number)), Some((b_prefix, b_number))) if a_prefix == b_prefix => {
                match a_number.cmp(&b_number) {
                    Ordering::Equal => a.cmp(b),
                    order => order,
                }
            }
            _ => a.cmp(b),
        },
    }
}

fn split_alpha_numeric_suffix(identifier: &str) -> Option<(&str, u64)> {
    let prefix_len = identifier
        .bytes()
        .take_while(|c| c.is_ascii_alphabetic())
        .count();
    if prefix_len == 0 || prefix_len == identifier.len() {
        return None;
    }
    let (prefix, suffix) = identifier.split_at(prefix_len);
    if !suffix.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    suffix.parse::<u64>().ok().map(|number| (prefix, number))
}

fn parse_numeric_component(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

fn parse_semver(version: &str) -> Option<SemVer> {
    let cleaned = trim_version_prefix(version);
    if cleaned.is_empty() {
        return None;
    }

    let (without_build, _build) = match cleaned.split_once('+') {
        Some((core, build)) => {
            if build.is_empty()
                || !build
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'))
            {
                return None;
            }
            (core, Some(build))
        }
        None => (cleaned, None),
    };

    let (core, prerelease) = match without_build.split_once('-') {
        Some((core, pre)) => {
            if pre.is_empty()
                || pre.split('.').any(|identifier| {
                    identifier.is_empty()
                        || !identifier
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
            {
                return None;
            }
            (core, Some(pre))
        }
        None => (without_build, None),
    };

    let mut parts = core.split('.');
    let major = parse_numeric_component(parts.next()?)?;
    let minor = parse_numeric_component(parts.next()?)?;
    let patch = parse_numeric_component(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }

    let prerelease = prerelease.map(|pre| pre.split('.').map(str::to_string).collect());

    Some(SemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_semver(candidate), parse_semver(current)) {
        (Some(new), Some(old)) => new > old,
        _ => false,
    }
}

fn asset_url<'a>(asset: &'a Json, token: Option<&str>) -> Option<&'a str> {
    if token.is_some() {
        asset
            .get("url")
            .and_then(Json::as_str)
            .or_else(|| asset.get("browser_download_url").and_then(Json::as_str))
    } else {
        asset
            .get("browser_download_url")
            .and_then(Json::as_str)
            .or_else(|| asset.get("url").and_then(Json::as_str))
    }
}

fn find_asset<'a>(assets: &'a [Json], name: &str) -> Option<&'a Json> {
    assets.iter().find(|item| {
        item.get("name")
            .and_then(Json::as_str)
            .is_some_and(|asset_name| asset_name.eq_ignore_ascii_case(name))
    })
}

fn parse_sha256sums(text: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let name = name.trim_start_matches('*');
        if name.eq_ignore_ascii_case("rostfunk.exe")
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn fetch_asset_text(url: &str, token: Option<&str>) -> Option<String> {
    let mut args = vec![
        "-sS".to_string(),
        "-f".to_string(),
        "-L".to_string(),
        "--connect-timeout".to_string(),
        "5".to_string(),
        "--max-time".to_string(),
        "15".to_string(),
        "-H".to_string(),
        "User-Agent: Rostfunk".to_string(),
        "-H".to_string(),
        "Accept: application/octet-stream".to_string(),
    ];
    if token.is_some() {
        args.push("-K".to_string());
        args.push("-".to_string());
    }
    args.push(url.to_string());
    let output = run_curl(&args, token)?;
    if !output.status.success() {
        let detail = summarize_stderr(&String::from_utf8_lossy(&output.stderr));
        logging::warn(format!(
            "fetch_asset_text: curl.exe failed for {url} ({detail})"
        ));
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn release_to_update(root: &Json, token: Option<&str>) -> Option<UpdateInfo> {
    let tag = root.get("tag_name").and_then(Json::as_str)?;
    let version = trim_version_prefix(tag).to_string();
    if !is_newer(&version, env!("CARGO_PKG_VERSION")) {
        logging::debug(format!(
            "release_to_update: release {version} is not newer than {}",
            env!("CARGO_PKG_VERSION")
        ));
        return None;
    }
    let Some(assets) = root.get("assets").and_then(Json::as_arr) else {
        logging::warn(format!("release_to_update: release {version} has no assets"));
        return None;
    };
    let Some(asset) = find_asset(assets, "rostfunk.exe") else {
        logging::warn(format!(
            "release_to_update: release {version} has no rostfunk.exe asset"
        ));
        return None;
    };
    let Some(download_url) = asset_url(asset, token) else {
        logging::warn(format!(
            "release_to_update: release {version} asset has no download URL"
        ));
        return None;
    };
    if download_url.is_empty() {
        logging::warn(format!(
            "release_to_update: release {version} asset download URL is empty"
        ));
        return None;
    }
    let size = asset.get("size").and_then(Json::as_u64);
    let sha256 = find_asset(assets, SHA256SUMS_NAME)
        .and_then(|sums| asset_url(sums, token))
        .filter(|url| !url.is_empty())
        .and_then(|url| fetch_asset_text(url, token))
        .and_then(|text: String| parse_sha256sums(text.as_str()));
    if sha256.is_none() {
        logging::warn(format!(
            "release_to_update: no SHA256 checksum available for {version}"
        ));
    }
    Some(UpdateInfo {
        version,
        download_url: download_url.to_string(),
        sha256,
        size,
    })
}

fn request_releases(url: &str, token: Option<&str>) -> Option<(String, String)> {
    let mut args = vec![
        "-sS".to_string(),
        "-L".to_string(),
        "--connect-timeout".to_string(),
        "5".to_string(),
        "--max-time".to_string(),
        "15".to_string(),
        "-H".to_string(),
        "User-Agent: Rostfunk".to_string(),
        "-H".to_string(),
        "Accept: application/vnd.github+json".to_string(),
    ];
    if token.is_some() {
        args.push("-K".to_string());
        args.push("-".to_string());
    }
    args.push("-w".to_string());
    args.push("\n%{http_code}".to_string());
    args.push(url.to_string());

    let output = run_curl(&args, token)?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let (body, status) = text.rsplit_once('\n')?;
    Some((body.to_string(), status.trim().to_string()))
}

pub fn check_for_update(channel: &str) -> Result<Option<UpdateInfo>, String> {
    let token = github_token();
    let prerelease = channel.trim().eq_ignore_ascii_case("prerelease");
    logging::info(format!(
        "Update check started (channel={}, token={})",
        if prerelease { "prerelease" } else { "stable" },
        token.is_some()
    ));

    if prerelease {
        let Some((body, status)) = request_releases(PRERELEASE_RELEASES_URL, token.as_deref())
        else {
            logging::warn("Update check failed: prerelease request failed");
            return Ok(None);
        };
        if status != "200" {
            logging::warn(format!(
                "Update check failed: prerelease request returned HTTP {status}"
            ));
            return Ok(None);
        }
        let Some(root) = Parser::new(&body).parse_document() else {
            logging::warn("Update check failed: could not parse prerelease response");
            return Ok(None);
        };
        let Some(releases) = root.as_arr() else {
            logging::warn("Update check failed: prerelease response is not an array");
            return Ok(None);
        };
        let mut best: Option<(SemVer, UpdateInfo)> = None;
        for release in releases {
            if release.get("draft").and_then(Json::as_bool).unwrap_or(false) {
                continue;
            }
            let Some(info) = release_to_update(release, token.as_deref()) else {
                continue;
            };
            let Some(parsed) = parse_semver(&info.version) else {
                logging::warn(format!(
                    "Update check: ignoring release with invalid version {}",
                    info.version
                ));
                continue;
            };
            if best
                .as_ref()
                .is_none_or(|(best_version, _)| parsed.cmp(best_version) == Ordering::Greater)
            {
                best = Some((parsed, info));
            }
        }
        match &best {
            Some((_, info)) => logging::info(format!(
                "Update check selected version {}",
                info.version
            )),
            None => logging::info("Update check: no newer prerelease available"),
        }
        return Ok(best.map(|(_, info)| info));
    }

    let Some((body, status)) = request_releases(RELEASES_URL, token.as_deref()) else {
        logging::warn("Update check failed: stable request failed");
        return Ok(None);
    };
    if status != "200" {
        logging::warn(format!(
            "Update check failed: stable request returned HTTP {status}"
        ));
        return Ok(None);
    }
    let Some(root) = Parser::new(&body).parse_document() else {
        logging::warn("Update check failed: could not parse release response");
        return Ok(None);
    };
    if root
        .get("prerelease")
        .and_then(Json::as_bool)
        .unwrap_or(false)
    {
        logging::info("Update check: latest release is a prerelease, skipping");
        return Ok(None);
    }
    let result = release_to_update(&root, token.as_deref());
    match &result {
        Some(info) => logging::info(format!("Update check selected version {}", info.version)),
        None => logging::info("Update check: no newer stable release available"),
    }
    Ok(result)
}

fn sanitize_version(version: &str) -> String {
    let cleaned: String = version
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    if cleaned.is_empty() { "new".to_string() } else { cleaned }
}

fn updater_script() -> &'static str {
    r#"param(
    [int]$ProcessId,
    [string]$NewExe,
    [string]$TargetExe,
    [string]$ScriptPath
)
$deadline = (Get-Date).AddSeconds(30)
while ((Get-Process -Id $ProcessId -ErrorAction SilentlyContinue) -and ((Get-Date) -lt $deadline)) {
    Start-Sleep -Milliseconds 250
}
$replaced = $false
for ($i = 0; $i -lt 120; $i++) {
    try {
        Copy-Item -LiteralPath $NewExe -Destination $TargetExe -Force -ErrorAction Stop
        $replaced = $true
        break
    } catch {
        Start-Sleep -Milliseconds 250
    }
}
Remove-Item -LiteralPath $NewExe -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $ScriptPath -Force -ErrorAction SilentlyContinue
if ($replaced -and (Test-Path -LiteralPath $TargetExe)) {
    Start-Process -FilePath $TargetExe -ArgumentList '--updated'
}
"#
}

fn remove_quietly(path: &PathBuf) {
    let _ = fs::remove_file(path);
}

fn summarize_stderr(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let cleaned: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > 120 {
        collapsed.chars().take(120).collect()
    } else {
        collapsed
    }
}

fn verify_sha256(path: &PathBuf) -> Result<String, String> {
    const CERTUTIL_ATTEMPTS: u32 = 3;
    const CERTUTIL_RETRY_DELAY_MS: u64 = 300;
    let mut last_error = String::new();
    for attempt in 1..=CERTUTIL_ATTEMPTS {
        if attempt > 1 {
            thread::sleep(Duration::from_millis(CERTUTIL_RETRY_DELAY_MS));
            logging::warn(format!(
                "certutil.exe retry {}/{} for {}",
                attempt,
                CERTUTIL_ATTEMPTS,
                path.display()
            ));
        }
        let mut cmd = Command::new("certutil.exe");
        cmd.args(["-hashfile"]);
        cmd.arg(path);
        cmd.arg("SHA256");
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd.creation_flags(CREATE_NO_WINDOW);

        let output = match cmd.output() {
            Ok(output) => output,
            Err(error) => {
                logging::error(format!("certutil.exe could not be launched: {error}"));
                return Err("failed to launch certutil.exe".to_string());
            }
        };
        if !output.status.success() {
            let detail = summarize_stderr(&String::from_utf8_lossy(&output.stderr));
            logging::warn(format!(
                "certutil.exe failed (attempt {}/{}, exit={:?}): {}",
                attempt,
                CERTUTIL_ATTEMPTS,
                output.status.code(),
                detail
            ));
            last_error = if detail.is_empty() {
                "certutil.exe failed while computing SHA256".to_string()
            } else {
                format!("certutil.exe failed while computing SHA256 ({detail})")
            };
            continue;
        }
        let text = String::from_utf8_lossy(&output.stdout);
        for line in text.lines() {
            let line = line.trim();
            if line.len() == 64 && line.chars().all(|c| c.is_ascii_hexdigit()) {
                return Ok(line.to_ascii_lowercase());
            }
        }
        logging::error("certutil.exe output did not contain a SHA256 hash");
        return Err("failed to parse SHA256 from certutil.exe output".to_string());
    }
    logging::error(format!("certutil.exe failed after retries: {last_error}"));
    Err(last_error)
}

fn temp_update_path(version: &str, pid: u32, attempt_id: u64) -> PathBuf {
    let safe_version = sanitize_version(version);
    std::env::temp_dir().join(format!(
        "rostfunk-update-{safe_version}-{pid}-{attempt_id}.exe"
    ))
}

fn verify_download_size(actual: u64, expected: Option<u64>) -> bool {
    match expected {
        Some(expected) if expected > 0 => actual == expected,
        _ => true,
    }
}

enum DownloadAttemptError {
    Retryable(String),
    Fatal(String),
}

fn download_and_verify_once<F: FnMut(UpdateProgress)>(
    info: &UpdateInfo,
    new_exe: &PathBuf,
    token: Option<&str>,
    on_progress: &mut F,
) -> Result<(), DownloadAttemptError> {
    let stderr_path = new_exe.with_extension("stderr");
    remove_quietly(&stderr_path);
    let result = download_and_verify_inner(info, new_exe, &stderr_path, token, on_progress);
    remove_quietly(&stderr_path);
    result
}

fn download_and_verify_inner<F: FnMut(UpdateProgress)>(
    info: &UpdateInfo,
    new_exe: &PathBuf,
    stderr_path: &PathBuf,
    token: Option<&str>,
    on_progress: &mut F,
) -> Result<(), DownloadAttemptError> {
    let accept = if token.is_some() {
        "Accept: application/octet-stream"
    } else {
        "Accept: application/vnd.github+json"
    };
    let mut args = vec![
        "-sS".to_string(),
        "-f".to_string(),
        "-L".to_string(),
        "--max-redirs".to_string(),
        "10".to_string(),
        "--connect-timeout".to_string(),
        "10".to_string(),
        "--max-time".to_string(),
        "180".to_string(),
        "-H".to_string(),
        "User-Agent: Rostfunk".to_string(),
        "-H".to_string(),
        accept.to_string(),
    ];
    if token.is_some() {
        args.push("-K".to_string());
        args.push("-".to_string());
    }
    args.push("-o".to_string());
    args.push(new_exe.to_string_lossy().into_owned());
    args.push(info.download_url.clone());

    let mut cmd = Command::new("curl.exe");
    cmd.args(&args);
    cmd.stdin(if token.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    cmd.stdout(Stdio::null());
    let stderr_file = File::create(stderr_path).map_err(|error| {
        logging::error(format!("Could not create curl stderr file: {error}"));
        DownloadAttemptError::Retryable("failed to prepare update download".to_string())
    })?;
    cmd.stderr(Stdio::from(stderr_file));
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().map_err(|error| {
        logging::warn(format!("curl.exe could not be launched: {error}"));
        DownloadAttemptError::Retryable("failed to launch curl.exe".to_string())
    })?;
    if let Some(token) = token {
        if let Some(mut stdin) = child.stdin.take() {
            if stdin.write_all(curl_config(token).as_bytes()).is_err() {
                let _ = child.kill();
                let _ = child.wait();
                logging::warn("Failed to authenticate update download (curl stdin write failed)");
                return Err(DownloadAttemptError::Retryable(
                    "failed to authenticate update download".to_string(),
                ));
            }
        }
    }

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                let downloaded = fs::metadata(new_exe).map(|m| m.len()).unwrap_or(0);
                on_progress(UpdateProgress::Downloading {
                    downloaded,
                    total: info.size,
                });
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                logging::warn(format!("Waiting for curl.exe failed: {error}"));
                return Err(DownloadAttemptError::Retryable(
                    "failed while downloading update".to_string(),
                ));
            }
        }
    };
    if !status.success() {
        let detail = fs::read(stderr_path)
            .map(|bytes| summarize_stderr(&String::from_utf8_lossy(&bytes)))
            .unwrap_or_default();
        logging::warn(format!(
            "curl.exe failed (exit={:?}, url={}): {}",
            status.code(),
            info.download_url,
            if detail.is_empty() { "no stderr output" } else { detail.as_str() }
        ));
        let message = if detail.is_empty() {
            "failed to download update".to_string()
        } else {
            format!("failed to download update ({detail})")
        };
        return Err(DownloadAttemptError::Retryable(message));
    }

    let downloaded = fs::metadata(new_exe).map(|m| m.len()).unwrap_or(0);
    on_progress(UpdateProgress::Downloading {
        downloaded,
        total: info.size,
    });
    on_progress(UpdateProgress::Verifying);

    let metadata = fs::metadata(new_exe).map_err(|_| {
        logging::warn("Downloaded update file not found after curl.exe exited");
        DownloadAttemptError::Retryable("downloaded update not found".to_string())
    })?;
    if !verify_download_size(metadata.len(), info.size) {
        logging::warn(format!(
            "Downloaded update size mismatch: got {}, expected {:?}",
            metadata.len(),
            info.size
        ));
        return Err(DownloadAttemptError::Retryable(
            "downloaded update size mismatch".to_string(),
        ));
    }
    if metadata.len() < 2 {
        logging::warn("Downloaded update file is empty");
        return Err(DownloadAttemptError::Retryable(
            "downloaded update is empty".to_string(),
        ));
    }
    let mut header = [0u8; 2];
    File::open(new_exe)
        .and_then(|mut file| file.read_exact(&mut header))
        .map_err(|error| {
            logging::warn(format!("Could not read downloaded update header: {error}"));
            DownloadAttemptError::Retryable("failed to read downloaded update".to_string())
        })?;
    if &header != b"MZ" {
        logging::warn("Downloaded update is not a valid PE executable (missing MZ header)");
        return Err(DownloadAttemptError::Retryable(
            "downloaded update is not a valid executable".to_string(),
        ));
    }

    if let Some(expected) = info.sha256.as_deref() {
        match verify_sha256(new_exe) {
            Ok(actual) if actual.eq_ignore_ascii_case(expected.trim()) => {}
            Ok(actual) => {
                logging::error(format!(
                    "Downloaded update SHA256 mismatch: expected {}, got {}",
                    expected.trim(),
                    actual
                ));
                return Err(DownloadAttemptError::Fatal(
                    "downloaded update failed SHA256 verification".to_string(),
                ));
            }
            Err(error) => {
                logging::warn(format!("SHA256 verification error: {error}"));
                return Err(DownloadAttemptError::Retryable(error));
            }
        }
    } else {
        logging::warn("No SHA256 checksum available; skipping verification");
    }

    Ok(())
}

pub fn download_and_verify_update<F: FnMut(UpdateProgress)>(
    info: &UpdateInfo,
    mut on_progress: F,
) -> Result<StagedUpdate, String> {
    let token = github_token();
    let mut last_error = String::new();
    for attempt in 0..DOWNLOAD_ATTEMPTS {
        if attempt > 0 {
            let delay = RETRY_BACKOFF_MS
                .get((attempt - 1) as usize)
                .copied()
                .unwrap_or(1500);
            thread::sleep(Duration::from_millis(delay));
        }
        let attempt_id = NEXT_TEMP_ID.fetch_add(1, AtomicOrdering::Relaxed);
        let new_exe = temp_update_path(&info.version, std::process::id(), attempt_id);
        remove_quietly(&new_exe);
        logging::info(format!(
            "Update download attempt {}/{} for version {}",
            attempt + 1,
            DOWNLOAD_ATTEMPTS,
            info.version
        ));
        on_progress(UpdateProgress::Downloading {
            downloaded: 0,
            total: info.size,
        });
        match download_and_verify_once(info, &new_exe, token.as_deref(), &mut on_progress) {
            Ok(()) => {
                logging::info(format!(
                    "Update {} downloaded and verified",
                    info.version
                ));
                return Ok(StagedUpdate {
                    version: info.version.clone(),
                    exe_path: new_exe,
                });
            }
            Err(DownloadAttemptError::Fatal(error)) => {
                logging::error(format!("Update download failed permanently: {error}"));
                remove_quietly(&new_exe);
                return Err(error);
            }
            Err(DownloadAttemptError::Retryable(error)) => {
                logging::warn(format!(
                    "Update download attempt {}/{} failed: {error}",
                    attempt + 1,
                    DOWNLOAD_ATTEMPTS
                ));
                remove_quietly(&new_exe);
                last_error = error;
            }
        }
    }
    logging::error(format!("Update download failed after retries: {last_error}"));
    Err(last_error)
}

pub fn schedule_replace(staged: &StagedUpdate) -> Result<(), String> {
    logging::info(format!("Scheduling update replacement for version {}", staged.version));
    if !staged.exe_path.is_file() {
        logging::error(format!(
            "Staged update executable missing: {}",
            staged.exe_path.display()
        ));
        return Err("downloaded update not found".to_string());
    }
    let temp_dir = std::env::temp_dir();
    let script_path = temp_dir.join("rostfunk-apply-update.ps1");
    fs::write(&script_path, updater_script()).map_err(|error| {
        logging::error(format!("Could not write updater script: {error}"));
        "failed to write updater script".to_string()
    })?;

    let current_exe = std::env::current_exe().map_err(|error| {
        logging::error(format!("Could not resolve current executable: {error}"));
        remove_quietly(&script_path);
        "failed to resolve current executable".to_string()
    })?;

    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
        &script_path.to_string_lossy(),
        "-ProcessId",
        &std::process::id().to_string(),
        "-NewExe",
        &staged.exe_path.to_string_lossy(),
        "-TargetExe",
        &current_exe.to_string_lossy(),
        "-ScriptPath",
        &script_path.to_string_lossy(),
    ]);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::null());
    cmd.stderr(Stdio::null());
    cmd.creation_flags(CREATE_NO_WINDOW);
    if let Err(error) = cmd.spawn() {
        logging::error(format!("Could not launch updater script: {error}"));
        remove_quietly(&script_path);
        return Err("failed to launch updater script".to_string());
    }
    logging::debug("Updater script launched");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(version: &str) -> SemVer {
        parse_semver(version).unwrap_or_else(|| panic!("expected valid SemVer: {version}"))
    }

    #[test]
    fn prerelease_precedence_chain() {
        let ordered = [
            "0.2.1",
            "0.2.2-rc1",
            "0.2.2-rc2",
            "0.2.2-rc10",
            "0.2.2",
        ];
        for pair in ordered.windows(2) {
            assert!(
                parse(pair[0]) < parse(pair[1]),
                "expected {} < {}",
                pair[0],
                pair[1]
            );
            assert!(is_newer(pair[1], pair[0]));
            assert!(!is_newer(pair[0], pair[1]));
        }
    }

    #[test]
    fn dot_separated_prerelease_numeric_order() {
        let ordered = ["0.2.2-rc.2", "0.2.2-rc.10", "0.2.2"];
        for pair in ordered.windows(2) {
            assert!(
                parse(pair[0]) < parse(pair[1]),
                "expected {} < {}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn prefix_and_invalid_versions() {
        assert_eq!(parse("v0.2.2"), parse("0.2.2"));
        assert_eq!(parse("V0.2.2"), parse("0.2.2"));
        assert_eq!(parse("  v0.2.2  "), parse("0.2.2"));

        for invalid in ["vv0.2.2", "0.2.2foo", "0.2.2.1", "0.2.2-"] {
            assert!(
                parse_semver(invalid).is_none(),
                "expected {invalid} to be rejected"
            );
        }
    }

    #[test]
    fn build_metadata_is_ignored_for_precedence() {
        assert_eq!(parse("0.2.2-rc1+build.5"), parse("0.2.2-rc1"));
        assert_eq!(parse("0.2.2+build.5"), parse("0.2.2"));
        assert!(!is_newer("0.2.2+build.5", "0.2.2"));
        assert!(parse_semver("0.2.2+").is_none());
    }

    #[test]
    fn sha256sums_extracts_rostfunk_exe() {
        let hash = "A".repeat(64);
        let text = format!("{hash}  rostfunk.exe\n");
        assert_eq!(parse_sha256sums(&text), Some("a".repeat(64)));

        let lower_hash = "0123456789abcdef".repeat(4);
        let text = format!("{lower_hash}  rostfunk.exe");
        assert_eq!(parse_sha256sums(&text), Some(lower_hash));
    }

    #[test]
    fn temp_update_path_is_unique_per_attempt() {
        let first = temp_update_path("1.2.3-rc1", 42, 1);
        let second = temp_update_path("1.2.3-rc1", 42, 2);
        let other_pid = temp_update_path("1.2.3-rc1", 43, 1);
        assert_ne!(first, second);
        assert_ne!(first, other_pid);
        let name = first.file_name().unwrap().to_string_lossy();
        assert_eq!(name, "rostfunk-update-1.2.3-rc1-42-1.exe");
        assert_eq!(first.parent(), Some(std::env::temp_dir().as_path()));
        let sanitized = temp_update_path("bad/version", 7, 9);
        assert_eq!(
            sanitized.file_name().unwrap().to_string_lossy(),
            "rostfunk-update-bad_version-7-9.exe"
        );
    }

    #[test]
    fn download_size_verification() {
        assert!(verify_download_size(123, Some(123)));
        assert!(!verify_download_size(122, Some(123)));
        assert!(!verify_download_size(124, Some(123)));
        assert!(verify_download_size(123, None));
        assert!(verify_download_size(0, Some(0)));
    }

    #[test]
    fn stderr_summary_is_single_line_and_truncated() {
        assert_eq!(summarize_stderr(""), "");
        assert_eq!(summarize_stderr("  \r\n\t \n"), "");
        assert_eq!(
            summarize_stderr("\n  curl: (22) The requested URL returned error: 404  \nsecond line"),
            "curl: (22) The requested URL returned error: 404"
        );
        assert_eq!(
            summarize_stderr("error\u{1b}[31m: bad\tthing\r\nmore"),
            "error [31m: bad thing"
        );
        let long = "x".repeat(200);
        assert_eq!(summarize_stderr(&long).chars().count(), 120);
    }
}

