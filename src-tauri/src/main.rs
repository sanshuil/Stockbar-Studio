// 发布版本隐藏控制台窗口，保持菜单栏面板体验。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    stockbar_studio_lib::run()
}
