//! 更新检查的纯逻辑：解析 GitHub Release 响应、校验正式版本并比较版本号（不涉及网络/平台 API）。

use std::cmp::Ordering;

use serde::Deserialize;

/// 官方公开仓库与正式发布页。
pub const PUBLIC_REPO: &str = "publieople/strokeflow";
pub const RELEASES_PAGE_URL: &str = "https://github.com/publieople/strokeflow/releases/latest";
pub const LATEST_RELEASE_API_PATH: &str = "/repos/publieople/strokeflow/releases/latest";
pub const DOWNLOAD_BASE_URL: &str = "https://github.com/publieople/strokeflow/releases/download";
pub const CHECKSUMS_ASSET: &str = "SHA256SUMS";
/// 发布说明最多保留的字符数，避免异常大的响应拖慢关于页。
pub const MAX_RELEASE_NOTES_CHARS: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LatestRelease {
    /// 去掉前导 v/V 后的版本显示文本
    pub version: String,
    /// 正式发布说明（GitHub Release body）
    pub notes: String,
    /// 发布资产清单（只信任名称与大小，下载地址由仓库约定自行拼出）
    pub assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    Installer,
    Portable,
}

/// 按仓库发布约定得到资产文件名：
/// 安装版 strokeflow-gpui-setup-v{version}-{arch}.exe，便携版 strokeflow-gpui-v{version}-{arch}.zip。
pub fn release_asset_name(version: &str, kind: AssetKind, arch: &str) -> Result<String, String> {
    let normalized = normalize_version(version)?;
    if arch.is_empty() || !arch.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err(format!("无法识别的平台架构：{arch}"));
    }
    let name = match kind {
        AssetKind::Installer => format!("strokeflow-gpui-setup-v{normalized}-{arch}.exe"),
        AssetKind::Portable => format!("strokeflow-gpui-v{normalized}-{arch}.zip"),
    };
    Ok(name)
}

/// 只用仓库约定拼下载地址，不直接使用响应里任意 URL。
pub fn release_download_url(version: &str, asset_name: &str) -> Result<String, String> {
    let normalized = normalize_version(version)?;
    if asset_name.is_empty()
        || asset_name.contains(['/', '\\', '?', '#', '%'])
        || !asset_name.chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(format!("资产名不合法：{asset_name}"));
    }
    Ok(format!("{DOWNLOAD_BASE_URL}/v{normalized}/{asset_name}"))
}

/// 在发布资产里按精确文件名选出一项；缺失、空大小或重复同名都判为失败。
pub fn select_asset<'a>(assets: &'a [ReleaseAsset], name: &str) -> Result<&'a ReleaseAsset, String> {
    let mut found: Option<&ReleaseAsset> = None;
    for asset in assets {
        if asset.name == name {
            if found.is_some() {
                return Err(format!("发布资产里有多个同名文件：{name}"));
            }
            found = Some(asset);
        }
    }
    let asset = found.ok_or_else(|| format!("该版本缺少发布资产：{name}"))?;
    if asset.size == 0 {
        return Err(format!("发布资产大小异常：{name}"));
    }
    Ok(asset)
}

#[derive(Debug, Deserialize)]
struct ReleaseAssetJson {
    name: Option<String>,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Deserialize)]
