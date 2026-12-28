use std::cmp::Ordering;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::cli::SelfUpdateArgs;

pub(crate) const DEFAULT_GITHUB_REPO: &str = "k-nkmt/sAst";
pub(crate) const CHECKSUMS_ASSET_NAME: &str = "SHA256SUMS";

#[allow(dead_code)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) enum ReleaseTarget {
    AArch64AppleDarwin,
    X86_64PcWindowsMsvc,
    X86_64UnknownLinuxGnu,
}

impl ReleaseTarget {
    fn triple(self) -> &'static str {
        match self {
            Self::AArch64AppleDarwin => "aarch64-apple-darwin",
            Self::X86_64PcWindowsMsvc => "x86_64-pc-windows-msvc",
            Self::X86_64UnknownLinuxGnu => "x86_64-unknown-linux-gnu",
        }
    }

    fn archive_ext(self) -> &'static str {
        match self {
            Self::X86_64PcWindowsMsvc => "zip",
            Self::AArch64AppleDarwin | Self::X86_64UnknownLinuxGnu => "tar.gz",
        }
    }

    fn binary_name(self) -> &'static str {
        match self {
            Self::X86_64PcWindowsMsvc => "sast.exe",
            Self::AArch64AppleDarwin | Self::X86_64UnknownLinuxGnu => "sast",
        }
    }
}

pub(crate) fn current_target() -> Result<ReleaseTarget, String> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        return Ok(ReleaseTarget::AArch64AppleDarwin);
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc"))]
    {
        return Ok(ReleaseTarget::X86_64PcWindowsMsvc);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    {
        return Ok(ReleaseTarget::X86_64UnknownLinuxGnu);
    }
    #[allow(unreachable_code)]
    Err(
        "self-update is not available for this OS/architecture; supported targets are aarch64-apple-darwin, x86_64-pc-windows-msvc, and x86_64-unknown-linux-gnu"
            .to_string(),
    )
}

pub(crate) fn resolve_repo(
    cli_repo: Option<&str>,
    env_repo: Option<&str>,
) -> Result<String, String> {
    let repo = cli_repo.or(env_repo).unwrap_or(DEFAULT_GITHUB_REPO).trim();
    let parts = repo.split('/').collect::<Vec<_>>();
    let valid = parts.len() == 2
        && parts.iter().all(|part| {
            !part.is_empty()
                && *part != "."
                && *part != ".."
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        });
    if valid {
        Ok(repo.to_string())
    } else {
        Err(format!(
            "invalid GitHub repository `{repo}`; expected <owner>/<repo> using ASCII letters, digits, '.', '_' or '-'"
        ))
    }
}

