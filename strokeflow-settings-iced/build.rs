//! 把图标嵌进最终的 strokeflow.exe：文件图标取 1 号资源，托盘图标取 2 号资源。
//!
//! 图标文件与 strokeflow-win 共用同一份，免得两处图标以后长得不一样。

fn main() {
    println!("cargo:rerun-if-changed=strokeflow.rc");
    println!("cargo:rerun-if-changed=../strokeflow-win/icons/strokeflow.ico");
    println!("cargo:rerun-if-changed=../strokeflow-win/icons/tray.ico");
    embed_resource::compile("strokeflow.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("嵌入图标资源失败");
}
