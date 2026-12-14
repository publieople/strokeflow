//! 把钴蓝彗尾图标嵌进 strokeflow-gpui.exe，让窗口与任务栏使用正式图标。
fn main() {
    // 调试构建下设置页的巨型渲染函数叠加会超出 Windows 主线程默认 1MB 栈。
    // 提高保留大小（按需提交，不影响 release 实际内存）。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        println!("cargo:rustc-link-arg=/STACK:16777216");
    }
    println!("cargo:rerun-if-changed=icons/strokeflow.ico");
    println!("cargo:rerun-if-changed=strokeflow.rc");
    embed_resource::compile("strokeflow.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("嵌入图标资源失败");
}