pub(crate) fn normalize_tag(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let tag = if trimmed.starts_with('v') {
        trimmed.to_string()
    } else {
        format!("v{trimmed}")
    };
    let suffix = &tag[1..];
    let valid = !suffix.is_empty()
        && !suffix.contains("..")
        && tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'));
    if valid {
        Ok(tag)
    } else {
        Err(format!(
            "invalid release tag `{raw}`; expected a tag such as v0.2.0 without path separators or traversal"
        ))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PrereleasePart>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum PrereleasePart {
    Numeric(u64),
    Text(String),
}

impl SemVer {
    pub(crate) fn parse(raw: &str) -> Result<Self, String> {
        let without_v = raw.strip_prefix('v').unwrap_or(raw);
        let without_build = without_v
            .split_once('+')
            .map_or(without_v, |(head, _)| head);
        let (core, prerelease) = without_build
            .split_once('-')
            .map_or((without_build, None), |(core, pre)| (core, Some(pre)));
        let numbers = core.split('.').collect::<Vec<_>>();
        if numbers.len() != 3
            || numbers
                .iter()
                .any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err(format!("invalid semantic version `{raw}`"));
        }
        let major = numbers[0]
            .parse()
            .map_err(|_| format!("invalid semantic version `{raw}`"))?;
        let minor = numbers[1]
            .parse()
            .map_err(|_| format!("invalid semantic version `{raw}`"))?;
        let patch = numbers[2]
            .parse()
            .map_err(|_| format!("invalid semantic version `{raw}`"))?;
        let mut parts = Vec::new();
        if let Some(prerelease) = prerelease {
            if prerelease.is_empty() {
                return Err(format!("invalid semantic version `{raw}`"));
            }
            for part in prerelease.split('.') {
                if part.is_empty()
                    || !part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                {
                    return Err(format!("invalid semantic version `{raw}`"));
                }
                if part.bytes().all(|byte| byte.is_ascii_digit()) {
                    parts.push(PrereleasePart::Numeric(
                        part.parse()
                            .map_err(|_| format!("invalid semantic version `{raw}`"))?,
                    ));
                } else {
                    parts.push(PrereleasePart::Text(part.to_string()));
                }
            }
        }
        Ok(Self {
            major,
            minor,
            patch,
            prerelease: parts,
        })
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(
                || match (self.prerelease.is_empty(), other.prerelease.is_empty()) {
                    (true, true) => Ordering::Equal,
                    (true, false) => Ordering::Greater,
                    (false, true) => Ordering::Less,
                    (false, false) => compare_prerelease(&self.prerelease, &other.prerelease),
                },
            )
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_prerelease(left: &[PrereleasePart], right: &[PrereleasePart]) -> Ordering {
    for (left_part, right_part) in left.iter().zip(right) {
        let ordering = match (left_part, right_part) {
            (PrereleasePart::Numeric(left), PrereleasePart::Numeric(right)) => left.cmp(right),
            (PrereleasePart::Numeric(_), PrereleasePart::Text(_)) => Ordering::Less,
            (PrereleasePart::Text(_), PrereleasePart::Numeric(_)) => Ordering::Greater,
            (PrereleasePart::Text(left), PrereleasePart::Text(right)) => left.cmp(right),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

pub(crate) fn archive_name(tag: &str, target: ReleaseTarget) -> String {
    format!("sast-{tag}-{}.{}", target.triple(), target.archive_ext())
}

pub(crate) fn parse_sha256sums(text: &str, filename: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hex) = parts.next() else {
            continue;
        };
        let Some(name) = parts.next() else {
            continue;
        };
        let name = name.strip_prefix('*').unwrap_or(name);
        let name = name.strip_prefix("./").unwrap_or(name);
        if name == filename && hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Some(hex.to_ascii_lowercase());
        }
    }
    None
}

pub(crate) fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), String> {
    let digest = format!("{:x}", Sha256::digest(bytes));
    let expected = expected_hex.to_ascii_lowercase();
    if digest == expected {
        Ok(())
    } else {
        Err(format!(
            "SHA256 mismatch for downloaded archive: expected {expected}, got {digest}; refusing to install"
        ))
    }
}

fn normalized_archive_components(path: &Path) -> Option<Vec<String>> {
    let mut components = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => components.push(part.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!components.is_empty() && components.len() <= 2).then_some(components)
}

fn archive_path_matches(path: &Path, binary_name: &str) -> bool {
    normalized_archive_components(path)
        .is_some_and(|components| components.last().is_some_and(|name| name == binary_name))
}

pub(crate) fn extract_binary_from_tar_gz(
    archive_bytes: &[u8],
    binary_name: &str,
) -> Result<Vec<u8>, String> {
    let decoder = flate2::read::GzDecoder::new(archive_bytes);
    let mut archive = tar::Archive::new(decoder);
    let entries = archive
        .entries()
        .map_err(|error| format!("failed to read tar.gz archive: {error}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|error| format!("failed to read tar.gz entry: {error}"))?;
        let path = entry
            .path()
            .map_err(|error| format!("invalid path in tar.gz archive: {error}"))?
            .into_owned();
        if !archive_path_matches(&path, binary_name) {
            continue;
        }
        if !entry.header().entry_type().is_file() {
            return Err(format!(
                "archive entry `{binary_name}` is not a regular file"
            ));
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| format!("failed to extract `{binary_name}`: {error}"))?;
        return Ok(bytes);
    }
    Err(format!("archive does not contain `{binary_name}`"))
}

pub(crate) fn extract_binary_from_zip(
    archive_bytes: &[u8],
    binary_name: &str,
) -> Result<Vec<u8>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(archive_bytes))
        .map_err(|error| format!("failed to read zip archive: {error}"))?;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|error| format!("failed to read zip entry: {error}"))?;
        let Some(path) = entry.enclosed_name() else {
            continue;
        };
        if !entry.is_file() || !archive_path_matches(&path, binary_name) {
            continue;
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| format!("failed to extract `{binary_name}`: {error}"))?;
        return Ok(bytes);
    }
    Err(format!("archive does not contain `{binary_name}`"))
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

