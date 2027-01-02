//! Host-local verification and staged native product installation.
//! No network access, service control, or activation in this installer.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::Path};

/// Supported local products with reviewed official Linux release artifacts.
/// No caller-provided URL, executable, member name or destination leaf.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Deserialize, Serialize, clap::ValueEnum,
)]
#[serde(rename_all = "lowercase")]
pub(crate) enum NativeProduct {
    Messaging,
    Workboard,
    Router,
    Harness,
    Gateway,
    Forge,
    Computer,
    Acp,
}

impl NativeProduct {
    pub(crate) fn version(self) -> &'static str {
        match self {
            Self::Messaging => "v0.7.0",
            Self::Workboard => "v0.5.0",
            Self::Router | Self::Forge => "v0.4.0",
            Self::Harness | Self::Gateway | Self::Computer | Self::Acp => "v0.2.0",
        }
    }

    // A non-Linux console also validates destinations from Linux helpers.
    pub(crate) fn directory(self) -> &'static str {
        match self {
            Self::Messaging => "soulsteads-agent-messaging-v0.7.0",
            Self::Workboard => "soulsteads-agent-workboard-v0.5.0",
            Self::Router => "soulsteads-model-router-v0.4.0",
            Self::Harness => "soulsteads-agent-harness-v0.2.0",
            Self::Gateway => "soulsteads-agent-gateway-v0.2.0",
            Self::Forge => "soulsteads-agent-forge-v0.4.0",
            Self::Computer => "soulsteads-agent-computer-v0.2.0",
            Self::Acp => "soulsteads-acp-v0.2.0",
        }
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn binary(self) -> &'static str {
        match self {
            Self::Messaging => "soulsteads-messaging",
            Self::Workboard => "soulsteads-workboard",
            Self::Router => "soulsteads-router",
            Self::Harness => "soulsteads-harness",
            Self::Gateway => "soulsteads-agent-gateway",
            Self::Forge => "soulsteads-forge",
            Self::Computer => "agent-computer",
            Self::Acp => "soulsteads-acp",
        }
    }

    #[cfg(target_os = "linux")]
    fn glibc_minor(self) -> u32 {
        match self {
            Self::Router => 34,
            Self::Gateway => 38,
            Self::Messaging
            | Self::Workboard
            | Self::Harness
            | Self::Forge
            | Self::Computer
            | Self::Acp => 39,
        }
    }
}

#[derive(Clone, Copy)]
struct Release {
    product: NativeProduct,
    asset: &'static str,
    sha256: &'static str,
    bytes: u64,
    #[cfg(target_os = "linux")]
    member: &'static str,
}

// Pin reviewed asset metadata from each official release. Do not infer
// trust from a checksum supplied alongside an arbitrary file.
const X86_64: Release = Release {
    product: NativeProduct::Messaging,
    asset: "soulsteads-agent-messaging-v0.7.0-linux-x86_64.tar.gz",
    sha256: "700fc449de731091f72675c21985e68a0847ce11c74e040301b8b49a72d42275",
    bytes: 40_828_991,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-messaging-linux-x86_64/soulsteads-messaging",
};
const AARCH64: Release = Release {
    product: NativeProduct::Messaging,
    asset: "soulsteads-agent-messaging-v0.7.0-linux-aarch64.tar.gz",
    sha256: "0165108b622331833ca8f58ad2670880b4e03433f4ca31fcf4dd3bef1e89816f",
    bytes: 41_428_921,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-messaging-linux-aarch64/soulsteads-messaging",
};

const WORKBOARD_X86_64: Release = Release {
    product: NativeProduct::Workboard,
    asset: "soulsteads-agent-workboard-linux-x86_64.tar.gz",
    sha256: "24df7ab7f52292b6a3bcff2b7483242bde33898a4f176368b05e63d3fe688a01",
    bytes: 4_361_986,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-workboard-linux-x86_64/soulsteads-workboard",
};
const WORKBOARD_AARCH64: Release = Release {
    product: NativeProduct::Workboard,
    asset: "soulsteads-agent-workboard-linux-aarch64.tar.gz",
    sha256: "37040782860d1331c3d303fac9b14ec9f10213a7c7238e887b7f23667b079f29",
    bytes: 4_334_375,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-workboard-linux-aarch64/soulsteads-workboard",
};
const ROUTER_X86_64: Release = Release {
    product: NativeProduct::Router,
    asset: "soulsteads-model-router-linux-x86_64.tar.gz",
    sha256: "4ae3759de6bf6fbe5d66047978ea5d9508adbf86e270042d8dc62b013d2aef4c",
    bytes: 7_121_147,
    #[cfg(target_os = "linux")]
    member: "soulsteads-model-router-linux-x86_64/soulsteads-router",
};
const ROUTER_AARCH64: Release = Release {
    product: NativeProduct::Router,
    asset: "soulsteads-model-router-linux-aarch64.tar.gz",
    sha256: "129e8bc2813c964291686e69a2beb70d079284d90b8a148a7f6096b596545e07",
    bytes: 7_128_699,
    #[cfg(target_os = "linux")]
    member: "soulsteads-model-router-linux-aarch64/soulsteads-router",
};
const HARNESS_X86_64: Release = Release {
    product: NativeProduct::Harness,
    asset: "soulsteads-harness-0.2.0-linux-amd64.tar.gz",
    sha256: "7e5fc14a871b8119b8a6269049757813a1dd38e39c17e2439dea3700b6bb7e91",
    bytes: 15_527_912,
    #[cfg(target_os = "linux")]
    member: "soulsteads-harness",
};
const HARNESS_AARCH64: Release = Release {
    product: NativeProduct::Harness,
    asset: "soulsteads-harness-0.2.0-linux-arm64.tar.gz",
    sha256: "ac4f7288a22f0f80e2e7c174249d0fc8f1c60d64c9afd223793825833cd96bc9",
    bytes: 14_657_987,
    #[cfg(target_os = "linux")]
    member: "soulsteads-harness",
};
const GATEWAY_X86_64: Release = Release {
    product: NativeProduct::Gateway,
    asset: "soulsteads-agent-gateway-linux-x86_64.tar.gz",
    sha256: "4dfe628f08166abbeeb8fb5f68215ff0eb6e481d32e3700d4f14a3013c59d4dd",
    bytes: 8_429_398,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-gateway-linux-x86_64/soulsteads-agent-gateway",
};
const GATEWAY_AARCH64: Release = Release {
    product: NativeProduct::Gateway,
    asset: "soulsteads-agent-gateway-linux-aarch64.tar.gz",
    sha256: "32f12a6e0819f5f11a2a981655e8c5806429cbdff4efeb9a11946c9fcdcc5698",
    bytes: 8_484_826,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-gateway-linux-aarch64/soulsteads-agent-gateway",
};
const FORGE_X86_64: Release = Release {
    product: NativeProduct::Forge,
    asset: "soulsteads-agent-forge-linux-x86_64.tar.gz",
    sha256: "9100dfbe1f1452fe43e4f156d0d1dc4954677692df93dd9eb91b008a48003e4c",
    bytes: 18_008_208,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-forge-linux-x86_64/soulsteads-forge",
};
const FORGE_AARCH64: Release = Release {
    product: NativeProduct::Forge,
    asset: "soulsteads-agent-forge-linux-aarch64.tar.gz",
    sha256: "3d32aae534e6abc7557885da057e48ec5f651bbd0ffa0ddc4d7fbc28fbd1a5d4",
    bytes: 17_967_212,
    #[cfg(target_os = "linux")]
    member: "soulsteads-agent-forge-linux-aarch64/soulsteads-forge",
};
const COMPUTER_X86_64: Release = Release {
    product: NativeProduct::Computer,
    asset: "agent-computer-v0.2.0-x86_64-unknown-linux-gnu.tar.gz",
    sha256: "a501f4117998b9277d91cd9b36b9d16d1395931f4e0da7b5d940318b099909ce",
    bytes: 2_299_962,
    #[cfg(target_os = "linux")]
    member: "agent-computer",
};
const COMPUTER_AARCH64: Release = Release {
    product: NativeProduct::Computer,
    asset: "agent-computer-v0.2.0-aarch64-unknown-linux-gnu.tar.gz",
    sha256: "53a4e5ce698c5e56669bc999e1fb81ff7a76bad009315c2e11710adc48731b9f",
    bytes: 2_217_279,
    #[cfg(target_os = "linux")]
    member: "agent-computer",
};

