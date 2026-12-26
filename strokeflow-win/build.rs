//! 把图标嵌进 strokeflow-win.exe：文件图标取 1 号资源，托盘图标取 2 号资源。

fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }

    println!("cargo:rerun-if-changed=icons/strokeflow.ico");
    println!("cargo:rerun-if-changed=icons/tray.ico");
    println!("cargo:rerun-if-changed=strokeflow.manifest");
    embed_resource::compile("strokeflow.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("嵌入图标资源失败");
}