struct TempBinary(PathBuf);

impl TempBinary {
    fn write(bytes: &[u8]) -> Result<Self, String> {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_nanos());
        let mut last_error = None;
        let mut written = None;
        for attempt in 0..100u32 {
            let path = std::env::temp_dir().join(format!(
                "sast-update-{}-{nanos}-{attempt}{}",
                std::process::id(),
                if cfg!(windows) { ".exe" } else { "" }
            ));
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    let temp = TempBinary(path);
                    file.write_all(bytes).map_err(|error| {
                        format!(
                            "failed to write temporary update binary {}: {error}",
                            temp.0.display()
                        )
                    })?;
                    written = Some(temp);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    last_error = Some(error);
                }
                Err(error) => {
                    return Err(format!(
                        "failed to create temporary update binary {}: {error}",
                        path.display()
                    ));
                }
            }
        }
        let temp = written.ok_or_else(|| {
            format!(
                "failed to create a unique temporary update binary: {}",
                last_error.map_or_else(
                    || "too many collisions".to_string(),
                    |error| error.to_string(),
                )
            )
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&temp.0, fs::Permissions::from_mode(0o755)).map_err(|error| {
                format!(
                    "failed to mark temporary update binary {} executable: {error}",
                    temp.0.display()
                )
            })?;
        }
        Ok(temp)
    }
}

