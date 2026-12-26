//! Linux 原生文件选择框，通过 zenity/kdialog 交给桌面环境处理。
use std::process::Command;

fn choose(save: bool, folder: bool, filters: &[&str]) -> Result<Option<String>, String> {
    if Command::new("zenity").arg("--version").output().is_ok() {
        let mut c = Command::new("zenity");
        c.arg("--file-selection");
        if save {
            c.args(["--save", "--confirm-overwrite", "--filename=config.toml"]);
        }
        if folder {
            c.arg("--directory");
        }
        for filter in filters {
            c.arg(format!("--file-filter={filter}"));
        }
        let out = c
            .output()
            .map_err(|e| format!("启动文件选择框失败（{e}）"))?;
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok((!s.is_empty()).then_some(s));
        }
        if out.status.code() == Some(1) {
            return Ok(None);
        }
        return Err(format!(
            "文件选择框失败（{}）",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    if Command::new("kdialog").arg("--version").output().is_ok() {
        let mut c = Command::new("kdialog");
        if folder {
            c.arg("--getexistingdirectory").arg(".");
        } else if save {
            c.arg("--getsavefilename").arg("config.toml");
        } else {
            c.arg("--getopenfilename").arg(".");
        }
        if let Some(filter) = filters.first() {
            c.arg(*filter);
        }
        let out = c
            .output()
            .map_err(|e| format!("启动文件选择框失败（{e}）"))?;
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok((!s.is_empty()).then_some(s));
        }
        return if out.status.code() == Some(1) {
            Ok(None)
        } else {
            Err("目录或文件选择框失败".into())
        };
    }
    Err("未找到 zenity 或 kdialog，无法打开桌面文件选择框".into())
}
pub fn open_toml() -> Result<Option<String>, String> {
    choose(false, false, &["配置文件 | *.toml", "所有文件 | *"])
}
pub fn save_toml() -> Result<Option<String>, String> {
    choose(true, false, &["配置文件 | *.toml", "所有文件 | *"])
}
pub fn browse_program() -> Result<Option<String>, String> {
    choose(
        false,
        false,
        &["程序或脚本 | *.desktop *.sh *.py", "所有文件 | *"],
    )
}
pub fn browse_exe() -> Result<Option<String>, String> {
    choose(false, false, &["可执行文件 | *", "所有文件 | *"])
}
pub fn browse_folder() -> Result<Option<String>, String> {
    choose(false, true, &[])
}