const ACP_X86_64: Release = Release {
    product: NativeProduct::Acp,
    asset: "soulsteads-acp-v0.2.0-linux-x86_64.tar.gz",
    sha256: "eb35b54caa87f4a6de20dd4b98d76005c537c0892310abfba570696248dc92ed",
    bytes: 3_813_888,
    #[cfg(target_os = "linux")]
    member: "soulsteads-acp-linux-x86_64/soulsteads-acp",
};
const ACP_AARCH64: Release = Release {
    product: NativeProduct::Acp,
    asset: "soulsteads-acp-v0.2.0-linux-aarch64.tar.gz",
    sha256: "8286ad3ef84593d1940514c505c79eb45a021c265d29edccf02ab096a7883ab7",
    bytes: 3_668_637,
    #[cfg(target_os = "linux")]
    member: "soulsteads-acp-linux-aarch64/soulsteads-acp",
};

fn target(product: NativeProduct) -> Result<Release> {
    ensure!(
        std::env::consts::OS == "linux",
        "Native archive preflight currently supports Linux only"
    );
    use NativeProduct::*;
    match (product, std::env::consts::ARCH) {
        (Messaging, "x86_64") => Ok(X86_64),
        (Messaging, "aarch64") => Ok(AARCH64),
        (Workboard, "x86_64") => Ok(WORKBOARD_X86_64),
        (Workboard, "aarch64") => Ok(WORKBOARD_AARCH64),
        (Router, "x86_64") => Ok(ROUTER_X86_64),
        (Router, "aarch64") => Ok(ROUTER_AARCH64),
        (Harness, "x86_64") => Ok(HARNESS_X86_64),
        (Harness, "aarch64") => Ok(HARNESS_AARCH64),
        (Gateway, "x86_64") => Ok(GATEWAY_X86_64),
        (Gateway, "aarch64") => Ok(GATEWAY_AARCH64),
        (Forge, "x86_64") => Ok(FORGE_X86_64),
        (Forge, "aarch64") => Ok(FORGE_AARCH64),
        (Computer, "x86_64") => Ok(COMPUTER_X86_64),
        (Computer, "aarch64") => Ok(COMPUTER_AARCH64),
        (Acp, "x86_64") => Ok(ACP_X86_64),
        (Acp, "aarch64") => Ok(ACP_AARCH64),
        _ => anyhow::bail!("unsupported host architecture for native archive preflight"),
    }
}

#[derive(Debug, Serialize)]
pub struct Inspection {
    release: &'static str,
    asset: &'static str,
    sha256: String,
    bytes: u64,
    archive_verified: bool,
    runtime_checked: bool,
    installed: bool,
    service_started: bool,
}

pub fn inspect(archive: &Path) -> Result<Inspection> {
    inspect_expected(archive, target(NativeProduct::Messaging)?)
}

fn inspect_expected(archive: &Path, release: Release) -> Result<Inspection> {
    Ok(read_verified(archive, release)?.0)
}

fn read_verified(archive: &Path, release: Release) -> Result<(Inspection, Vec<u8>)> {
    ensure!(
        archive.file_name().and_then(|name| name.to_str()) == Some(release.asset),
        "select the official {} archive for this host",
        release.asset,
    );
    // Do not follow a final symlink or block opening a FIFO. Inspection is
    // local only and uses a single opened descriptor throughout.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(archive)
        .context("unable to open local native archive")?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "archive must be a regular file");
    ensure!(
        metadata.len() == release.bytes,
        "archive size differs from reviewed release"
    );
    let mut reader = file.take(release.bytes + 1);
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    let mut data = Vec::new();
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buffer[..n]);
        data.extend_from_slice(&buffer[..n]);
    }
    ensure!(
        total == release.bytes,
        "archive length changed during inspection"
    );
    let sha256 = format!("{:x}", hasher.finalize());
    ensure!(
        sha256 == release.sha256,
        "archive checksum differs from reviewed release"
    );
    Ok((
        Inspection {
            release: release.product.version(),
            asset: release.asset,
            sha256,
            bytes: total,
            archive_verified: true,
            runtime_checked: false,
            installed: false,
            service_started: false,
        },
        data,
    ))
}

/// Exact host-owner native archive enrollment. Install and observation grants
/// are distinct and neither permits service control.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ObservationPolicy {
    archive: std::path::PathBuf,
    root: std::path::PathBuf,
    inspect: bool,
    #[serde(default)]
    install: bool,
}

impl ObservationPolicy {
    pub(crate) fn install_directory(&self, product: NativeProduct) -> std::path::PathBuf {
        self.root.join(product.directory())
    }

    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            self.inspect
                && self.archive.is_absolute()
                && self.root.is_absolute()
                && !self.archive.starts_with(&self.root)
                && !self.root.starts_with(&self.archive),
            "Native install observation requires an explicit grant and separate absolute paths"
        );
        Ok(())
    }
}