impl Drop for TempBinary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn download_api_json(
    agent: &ureq::Agent,
    url: &str,
    token: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut request = agent
        .get(url)
        .set("User-Agent", concat!("sast/", env!("CARGO_PKG_VERSION")))
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token.filter(|token| !token.is_empty()) {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let response = request
        .call()
        .map_err(|error| format!("failed to download {url}: {error}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|error| format!("failed to read response body from {url}: {error}"))?;
    Ok(bytes)
}

fn download_asset(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    let response = agent
        .get(url)
        .set("User-Agent", concat!("sast/", env!("CARGO_PKG_VERSION")))
        .set("Accept", "application/octet-stream")
        .call()
        .map_err(|error| format!("failed to download {url}: {error}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|error| format!("failed to read response body from {url}: {error}"))?;
    Ok(bytes)
}

fn download_release(
    agent: &ureq::Agent,
    repo: &str,
    version: Option<&str>,
    token: Option<&str>,
) -> Result<GithubRelease, String> {
    let url = if let Some(version) = version {
        format!("https://api.github.com/repos/{repo}/releases/tags/{version}")
    } else {
        format!("https://api.github.com/repos/{repo}/releases/latest")
    };
    let bytes = download_api_json(agent, &url, token)?;
    let text = String::from_utf8(bytes)
        .map_err(|error| format!("GitHub release response was not UTF-8: {error}"))?;
    serde_json::from_str(&text)
        .map_err(|error| format!("failed to parse GitHub release response: {error}"))
}

pub(crate) fn run_self_update(args: &SelfUpdateArgs) -> i32 {
    match self_update_result(args) {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(error) => {
            eprintln!("error: {error}");
            2
        }
    }
}

fn self_update_result(args: &SelfUpdateArgs) -> Result<String, String> {
    let repo = resolve_repo(
        args.repo.as_deref(),
        std::env::var("SAST_UPDATE_REPO").ok().as_deref(),
    )?;
    let target = current_target()?;
    let requested_version = args.version.as_deref().map(normalize_tag).transpose()?;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .build();
    let token = std::env::var("GITHUB_TOKEN").ok();
    let release = download_release(
        &agent,
        &repo,
        requested_version.as_deref(),
        token.as_deref(),
    )?;
    let current = env!("CARGO_PKG_VERSION");
    let current_version = SemVer::parse(current)?;
    let release_version = SemVer::parse(&release.tag_name)
        .map_err(|error| format!("release tag `{}` is invalid: {error}", release.tag_name))?;
    if !args.force && release_version <= current_version {
        let message = if requested_version.is_some() {
            if release_version == current_version {
                format!(
                    "sast v{current} is already at version {}.",
                    release.tag_name
                )
            } else {
                format!(
                    "sast v{current} is newer than requested {}; pass --force to downgrade.",
                    release.tag_name
                )
            }
        } else {
            format!(
                "sast v{current} is already up to date (latest: {}).",
                release.tag_name
            )
        };
        return Ok(message);
    }
    if args.check {
        return Ok(format!(
            "Update available: v{current} -> {} ({})",
            release.tag_name, release.html_url
        ));
    }

    let archive_filename = archive_name(&release.tag_name, target);
    let archive_asset = release
        .assets
        .iter()
        .find(|asset| asset.name == archive_filename)
        .ok_or_else(|| {
            format!(
                "release {} does not contain expected asset `{archive_filename}`",
                release.tag_name
            )
        })?;
    let checksums_asset = release
        .assets
        .iter()
        .find(|asset| asset.name == CHECKSUMS_ASSET_NAME)
        .ok_or_else(|| {
            format!(
                "release {} does not contain required `{CHECKSUMS_ASSET_NAME}` asset",
                release.tag_name
            )
        })?;
    let checksums_bytes = download_asset(&agent, &checksums_asset.browser_download_url)?;
    let checksums = String::from_utf8(checksums_bytes)
        .map_err(|error| format!("{CHECKSUMS_ASSET_NAME} was not UTF-8: {error}"))?;
    let expected_sha256 = parse_sha256sums(&checksums, &archive_filename).ok_or_else(|| {
        format!("{CHECKSUMS_ASSET_NAME} does not contain an entry for `{archive_filename}`")
    })?;
    let archive_bytes = download_asset(&agent, &archive_asset.browser_download_url)?;
    verify_sha256(&archive_bytes, &expected_sha256)?;
    let binary_name = target.binary_name();
    let binary_bytes = if target.archive_ext() == "zip" {
        extract_binary_from_zip(&archive_bytes, binary_name)?
    } else {
        extract_binary_from_tar_gz(&archive_bytes, binary_name)?
    };
    let temp_binary = TempBinary::write(&binary_bytes)?;
    self_replace::self_replace(&temp_binary.0)
        .map_err(|error| format!("failed to replace current executable: {error}"))?;
    Ok(format!("Updated sast: v{current} -> {}", release.tag_name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn resolve_repo_default_precedence_and_validation() {
        assert_eq!(resolve_repo(None, None).unwrap(), "k-nkmt/sAst");
        assert_eq!(
            resolve_repo(Some("cli/repo"), Some("env/repo")).unwrap(),
            "cli/repo"
        );
        assert_eq!(resolve_repo(None, Some("env/repo")).unwrap(), "env/repo");
        for invalid in [
            "bad/repo/extra",
            "/repo",
            "owner/",
            "owner//repo",
            "owner/.",
            "owner/..",
            "owner/re po",
            "owner/re?po",
        ] {
            assert!(resolve_repo(Some(invalid), None).is_err(), "{invalid}");
        }
    }

    #[test]
    fn normalize_tag_adds_v_and_rejects_traversal() {
        assert_eq!(normalize_tag("0.2.0").unwrap(), "v0.2.0");
        assert_eq!(normalize_tag(" v0.2.0 ").unwrap(), "v0.2.0");
        for invalid in ["", "v", "../v0.2.0", "v0.2.0/../x", "v0.2.0/x"] {
            assert!(normalize_tag(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn semver_ordering_handles_numeric_and_prerelease() {
        let v010 = SemVer::parse("0.1.0").unwrap();
        let v020rc = SemVer::parse("v0.2.0-rc.1").unwrap();
        let v020 = SemVer::parse("0.2.0").unwrap();
        let v0100 = SemVer::parse("0.10.0+build").unwrap();
        assert!(v020 > v020rc);
        assert!(v020rc > v010);
        assert!(v0100 > v020);
    }

    #[test]
    fn archive_names_match_release_workflow_contract() {
        assert_eq!(
            archive_name("v0.2.0", ReleaseTarget::AArch64AppleDarwin),
            "sast-v0.2.0-aarch64-apple-darwin.tar.gz"
        );
        assert_eq!(
            archive_name("v0.2.0", ReleaseTarget::X86_64PcWindowsMsvc),
            "sast-v0.2.0-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(
            archive_name("v0.2.0", ReleaseTarget::X86_64UnknownLinuxGnu),
            "sast-v0.2.0-x86_64-unknown-linux-gnu.tar.gz"
        );
    }

    #[test]
    fn parse_sha256sums_supports_standard_binary_and_dot_slash_names() {
        let text = concat!(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  sast-v0.2.0-one.tar.gz\n",
            "ABCDEF23456789abcdef0123456789abcdef0123456789abcdef0123456789ab *./sast-v0.2.0-two.zip\n"
        );
        assert_eq!(
            parse_sha256sums(text, "sast-v0.2.0-one.tar.gz").unwrap(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        );
        assert_eq!(
            parse_sha256sums(text, "sast-v0.2.0-two.zip").unwrap(),
            "abcdef23456789abcdef0123456789abcdef0123456789abcdef0123456789ab"
        );
        assert_eq!(parse_sha256sums(text, "missing.zip"), None);
        assert_eq!(
            parse_sha256sums("not-hex  missing.zip", "missing.zip"),
            None
        );
    }

    #[test]
    fn verify_sha256_accepts_and_rejects_digest() {
        let bytes = b"sast binary";
        let digest = format!("{:x}", Sha256::digest(bytes));
        verify_sha256(bytes, &digest.to_ascii_uppercase()).unwrap();
        let error = verify_sha256(bytes, &"0".repeat(64)).unwrap_err();
        assert!(error.contains("SHA256 mismatch"));
    }

    fn tar_gz_with_entries(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (path, bytes) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, path, *bytes).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    fn raw_tar_gz_entry(path: &str, bytes: &[u8]) -> Vec<u8> {
        fn octal_field(value: u64, width: usize) -> Vec<u8> {
            let mut field = format!("{:0>width$}", format!("{value:o}"), width = width - 1);
            field.push('\0');
            field.into_bytes()
        }

        let mut header = [0u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        header[100..108].copy_from_slice(&octal_field(0o755, 8));
        header[108..116].copy_from_slice(&octal_field(0, 8));
        header[116..124].copy_from_slice(&octal_field(0, 8));
        header[124..136].copy_from_slice(&octal_field(bytes.len() as u64, 12));
        header[136..148].copy_from_slice(&octal_field(0, 12));
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        let mut checksum_field = format!("{:0>6}", format!("{checksum:o}"));
        checksum_field.push('\0');
        checksum_field.push(' ');
        header[148..156].copy_from_slice(checksum_field.as_bytes());
        let mut raw = header.to_vec();
        raw.extend_from_slice(bytes);
        raw.resize(raw.len() + bytes.len().div_ceil(512) * 512 - bytes.len(), 0);
        raw.extend_from_slice(&[0; 1024]);
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(&raw).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn extract_binary_from_tar_gz_extracts_and_rejects_bad_archives() {
        let archive = tar_gz_with_entries(&[("package/sast", b"tar-binary")]);
        assert_eq!(
            extract_binary_from_tar_gz(&archive, "sast").unwrap(),
            b"tar-binary"
        );
        let missing = tar_gz_with_entries(&[("package/other", b"nope")]);
        assert!(extract_binary_from_tar_gz(&missing, "sast").is_err());
        let traversal = raw_tar_gz_entry("../sast", b"evil");
        assert!(extract_binary_from_tar_gz(&traversal, "sast").is_err());
    }

    fn zip_with_entries(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (path, bytes) in entries {
            writer.start_file(path, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn extract_binary_from_zip_extracts_and_rejects_bad_archives() {
        let archive = zip_with_entries(&[("package/sast.exe", b"zip-binary")]);
        assert_eq!(
            extract_binary_from_zip(&archive, "sast.exe").unwrap(),
            b"zip-binary"
        );
        let missing = zip_with_entries(&[("package/other.exe", b"nope")]);
        assert!(extract_binary_from_zip(&missing, "sast.exe").is_err());
        let traversal = zip_with_entries(&[("../sast.exe", b"evil")]);
        assert!(extract_binary_from_zip(&traversal, "sast.exe").is_err());
    }
}
