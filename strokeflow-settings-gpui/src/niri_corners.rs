//! Conservative editing of an existing niri hot-corners block. Never create a new setting implicitly.
use std::{
    env, fs,
    io::{self, Write},
    ops::Range,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::SystemTime,
};

const NAMES: [&str; 4] = ["top-left", "top-right", "bottom-left", "bottom-right"];
const COMPLEX: &str = "无法安全识别唯一的热角配置，请手动合并片段";

fn settings(mask: u8) -> String {
    if mask == 0 {
        return "off;".into();
    }
    let names: Vec<_> = NAMES
        .iter()
        .enumerate()
        .filter_map(|(i, n)| (mask & (1 << i) != 0).then_some(*n))
        .collect();
    format!("{};", names.join("; "))
}

pub fn snippet(mask: u8) -> String {
    format!("gestures {{ hot-corners {{ {} }}; }}", settings(mask))
}

#[derive(Clone, PartialEq)]
pub struct Config {
    root: PathBuf,
    main: String,
    include: Option<String>,
    pub target: PathBuf,
    source: String,
    nodes: Vec<Range<usize>>,
    pub mask: u8,
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("{} · {e}", path.display()))
}

impl Config {
    pub fn open() -> Result<Self, String> {
        let root = env::var_os("NIRI_CONFIG")
            .map(PathBuf::from)
            .or_else(|| {
                env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .or_else(|| env::home_dir().map(|p| p.join(".config")))
                    .map(|p| p.join("niri/config.kdl"))
            })
            .ok_or(COMPLEX)?;
        Self::load(root)
    }

    fn load(root: PathBuf) -> Result<Self, String> {
        let main = read(&root)?;
        let mut include = None;
        let mut source = main.clone();
        let mut path = root.clone();
        // Only follow a flat list of explicit relative includes. Never guess which file wins.
        if main.contains("include") {
            for line in main.lines() {
                let code = line.split("//").next().unwrap().trim();
                if code.is_empty() {
                    continue;
                }
                let name = code
                    .strip_prefix("include \"")
                    .and_then(|s| s.strip_suffix('"'))
                    .ok_or(COMPLEX)?;
                if name.contains(['"', '\\']) || !name.starts_with("./") || name.contains("..") {
                    return Err(COMPLEX.into());
                }
                let file = root.with_file_name(name);
                let text = read(&file)?;
                if text.contains("include") {
                    return Err(COMPLEX.into());
                }
                if text.contains("hot-corners") || text.contains("gestures") {
                    if include.is_some() || main.matches(name).count() != 1 {
                        return Err(COMPLEX.into());
                    }
                    include = Some(name.to_owned());
                    source = text;
                    path = file;
                }
            }
            if include.is_none() {
                return Err(COMPLEX.into());
            }
        }
        let target = path.canonicalize().map_err(|e| e.to_string())?;
        let (nodes, mask) = parse(&source).ok_or(COMPLEX)?;
        Ok(Self {
            root,
            main,
            include,
            target,
            source,
            nodes,
            mask,
        })
    }

    fn changed(&self, mask: u8) -> String {
        let mut text = self.source.clone();
        for pair in self.nodes.windows(2).rev() {
            let gap = &text[pair[0].end..pair[1].start];
            let start = if gap.trim().is_empty() {
                pair[0].end
            } else {
                pair[1].start
            };
            text.replace_range(start..pair[1].end, "");
        }
        text.replace_range(self.nodes[0].clone(), &settings(mask));
        text
    }

    pub fn apply(&self, mask: u8) -> Result<PathBuf, String> {
        let changed = self.changed(mask);
        let meta = fs::metadata(&self.target).map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.nlink() != 1 || meta.permissions().readonly() {
            return Err(COMPLEX.into());
        }
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let stage = self.target.with_file_name(format!(".strokeflow-{stamp}.kdl"));
        let preview = self.root.with_file_name(format!(".strokeflow-main-{stamp}.kdl"));
        let backup = self.target.with_file_name(format!("strokeflow-{stamp}.bak"));
        let staged = Temp::write(stage, &changed).map_err(|e| e.to_string())?;
        let main;
        let check = if let Some(name) = &self.include {
            let path = staged
                .0
                .to_str()
                .filter(|s| !s.contains(['"', '\\', '\n', '\r']))
                .ok_or(COMPLEX)?;
            main = Temp::write(preview, &self.main.replacen(name, path, 1)).map_err(|e| e.to_string())?;
            &main.0
        } else {
            &staged.0
        };
        let result = Command::new("niri")
            .arg("validate")
            .arg("-c")
            .arg(check)
            .output()
            .map_err(|e| format!("无法运行 niri validate · {e}"))?;
        if !result.status.success() {
            return Err("niri validate 未通过，未写入".into());
        }
        if Self::load(self.root.clone())? != *self || read(&staged.0)? != changed {
            return Err("配置已变化，请重新打开热角设置".into());
        }
        fs::set_permissions(&staged.0, meta.permissions()).map_err(|e| e.to_string())?;
        fs::hard_link(&self.target, &backup).map_err(|e| e.to_string())?;
        if let Err(e) = fs::rename(&staged.0, &self.target) {
            let _ = fs::remove_file(&backup);
            return Err(e.to_string());
        }
        Ok(backup)
    }
}