#[derive(Debug, serde::Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Observation {
    NotEnrolled,
    Unavailable,
    ArchiveRejected,
    ArchiveVerified,
    ReceiptMatches,
    ExistingUnverified,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ObservationDetail {
    UnsupportedHost,
    #[cfg(target_os = "linux")]
    UnsupportedLibc,
    #[cfg(target_os = "linux")]
    RootUnavailable,
    #[cfg(target_os = "linux")]
    ArchiveMissing,
    #[cfg(target_os = "linux")]
    ArchiveInvalid,
    #[cfg(target_os = "linux")]
    DestinationUnavailable,
}

#[derive(Debug, serde::Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Status {
    pub outcome: Observation,
    pub release: String,
    pub archive_sha256: Option<String>,
    pub runtime_checked: bool,
    pub install_granted: bool,
    // Local display hints must not alter the strict SSH node reply schema.
    #[serde(skip)]
    detail: Option<ObservationDetail>,
    #[serde(skip)]
    expected_asset: Option<&'static str>,
    #[serde(skip)]
    min_glibc_minor: Option<u32>,
}

#[derive(Debug, Serialize)]
pub(crate) struct StatusView {
    #[serde(flatten)]
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<ObservationDetail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_asset: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    min_glibc_minor: Option<u32>,
}

impl Status {
    pub(crate) fn new(
        product: NativeProduct,
        outcome: Observation,
        archive_sha256: Option<&'static str>,
    ) -> Self {
        Self {
            outcome,
            release: product.version().into(),
            archive_sha256: archive_sha256.map(str::to_owned),
            runtime_checked: false,
            install_granted: false,
            detail: None,
            expected_asset: target(product).ok().map(|release| release.asset),
            #[cfg(target_os = "linux")]
            min_glibc_minor: Some(product.glibc_minor()),
            #[cfg(not(target_os = "linux"))]
            min_glibc_minor: None,
        }
    }

    pub(crate) fn view(self) -> StatusView {
        StatusView {
            detail: self.detail,
            expected_asset: self.expected_asset,
            min_glibc_minor: self.min_glibc_minor,
            status: self,
        }
    }

    fn with_detail(mut self, detail: ObservationDetail) -> Self {
        self.detail = Some(detail);
        self
    }
}

