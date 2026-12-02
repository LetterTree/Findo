//! Windows 桌面程序入口。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    finedo::run();
}