struct ReleaseJson {
    tag_name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<ReleaseAssetJson>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// 解析 `/releases/latest` 的 JSON，拒绝草稿、预发布和无法识别的版本号。
pub fn parse_latest_release(json: &str) -> Result<LatestRelease, String> {
    let release: ReleaseJson = serde_json::from_str(json).map_err(|error| format!("发布信息不是有效 JSON：{error}"))?;
    if release.draft {
        return Err("最新发布仍是草稿".to_string());
    }
    if release.prerelease {
        return Err("最新发布是预发布版本".to_string());
    }
    let tag = release.tag_name.ok_or_else(|| "发布信息缺少 tag_name".to_string())?;
    let version = normalize_version(&tag)?;
    let notes: String = release
        .body
        .unwrap_or_default()
        .trim()
        .chars()
        .take(MAX_RELEASE_NOTES_CHARS)
        .collect();
    let mut assets: Vec<ReleaseAsset> = Vec::new();
    for asset in release.assets {
        let name = asset.name.unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        if name.contains(['/', '\\']) || name.contains("..") {
            return Err(format!("发布资产名不合法：{name}"));
        }
        if assets.iter().any(|existing| existing.name == name) {
            return Err(format!("发布资产里有多个同名文件：{name}"));
        }
        assets.push(ReleaseAsset { name, size: asset.size });
    }
    Ok(LatestRelease { version, notes, assets })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Numeric(u64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    core: [u64; 3],
    pre: Option<Vec<PreId>>,
}

fn normalize_version(text: &str) -> Result<String, String> {
    let trimmed = text.trim();
    let stripped = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    parse_version(trimmed)?;
    // 构建元数据不参与比较，也不允许进入下载地址或缓存目录名。
    Ok(stripped.split('+').next().unwrap_or(stripped).to_string())
}

fn parse_version(text: &str) -> Result<Version, String> {
    let trimmed = text.trim();
    let stripped = trimmed.strip_prefix(['v', 'V']).unwrap_or(trimmed);
    if stripped.is_empty() {
        return Err("版本号为空".to_string());
    }
    let no_build = stripped.split('+').next().unwrap_or(stripped);
    let (core_part, pre_part) = match no_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (no_build, None),
    };
    let parts: Vec<&str> = core_part.split('.').collect();
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|part| part.is_empty()) {
        return Err(format!("版本号核心部分无法识别：{text}"));
    }
    let mut core = [0u64; 3];
    for (index, part) in parts.iter().enumerate() {
        if !part.chars().all(|ch| ch.is_ascii_digit()) {
            return Err(format!("版本号核心部分不是数字：{text}"));
        }
        core[index] = part.parse::<u64>().map_err(|_| format!("版本号数字过大：{text}"))?;
    }
    let pre = match pre_part {
        None => None,
        Some(pre) if pre.is_empty() => return Err(format!("版本号预发布部分为空：{text}")),
        Some(pre) => {
            let mut ids = Vec::new();
            for id in pre.split('.') {
                if id.is_empty() {
                    return Err(format!("版本号预发布部分为空：{text}"));
                }
                if !id.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-') {
                    return Err(format!("版本号预发布部分无法识别：{text}"));
                }
                if id.chars().all(|ch| ch.is_ascii_digit()) {
                    ids.push(PreId::Numeric(id.parse::<u64>().map_err(|_| format!("版本号数字过大：{text}"))?));
                } else {
                    ids.push(PreId::Text(id.to_string()));
                }
            }
            Some(ids)
        }
    };
    Ok(Version { core, pre })
}

fn compare_pre(left: &Option<Vec<PreId>>, right: &Option<Vec<PreId>>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(a), Some(b)) => {
            for (x, y) in a.iter().zip(b.iter()) {
                let order = match (x, y) {
                    (PreId::Numeric(x), PreId::Numeric(y)) => x.cmp(y),
                    (PreId::Numeric(_), PreId::Text(_)) => Ordering::Less,
                    (PreId::Text(_), PreId::Numeric(_)) => Ordering::Greater,
                    (PreId::Text(x), PreId::Text(y)) => x.as_bytes().cmp(y.as_bytes()),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
            a.len().cmp(&b.len())
        }
    }
}