pub(crate) fn observe(product: NativeProduct, policy: &ObservationPolicy) -> Status {
    let Ok(release) = target(product) else {
        return Status::new(product, Observation::Unavailable, None)
            .with_detail(ObservationDetail::UnsupportedHost);
    };
    #[cfg(target_os = "linux")]
    {
        local::observe(policy, release)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (policy, release);
        Status::new(product, Observation::Unavailable, None)
            .with_detail(ObservationDetail::UnsupportedHost)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct InstallBinding {
    product: NativeProduct,
    chain: Vec<DirectoryIdentity>,
    pub(crate) archive_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct DirectoryIdentity {
    device: u64,
    inode: u64,
    uid: u32,
    mode: u32,
}

fn releases(product: NativeProduct) -> [Release; 2] {
    use NativeProduct::*;
    match product {
        Messaging => [X86_64, AARCH64],
        Workboard => [WORKBOARD_X86_64, WORKBOARD_AARCH64],
        Router => [ROUTER_X86_64, ROUTER_AARCH64],
        Harness => [HARNESS_X86_64, HARNESS_AARCH64],
        Gateway => [GATEWAY_X86_64, GATEWAY_AARCH64],
        Forge => [FORGE_X86_64, FORGE_AARCH64],
        Computer => [COMPUTER_X86_64, COMPUTER_AARCH64],
        Acp => [ACP_X86_64, ACP_AARCH64],
    }
}

pub(crate) fn is_pinned_product(product: NativeProduct, digest: &str) -> bool {
    releases(product)
        .iter()
        .any(|release| release.sha256 == digest)
}

#[derive(Serialize)]
pub(crate) struct CatalogAsset {
    pub(crate) architecture: &'static str,
    pub(crate) asset: &'static str,
    pub(crate) sha256: &'static str,
    pub(crate) bytes: u64,
    pub(crate) url: String,
}

pub(crate) fn catalog(product: NativeProduct) -> Vec<CatalogAsset> {
    use NativeProduct::*;
    let repository = match product {
        Messaging => "soulsteads-agent-messaging",
        Workboard => "soulsteads-agent-workboard",
        Router => "soulsteads-model-router",
        Harness => "soulsteads-agent-harness",
        Gateway => "soulsteads-agent-gateway",
        Forge => "soulsteads-agent-forge",
        Computer => "soulsteads-agent-computer",
        Acp => "soulsteads-acp",
    };
    releases(product)
        .into_iter()
        .zip(["x86_64", "aarch64"])
        .map(|(release, architecture)| CatalogAsset {
            architecture,
            asset: release.asset,
            sha256: release.sha256,
            bytes: release.bytes,
            url: format!(
                "https://github.com/soulsteads/{repository}/releases/download/{}/{}",
                product.version(),
                release.asset
            ),
        })
        .collect()
}

#[derive(Serialize)]
pub(crate) struct StagedArtifact {
    inspection: Inspection,
    staged_path: std::path::PathBuf,
}

/// Verify the pinned release before exclusively publishing a private staging copy.
pub(crate) fn stage(product: NativeProduct, archive: &Path, root: &Path) -> Result<StagedArtifact> {
    use std::io::Write;
    let release = target(product)?;
    let root = root.canonicalize()?;
    crate::owner::private_root(&root)?;
    let destination = root.join(release.asset);
    crate::settings::check_ancestors(&destination)?;
    let (inspection, bytes) = read_verified(archive, release)?;
    let mut temporary = tempfile::NamedTempFile::new_in(&root)?;
    temporary.write_all(&bytes)?;
    temporary.as_file().sync_all()?;
    temporary
        .persist_noclobber(&destination)
        .context("staging destination exists or cannot be published")?;
    std::fs::File::open(&root)?.sync_all()?;
    Ok(StagedArtifact {
        inspection,
        staged_path: destination,
    })
}

pub(crate) fn reconcile_install(
    product: NativeProduct,
    policy: &ObservationPolicy,
    matches_review: impl FnOnce(&InstallBinding) -> Result<bool>,
) -> Result<bool> {
    policy.validate()?;
    #[cfg(target_os = "linux")]
    return local::reconcile_install(policy, target(product)?, matches_review);
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (product, matches_review);
        Ok(false)
    }
}

pub(crate) fn review_install(
    product: NativeProduct,
    policy: &ObservationPolicy,
) -> Result<InstallBinding> {
    ensure!(
        policy.install,
        "Native install is not granted by the host owner"
    );
    policy.validate()?;
    #[cfg(target_os = "linux")]
    {
        local::review_install(product, policy)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = product;
        anyhow::bail!("local native installation currently supports Linux only")
    }
}

pub(crate) fn confirm_install(
    product: NativeProduct,
    policy: &ObservationPolicy,
    binding: &InstallBinding,
    recheck: impl FnOnce() -> Result<()>,
) -> Result<()> {
    ensure!(
        policy.install,
        "Native install is not granted by the host owner"
    );
    policy.validate()?;
    #[cfg(target_os = "linux")]
    {
        local::install_reviewed(
            product,
            &policy.archive,
            &policy.root,
            Some(binding),
            recheck,
        )?;
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (product, binding, recheck);
        anyhow::bail!("local native installation currently supports Linux only")
    }
}

#[derive(Debug, Serialize)]
pub struct InstallReceipt {
    release: &'static str,
    archive_sha256: String,
    binary_sha256: String,
    binary_bytes: u64,
    install_directory: std::path::PathBuf,
    archive_verified: bool,
    installed: bool,
    runtime_checked: bool,
    service_started: bool,
}

pub fn install(archive: &Path, root: &Path, confirm_release: &str) -> Result<InstallReceipt> {
    ensure!(
        confirm_release == "v0.7.0",
        "review the archive and confirm v0.7.0"
    );
    #[cfg(target_os = "linux")]
    {
        local::install_reviewed(NativeProduct::Messaging, archive, root, None, || Ok(()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (archive, root);
        anyhow::bail!("local native installation currently supports Linux only")
    }
}

#[cfg(target_os = "linux")]
mod local {
    use super::*;
    use rustix::fs::{self as at, AtFlags, Mode, OFlags, RenameFlags};
    use std::{
        fs::{self, File, Permissions},
        io::{self, Seek, SeekFrom, Write},
        os::unix::fs::{MetadataExt, PermissionsExt},
        process::{Command, Stdio},
    };

    const RECEIPT: &str = "install-receipt.json";
    const MAX_BINARY: u64 = 256 * 1024 * 1024;

    struct InstallRoot<'a> {
        path: &'a Path,
        file: File,
        chain: Vec<DirectoryIdentity>,
        uid: u32,
    }

    impl<'a> InstallRoot<'a> {
        fn open(path: &'a Path) -> Result<Self> {
            use std::path::{Component, PathBuf};

            let uid = crate::policy_edit::owner_uid();
            ensure!(uid != 0, "run as the host owner, not root");
            let lexical: PathBuf = path.components().collect();
            ensure!(
                path.is_absolute() && lexical.as_os_str() == path.as_os_str(),
                "use an absolute physical install parent"
            );
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            let mut file = File::from(at::openat(at::CWD, "/", flags, Mode::empty())?);
            let identity = |file: &File| -> Result<DirectoryIdentity> {
                let meta = file.metadata()?;
                Ok(DirectoryIdentity {
                    device: meta.dev(),
                    inode: meta.ino(),
                    uid: meta.uid(),
                    mode: meta.mode(),
                })
            };
            // `/` is the mount namespace anchor. Keep its identity even in
            // user namespaces where its owner can be unmapped.
            let mut chain = vec![identity(&file)?];
            ensure!(chain[0].mode & 0o022 == 0, "unsafe namespace root");
            for component in path.components().skip(1) {
                let Component::Normal(name) = component else {
                    anyhow::bail!("invalid install parent");
                };
                file = File::from(at::openat(&file, name, flags, Mode::empty())?);
                let dir = identity(&file)?;
                ensure!(
                    (dir.uid == 0 || dir.uid == uid)
                        && (dir.mode & 0o022 == 0 || (dir.uid == 0 && dir.mode & 0o1000 != 0)),
                    "install parent has an unsafe ancestor"
                );
                chain.push(dir);
            }
            let leaf = chain.last().context("missing install parent identity")?;
            ensure!(
                chain.len() > 1 && leaf.uid == uid && leaf.mode & 0o777 == 0o700,
                "use an owned private install parent (0700)"
            );
            Ok(Self {
                path,
                file,
                chain,
                uid,
            })
        }

        fn recheck(&self) -> Result<()> {
            ensure!(
                Self::open(self.path)?.chain == self.chain,
                "install parent chain changed"
            );
            Ok(())
        }

        fn unused(&self, product: NativeProduct) -> Result<()> {
            ensure!(
                matches!(
                    at::statat(&self.file, product.directory(), AtFlags::SYMLINK_NOFOLLOW),
                    Err(rustix::io::Errno::NOENT)
                ),
                "destination exists or cannot be inspected"
            );
            Ok(())
        }

        fn binding(&self, release: Release) -> InstallBinding {
            InstallBinding {
                product: release.product,
                chain: self.chain.clone(),
                archive_sha256: release.sha256.into(),
            }
        }
    }

    // Hold both the reviewed root and a private child descriptor. Never
    // create or clean up files by resolving the configured root pathname.
    struct Stage<'a> {
        root: &'a File,
        name: String,
        file: File,
        metadata: fs::Metadata,
        binary: &'static str,
        published: bool,
    }

    fn open_dir_at(root: &File, name: &str) -> Result<File> {
        Ok(File::from(at::openat(
            root,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?))
    }

    fn relative_dir_matches(root: &File, name: &str, expected: &fs::Metadata) -> Result<bool> {
        let current = open_dir_at(root, name)?.metadata()?;
        Ok(current.is_dir()
            && current.dev() == expected.dev()
            && current.ino() == expected.ino()
            && current.uid() == expected.uid()
            && current.mode() & 0o777 == 0o700)
    }

    impl<'a> Stage<'a> {
        fn create(root: &'a File, binary: &'static str) -> Result<Self> {
            let name = format!(".native-install-{}", uuid::Uuid::new_v4());
            at::mkdirat(root, name.as_str(), Mode::RUSR | Mode::WUSR | Mode::XUSR)?;
            // If the newly created name cannot be safely opened or checked,
            // leave it alone rather than removing an unverified directory.
            let file = open_dir_at(root, &name)?;
            let metadata = file.metadata()?;
            ensure!(
                metadata.uid() == crate::policy_edit::owner_uid()
                    && metadata.mode() & 0o777 == 0o700,
                "staging directory is not private (0700 required)"
            );
            ensure!(
                relative_dir_matches(root, &name, &metadata)?,
                "staging directory changed"
            );
            Ok(Self {
                root,
                name,
                file,
                metadata,
                binary,
                published: false,
            })
        }

        fn create_new(&self, name: &str) -> Result<File> {
            let file = File::from(at::openat(
                &self.file,
                name,
                OFlags::RDWR | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            )?);
            file.set_permissions(Permissions::from_mode(0o600))?;
            Ok(file)
        }

        fn verify(&self, root: &InstallRoot<'_>, name: &str) -> Result<()> {
            root.recheck()?;
            ensure!(
                relative_dir_matches(self.root, name, &self.metadata)?,
                "staging directory binding changed"
            );
            Ok(())
        }
    }

    impl Drop for Stage<'_> {
        fn drop(&mut self) {
            if self.published
                || !relative_dir_matches(self.root, &self.name, &self.metadata).unwrap_or(false)
            {
                return;
            }
            // Clean only the known private files through our retained
            // descriptor while still bound. Never recursively remove a pathname.
            for name in [self.binary, RECEIPT] {
                let _ = at::unlinkat(&self.file, name, AtFlags::empty());
            }
            if relative_dir_matches(self.root, &self.name, &self.metadata).unwrap_or(false) {
                let _ = at::unlinkat(self.root, self.name.as_str(), AtFlags::REMOVEDIR);
            }
        }
    }

    fn open_private_at(directory: &File, name: &str, mode: u32, uid: u32) -> Result<File> {
        let file = File::from(at::openat(
            directory,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.uid() == uid && meta.mode() & 0o777 == mode && meta.nlink() == 1,
            "not a private installation file"
        );
        Ok(file)
    }

    fn same_file(one: &File, other: &File) -> Result<bool> {
        let a = one.metadata()?;
        let b = other.metadata()?;
        Ok(a.dev() == b.dev() && a.ino() == b.ino())
    }

    pub(super) fn review_install(
        product: NativeProduct,
        policy: &ObservationPolicy,
    ) -> Result<InstallBinding> {
        let release = target(product)?;
        check_glibc(product)?;
        let root = InstallRoot::open(&policy.root)?;
        root.unused(product)?;
        ensure!(
            fs::canonicalize(&policy.archive)? == policy.archive,
            "archive path must be canonical"
        );
        inspect_expected(&policy.archive, release)?;
        root.recheck()?;
        Ok(root.binding(release))
    }

    pub(super) fn install_reviewed(
        product: NativeProduct,
        archive: &Path,
        root: &Path,
        expected: Option<&InstallBinding>,
        recheck: impl FnOnce() -> Result<()>,
    ) -> Result<InstallReceipt> {
        let release = target(product)?;
        check_glibc(product)?;
        let root = InstallRoot::open(root)?;
        root.unused(product)?;
        if expected.is_some() {
            ensure!(
                fs::canonicalize(archive)? == archive,
                "archive path must be canonical"
            );
        }
        let (_, data) = read_verified(archive, release)?;
        ensure!(
            expected.is_none_or(|reviewed| *reviewed == root.binding(release)),
            "reviewed root or archive differs"
        );
        root.recheck()?;
        let stage = Stage::create(&root.file, product.binary())?;
        stage.verify(&root, &stage.name)?;
        let mut binary = stage.create_new(product.binary())?;
        extract_member(&data, release.member, &mut binary)?;
        commit(&root, stage, binary, release, recheck)
    }

    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct StoredReceipt {
        release: String,
        archive_sha256: String,
        binary_sha256: String,
        binary_bytes: u64,
        install_directory: std::path::PathBuf,
        archive_verified: bool,
        installed: bool,
        runtime_checked: bool,
        service_started: bool,
    }

    pub(super) fn observe(policy: &ObservationPolicy, release: Release) -> Status {
        observe_with_libc(policy, release, || check_glibc(release.product).is_ok())
    }

    fn observe_with_libc(
        policy: &ObservationPolicy,
        release: Release,
        supported_libc: impl FnOnce() -> bool,
    ) -> Status {
        let product = release.product;
        if policy.validate().is_err() {
            return Status::new(product, Observation::Unavailable, None)
                .with_detail(ObservationDetail::RootUnavailable);
        }
        let Ok(root) = InstallRoot::open(&policy.root) else {
            return Status::new(product, Observation::Unavailable, None)
                .with_detail(ObservationDetail::RootUnavailable);
        };
        let status = match at::statat(&root.file, product.directory(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(_) => {
                // Receipt matching is distinct from proving package provenance
                // or runtime health. A local install may predate Manager.
                let outcome = if receipt_matches(&root, release).unwrap_or(false) {
                    Observation::ReceiptMatches
                } else {
                    Observation::ExistingUnverified
                };
                Status::new(product, outcome, None)
            }
            Err(rustix::io::Errno::NOENT) => {
                if !supported_libc() {
                    Status::new(product, Observation::Unavailable, None)
                        .with_detail(ObservationDetail::UnsupportedLibc)
                } else {
                    let canonical = fs::canonicalize(&policy.archive);
                    if canonical
                        .as_ref()
                        .is_err_and(|err| err.kind() == io::ErrorKind::NotFound)
                    {
                        Status::new(product, Observation::ArchiveRejected, None)
                            .with_detail(ObservationDetail::ArchiveMissing)
                    } else if canonical.ok().as_deref() != Some(policy.archive.as_path())
                        || inspect_expected(&policy.archive, release).is_err()
                    {
                        Status::new(product, Observation::ArchiveRejected, None)
                            .with_detail(ObservationDetail::ArchiveInvalid)
                    } else {
                        let mut status = Status::new(
                            product,
                            Observation::ArchiveVerified,
                            Some(release.sha256),
                        );
                        status.install_granted = policy.install;
                        status
                    }
                }
            }
            Err(_) => Status::new(product, Observation::Unavailable, None)
                .with_detail(ObservationDetail::DestinationUnavailable),
        };
        if root.recheck().is_ok() {
            status
        } else {
            Status::new(product, Observation::Unavailable, None)
                .with_detail(ObservationDetail::RootUnavailable)
        }
    }

    pub(super) fn reconcile_install(
        policy: &ObservationPolicy,
        release: Release,
        matches_review: impl FnOnce(&InstallBinding) -> Result<bool>,
    ) -> Result<bool> {
        let root = InstallRoot::open(&policy.root)?;
        if !matches_review(&root.binding(release))? {
            return Ok(false);
        }
        receipt_matches(&root, release)
    }

    fn receipt_matches(root: &InstallRoot<'_>, release: Release) -> Result<bool> {
        let root_file = &root.file;
        let uid = root.uid;
        let name = release.product.directory();
        let directory = open_dir_at(root_file, name)?;
        let metadata = directory.metadata()?;
        ensure!(
            metadata.uid() == uid && relative_dir_matches(root_file, name, &metadata)?,
            "not a private installation directory"
        );
        let receipt = open_private_at(&directory, RECEIPT, 0o600, uid)?;
        ensure!(receipt.metadata()?.len() <= 4096, "receipt too large");
        let stored: StoredReceipt = serde_json::from_reader((&receipt).take(4097))?;
        ensure!(
            stored.release == release.product.version()
                && stored.archive_sha256 == release.sha256
                && stored.install_directory == root.path.join(name)
                && stored.archive_verified
                && stored.installed
                && !stored.runtime_checked
                && !stored.service_started,
            "wrong installation receipt"
        );
        let mut binary = open_private_at(&directory, release.product.binary(), 0o700, uid)?;
        let matches = binary_digest(&mut binary)? == (stored.binary_sha256, stored.binary_bytes);
        ensure!(
            relative_dir_matches(root_file, name, &metadata)?
                && same_file(&receipt, &open_private_at(&directory, RECEIPT, 0o600, uid)?)?
                && same_file(
                    &binary,
                    &open_private_at(&directory, release.product.binary(), 0o700, uid)?
                )?,
            "installation directory or files changed during observation"
        );
        root.recheck()?;
        Ok(matches)
    }

    fn check_glibc(product: NativeProduct) -> Result<()> {
        let output = Command::new("/usr/bin/getconf")
            .arg("GNU_LIBC_VERSION")
            .env_clear()
            .output()
            .context("check required glibc version")?;
        let version = std::str::from_utf8(&output.stdout)?
            .trim()
            .strip_prefix("glibc ")
            .context("unable to identify glibc")?;
        let (major, minor) = version.split_once('.').context("invalid glibc version")?;
        let major: u32 = major.parse()?;
        let minor: u32 = minor.parse()?;
        ensure!(
            output.status.success()
                && (major > 2 || (major == 2 && minor >= product.glibc_minor())),
            "native release requires glibc 2.{} or newer",
            product.glibc_minor()
        );
        Ok(())
    }

    // The input is a private copy of the exact pinned archive bytes. Never
    // unpack a directory tree; stream only one fixed member into our own file.
    fn extract_member(data: &[u8], member: &str, output: &mut File) -> Result<()> {
        let mut input = tempfile::tempfile()?;
        input.write_all(data)?;
        input.seek(SeekFrom::Start(0))?;
        let mut child = Command::new("/usr/bin/tar")
            .args(["-xOzf", "-", "--", member])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LC_ALL", "C")
            .stdin(Stdio::from(input))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("start system tar for official native archive")?;
        let mut stdout = child
            .stdout
            .take()
            .context("read archive member")?
            .take(MAX_BINARY + 1);
        let copied = io::copy(&mut stdout, output);
        drop(stdout);
        if !matches!(copied, Ok(size) if size > 0 && size <= MAX_BINARY) {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("archive member is empty, too large, or could not be read");
        }
        ensure!(
            child.wait()?.success(),
            "expected native archive member could not be extracted"
        );
        Ok(())
    }

    fn binary_digest(file: &mut File) -> Result<(String, u64)> {
        file.seek(SeekFrom::Start(0))?;
        let mut reader = file.take(MAX_BINARY + 1);
        let mut total = 0;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            hasher.update(&buf[..n]);
        }
        ensure!(total > 0 && total <= MAX_BINARY, "invalid binary length");
        Ok((format!("{:x}", hasher.finalize()), total))
    }

    fn commit(
        root: &InstallRoot<'_>,
        mut stage: Stage<'_>,
        mut binary: File,
        release: Release,
        recheck: impl FnOnce() -> Result<()>,
    ) -> Result<InstallReceipt> {
        let root_file = &root.file;
        let uid = root.uid;
        let product = release.product;
        stage.verify(root, &stage.name)?;
        let (binary_sha256, binary_bytes) = binary_digest(&mut binary)?;
        binary.set_permissions(Permissions::from_mode(0o700))?;
        binary.sync_all()?;
        let receipt = InstallReceipt {
            release: product.version(),
            archive_sha256: release.sha256.to_owned(),
            binary_sha256,
            binary_bytes,
            install_directory: root.path.join(product.directory()),
            archive_verified: true,
            installed: true,
            runtime_checked: false,
            service_started: false,
        };
        let mut report = stage.create_new(RECEIPT)?;
        let mut receipt_bytes = serde_json::to_vec_pretty(&receipt)?;
        receipt_bytes.push(b'\n');
        report.write_all(&receipt_bytes)?;
        report.sync_all()?;
        stage.file.sync_all()?;
        // Recheck owner policy and then the exact directory and file bindings
        // immediately before the descriptor-relative no-replace publication.
        recheck()?;
        stage.verify(root, &stage.name)?;
        ensure!(
            same_file(
                &binary,
                &open_private_at(&stage.file, product.binary(), 0o700, uid)?,
            )? && same_file(&report, &open_private_at(&stage.file, RECEIPT, 0o600, uid)?,)?,
            "staged installation files changed"
        );
        stage.verify(root, &stage.name)?;
        at::renameat_with(
            root_file,
            stage.name.as_str(),
            root_file,
            product.directory(),
            RenameFlags::NOREPLACE,
        )
        .context("install not published; destination may already exist")?;
        // From this point onward, an error is an uncertain receipt. Never
        // remove or retry the published directory automatically.
        stage.published = true;
        root_file
            .sync_all()
            .context("installation published; inspect receipt before retrying")?;
        stage
            .verify(root, product.directory())
            .context("installation published; directory binding changed")?;
        let mut readback = open_private_at(&stage.file, product.binary(), 0o700, uid)
            .context("installation published; inspect receipt before retrying")?;
        ensure!(
            same_file(&binary, &readback)?
                && binary_digest(&mut readback)?
                    == (receipt.binary_sha256.clone(), receipt.binary_bytes),
            "installation published; binary readback differs"
        );
        let report_readback = open_private_at(&stage.file, RECEIPT, 0o600, uid)
            .context("installation published; inspect receipt before retrying")?;
        ensure!(
            same_file(&report, &report_readback)?,
            "installation published; receipt file binding changed"
        );
        let mut actual = Vec::new();
        report_readback
            .take(receipt_bytes.len() as u64 + 1)
            .read_to_end(&mut actual)?;
        ensure!(
            actual == receipt_bytes,
            "installation published; receipt readback differs"
        );
        ensure!(
            same_file(
                &binary,
                &open_private_at(&stage.file, product.binary(), 0o700, uid)?
            )? && same_file(&report, &open_private_at(&stage.file, RECEIPT, 0o600, uid)?)?,
            "installation published; file bindings changed during readback"
        );
        stage
            .verify(root, product.directory())
            .context("installation published; directory binding changed")?;
        Ok(receipt)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn observation_distinguishes_prerequisite_and_staging_failures() -> Result<()> {
            let fixture = crate::paths::private_fixture_builder().tempdir()?;
            let root = fixture.path().join("install");
            fs::create_dir(&root)?;
            fs::set_permissions(&root, Permissions::from_mode(0o700))?;
            let archive = fixture.path().join(X86_64.asset);
            let policy = ObservationPolicy {
                inspect: true,
                install: true,
                archive: archive.clone(),
                root: root.clone(),
            };
            let unsupported = observe_with_libc(&policy, X86_64, || false);
            assert_eq!(unsupported.outcome, Observation::Unavailable);
            assert_eq!(unsupported.detail, Some(ObservationDetail::UnsupportedLibc));
            assert_eq!(unsupported.min_glibc_minor, Some(39));
            assert!(!unsupported.install_granted);
            let missing = observe_with_libc(&policy, X86_64, || true);
            assert_eq!(missing.outcome, Observation::ArchiveRejected);
            assert_eq!(missing.detail, Some(ObservationDetail::ArchiveMissing));
            fs::write(&archive, b"not the release")?;
            let invalid = observe_with_libc(&policy, X86_64, || true);
            assert_eq!(invalid.detail, Some(ObservationDetail::ArchiveInvalid));
            assert!(!invalid.install_granted);
            fs::set_permissions(&root, Permissions::from_mode(0o755))?;
            let root_unavailable = observe_with_libc(&policy, X86_64, || {
                panic!("root validation must precede libc check")
            });
            assert_eq!(
                root_unavailable.detail,
                Some(ObservationDetail::RootUnavailable)
            );
            assert_eq!(fs::read_dir(&root)?.count(), 0);
            Ok(())
        }

        #[test]
        fn extracts_only_the_expected_member_from_disposable_fixture() -> Result<()> {
            let root = tempfile::tempdir()?;
            fs::create_dir(root.path().join("fixture"))?;
            fs::write(root.path().join("fixture/binary"), b"binary")?;
            fs::write(root.path().join("fixture/other"), b"other")?;
            let archive = Command::new("/usr/bin/tar")
                .args(["-czf", "-", "fixture"])
                .current_dir(root.path())
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .output()?;
            ensure!(archive.status.success(), "fixture archive creation failed");
            let mut out = tempfile::tempfile()?;
            extract_member(&archive.stdout, "fixture/binary", &mut out)?;
            out.seek(SeekFrom::Start(0))?;
            let mut bytes = Vec::new();
            out.read_to_end(&mut bytes)?;
            assert_eq!(bytes, b"binary");
            assert!(
                extract_member(
                    &archive.stdout,
                    "fixture/missing",
                    &mut tempfile::tempfile()?
                )
                .is_err()
            );
            Ok(())
        }

        #[test]
        fn directory_rebind_leaves_replacement_tree_untouched() -> Result<()> {
            let fixture = crate::paths::private_fixture_builder().tempdir()?;
            let root = fixture.path().join("root");
            let moved = fixture.path().join("retained");
            fs::create_dir(&root)?;
            fs::set_permissions(&root, Permissions::from_mode(0o700))?;
            let bound = InstallRoot::open(&root)?;
            let product = NativeProduct::Messaging;
            let stage = Stage::create(&bound.file, product.binary())?;
            let mut binary = stage.create_new(product.binary())?;
            binary.write_all(b"fixture")?;
            assert!(
                commit(&bound, stage, binary, X86_64, || {
                    fs::rename(&root, &moved)?;
                    fs::create_dir(&root)?;
                    fs::set_permissions(&root, Permissions::from_mode(0o700))?;
                    Ok(())
                },)
                .is_err()
            );
            assert_eq!(fs::read_dir(&root)?.count(), 0);
            assert!(!moved.join(product.directory()).exists());
            assert_eq!(fs::read_dir(&moved)?.count(), 0);
            Ok(())
        }

        #[test]
        fn stage_creation_remains_bound_to_retained_root() -> Result<()> {
            let fixture = crate::paths::private_fixture_builder().tempdir()?;
            let root = fixture.path().join("root");
            let moved = fixture.path().join("retained");
            fs::create_dir(&root)?;
            fs::set_permissions(&root, Permissions::from_mode(0o700))?;
            let bound = InstallRoot::open(&root)?;
            fs::rename(&root, &moved)?;
            fs::create_dir(&root)?;
            fs::set_permissions(&root, Permissions::from_mode(0o700))?;
            let stage = Stage::create(&bound.file, NativeProduct::Messaging.binary())?;
            assert!(stage.verify(&bound, &stage.name).is_err());
            assert_eq!(fs::read_dir(&root)?.count(), 0);
            assert_eq!(fs::read_dir(&moved)?.count(), 1);
            drop(stage);
            assert_eq!(fs::read_dir(&moved)?.count(), 0);
            assert_eq!(fs::read_dir(&root)?.count(), 0);
            Ok(())
        }

        #[test]
        fn install_parent_requires_the_same_physical_ancestors() -> Result<()> {
            use std::os::unix::fs::DirBuilderExt;
            let fixture = crate::paths::private_fixture_builder().tempdir()?;
            let ancestor = fixture.path().join("parent");
            let previous = fixture.path().join("previous");
            let path = ancestor.join("install");
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&path)?;
            let bound = InstallRoot::open(&path)?;
            fs::write(ancestor.join("unrelated"), b"not part of the binding")?;
            bound.recheck()?;

            fs::rename(&ancestor, &previous)?;
            std::os::unix::fs::symlink(&previous, &ancestor)?;
            assert!(InstallRoot::open(&path).is_err());
            assert!(bound.recheck().is_err());

            fs::remove_file(&ancestor)?;
            fs::DirBuilder::new().mode(0o700).create(&ancestor)?;
            fs::rename(previous.join("install"), &path)?;
            assert_eq!(
                InstallRoot::open(&path)?.file.metadata()?.ino(),
                bound.file.metadata()?.ino()
            );
            assert!(bound.recheck().is_err());
            Ok(())
        }

        #[test]
        fn stage_rebind_does_not_write_or_remove_replacement() -> Result<()> {
            let root = tempfile::tempdir()?;
            fs::set_permissions(root.path(), Permissions::from_mode(0o700))?;
            let bound = InstallRoot::open(root.path())?;
            let product = NativeProduct::Messaging;
            let stage = Stage::create(&bound.file, product.binary())?;
            let mut binary = stage.create_new(product.binary())?;
            binary.write_all(b"fixture")?;
            let replacement = root.path().join(&stage.name);
            let retained = root.path().join("retained-stage");
            fs::rename(&replacement, &retained)?;
            fs::create_dir(&replacement)?;
            fs::set_permissions(&replacement, Permissions::from_mode(0o700))?;
            assert!(commit(&bound, stage, binary, X86_64, || Ok(())).is_err());
            assert_eq!(fs::read_dir(&replacement)?.count(), 0);
            assert!(!root.path().join(product.directory()).exists());
            assert!(!retained.join(RECEIPT).exists());
            Ok(())
        }

        #[test]
        fn commits_binary_and_receipt_without_replacement() -> Result<()> {
            let root = tempfile::tempdir()?;
            fs::set_permissions(root.path(), Permissions::from_mode(0o700))?;
            let bound = InstallRoot::open(root.path())?;
            let commit_fixture = |release: Release, bytes: &[u8]| -> Result<InstallReceipt> {
                let product = release.product;
                let stage = Stage::create(&bound.file, product.binary())?;
                let mut binary = stage.create_new(product.binary())?;
                binary.write_all(bytes)?;
                commit(&bound, stage, binary, release, || Ok(()))
            };
            let product = NativeProduct::Messaging;
            let receipt = commit_fixture(X86_64, b"test binary")?;
            assert!(!receipt.runtime_checked);
            assert!(!receipt.service_started);
            assert_eq!(
                fs::read(receipt.install_directory.join(product.binary()))?,
                b"test binary"
            );
            let receipt_before = fs::read(receipt.install_directory.join(RECEIPT))?;
            assert!(receipt_matches(&bound, X86_64)?);
            assert!(commit_fixture(X86_64, b"different binary").is_err());
            assert_eq!(
                fs::read(receipt.install_directory.join(product.binary()))?,
                b"test binary"
            );
            assert_eq!(
                fs::read(receipt.install_directory.join(RECEIPT))?,
                receipt_before
            );
            for release in [
                WORKBOARD_X86_64,
                ROUTER_X86_64,
                HARNESS_X86_64,
                GATEWAY_X86_64,
                FORGE_X86_64,
                COMPUTER_X86_64,
                ACP_X86_64,
            ] {
                let other = commit_fixture(release, b"other product binary")?;
                assert_ne!(other.install_directory, receipt.install_directory);
                assert_eq!(other.release, release.product.version());
                assert!(receipt_matches(&bound, release)?);
                assert!(
                    receipt_matches(
                        &bound,
                        Release {
                            sha256: X86_64.sha256,
                            ..release
                        }
                    )
                    .is_err()
                );
                assert!(commit_fixture(release, b"replacement").is_err());
            }
            assert!(receipt_matches(&bound, X86_64)?);
            fs::write(
                receipt.install_directory.join(product.binary()),
                b"tampered",
            )?;
            assert!(!receipt_matches(&bound, X86_64)?);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    const TEST_RELEASE: Release = Release {
        product: NativeProduct::Messaging,
        asset: "fixture.tar.gz",
        sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        bytes: 3,
        #[cfg(target_os = "linux")]
        member: "fixture/binary",
    };

    #[test]
    fn local_display_hints_preserve_strict_node_wire_shape() -> Result<()> {
        let status = Status::new(NativeProduct::Workboard, Observation::Unavailable, None)
            .with_detail(ObservationDetail::UnsupportedHost);
        let wire = serde_json::to_value(&status)?;
        assert_eq!(wire.as_object().unwrap().len(), 5);
        assert!(wire.get("detail").is_none());
        assert!(wire.get("expected_asset").is_none());
        assert!(wire.get("min_glibc_minor").is_none());
        assert_eq!(wire["runtime_checked"], false);
        assert_eq!(wire["install_granted"], false);
        let remote: Status = serde_json::from_value(wire.clone())?;
        assert_eq!(serde_json::to_value(remote.view())?, wire);
        let local = serde_json::to_value(status.view())?;
        assert_eq!(local["detail"], "unsupported_host");
        for (key, value) in wire.as_object().unwrap() {
            assert_eq!(&local[key], value);
        }
        let mut invalid = wire;
        invalid["detail"] = "unsupported_host".into();
        assert!(serde_json::from_value::<Status>(invalid).is_err());
        let verified = Status::new(
            NativeProduct::Workboard,
            Observation::ArchiveVerified,
            Some("fixture"),
        );
        let view = serde_json::to_value(verified.view())?;
        assert_eq!(view["outcome"], "archive_verified");
        assert!(view.get("detail").is_none());
        Ok(())
    }

    #[test]
    fn inspection_verifies_bytes_without_installing() -> Result<()> {
        let root = tempfile::tempdir()?;
        let archive = root.path().join(TEST_RELEASE.asset);
        fs::write(&archive, b"abc")?;
        let result = inspect_expected(&archive, TEST_RELEASE)?;
        assert!(result.archive_verified);
        assert!(!result.runtime_checked);
        assert!(!result.installed);
        assert!(!result.service_started);
        assert_eq!(result.bytes, 3);
        assert_eq!(fs::read(&archive)?, b"abc");
        assert_eq!(fs::read_dir(root.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn preflight_rejects_tamper_wrong_name_directory_and_symlink() -> Result<()> {
        let root = tempfile::tempdir()?;
        let archive = root.path().join(TEST_RELEASE.asset);
        let other = root.path().join("other");
        fs::write(&archive, b"abd")?;
        assert!(inspect_expected(&archive, TEST_RELEASE).is_err());
        fs::write(&archive, b"abcd")?;
        assert!(inspect_expected(&archive, TEST_RELEASE).is_err());
        fs::write(&other, b"abc")?;
        assert!(inspect_expected(&other, TEST_RELEASE).is_err());
        fs::remove_file(&archive)?;
        fs::create_dir(&archive)?;
        assert!(inspect_expected(&archive, TEST_RELEASE).is_err());
        fs::remove_dir(&archive)?;
        symlink(&other, &archive)?;
        assert!(inspect_expected(&archive, TEST_RELEASE).is_err());
        Ok(())
    }
}
