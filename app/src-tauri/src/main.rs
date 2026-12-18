// Niente finestra di console su Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    gvmr_app_lib::run()
}