struct Temp(PathBuf);
impl Temp {
    fn write(path: PathBuf, text: &str) -> io::Result<Self> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
        let temp = Self(path);
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(temp)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

// Match only complete simple nodes. Keep all whitespace and // comments outside their ranges.
fn parse(text: &str) -> Option<(Vec<Range<usize>>, u8)> {
    let mut depth = 0;
    let mut outer = 0usize;
    let mut seen = false;
    let mut mask = 0;
    let mut nodes = Vec::new();
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let code = line.split("//").next()?;
        if code.contains("/*")
            || code.contains("/-")
            || code.contains("r#\"")
            || code.matches('"').count() % 2 != 0
            || code.trim_end().ends_with('\\')
        {
            return None;
        }
        let mut pos = offset;
        for part in code.split_inclusive(['{', '}', ';']) {
            let token = part.trim();
            let start = pos + part.len() - part.trim_start().len();
            pos += part.len();
            match (depth, token) {
                (_, "" | ";") => (),
                (0, "gestures {") if !seen && outer == 0 => {
                    seen = true;
                    depth = 1;
                }
                (1, "hot-corners {") if nodes.is_empty() => depth = 2,
                (1 | 2, "}") => depth -= 1,
                (2, node) => {
                    let name = node.trim_end_matches(';').trim();
                    if name == "off" && nodes.is_empty() {
                        mask = 16;
                    } else {
                        let bit = 1 << NAMES.iter().position(|n| *n == name)?;
                        if mask & (16 | bit) != 0 {
                            return None;
                        }
                        mask |= bit;
                    }
                    nodes.push(start..start + token.len());
                }
                (0, other) if !other.contains("gestures") && !other.contains("hot-corners") => {
                    if other.ends_with('{') {
                        outer += 1;
                    }
                    if other.ends_with('}') {
                        outer = outer.checked_sub(1)?;
                    }
                }
                _ => return None,
            }
        }
        offset += line.len();
    }
    (outer == 0 && depth == 0 && !nodes.is_empty()).then_some((nodes, mask & 15))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selections_round_trip_and_ambiguous_blocks_fail_closed() {
        for mask in 0..16 {
            assert_eq!(parse(&snippet(mask)).unwrap().1, mask);
        }
        for text in [
            "// gestures { hot-corners { off; }; }",
            "/* gestures { hot-corners { off; }; } */",
            "/- gestures { hot-corners { off; }; }",
            "gestures { hot-corners { off; bottom-left; }; }",
            "gestures { hot-corners { future-option; }; }",
        ] {
            assert!(parse(text).is_none());
        }
        assert!(parse(&format!("{}\n{}", snippet(0), snippet(1))).is_none());
    }

    #[test]
    fn validates_before_replacing_symlink_target() {
        use std::os::unix::fs::symlink;
        if Command::new("niri").arg("--version").output().is_err() {
            return;
        }
        let dir = env::temp_dir().join(format!(
            "strokeflow-niri-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let root = dir.join("config.kdl");
        let link = dir.join("misc.kdl");
        let target = dir.join("dotfiles.kdl");
        let original = "// 说明\ngestures {\n hot-corners {\n  off // 保留\n }\n}\n";
        fs::write(&root, "include \"./misc.kdl\"\ninclude \"./other.kdl\"\n").unwrap();
        fs::write(dir.join("other.kdl"), "invalid-node\n").unwrap();
        fs::write(&target, original).unwrap();
        symlink(&target, &link).unwrap();
        let config = Config::load(root.clone()).unwrap();
        assert!(config.apply(12).unwrap_err().contains("validate"));
        assert_eq!(read(&target).unwrap(), original);
        fs::write(dir.join("other.kdl"), "").unwrap();
        fs::write(&target, format!("{original}\n")).unwrap();
        assert!(config.apply(12).is_err());
        fs::write(&target, original).unwrap();
        let backup = config.apply(12).unwrap();
        assert!(link.is_symlink());
        assert_eq!(read(&backup).unwrap(), original);
        assert_eq!(
            read(&link).unwrap(),
            original.replace("off", "bottom-left; bottom-right;")
        );
        let config = Config::load(root).unwrap();
        assert_eq!(config.mask, 12);
        config.apply(0).unwrap();
        assert_eq!(parse(&read(&target).unwrap()).unwrap().1, 0);
        fs::remove_dir_all(dir).unwrap();
    }
}
