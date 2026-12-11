fn main() {
    // 换图标文件后要重跑构建脚本，否则 exe 里嵌的还是旧资源
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    tauri_build::build()
}