/// 按 SemVer 语义比较两个版本号（允许前导 v/V、1~3 段数字、预发布后缀；忽略构建元数据）。
pub fn compare_versions(left: &str, right: &str) -> Result<Ordering, String> {
    let a = parse_version(left)?;
    let b = parse_version(right)?;
    let core = a.core.cmp(&b.core);
    if core != Ordering::Equal {
        return Ok(core);
    }
    Ok(compare_pre(&a.pre, &b.pre))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateVerdict {
    UpToDate { current: String, latest: String },
    UpdateAvailable { current: String, latest: String },
}

/// 比较当前版本与解析出的正式最新版本。
pub fn evaluate(current: &str, release: &LatestRelease) -> Result<UpdateVerdict, String> {
    let normalized_current = normalize_version(current)?;
    let order = compare_versions(&release.version, &normalized_current)?;
    if order == Ordering::Greater {
        Ok(UpdateVerdict::UpdateAvailable { current: normalized_current, latest: release.version.clone() })
    } else {
        Ok(UpdateVerdict::UpToDate { current: normalized_current, latest: release.version.clone() })
    }
}

pub fn evaluate_json(current: &str, json: &str) -> Result<UpdateVerdict, String> {
    let release = parse_latest_release(json)?;
    evaluate(current, &release)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_handles_v_prefix_prerelease_and_current_newer() {
        assert_eq!(compare_versions("v0.2.0", "0.1.0").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("0.1.0", "v0.1.0").unwrap(), Ordering::Equal);
        assert_eq!(compare_versions("0.1", "0.1.0").unwrap(), Ordering::Equal);
        assert_eq!(compare_versions("0.0.9", "0.1.0").unwrap(), Ordering::Less);
        assert_eq!(compare_versions("1.0.0", "1.0.0-rc.1").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0-rc.2", "1.0.0-rc.1").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("1.0.0-rc.1", "1.0.0-beta.9").unwrap(), Ordering::Greater);
        assert_eq!(compare_versions("0.1.0+meta", "0.1.0").unwrap(), Ordering::Equal);
        assert!(compare_versions("", "0.1.0").is_err());
        assert!(compare_versions("v1.x.0", "0.1.0").is_err());
        assert!(compare_versions("1.2.3.4", "0.1.0").is_err());
    }

    #[test]
    fn latest_release_json_parsing_and_verdicts_cover_simulated_responses() {
        let available = evaluate_json("0.1.0", r#"{"tag_name":"v0.2.0","draft":false,"prerelease":false}"#).unwrap();
        assert_eq!(
            available,
            UpdateVerdict::UpdateAvailable { current: "0.1.0".into(), latest: "0.2.0".into() }
        );
        let same = evaluate_json("0.1.0", r#"{"tag_name":"0.1.0"}"#).unwrap();
        assert_eq!(same, UpdateVerdict::UpToDate { current: "0.1.0".into(), latest: "0.1.0".into() });
        let behind = evaluate_json("0.3.0", r#"{"tag_name":"v0.2.0"}"#).unwrap();
        assert!(matches!(behind, UpdateVerdict::UpToDate { .. }));
        assert!(evaluate_json("0.1.0", r#"{"tag_name":"v0.2.0","draft":true}"#).is_err());
        assert!(evaluate_json("0.1.0", r#"{"tag_name":"v0.2.0","prerelease":true}"#).is_err());
        assert!(evaluate_json("0.1.0", r#"{"missing":"tag"}"#).is_err());
        assert!(evaluate_json("0.1.0", "not json").is_err());
    }

    #[test]
    fn release_metadata_assets_and_notes_are_parsed_and_selected_strictly() {
        let json = r#"{
            "tag_name":"v0.2.0",
            "body":"更新说明\r\n- 修复 A",
            "assets":[
                {"name":"SHA256SUMS","size":202},
                {"name":"strokeflow-gpui-setup-v0.2.0-x64.exe","size":9588592},
                {"name":"strokeflow-gpui-v0.2.0-x64.zip","size":12153760}
            ]
        }"#;
        let release = parse_latest_release(json).unwrap();
        assert_eq!(release.version, "0.2.0");
        assert!(release.notes.contains("修复 A"));
        assert_eq!(release.assets.len(), 3);

        assert_eq!(
            release_asset_name("0.2.0", AssetKind::Installer, "x64").unwrap(),
            "strokeflow-gpui-setup-v0.2.0-x64.exe"
        );
        assert_eq!(
            release_asset_name("v0.2.0", AssetKind::Portable, "x64").unwrap(),
            "strokeflow-gpui-v0.2.0-x64.zip"
        );
        assert!(release_asset_name("0.2.0", AssetKind::Portable, "../x").is_err());
        let selected = select_asset(&release.assets, "SHA256SUMS").unwrap();
        assert_eq!(selected.size, 202);
        assert!(select_asset(&release.assets, "missing.exe").is_err());
        let duplicated = vec![
            ReleaseAsset { name: "SHA256SUMS".into(), size: 1 },
            ReleaseAsset { name: "SHA256SUMS".into(), size: 1 },
        ];
        assert!(select_asset(&duplicated, "SHA256SUMS").is_err());
        assert!(select_asset(&[ReleaseAsset { name: "a".into(), size: 0 }], "a").is_err());

        assert_eq!(
            release_download_url("0.2.0", "SHA256SUMS").unwrap(),
            "https://github.com/publieople/strokeflow/releases/download/v0.2.0/SHA256SUMS"
        );
        assert_eq!(
            release_download_url("0.2.0+meta", "SHA256SUMS").unwrap(),
            "https://github.com/publieople/strokeflow/releases/download/v0.2.0/SHA256SUMS"
        );
        assert!(release_download_url("0.2.0", "../evil.exe").is_err());
        assert!(release_download_url("0.2.0", "https://evil.example/x").is_err());
        let bad = r#"{"tag_name":"v0.2.0","assets":[{"name":"../evil","size":1}]}"#;
        assert!(parse_latest_release(bad).is_err());
    }
}
