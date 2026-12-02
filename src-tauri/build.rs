//! 构建入口只为桌面目标生成 Tauri 资源。

fn main() {
    #[cfg(feature = "desktop")]
    tauri_build::build();
}
